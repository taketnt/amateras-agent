//! Cache identities never contain the supplied key.
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};
pub type EndpointMemoKey = (String, String);

#[derive(Clone, Copy)]
pub enum CredentialIdentity<'a> {
    Anonymous,
    Static(&'a str),
    Source(&'a str),
    Minted(u64),
}
impl CredentialIdentity<'_> {
    pub fn minted() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self::Minted(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}
pub(crate) fn fingerprint(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let digest = format!("{:x}", Sha256::digest(value.as_bytes()));
    format!("sha256:{}", &digest[..16])
}
pub fn endpoint_memo_key(normalized: &str, identity: CredentialIdentity<'_>) -> EndpointMemoKey {
    let slot = match identity {
        CredentialIdentity::Anonymous => String::new(),
        CredentialIdentity::Static(s) => fingerprint(s),
        CredentialIdentity::Source(s) if !s.is_empty() => format!("source:{}", fingerprint(s)),
        CredentialIdentity::Source(_) => {
            return endpoint_memo_key(normalized, CredentialIdentity::minted())
        }
        CredentialIdentity::Minted(n) => format!("minted:{n:x}"),
    };
    (normalized.into(), slot)
}
pub fn endpoint_disk_slot((url, slot): &EndpointMemoKey) -> Option<String> {
    if slot.is_empty() {
        Some(url.clone())
    } else if slot.starts_with("minted:") {
        None
    } else {
        Some(format!("{url} [{slot}]"))
    }
}

#[test]
fn catalog_slots_do_not_share_credentials_or_persist_minted_ids() {
    use CredentialIdentity::*;
    let slot = |credential| endpoint_memo_key("url", credential);
    assert_eq!(slot(Anonymous), slot(Static("")));
    assert_eq!(endpoint_disk_slot(&slot(Anonymous)).as_deref(), Some("url"));
    assert_eq!(
        endpoint_disk_slot(&slot(Static("abc"))).as_deref(),
        Some("url [sha256:ba7816bf8f01cfea]")
    );
    assert_eq!(
        endpoint_disk_slot(&slot(Source("abc"))).as_deref(),
        Some("url [source:sha256:ba7816bf8f01cfea]")
    );
    let source = CredentialIdentity::minted();
    assert_eq!(slot(source), slot(source));
    assert_ne!(slot(source), slot(CredentialIdentity::minted()));
    assert_eq!(endpoint_disk_slot(&slot(source)), None);
}
