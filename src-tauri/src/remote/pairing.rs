use rand::RngCore;

const ALPH: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"; // Crockford base32, no I/L/O/U

fn b32(buf: &[u8]) -> String {
    let mut bits = 0u32;
    let mut value = 0u32;
    let mut out = String::new();
    for &byte in buf {
        value = (value << 8) | byte as u32;
        bits += 8;
        while bits >= 5 {
            out.push(ALPH[((value >> (bits - 5)) & 31) as usize] as char);
            bits -= 5;
        }
        value &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(ALPH[((value << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn random_b32(n: usize) -> String {
    let mut buf = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut buf);
    b32(&buf)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PairCode {
    pub room: String,
    pub secret: String,
}

pub fn generate_code() -> PairCode {
    PairCode { room: random_b32(8), secret: random_b32(20) }
}

pub fn format_code(c: &PairCode) -> String {
    format!("{}-{}", c.room, c.secret)
}

pub fn parse_code(s: &str) -> Result<PairCode, String> {
    let (room, secret) = s.split_once('-').ok_or("invalid pairing code")?;
    Ok(PairCode { room: room.to_string(), secret: secret.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_pairing_generated_code_round_trips() {
        let c = generate_code();
        assert_eq!(parse_code(&format_code(&c)).unwrap(), c);
    }

    #[test]
    fn remote_pairing_room_and_secret_have_high_entropy_length() {
        let c = generate_code();
        assert!(c.room.len() >= 10, "room too short: {}", c.room);
        assert!(c.secret.len() >= 25, "secret too short: {}", c.secret);
        assert_eq!((c.room.len(), c.secret.len()), (13, 32));
    }

    #[test]
    fn remote_pairing_two_codes_differ() {
        assert_ne!(format_code(&generate_code()), format_code(&generate_code()));
    }

    #[test]
    fn remote_pairing_parse_splits_only_on_first_separator() {
        let p = parse_code("ABCDE-FG-HI").unwrap();
        assert_eq!(p.room, "ABCDE");
        assert_eq!(p.secret, "FG-HI");
        assert!(parse_code("NOSEP").is_err());
    }

    // Same bytes through electron/remote/pairing.ts b32():
    //   [0x00,0x01,0xfe,0xff,0x10,0x80,0x7f,0x42] → "000ZXZRGG1ZM4"
    #[test]
    fn remote_pairing_b32_matches_electron() {
        assert_eq!(b32(&[0x00, 0x01, 0xfe, 0xff, 0x10, 0x80, 0x7f, 0x42]), "000ZXZRGG1ZM4");
    }
}
