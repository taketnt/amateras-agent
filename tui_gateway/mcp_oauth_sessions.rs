//! Gateway-local registry for profile-bound MCP sign-in. The host owns
//! provider discovery, PKCE material, the optional listener and token store.
use super::mcp_rpc_helpers::{Failure, Reply};
use crate::{
    hermes_cli::web_routers::_common::parse_target,
    tools::{
        connectors::mcp_oauth::validate_client_redirect_uri,
        mcp::{
            auth::{coordinator::validate_issuer, flows::DashboardOAuthFlow},
            transport::valid_name,
        },
    },
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

const TTL: Duration = Duration::from_secs(900);
const URL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PENDING: usize = 12;
const MAX_RECORDS: usize = 128;

#[derive(Clone, PartialEq, Eq)]
pub struct Binding {
    pub subject: String,
    pub profile: String,
    pub generation: u64,
    pub server: String,
    pub config_digest: String,
    pub resource: String,
    pub plugin: Option<String>,
}

pub struct Start<'a> {
    pub binding: &'a Binding,
    pub config: &'a Value,
    pub client_redirect: Option<&'a str>,
    pub url_deadline: Instant,
    pub expires: Instant,
}

/// A fresh, unpredictable session ID and state, and an authorization URL
/// from the host's trusted discovery result. Never include a verifier.
pub struct Prepared {
    pub id: String,
    pub state: String,
    pub issuer: String,
    pub auth_url: String,
    pub redirect: String,
    pub require_issuer: bool,
    pub worker: Box<dyn Worker>,
}

pub trait Provider: Send {
    /// Return by url_deadline. A client redirect must not open a listener.
    fn prepare(&mut self, request: Start<'_>) -> Option<Prepared>;
}

pub struct Callback {
    pub state: String,
    pub issuer: Option<String>,
    pub code: Option<String>,
    pub denied: bool,
}

pub enum Progress {
    Pending,
    Redirect(Callback),
    Ready(Vec<String>),
    Failed,
}

pub trait Worker: Send {
    /// Accept a validated code once. Exchange into private staged storage.
    fn exchange(&mut self, code: &str) -> bool;
    /// Nonblocking. Listener callbacks go through the same checks as relays.
    fn poll(&mut self) -> Progress;
    /// Atomically verify ownership, configuration, issuer and deadline again
    /// at commit. Do not change configuration for a plugin-owned server.
    fn commit_if_current(&mut self, binding: &Binding, expires: Instant) -> bool;
    /// Release listener and discard any uncommitted staged credentials.
    fn close(&mut self);
}

struct Active(Option<Box<dyn Worker>>);
impl Active {
    fn close(&mut self) {
        if let Some(mut worker) = self.0.take() {
            worker.close();
        }
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        self.close();
    }
}

enum Outcome {
    Waiting,
    Exchanging,
    Approved(Vec<String>),
    Error(&'static str),
}
struct Record {
    binding: Binding,
    expires: Instant,
    issuer: String,
    require_issuer: bool,
    relay: bool,
    url: String,
    flow: DashboardOAuthFlow,
    worker: Active,
    outcome: Outcome,
}

impl Record {
    fn fail(&mut self, message: &'static str) {
        self.flow.mark_error();
        self.worker.close();
        self.url.clear();
        self.outcome = Outcome::Error(message);
    }
    fn cancel(&mut self) {
        if !self.flow.done() {
            self.flow.cancel();
            self.fail("OAuth cancelled by user");
        }
    }
    fn callback(&mut self, cb: Callback) -> bool {
        if !matches!(self.outcome, Outcome::Waiting)
            || Instant::now() >= self.expires
            || cb.issuer.is_none() && self.require_issuer
            || cb.denied == cb.code.is_some()
            || cb.code.as_deref().is_some_and(|s| !field(s, 8192))
            || self
                .flow
                .deliver_callback(&cb.state, cb.issuer.as_deref().unwrap_or(&self.issuer))
                .is_err()
        {
            return false;
        }
        self.url.clear();
        if let Some(code) = cb.code {
            self.outcome = Outcome::Exchanging;
            if !self.worker.0.as_mut().is_some_and(|w| w.exchange(&code)) {
                self.fail("OAuth exchange failed");
            }
        } else {
            self.fail("OAuth authorization denied");
        }
        true
    }
    fn advance(&mut self) {
        let Some(worker) = self.worker.0.as_mut() else {
            return;
        };
        match worker.poll() {
            Progress::Pending => {}
            Progress::Failed => self.fail("OAuth sign-in failed"),
            Progress::Redirect(cb) => {
                if self.relay || !self.callback(cb) {
                    self.fail("OAuth callback rejected");
                }
            }
            Progress::Ready(names) => {
                if !matches!(self.outcome, Outcome::Exchanging)
                    || Instant::now() >= self.expires
                    || names.len() > 4096
                    // Finish local protocol validation before committing. A
                    // successful commit is the final observable decision.
                    || self.flow.mark_approved().is_err()
                    || !worker.commit_if_current(&self.binding, self.expires)
                {
                    self.fail("OAuth commit rejected");
                    return;
                }
                self.worker.close();
                let mut seen = BTreeSet::new();
                self.outcome = Outcome::Approved(
                    names
                        .into_iter()
                        .filter(|n| valid_name(n) && seen.insert(n.clone()))
                        .collect(),
                );
            }
        }
    }
    fn result(&self, id: &str) -> Value {
        let mut out = json!({"ok":true,"session_id":id,"status":"pending","auth_url":null,"error_message":null});
        match &self.outcome {
            Outcome::Waiting => out["auth_url"] = json!(self.url),
            Outcome::Exchanging => {}
            Outcome::Approved(names) => {
                out["status"] = json!("approved");
                out["tools"] = json!(names
                    .iter()
                    .map(|n| json!({"name":n,"description":""}))
                    .collect::<Vec<_>>());
            }
            Outcome::Error(message) => {
                out["status"] = json!("error");
                out["error_message"] = json!(message);
            }
        }
        out
    }
}

fn field(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control)
}

fn valid_url(url: &str, state: &str, redirect: &str) -> bool {
    let Some((base, query)) = url.split_once('?') else {
        return false;
    };
    if url.len() > 16384 || validate_issuer(base).is_err() {
        return false;
    }
    let Ok((_, fields)) = parse_target(&format!("/?{query}"), "") else {
        return false;
    };
    let get = |key: &str| fields.get(key).map(String::as_str);
    get("state") == Some(state)
        && get("redirect_uri") == Some(redirect)
        && get("response_type") == Some("code")
        && get("code_challenge_method") == Some("S256")
        && get("code_challenge").is_some_and(|s| s.len() == 43 && url_safe(s))
        && get("client_id").is_some_and(|s| field(s, 1024))
        && !fields.keys().any(|k| {
            matches!(
                k.to_ascii_lowercase().as_str(),
                "code_verifier"
                    | "client_secret"
                    | "access_token"
                    | "refresh_token"
                    | "id_token"
                    | "code"
            )
        })
}
fn url_safe(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Keep one registry per gateway runtime, shared by its authenticated
/// connections. Only live flows count toward the pending limit.
pub struct Sessions {
    provider: Box<dyn Provider>,
    records: BTreeMap<String, Record>,
}
impl Sessions {
    pub fn new(provider: impl Provider + 'static) -> Self {
        Self {
            provider: Box::new(provider),
            records: BTreeMap::new(),
        }
    }
    /// May also be called by the runtime's idle timer.
    pub fn expire(&mut self, now: Instant) {
        self.records.retain(|_, r| r.expires > now);
    }
    pub fn pending(&self) -> usize {
        self.records.values().filter(|r| !r.flow.done()).count()
    }
    pub(super) fn start(
        &mut self,
        binding: Binding,
        config: &Value,
        redirect: Option<&str>,
    ) -> Reply {
        let client = redirect
            .map(validate_client_redirect_uri)
            .transpose()
            .map_err(|_| Failure::Rejected)?;
        let now = Instant::now();
        self.expire(now);
        // A replaced destination must not block its owner's new attempt.
        // Keep the old ID reserved until expiry to reject replay.
        for record in self.records.values_mut() {
            if record.binding.profile == binding.profile
                && record.binding.subject == binding.subject
                && record.binding.server == binding.server
                && record.binding != binding
            {
                record.cancel();
            }
        }
        if self.pending() >= MAX_PENDING
            || self.records.values().any(|r| {
                !r.flow.done()
                    && r.binding.profile == binding.profile
                    && r.binding.server == binding.server
            })
        {
            return Err(Failure::Conflict);
        }
        let expires = now + TTL;
        let url_deadline = now + URL_TIMEOUT;
        let Prepared {
            id,
            state,
            issuer,
            auth_url,
            redirect,
            worker,
            require_issuer,
        } = self
            .provider
            .prepare(Start {
                binding: &binding,
                config,
                client_redirect: client.as_deref(),
                url_deadline,
                expires,
            })
            .ok_or(Failure::Failed)?;
        let worker = Active(Some(worker));
        if Instant::now() >= url_deadline
            || !(32..=256).contains(&id.len())
            || !url_safe(&id)
            || self.records.contains_key(&id)
            || !field(&state, 1024)
            || state == id
            || client.as_ref().is_some_and(|s| s != &redirect)
            || validate_client_redirect_uri(&redirect).as_ref() != Ok(&redirect)
            || !valid_url(&auth_url, &state, &redirect)
        {
            return Err(Failure::Failed);
        }
        let mut flow = DashboardOAuthFlow::new(
            &id,
            &binding.server,
            &issuer,
            expires.saturating_duration_since(Instant::now()),
        )
        .map_err(|_| Failure::Failed)?;
        flow.publish_authorization(&state)
            .map_err(|_| Failure::Failed)?;
        if self.records.len() >= MAX_RECORDS {
            let oldest = self
                .records
                .iter()
                .filter(|(_, r)| r.flow.done())
                .min_by_key(|(_, r)| r.expires)
                .map(|(id, _)| id.clone())
                .ok_or(Failure::Conflict)?;
            self.records.remove(&oldest);
        }
        let response = json!({"ok":true,"session_id":id,"flow":"pkce","auth_url":auth_url});
        self.records.insert(
            id,
            Record {
                binding,
                expires,
                issuer,
                require_issuer,
                relay: client.is_some(),
                url: auth_url,
                flow,
                worker,
                outcome: Outcome::Waiting,
            },
        );
        Ok(response)
    }

    pub(super) fn remove(&mut self, id: &str, binding: &Binding) {
        if self.records.get(id).is_some_and(|r| &r.binding == binding) {
            self.records.remove(id);
        }
    }

    pub(super) fn request(&mut self, binding: &Binding, method: &str, p: &Value) -> Reply {
        self.expire(Instant::now());
        let id = p["session_id"].as_str().ok_or(Failure::Invalid)?;
        let Some(record) = self.records.get_mut(id).filter(|r| &r.binding == binding) else {
            let message = "OAuth session not found or expired";
            return Ok(if method == "mcp.servers.oauth.poll" {
                json!({"ok":true,"status":"error","error_message":message})
            } else {
                json!({"ok":false,"error_message":message})
            });
        };
        match method {
            "mcp.servers.oauth.poll" => {
                record.advance();
                Ok(record.result(id))
            }
            "mcp.servers.oauth.cancel" => {
                record.cancel();
                Ok(
                    json!({"ok":true,"status":if matches!(record.outcome,Outcome::Approved(_)){"approved"}else{"error"}}),
                )
            }
            "mcp.servers.oauth.callback" => {
                let text = |k: &str| p[k].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
                let accepted = record.relay
                    && record.callback(Callback {
                        state: text("state").unwrap_or_default(),
                        issuer: text("iss"),
                        code: text("code"),
                        denied: text("error").is_some(),
                    });
                Ok(if accepted {
                    json!({"ok":true,"session_id":id})
                } else {
                    json!({"ok":false,"error_message":"OAuth callback rejected"})
                })
            }
            _ => Err(Failure::Unavailable),
        }
    }
}
