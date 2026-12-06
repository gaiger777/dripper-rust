use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce, Tag};
use hkdf::Hkdf;
use rand::RngCore;
use sha2::Sha256;

const IV_LEN: usize = 12;
const TAG_LEN: usize = 16;

pub type Key = [u8; 32];

pub fn derive_key(secret: &str) -> Key {
    let mut key = [0u8; 32];
    Hkdf::<Sha256>::new(Some(&[]), secret.as_bytes())
        .expand(b"dripper-relay-v1", &mut key)
        .expect("32 bytes is a valid HKDF-SHA256 length");
    key
}

// Wire layout matches node:crypto in electron/remote/crypto.ts: iv | tag | ct.
pub fn seal(key: &Key, plaintext: &[u8]) -> Vec<u8> {
    let mut iv = [0u8; IV_LEN];
    rand::thread_rng().fill_bytes(&mut iv);
    seal_with_iv(key, &iv, plaintext)
}

fn seal_with_iv(key: &Key, iv: &[u8; IV_LEN], plaintext: &[u8]) -> Vec<u8> {
    let mut ct = plaintext.to_vec();
    let tag = Aes256Gcm::new(key.into())
        .encrypt_in_place_detached(Nonce::from_slice(iv), &[], &mut ct)
        .expect("AES-GCM plaintext within size limits");
    let mut out = Vec::with_capacity(IV_LEN + TAG_LEN + ct.len());
    out.extend_from_slice(iv);
    out.extend_from_slice(&tag);
    out.extend_from_slice(&ct);
    out
}

pub fn open(key: &Key, blob: &[u8]) -> Result<Vec<u8>, String> {
    if blob.len() < IV_LEN + TAG_LEN {
        return Err("sealed blob too short".into());
    }
    let (iv, rest) = blob.split_at(IV_LEN);
    let (tag, ct) = rest.split_at(TAG_LEN);
    let mut pt = ct.to_vec();
    Aes256Gcm::new(key.into())
        .decrypt_in_place_detached(Nonce::from_slice(iv), &[], &mut pt, Tag::from_slice(tag))
        .map_err(|_| "Unsupported state or unable to authenticate data".to_string())?;
    Ok(pt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_crypto_seal_then_open_round_trips() {
        let key = derive_key("TESTSECRET123456");
        let msg = b"daemon frame bytes";
        assert_eq!(open(&key, &seal(&key, msg)).unwrap(), msg);
    }

    #[test]
    fn remote_crypto_different_secrets_cannot_open() {
        let blob = seal(&derive_key("alpha"), b"x");
        assert!(open(&derive_key("beta"), &blob).is_err());
    }

    #[test]
    fn remote_crypto_tampered_ciphertext_is_rejected() {
        let key = derive_key("alpha");
        let mut blob = seal(&key, b"x");
        let last = blob.len() - 1;
        blob[last] ^= 0xff;
        assert!(open(&key, &blob).is_err());
    }

    #[test]
    fn remote_crypto_each_seal_uses_a_fresh_nonce() {
        let key = derive_key("alpha");
        assert_ne!(seal(&key, b"same"), seal(&key, b"same"));
    }

    #[test]
    fn remote_crypto_short_blob_is_rejected() {
        assert!(open(&derive_key("alpha"), &[1, 2, 3, 4, 5]).is_err());
    }

    // Vectors produced by Node with the exact algorithm of
    // electron/remote/crypto.ts (hkdfSync sha256, empty salt, info
    // "dripper-relay-v1"; aes-256-gcm, iv|tag|ct), fixed iv for determinism:
    //   node -e 'const c=require("crypto");
    //     const k=Buffer.from(c.hkdfSync("sha256",Buffer.from("ROOMSECRET-0123456789ABCDEFGHJK"),
    //       Buffer.alloc(0),Buffer.from("dripper-relay-v1"),32));
    //     const iv=Buffer.from("000102030405060708090a0b","hex");
    //     const ci=c.createCipheriv("aes-256-gcm",k,iv);
    //     const ct=Buffer.concat([ci.update(Buffer.from("\x02\x00\x00\x00\x07hello from node")),ci.final()]);
    //     console.log(k.toString("hex"),Buffer.concat([iv,ci.getAuthTag(),ct]).toString("hex"))'
    const NODE_KEY: &str = "164de9e284a6201e716a519c12b89bbcaa86e88c07a257933ec5cffccb854559";
    const NODE_BLOB: &str = "000102030405060708090a0b6aa8e1fb78d4548516c53cfd69b4933e3094ae1358798c1ff2f9d0f708d4993208312dd1";

    #[test]
    fn remote_crypto_interop_with_node() {
        let key = derive_key("ROOMSECRET-0123456789ABCDEFGHJK");
        assert_eq!(hex::encode(key), NODE_KEY);
        let blob = hex::decode(NODE_BLOB).unwrap();
        let pt = open(&key, &blob).unwrap();
        assert_eq!(pt, b"\x02\x00\x00\x00\x07hello from node");
        let iv: [u8; 12] = blob[..12].try_into().unwrap();
        assert_eq!(seal_with_iv(&key, &iv, &pt), blob);
    }
}
