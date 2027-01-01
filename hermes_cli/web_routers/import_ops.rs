use sha2::{Digest, Sha256};
/// A missing key calls for a fresh host-issued action ID.
pub fn action_id(profile: Option<&str>, key: &str) -> Option<String> {
    if key.is_empty() || key.contains('\0') || profile.is_some_and(|p| p.contains('\0')) {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(profile.unwrap_or(""));
    digest.update([0]);
    digest.update(key);
    Some(format!("{:x}", digest.finalize())[..32].into())
}
pub fn refuse_superseded_undo(expected: &str, last: Option<&str>) -> Result<(), u16> {
    if !expected.is_empty() && last == Some(expected) {
        Ok(())
    } else {
        Err(409)
    }
}

pub const REQUEST_KEY_MAX: usize = 128;

crate::native::inputs::required! {
    Response {
        pid,
    }
}
