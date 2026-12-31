//! Stable SQLite identity keys. The legacy session reader accepts omitted namespaces.
use crate::persistence::authority::bindings::local_session_id;
pub use crate::persistence::{
    authority::{
        bindings::{cron_request_id, cron_run_from_request, legacy_cron_run_job},
        vocabulary::{admission_fingerprint, CRON_PRINCIPAL_ID, CRON_REQUEST_PREFIX},
    },
    core::keys::profile_from_session_key_namespace,
};

pub fn prefix_range(prefix: &str) -> Option<(&str, String)> {
    let (i, last) = prefix.char_indices().next_back()?;
    let end = char::from_u32(u32::from(last) + 1)?;
    Some((prefix, format!("{}{end}", &prefix[..i])))
}
pub fn cron_request_range(job_id: &str) -> (String, String) {
    let start = cron_request_id(job_id, "");
    let upper = prefix_range(&start).expect("cron request ends in colon").1;
    (start, upper)
}
pub fn local_identity(profile: &str, principal: &str, request: &str) -> String {
    local_session_id(profile, principal, request).0
}
pub fn profile_from_session_key(key: &str) -> Option<&str> {
    let namespace = key.strip_prefix("agent:")?.split(':').next()?;
    Some(profile_from_session_key_namespace(
        if namespace.is_empty() {
            "main"
        } else {
            namespace
        },
    ))
}
crate::native::patterns::compiled!(LEGACY_CRON_RUN_ID_PATTERN, r#"^cron_(.+)_\d{8}_\d{6}$"#);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_and_legacy_namespaces() {
        assert_eq!(
            cron_request_range("a:b"),
            ("cron:a:b:".into(), "cron:a:b;".into())
        );
        assert_eq!(prefix_range("αβ"), Some(("αβ", "αγ".into())));
        assert_eq!(profile_from_session_key("agent:"), Some("default"));
        assert_eq!(profile_from_session_key("agent:main~"), Some("main"));
        assert_eq!(profile_from_session_key("chat:abc"), None);
    }
}
