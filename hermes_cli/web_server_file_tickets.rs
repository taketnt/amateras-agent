//! Process-local grants for one authenticated file request scope.
use super::{
    browser_credential::{BrowserCredential, Generation},
    web_server_file_response::{OpenedFileResponse, ResponseSink},
    web_server_session_token::resolve_session_token_from,
};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const DOWNLOAD_TTL_SECONDS: u64 = 60;
pub const STREAM_TTL_SECONDS: u64 = 3600;
pub const DOWNLOAD_MAX_REDEMPTIONS: u8 = 3;
const MAX_TICKETS: usize = 1024;

#[derive(Clone)]
pub struct FileAuthority {
    pub target: PathBuf,
    pub homes: Vec<PathBuf>,
    /// Opaque key into the host's authorized workspace registry.
    pub workspace: Option<String>,
}

impl FileAuthority {
    pub fn check_live(&self, check: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
        for home in &self.homes {
            check(home)?;
        }
        Ok(())
    }

    /// Open under a profile lease. Keep the lease through validation and open,
    /// then release it before sending bytes over the pinned descriptor.
    pub fn dispatch_local<G>(
        &self,
        response: &OpenedFileResponse,
        lease: impl FnOnce(&[PathBuf]) -> io::Result<G>,
        check: impl Fn(&Path) -> io::Result<()>,
        checked_open: impl FnOnce(&Path) -> io::Result<File>,
        random: impl FnOnce() -> io::Result<[u8; 13]>,
        sink: &mut impl ResponseSink,
    ) -> io::Result<()> {
        if self.workspace.is_some() {
            return Err(io::Error::other("workspace reader required"));
        }
        response.dispatch(
            || {
                let _guard = lease(&self.homes)?;
                self.check_live(check)?;
                checked_open(&self.target)
            },
            random,
            sink,
        )
    }
}

#[derive(Clone, Copy)]
pub enum Admission {
    Browser(Generation),
    OtherAuthenticated,
}

struct Ticket {
    key: String,
    route: &'static str,
    query: Vec<(String, String)>,
    expires: Instant,
    remaining: Option<u8>,
    authority: FileAuthority,
    admission: Admission,
}

pub struct FileTickets {
    credentials: Arc<BrowserCredential>,
    tickets: Mutex<VecDeque<Ticket>>,
}

impl FileTickets {
    /// Install one registry per server. Bind the generation captured at admission,
    /// never a generation looked up later after a possible sign-out.
    pub fn new(credentials: Arc<BrowserCredential>) -> Result<Arc<Self>, &'static str> {
        let registry = Arc::new(Self {
            credentials,
            tickets: Mutex::default(),
        });
        let weak = Arc::downgrade(&registry);
        registry.credentials.on_rotate("file tickets", move |_| {
            weak.upgrade()
                .map_or(0, |registry| registry.revoke_replaced())
        })?;
        Ok(registry)
    }

    fn current(&self, admission: Admission) -> bool {
        match admission {
            Admission::Browser(generation) => self.credentials.is_current(Some(generation)),
            Admission::OtherAuthenticated => true,
        }
    }

    pub fn revoke_replaced(&self) -> usize {
        let mut store = self.tickets.lock().unwrap_or_else(|e| e.into_inner());
        let before = store.len();
        store.retain(|t| self.current(t.admission));
        before - store.len()
    }

    /// Call only after authentication and path authorization. Supply fresh OS randomness.
    pub fn mint(
        &self,
        route: &str,
        query: BTreeMap<String, String>,
        authority: FileAuthority,
        admission: Admission,
        random: impl FnOnce() -> io::Result<[u8; 32]>,
    ) -> io::Result<String> {
        let (route, ttl, remaining) = match route {
            "download" => (
                "/api/fs/download",
                DOWNLOAD_TTL_SECONDS,
                Some(DOWNLOAD_MAX_REDEMPTIONS),
            ),
            "stream" => ("/api/files/stream", STREAM_TTL_SECONDS, None),
            _ => return Err(io::Error::other("unknown file route")),
        };
        if query.contains_key("ticket") {
            return Err(io::Error::other("reserved ticket parameter"));
        }
        let key = resolve_session_token_from(None, random)?
            .as_str()
            .to_owned();
        let mut store = self
            .tickets
            .lock()
            .map_err(|_| io::Error::other("ticket registry unavailable"))?;
        let now = Instant::now();
        store.retain(|t| t.expires > now);
        if !self.current(admission) || store.iter().any(|t| t.key == key) {
            return Err(io::Error::other("file grant unavailable"));
        }
        while store.len() >= MAX_TICKETS {
            store.pop_front();
        }
        store.push_back(Ticket {
            key: key.clone(),
            route,
            query: query.into_iter().collect(),
            remaining,
            expires: now + Duration::from_secs(ttl),
            authority,
            admission,
        });
        Ok(key)
    }

    pub fn redeem(
        &self,
        method: &str,
        path: &str,
        query: &[(String, String)],
    ) -> Option<FileAuthority> {
        if !matches!(method, "GET" | "HEAD") {
            return None;
        }
        let mut params = query.to_vec();
        let index = params.iter().position(|(key, _)| key == "ticket")?;
        let (_, token) = params.remove(index);
        params.sort();
        let mut store = self.tickets.lock().ok()?;
        let index = store.iter().position(|t| t.key == token)?;
        let ticket = &mut store[index];
        if ticket.route != path || ticket.query != params {
            return None;
        }
        if ticket.expires <= Instant::now() || !self.current(ticket.admission) {
            store.remove(index);
            return None;
        }
        let authority = ticket.authority.clone();
        if let Some(left) = &mut ticket.remaining {
            *left -= 1;
            if *left == 0 {
                store.remove(index);
            }
        }
        Some(authority)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    FileAuthority {
        target,
        homes,
        workspace => null,
    }
}

#[cfg(test)]
mod tests {
    use super::super::browser_credential::generation_of;
    use super::*;

    #[test]
    fn exact_scope_budget_and_credential_rotation() -> io::Result<()> {
        let credentials = Arc::new(BrowserCredential::default());
        let generation = generation_of(b"one").unwrap();
        credentials.rotate(generation).unwrap();
        let store = FileTickets::new(credentials.clone()).unwrap();
        let authority = FileAuthority {
            target: "a".into(),
            homes: vec![],
            workspace: None,
        };
        let params = BTreeMap::from([("path".to_owned(), "a".to_owned())]);
        let key = store.mint(
            "download",
            params.clone(),
            authority.clone(),
            Admission::OtherAuthenticated,
            || Ok([1; 32]),
        )?;
        let mut query = vec![
            ("ticket".to_owned(), key),
            ("path".to_owned(), "a".to_owned()),
        ];
        let path = "/api/fs/download";
        assert!(store.redeem("POST", path, &query).is_none());
        assert!(store.redeem("GET", path, &query[..1]).is_none());
        for method in ["HEAD", "GET", "GET"] {
            assert!(store.redeem(method, path, &query).is_some());
        }
        assert!(store.redeem("GET", path, &query).is_none());
        query[0].1 = store.mint(
            "stream",
            params,
            authority,
            Admission::Browser(generation),
            || Ok([2; 32]),
        )?;
        for _ in 0..5 {
            assert!(store.redeem("GET", "/api/files/stream", &query).is_some());
        }
        let revoked = credentials.rotate(generation_of(b"two").unwrap()).unwrap();
        assert_eq!(revoked["file tickets"], 1);
        assert!(store.redeem("GET", "/api/files/stream", &query).is_none());
        Ok(())
    }
}
