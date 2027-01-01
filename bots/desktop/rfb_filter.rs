//! Filter client input on an already authorized, host-managed RFB stream.
const MAX_CUT_TEXT: usize = 256 * 1024;
fn length(bytes: &[u8]) -> Result<Option<usize>, &'static str> {
    let Some(&tag) = bytes.first() else {
        return Ok(None);
    };
    let size = match tag {
        0 => 20,
        3 | 150 => 10,
        4 => 8,
        5 => 6,
        255 => 12,
        2 if bytes.len() >= 4 => 4 + 4 * usize::from(u16::from_be_bytes([bytes[2], bytes[3]])),
        6 if bytes.len() >= 8 => {
            let len = i32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]).unsigned_abs()
                as usize;
            if len > MAX_CUT_TEXT {
                return Err("clipboard message too large");
            }
            8 + len
        }
        248 if bytes.len() >= 9 => 9 + usize::from(bytes[8]),
        251 if bytes.len() >= 8 => 8 + 16 * usize::from(bytes[6]),
        2 | 6 | 248 | 251 => return Ok(None),
        _ => return Err("unknown RFB client message"),
    };
    Ok(Some(size))
}
pub struct RfbClientFilter<F> {
    allow_input: F,
    buffer: Vec<u8>,
    handshake_left: usize,
    failed: bool,
}
impl<F: FnMut() -> bool> RfbClientFilter<F> {
    pub fn new(allow_input: F) -> Self {
        Self {
            allow_input,
            buffer: vec![],
            handshake_left: 14,
            failed: false,
        }
    }
    pub fn feed(&mut self, chunk: &[u8]) -> Result<Vec<u8>, &'static str> {
        if self.failed {
            return Err("stream closed");
        }
        let mut out = Vec::new();
        let head = self.handshake_left.min(chunk.len());
        if head > 0 {
            out.extend_from_slice(&chunk[..head]);
            self.handshake_left -= head;
            if self.handshake_left == 0 {
                out[head - 1] = 1;
            }
        }
        self.buffer.extend_from_slice(&chunk[head..]);
        let mut start = 0;
        while start < self.buffer.len() {
            let bytes = &self.buffer[start..];
            let n = match length(bytes) {
                Ok(Some(n)) if n <= bytes.len() => n,
                Ok(_) => break,
                Err(e) => {
                    self.failed = true;
                    self.buffer.clear();
                    return Err(e);
                }
            };
            if !matches!(bytes[0], 4 | 5 | 6 | 251 | 255) || (self.allow_input)() {
                out.extend_from_slice(&bytes[..n]);
            }
            start += n;
        }
        self.buffer.drain(..start);
        Ok(out)
    }
}
pub const SET_DESKTOP_SIZE: usize = 251;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_frames_and_revoked_input() {
        let mut filter = RfbClientFilter::new(|| false);
        assert_eq!(filter.feed(&[0; 13]).unwrap(), vec![0; 13]);
        assert_eq!(filter.feed(&[0, 5, 1]).unwrap(), vec![1]);
        let mut rest = vec![0; 4];
        rest.extend([3; 10]);
        assert_eq!(filter.feed(&rest).unwrap(), vec![3; 10]);
        assert!(filter.feed(&[6, 0, 0, 0, 128, 0, 0, 0]).is_err());
        assert!(filter.feed(&[3; 10]).is_err());
    }
}
