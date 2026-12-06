pub const OPEN: u8 = 1;
pub const DATA: u8 = 2;
pub const CLOSE: u8 = 3;

pub struct MuxFrame {
    pub ty: u8,
    pub channel: u32,
    pub payload: Vec<u8>,
}

pub fn encode_frame(ty: u8, channel: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(ty);
    out.extend_from_slice(&channel.to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn decode_frame(buf: &[u8]) -> Result<MuxFrame, String> {
    if buf.len() < 5 {
        return Err("mux frame too short".into());
    }
    Ok(MuxFrame {
        ty: buf[0],
        channel: u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]),
        payload: buf[5..].to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_mux_round_trips_type_channel_payload() {
        let d = decode_frame(&encode_frame(DATA, 42, b"hello")).unwrap();
        assert_eq!(d.ty, DATA);
        assert_eq!(d.channel, 42);
        assert_eq!(d.payload, b"hello");
    }

    #[test]
    fn remote_mux_handles_empty_payload() {
        let f = encode_frame(OPEN, 7, &[]);
        assert_eq!(f, [1, 0, 0, 0, 7]);
        let d = decode_frame(&f).unwrap();
        assert_eq!(d.ty, OPEN);
        assert_eq!(d.channel, 7);
        assert!(d.payload.is_empty());
    }

    #[test]
    fn remote_mux_preserves_binary_payload_exactly() {
        let raw = [0u8, 1, 2, 255, 254, 0, 5];
        assert_eq!(decode_frame(&encode_frame(DATA, 1, &raw)).unwrap().payload, raw);
    }

    #[test]
    fn remote_mux_channel_is_big_endian() {
        assert_eq!(encode_frame(CLOSE, 0x01020304, &[]), [3, 1, 2, 3, 4]);
    }
}
