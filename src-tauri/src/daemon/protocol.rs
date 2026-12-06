use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use serde::Serialize;

// v3: re-attach no longer replays raw scrollback bytes. The daemon owns a
// headless screen model and sends a serialized CLEAN_FRAME (clean repaint) the
// renderer resets-and-writes. Bumped so a surviving v2 daemon — which would
// send a raw-byte REPLAY the renderer no longer knows how to reset against — is
// rejected via STALE instead of corrupting the screen.
pub const PROTOCOL_VERSION: u32 = 3;

// Code identity of this process, frozen at first use. Without build.rs there is
// no compile-time timestamp, so unless DRIPPER_BUILD_ID is set at compile time
// we take the executable's mtime once at startup: every rebuild changes it, and
// a daemon that survived a rebuild keeps the old value it captured, so the
// HELLO identity echo forces STALE → kill + respawn exactly like Electron's
// vite-injected __BUILD_ID__. Must not contain ':' (see protocol_of).
static BUILD_ID: LazyLock<String> = LazyLock::new(|| {
    let stamp = option_env!("DRIPPER_BUILD_ID")
        .map(str::to_string)
        .unwrap_or_else(exe_stamp);
    format!("{}+{}", env!("CARGO_PKG_VERSION"), stamp).replace(':', "_")
});

static DAEMON_IDENTITY: LazyLock<String> =
    LazyLock::new(|| format!("{PROTOCOL_VERSION}:{}", *BUILD_ID));

fn exe_stamp() -> String {
    std::env::current_exe()
        .and_then(std::fs::metadata)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis().to_string())
        .unwrap_or_else(|| "dev".into())
}

pub fn build_id() -> &'static str {
    &BUILD_ID
}

// PROTOCOL_VERSION gates genuine wire-format breaks; BUILD_ID gates code
// identity. Either differing means a LOCAL daemon must be replaced.
pub fn daemon_identity() -> &'static str {
    &DAEMON_IDENTITY
}

// The wire-compatibility part of an identity. A BUILD_ID-only difference is
// wire-compatible, so the daemon gates connections on this, not the identity.
pub fn protocol_of(identity: &str) -> &str {
    identity.split(':').next().unwrap_or("")
}

#[allow(non_snake_case)]
pub mod F {
    pub const HELLO: u8 = 1;
    pub const STALE: u8 = 2;
    pub const REQ: u8 = 3;
    pub const RESP: u8 = 4;
    pub const ATTACH: u8 = 10;
    pub const INPUT: u8 = 11;
    pub const RESIZE: u8 = 12;
    pub const DETACH: u8 = 13;
    pub const UPLOAD_BEGIN: u8 = 14;
    pub const UPLOAD_CHUNK: u8 = 15;
    pub const UPLOAD_END: u8 = 16;
    pub const OUTPUT: u8 = 20;
    pub const EXIT: u8 = 21;
    pub const ERROR: u8 = 22;
    pub const CLEAN_FRAME: u8 = 23;
    pub const UPLOADED: u8 = 24;
    pub const UPLOAD_ACK: u8 = 25;
    pub const SIZE: u8 = 26;
    pub const SUBSCRIBE: u8 = 30;
    pub const CHANGED: u8 = 31;
}

// Per-frame ceiling — a misbehaving-peer guard, NOT the upload size limit.
// Attachments stream as UPLOAD_CHUNK frames, so this only has to exceed one
// chunk + header.
pub const MAX: usize = 16 * 1024 * 1024;

pub fn encode_frame(ty: u8, payload: &[u8]) -> Result<Vec<u8>, String> {
    if payload.len() > MAX {
        return Err(format!("frame too large: {}", payload.len()));
    }
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(ty);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

// JSON frames are always tiny, so the size check cannot fail.
pub fn encode_json<T: Serialize + ?Sized>(ty: u8, obj: &T) -> Vec<u8> {
    let body = serde_json::to_vec(obj).unwrap_or_else(|_| b"null".to_vec());
    encode_frame(ty, &body).unwrap_or_default()
}

// Incremental reader: feed socket chunks, emit complete frames.
#[derive(Default)]
pub struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    pub fn push(&mut self, chunk: &[u8], mut on_frame: impl FnMut(u8, &[u8])) -> Result<(), String> {
        self.buf.extend_from_slice(chunk);
        let mut off = 0;
        let res = loop {
            let rest = &self.buf[off..];
            if rest.len() < 5 {
                break Ok(());
            }
            let len = u32::from_be_bytes([rest[1], rest[2], rest[3], rest[4]]) as usize;
            if len > MAX {
                break Err(format!("frame too large: {len}"));
            }
            if rest.len() < 5 + len {
                break Ok(());
            }
            on_frame(rest[0], &rest[5..5 + len]);
            off += 5 + len;
        };
        self.buf.drain(..off);
        res
    }

    // Like push, but collects the frames so the caller can await between them.
    pub fn frames(&mut self, chunk: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, String> {
        let mut out = Vec::new();
        self.push(chunk, |t, p| out.push((t, p.to_vec())))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daemon_protocol_frame_round_trip_via_reader() {
        let bytes = encode_frame(F::OUTPUT, b"hello").unwrap();
        let mut r = FrameReader::default();
        let got = r.frames(&bytes).unwrap();
        assert_eq!(got, vec![(F::OUTPUT, b"hello".to_vec())]);
    }

    #[test]
    fn daemon_protocol_split_bytes_reassemble() {
        let mut full = vec![F::INPUT, 0, 0, 0, 3];
        full.extend_from_slice(b"abc");
        let mut r = FrameReader::default();
        assert!(r.frames(&full[..2]).unwrap().is_empty());
        let got = r.frames(&full[2..]).unwrap();
        assert_eq!(got, vec![(F::INPUT, b"abc".to_vec())]);
    }

    #[test]
    fn daemon_protocol_header_matches_electron_layout() {
        let f = encode_json(F::HELLO, &serde_json::json!({ "ver": "3:x" }));
        assert_eq!(f[0], 1);
        assert_eq!(&f[1..5], &(f.len() as u32 - 5).to_be_bytes());
        assert_eq!(&f[5..], br#"{"ver":"3:x"}"#);
        assert_eq!(encode_json(F::DETACH, &serde_json::Value::Null)[5..], *b"null");
    }

    #[test]
    fn daemon_protocol_oversized_frame_rejected() {
        let mut r = FrameReader::default();
        let mut hdr = vec![F::OUTPUT];
        hdr.extend_from_slice(&((MAX as u32) + 1).to_be_bytes());
        assert!(r.frames(&hdr).is_err());
    }

    #[test]
    fn daemon_protocol_version_and_identity() {
        assert!(PROTOCOL_VERSION > 0);
        assert_eq!(protocol_of(daemon_identity()), "3");
        assert!(!build_id().contains(':'));
        assert_eq!(protocol_of("999:abc"), "999");
    }
}
