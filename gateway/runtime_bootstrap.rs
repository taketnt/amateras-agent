//! Short-lived, single-use local bootstrap grants. Persist neither tickets nor secrets.
use super::{control_socket::PeerSubject, session_contract::SessionActor};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Mutex,
    time::{Duration, Instant},
};
pub const DASHBOARD_LOGIN: &str = "dashboard-login";
pub const TTL_SECONDS: u64 = 30;
pub const MAX_ENTRIES: usize = 1024;
pub(crate) fn capabilities(purpose: &str) -> Option<&'static [&'static str]> {
    Some(match purpose {
        "interactive" => &[
            "session:create",
            "session:read",
            "session:submit",
            "session:control",
            "session:approve",
            "session:respond",
        ],
        "native-http" => &["http:owner"],
        "native-profile-create" => &["profiles:create"],
        "native-profile-registry" => &["profiles:registry"],
        "exposure" => &["transport:delegate"],
        "worker-adoption" => &["worker:adopt"],
        _ => return None,
    })
}
pub struct Grant {
    pub instance_id: String,
    pub profile_id: String,
    pub subject: String,
    pub purpose: String,
    pub scope: String,
    pub capabilities: BTreeSet<String>,
    pub refuse_restart_wait: bool,
    pub via: Option<String>,
}
impl Grant {
    pub fn into_session_actor(self, transport_id: String) -> Result<SessionActor, &'static str> {
        if self.purpose != "interactive" || transport_id.is_empty() {
            return Err("invalid interactive binding");
        }
        Ok(SessionActor {
            subject: self.subject,
            profile_id: self.profile_id,
            capabilities: self.capabilities,
            transport_id,
        })
    }
}
fn encode(input: &[u8; 32]) -> String {
    const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(43);
    for block in input.chunks(3) {
        let word = u32::from_be_bytes([
            0,
            block[0],
            block.get(1).copied().unwrap_or_default(),
            block.get(2).copied().unwrap_or_default(),
        ]);
        for i in 0..=block.len() {
            out.push(URL[((word >> (18 - 6 * i)) & 63) as usize] as char)
        }
    }
    out
}
fn digest(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}
pub struct TicketStore {
    instance_id: String,
    profiles: BTreeSet<String>,
    entries: Mutex<HashMap<[u8; 32], (Instant, Grant)>>,
}
impl TicketStore {
    pub fn new(instance_id: &str, profiles: BTreeSet<String>) -> Result<Self, &'static str> {
        if instance_id.trim().is_empty()
            || profiles.is_empty()
            || profiles.iter().any(|name| name.trim().is_empty())
        {
            return Err("missing runtime binding");
        }
        Ok(Self {
            instance_id: instance_id.into(),
            profiles,
            entries: Mutex::new(HashMap::new()),
        })
    }
    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }
    /// Called from ControlHost::mint_ticket after authorization. Use only an OS random source.
    pub fn mint_with(
        &self,
        peer: &PeerSubject,
        params: &Value,
        fill: impl FnOnce(&mut [u8; 32]) -> std::io::Result<()>,
    ) -> Result<String, &'static str> {
        let denied = "bootstrap binding rejected";
        let profile = params["profile_id"].as_str().ok_or(denied)?;
        let purpose = params["purpose"].as_str().ok_or(denied)?;
        let scope = params
            .get("scope")
            .map_or(Some("profile"), Value::as_str)
            .ok_or(denied)?;
        if params["instance_id"] != self.instance_id.as_str()
            || !self.profiles.contains(profile)
            || peer.subject().is_empty()
            || params.get("subject").is_some_and(|v| v != peer.subject())
            || !(scope == "profile" || scope == "host" && purpose == "interactive")
            || params
                .get("via")
                .is_some_and(|v| v != DASHBOARD_LOGIN || purpose != "interactive")
            || params.get("restart_wait").is_some_and(|v| v != "refuse")
        {
            return Err(denied);
        }
        let capabilities = capabilities(purpose)
            .ok_or(denied)?
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut entries = self
            .entries
            .lock()
            .map_err(|_| "ticket store unavailable")?;
        let now = Instant::now();
        entries.retain(|_, (expires, _)| *expires > now);
        if entries.len() >= MAX_ENTRIES {
            return Err("bootstrap capacity exhausted");
        }
        let mut random = [0u8; 32];
        fill(&mut random).map_err(|_| "secure random unavailable")?;
        let ticket = encode(&random);
        let key = digest(&ticket);
        if entries.contains_key(&key) {
            return Err("ticket collision");
        }
        let grant = Grant {
            instance_id: self.instance_id.clone(),
            profile_id: profile.into(),
            subject: peer.subject().into(),
            purpose: purpose.into(),
            scope: scope.into(),
            capabilities,
            refuse_restart_wait: params.get("restart_wait").is_some(),
            via: params["via"].as_str().map(str::to_owned),
        };
        entries.insert(key, (now + Duration::from_secs(TTL_SECONDS), grant));
        Ok(ticket)
    }
    #[cfg(unix)]
    pub fn mint(&self, peer: &PeerSubject, params: &Value) -> Result<String, &'static str> {
        use std::io::Read;
        self.mint_with(peer, params, |bytes| {
            std::fs::File::open("/dev/urandom")?.read_exact(bytes)
        })
    }
    pub fn redeem(
        &self,
        ticket: &str,
        profile: Option<&str>,
        purpose: &str,
    ) -> Result<Grant, &'static str> {
        let invalid = "invalid bootstrap ticket";
        if ticket.len() != 43 {
            return Err(invalid);
        }
        let key = digest(ticket);
        let mut entries = self.entries.lock().map_err(|_| invalid)?;
        let (expires, grant) = entries.get(&key).ok_or(invalid)?;
        if *expires <= Instant::now() {
            entries.remove(&key);
            return Err("expired bootstrap ticket");
        }
        if grant.purpose != purpose
            || !self.profiles.contains(&grant.profile_id)
            || profile.is_some_and(|p| p != grant.profile_id)
        {
            return Err("bootstrap binding rejected");
        }
        entries.remove(&key).map(|(_, grant)| grant).ok_or(invalid)
    }
    pub fn outstanding(&self) -> bool {
        self.entries.lock().map_or(true, |items| {
            items.values().any(|(expires, _)| *expires > Instant::now())
        })
    }
    pub fn revoke(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear()
    }
}

#[cfg(all(test, unix))]
#[test]
fn bound_tickets_expire_revoke_and_are_single_use() {
    use serde_json::json;
    use std::{
        fs,
        os::unix::fs::{DirBuilderExt, MetadataExt},
        sync::atomic::{AtomicUsize, Ordering},
    };
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let home = std::env::temp_dir().join(format!(
        "aa-grants-{}-{}-{}",
        std::process::id(),
        crate::cron::jobs_time::now_epoch(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
    let home = home.canonicalize().unwrap();
    let uid = home.metadata().unwrap().uid();
    let peer = PeerSubject::from_socket_credentials(&home, uid, uid, None).unwrap();
    let store = TicketStore::new("instance", BTreeSet::from(["p".to_owned()])).unwrap();
    let mut params = json!({"instance_id":"instance","profile_id":"p","purpose":"interactive","scope":"host","via":DASHBOARD_LOGIN,"restart_wait":"refuse"});
    let ticket = store.mint(&peer, &params).unwrap();
    assert_eq!(ticket.len(), 43);
    assert!(store.outstanding());
    assert!(store.redeem(&ticket, Some("other"), "interactive").is_err());
    assert!(store.redeem(&ticket, None, "worker-adoption").is_err());
    let grant = store.redeem(&ticket, None, "interactive").unwrap();
    assert_eq!(grant.subject, peer.subject());
    assert_eq!(grant.via.as_deref(), Some(DASHBOARD_LOGIN));
    assert!(grant.refuse_restart_wait);
    assert_eq!(grant.capabilities.len(), 6);
    assert!(store.redeem(&ticket, None, "interactive").is_err());
    assert!(!store.outstanding());
    params["purpose"] = json!("native-http");
    assert!(store.mint(&peer, &params).is_err());
    params["scope"] = json!("profile");
    assert!(store.mint(&peer, &params).is_err());
    params.as_object_mut().unwrap().remove("via");
    let ticket = store.mint(&peer, &params).unwrap();
    store
        .entries
        .lock()
        .unwrap()
        .get_mut(&digest(&ticket))
        .unwrap()
        .0 = Instant::now();
    assert!(!store.outstanding());
    assert_eq!(
        store.redeem(&ticket, None, "native-http").err(),
        Some("expired bootstrap ticket")
    );
    for purpose in [
        "native-http",
        "native-profile-create",
        "native-profile-registry",
        "exposure",
        "worker-adoption",
    ] {
        params["purpose"] = json!(purpose);
        let key = store.mint(&peer, &params).unwrap();
        let grant = store.redeem(&key, Some("p"), purpose).unwrap();
        assert_eq!(grant.capabilities.len(), 1);
        assert!(!grant.capabilities.contains("session:submit"));
    }
    let ticket = store.mint(&peer, &params).unwrap();
    store.revoke();
    assert!(store.redeem(&ticket, None, "worker-adoption").is_err());
    assert_eq!((TTL_SECONDS, MAX_ENTRIES), (30, 1024));
    for i in 0..MAX_ENTRIES {
        store
            .mint_with(&peer, &params, |bytes| {
                bytes[..8].copy_from_slice(&(i as u64).to_be_bytes());
                Ok(())
            })
            .unwrap();
    }
    assert!(store.mint(&peer, &params).is_err());
    fs::remove_dir(home).unwrap();
}
