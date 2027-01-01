//! Compare the local checkout with the revision captured on boot.
fn object_id(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn only_acceptor_changed(
    boot: &str,
    disk: &str,
    diff: impl FnOnce(&str, &str) -> Option<Vec<u8>>,
) -> bool {
    let Some((left, a)) = boot.rsplit_once(':') else {
        return false;
    };
    let Some((right, b)) = disk.rsplit_once(':') else {
        return false;
    };
    if left != right || !object_id(a) || !object_id(b) || a.len() != b.len() {
        return false;
    }
    let Some(raw) = diff(a, b) else { return false };
    let Ok(text) = std::str::from_utf8(&raw) else {
        return false;
    };
    let Some(header) = text.strip_suffix(" M\0gateway/listener/accept.rs\0") else {
        return false;
    };
    let fields: Vec<_> = header.split(' ').collect();
    fields.len() == 4
        && matches!(fields[0], ":100644" | ":100755")
        && matches!(fields[1], "100644" | "100755")
        && fields[2..]
            .iter()
            .all(|s| s.len() == b.len() && object_id(s))
}
fn short(fp: &str) -> String {
    let id = fp.rsplit(':').next().unwrap_or(fp);
    if id.is_empty() {
        return fp.into();
    }
    id.chars().take(10).collect()
}
pub fn current_code_sha(fp: &str) -> Option<&str> {
    fp.rsplit(':')
        .next()
        .filter(|s| !s.is_empty() && *s != "unresolved")
}
#[derive(Default)]
pub struct CodeSkew {
    boot: Option<String>,
    listener_only: Option<String>,
}
impl CodeSkew {
    pub fn record_boot_fingerprint(&mut self, read: impl FnOnce() -> Option<String>) {
        if self.boot.is_none() {
            self.boot = read()
        }
    }
    pub fn moved_fingerprint<'a>(&self, current: Option<&'a str>) -> Option<&'a str> {
        let boot = self.boot.as_deref()?;
        current.filter(|s| *s != boot)
    }
    pub fn accept_listener_only_move(
        &mut self,
        moved: &str,
        diff: impl FnOnce(&str, &str) -> Option<Vec<u8>>,
    ) {
        if self
            .boot
            .as_deref()
            .is_some_and(|s| only_acceptor_changed(s, moved, diff))
        {
            self.listener_only = Some(moved.into())
        }
    }
    pub fn detect_code_skew(&self, current: Option<&str>) -> Option<(String, String)> {
        let moved = self.moved_fingerprint(current)?;
        if self.listener_only.as_deref() == Some(moved) {
            return None;
        }
        Some((short(self.boot.as_deref()?), short(moved)))
    }
}

pub const GIT_TIMEOUT_S: f64 = 5.0;
