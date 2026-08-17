use bytes::{BufMut, Bytes, BytesMut};

pub const HEADER_LEN: usize = 4;

/// Maximum frame size to not reach. 
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

/// Allow to wrap payload in a frame: its length as a u32, then its bytes.
///
/// # Arguments
/// - `payload`: the encoded message to frame.
///
/// # Returns
/// The framed bytes
pub fn frame(payload: &[u8]) -> Bytes {
    let mut buf = BytesMut::with_capacity(HEADER_LEN + payload.len());
    buf.put_u32(payload.len() as u32);
    buf.extend_from_slice(payload);
    buf.freeze()
}

/// Allows to get the next frame from `buffer`, it's consuming it.
///
/// # Arguments
/// - `buffer`: the TCP frame buffer
///
/// # Returns
/// - `Ok(Some(payload))` on full fletch
/// - `Ok(None)` on un finished reading
/// - `Err` on length exceeds the maximum lenght
pub fn take_frame(buffer: &mut BytesMut) -> Result<Option<Bytes>, String> {
    if buffer.len() < HEADER_LEN {
        return Ok(None);
    }

    let declared = u32::from_be_bytes(buffer[..HEADER_LEN].try_into().unwrap()) as usize;
    if declared > MAX_FRAME_LEN {
        return Err(format!(
            "frame of {declared} bytes exceeds the {MAX_FRAME_LEN} byte maximum"
        ));
    }

    if buffer.len() < HEADER_LEN + declared {
        return Ok(None);
    }

    // The header is dropped, the payload handed out; whatever trails it is the
    // beginning of the next frame and stays in the buffer.
    let _ = buffer.split_to(HEADER_LEN);
    Ok(Some(buffer.split_to(declared).freeze()))
}

// ===============
// |    TESTS    |
// ===============

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_should_prefix_the_payload_with_its_length() {
        let framed = frame(b"abc");
        assert_eq!(&framed[..], &[0, 0, 0, 3, b'a', b'b', b'c']);
    }

    #[test]
    fn frame_should_encode_an_empty_payload() {
        assert_eq!(&frame(b"")[..], &[0, 0, 0, 0]);
    }

    #[test]
    fn take_frame_should_return_the_payload_of_a_complete_frame() {
        let mut buffer = BytesMut::from(&frame(b"payload")[..]);

        let taken = take_frame(&mut buffer).unwrap();

        assert_eq!(taken.as_deref(), Some(&b"payload"[..]));
        assert!(buffer.is_empty());
    }

    #[test]
    fn take_frame_should_return_none_when_the_header_is_incomplete() {
        let mut buffer = BytesMut::from(&[0u8, 0, 0][..]);

        assert_eq!(take_frame(&mut buffer).unwrap(), None);
        // Nothing consumed: the caller reads more and retries.
        assert_eq!(buffer.len(), 3);
    }

    #[test]
    fn take_frame_should_return_none_when_the_payload_is_incomplete() {
        let mut buffer = BytesMut::from(&frame(b"payload")[..HEADER_LEN + 2]);

        assert_eq!(take_frame(&mut buffer).unwrap(), None);
        assert_eq!(buffer.len(), HEADER_LEN + 2);
    }

    #[test]
    fn take_frame_should_leave_the_next_frame_in_the_buffer() {
        let mut buffer = BytesMut::new();
        buffer.extend_from_slice(&frame(b"first"));
        buffer.extend_from_slice(&frame(b"second"));

        assert_eq!(take_frame(&mut buffer).unwrap().as_deref(), Some(&b"first"[..]));
        assert_eq!(take_frame(&mut buffer).unwrap().as_deref(), Some(&b"second"[..]));
        assert_eq!(take_frame(&mut buffer).unwrap(), None);
    }

    #[test]
    fn take_frame_should_reassemble_a_frame_split_across_reads() {
        let framed = frame(b"payload");
        let mut buffer = BytesMut::from(&framed[..5]);

        assert_eq!(take_frame(&mut buffer).unwrap(), None);

        buffer.extend_from_slice(&framed[5..]);

        assert_eq!(take_frame(&mut buffer).unwrap().as_deref(), Some(&b"payload"[..]));
    }

    #[test]
    fn take_frame_should_take_an_empty_payload() {
        let mut buffer = BytesMut::from(&frame(b"")[..]);

        assert_eq!(take_frame(&mut buffer).unwrap().as_deref(), Some(&b""[..]));
    }

    #[test]
    fn take_frame_should_reject_a_length_over_the_maximum() {
        let mut buffer = BytesMut::new();
        buffer.put_u32(MAX_FRAME_LEN as u32 + 1);

        let result = take_frame(&mut buffer);

        assert!(result.is_err(), "an oversized length must not be treated as a short read");
    }

    #[test]
    fn take_frame_should_not_reject_a_length_at_the_maximum() {
        let mut buffer = BytesMut::new();
        buffer.put_u32(MAX_FRAME_LEN as u32);

        // Incomplete, but legal: the caller keeps reading rather than failing.
        assert_eq!(take_frame(&mut buffer).unwrap(), None);
    }
}
