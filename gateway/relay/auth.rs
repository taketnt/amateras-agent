//! Explicit, local relay ticket formatting. Signing keys remain inside the host.
pub const DEFAULT_UPGRADE_TTL_SECONDS: i64 = 300;
pub trait RelaySigner {
    fn hmac_sha256(&self, payload: &[u8]) -> Result<[u8; 32], &'static str>;
}

pub fn sign(payload: &str, signer: &dyn RelaySigner) -> Result<String, &'static str> {
    let bytes = signer
        .hmac_sha256(payload.as_bytes())
        .map_err(|_| "relay signing failed")?;
    use std::fmt::Write;
    let mut hex = String::with_capacity(64);
    for b in bytes {
        write!(hex, "{b:02x}").map_err(|_| "invalid signature encoding")?;
    }
    Ok(hex)
}

fn encode(data: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let mut word = [0u8; 4];
        word[1..=chunk.len()].copy_from_slice(chunk);
        let n = u32::from_be_bytes(word);
        for i in 0..=chunk.len() {
            out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

/// Opaque bearer ticket with no Debug or Display implementation.
pub struct Ticket(String);
impl Ticket {
    pub fn into_wire(self) -> String {
        self.0
    }
}

pub fn make_token(
    payload: &str,
    signer: &dyn RelaySigner,
    now: u64,
    ttl_seconds: i64,
) -> Result<Ticket, &'static str> {
    if payload.is_empty() || payload.chars().any(char::is_control) {
        return Err("invalid relay payload");
    }
    let exp = if ttl_seconds > 0 {
        now.checked_add(ttl_seconds as u64)
            .ok_or("expiration overflow")?
    } else {
        0
    };
    let signed = format!("{payload}:{exp}");
    let signature = sign(&signed, signer)?;
    Ok(Ticket(encode(format!("{signed}:{signature}").as_bytes())))
}

pub fn make_upgrade_token(
    gateway_id: &str,
    signer: &dyn RelaySigner,
    now: u64,
) -> Result<Ticket, &'static str> {
    make_token(gateway_id, signer, now, DEFAULT_UPGRADE_TTL_SECONDS)
}

#[test]
fn upgrade_signs_expiration_before_unpadded_encoding() {
    struct Expected(&'static str);
    impl RelaySigner for Expected {
        fn hmac_sha256(&self, payload: &[u8]) -> Result<[u8; 32], &'static str> {
            assert_eq!(payload, self.0.as_bytes());
            Ok([0xab; 32])
        }
    }
    let token = make_upgrade_token("gw", &Expected("gw:310"), 10).unwrap();
    assert_eq!(
        token.into_wire(),
        encode(format!("gw:310:{}", "ab".repeat(32)).as_bytes())
    );
    assert_eq!(encode(&[251, 255]), "-_8");
    assert!(make_token("gw", &Expected("gw:0"), 10, 0).is_ok());
    assert!(make_upgrade_token("gw", &Expected(""), u64::MAX).is_err());
}
