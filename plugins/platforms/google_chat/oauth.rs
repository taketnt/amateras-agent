//! Per-user OAuth storage. The host supplies a trusted OAuth client and PKCE flow.
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub const SCOPES: &[&str] = &["https://www.googleapis.com/auth/chat.messages.create"];
pub const REDIRECT_URI: &str = "http://localhost:1";

pub struct Authorization {
    pub url: String,
    pub state: String,
    pub code_verifier: String,
}
/// Implement with an OAuth library using the Google endpoints and an OS random
/// source. Validate the grant's principal and scope on exchange and refresh.
/// Never log credentials, callback parameters or authorization URLs.
pub trait OAuthClient {
    fn begin(
        &mut self,
        client: &Value,
        scopes: &[&str],
        redirect: &str,
    ) -> Result<Authorization, String>;
    fn exchange(&mut self, client: &Value, pending: &Value, code: &str) -> Result<Value, String>;
    fn valid(&self, credentials: &Value, email: &str, scopes: &[&str]) -> bool;
    fn refresh(&mut self, credentials: &Value) -> Result<Value, String>;
    fn revoke(&mut self, credentials: &Value) -> Result<(), String>;
}

pub fn sanitize_email(email: &str) -> String {
    let mut out = String::new();
    let mut last_bad = false;
    for c in email.trim().to_ascii_lowercase().chars() {
        let bad = !(c.is_ascii_alphanumeric() || "._@-".contains(c));
        if !bad {
            out.push(c);
        } else if !last_bad {
            out.push('_');
        }
        last_bad = bad;
    }
    if out.is_empty() {
        "_unknown_".into()
    } else {
        out
    }
}
fn identity(raw: &str) -> Result<String, String> {
    let email = raw.trim().to_ascii_lowercase();
    let (user, domain) = email
        .split_once('@')
        .ok_or("missing Google Chat user email")?;
    if user.is_empty()
        || domain.is_empty()
        || email.len() > 254
        || domain.contains('@')
        || email
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err("invalid Google Chat user email".into());
    }
    Ok(email)
}
fn account_file(email: &str) -> Result<String, String> {
    let email = identity(email)?;
    // Preserve simple addresses and escape aliases without collisions.
    let mut file = String::new();
    for c in email.bytes() {
        if c.is_ascii_alphanumeric() || b"._@-".contains(&c) {
            file.push(c as char);
        } else {
            file.push_str(&format!("%{c:02X}"));
        }
    }
    Ok(format!("{file}.json"))
}
fn decode(raw: &str) -> Result<String, String> {
    let mut out = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(c) = bytes.next() {
        match c {
            b'+' => out.push(b' '),
            b'%' => {
                let mut hex = || {
                    bytes
                        .next()
                        .and_then(|v| (v as char).to_digit(16))
                        .ok_or("invalid URL encoding")
                };
                out.push((hex()? * 16 + hex()?) as u8);
            }
            _ => out.push(c),
        }
    }
    String::from_utf8(out).map_err(|_| "invalid callback encoding".into())
}
pub fn extract_code_and_state(input: &str) -> Result<(String, Option<String>), String> {
    let raw = input.trim();
    if !raw.starts_with("http") {
        if raw.is_empty() || raw.chars().any(char::is_whitespace) {
            return Err("invalid authorization code".into());
        }
        return Ok((raw.into(), None));
    }
    let (uri, q) = raw.split_once('?').ok_or("missing OAuth query")?;
    if uri.trim_end_matches('/') != REDIRECT_URI {
        return Err("unexpected callback address".into());
    }
    let mut code = None;
    let mut state = None;
    for pair in q.split('#').next().unwrap_or_default().split('&') {
        let (key, v) = pair.split_once('=').unwrap_or((pair, ""));
        match decode(key)?.as_str() {
            "code" if code.is_none() => code = Some(decode(v)?),
            "state" if state.is_none() => state = Some(decode(v)?),
            "error" | "state" | "code" => return Err("invalid OAuth callback".into()),
            _ => {}
        }
    }
    Ok((
        code.filter(|s| !s.is_empty())
            .ok_or("missing authorization code")?,
        Some(
            state
                .filter(|s| !s.is_empty())
                .ok_or("missing OAuth state")?,
        ),
    ))
}

pub(super) fn write_private_json(path: &Path, value: &Value) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(parent)?;
    if fs::symlink_metadata(parent)?.file_type().is_symlink() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let tmp = parent.join(format!(
        ".google_chat.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp)?;
    let result = (|| {
        file.write_all(value.to_string().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn read(path: &Path) -> Result<Value, String> {
    let m = fs::symlink_metadata(path).map_err(|_| "missing Google OAuth configuration")?;
    if !m.is_file() || path.parent().is_some_and(Path::is_symlink) {
        return Err("invalid OAuth file".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if m.permissions().mode() & 0o077 != 0 {
            return Err("OAuth file permissions are too broad".into());
        }
    }
    let s = fs::read_to_string(path).map_err(|_| "cannot read OAuth file")?;
    serde_json::from_str(s.trim_start_matches('\u{feff}')).map_err(|_| "invalid OAuth file".into())
}
fn save(path: &Path, payload: &Value) -> Result<(), String> {
    write_private_json(path, payload).map_err(|_| "cannot save OAuth file".into())
}
fn remove(path: &Path) -> Result<(), String> {
    if path.parent().is_some_and(Path::is_symlink) {
        return Err("invalid credential directory".into());
    }
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("cannot remove OAuth file".into()),
    }
}

pub struct OAuthStore {
    home: PathBuf,
}
impl OAuthStore {
    pub fn new(amateras_home: impl Into<PathBuf>) -> Self {
        Self {
            home: amateras_home.into(),
        }
    }
    pub fn client_secret_path(&self) -> PathBuf {
        self.home.join("google_chat_user_client_secret.json")
    }
    pub fn token_path(&self, email: &str) -> Result<PathBuf, String> {
        Ok(self
            .home
            .join("google_chat_user_tokens")
            .join(account_file(email)?))
    }
    pub fn pending_auth_path(&self, email: &str) -> Result<PathBuf, String> {
        Ok(self
            .home
            .join("google_chat_user_oauth_pending")
            .join(account_file(email)?))
    }
    pub fn store_client_secret(&self, data: &Value) -> Result<(), String> {
        if !data["installed"].is_object() && !data["web"].is_object() {
            return Err("expected an OAuth client configuration".into());
        }
        save(&self.client_secret_path(), data)
    }
    pub fn list_authorized_emails(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(dir) = fs::read_dir(self.home.join("google_chat_user_tokens")) {
            for entry in dir.flatten() {
                let path = entry.path();
                if !entry.file_type().is_ok_and(|t| t.is_file())
                    || path.extension().and_then(|s| s.to_str()) != Some("json")
                {
                    continue;
                }
                if let Some(email) = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|s| decode(s).ok())
                    .and_then(|s| identity(&s).ok())
                {
                    if self.token_path(&email).ok().as_ref() == Some(&path) {
                        out.push(email);
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }
    pub fn get_auth_url(
        &mut self,
        email: &str,
        client: &mut dyn OAuthClient,
    ) -> Result<String, String> {
        let email = identity(email)?;
        let auth = client
            .begin(&read(&self.client_secret_path())?, SCOPES, REDIRECT_URI)
            .map_err(|_| "OAuth setup failed")?;
        if auth.state.is_empty()
            || auth.code_verifier.is_empty()
            || !auth.url.starts_with("https://accounts.google.com/")
        {
            return Err("invalid OAuth initiation".into());
        }
        save(
            &self.pending_auth_path(&email)?,
            &json!({"state":auth.state,"code_verifier":auth.code_verifier,"redirect_uri":REDIRECT_URI,"email":email}),
        )?;
        Ok(auth.url)
    }
    fn persist(
        &self,
        email: &str,
        mut creds: Value,
        client: &dyn OAuthClient,
    ) -> Result<Value, String> {
        if !creds.is_object() || !client.valid(&creds, email, SCOPES) {
            return Err("OAuth grant rejected".into());
        }
        if creds["type"].is_null() {
            creds["type"] = "authorized_user".into();
        }
        save(&self.token_path(email)?, &creds)?;
        Ok(creds)
    }
    pub fn exchange_auth_code(
        &mut self,
        email: &str,
        input: &str,
        client: &mut dyn OAuthClient,
    ) -> Result<(), String> {
        let email = identity(email)?;
        let path = self.pending_auth_path(&email)?;
        let pending = read(&path)?;
        let (code, state) = extract_code_and_state(input)?;
        if pending["email"] != email
            || pending["redirect_uri"] != REDIRECT_URI
            || !pending["code_verifier"]
                .as_str()
                .is_some_and(|v| !v.is_empty())
            || !pending["state"].as_str().is_some_and(|v| !v.is_empty())
            || state.as_deref().is_some_and(|v| pending["state"] != v)
        {
            return Err("OAuth state mismatch".into());
        }
        let creds = client
            .exchange(&read(&self.client_secret_path())?, &pending, &code)
            .map_err(|_| "OAuth exchange failed")?;
        remove(&path)?;
        self.persist(&email, creds, client).map(drop)
    }
    pub fn load_user_credentials(
        &mut self,
        email: &str,
        client: &mut dyn OAuthClient,
    ) -> Result<Value, String> {
        let email = identity(email)?;
        let creds = read(&self.token_path(&email)?)?;
        if client.valid(&creds, &email, SCOPES) {
            return Ok(creds);
        }
        if !creds["refresh_token"]
            .as_str()
            .is_some_and(|v| !v.is_empty())
        {
            return Err("OAuth grant unavailable".into());
        }
        let refreshed = client.refresh(&creds).map_err(|_| "OAuth refresh failed")?;
        self.persist(&email, refreshed, client)
    }
    pub fn revoke(&mut self, email: &str, client: &mut dyn OAuthClient) -> Result<(), String> {
        let email = identity(email)?;
        let path = self.token_path(&email)?;
        let remote = if path.exists() {
            read(&path).and_then(|v| {
                client
                    .revoke(&v)
                    .map_err(|_| "remote revocation failed".to_owned())
            })
        } else {
            Ok(())
        };
        let pending = remove(&self.pending_auth_path(&email)?);
        remove(&path)?;
        pending?;
        remote
    }
}
