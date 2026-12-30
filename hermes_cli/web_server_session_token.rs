//! Local launch token. Never include a token or its contents in diagnostics.
use std::{env, fs, io};

pub const TOKEN_ENV: &str = "AMATERAS_DASHBOARD_SESSION_TOKEN";

pub struct SessionToken(String);

impl SessionToken {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn encode(bytes: [u8; 32]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::with_capacity(43);
    for chunk in bytes.chunks(3) {
        let mut n = u32::from(chunk[0]) << 16;
        n |= u32::from(chunk.get(1).copied().unwrap_or(0)) << 8;
        n |= u32::from(chunk.get(2).copied().unwrap_or(0));
        for shift in [18, 12, 6, 0].into_iter().take(chunk.len() + 1) {
            output.push(ALPHABET[((n >> shift) & 63) as usize] as char);
        }
    }
    output
}

pub fn resolve_session_token_from(
    configured: Option<&str>,
    random: impl FnOnce() -> io::Result<[u8; 32]>,
) -> io::Result<SessionToken> {
    let Some(value) = configured.filter(|s| !s.is_empty()) else {
        return Ok(SessionToken(encode(random()?)));
    };
    let Some(path) = value.strip_prefix("file:") else {
        return Ok(SessionToken(value.to_owned()));
    };
    let raw = fs::read_to_string(path).map_err(|e| {
        io::Error::new(
            e.kind(),
            "AMATERAS_DASHBOARD_SESSION_TOKEN file is unreadable",
        )
    })?;
    let token = raw
        .strip_prefix('\u{feff}')
        .unwrap_or(&raw)
        .trim_matches(super::input_sanitize::whitespace);
    if token.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "AMATERAS_DASHBOARD_SESSION_TOKEN file is empty",
        ));
    }
    Ok(SessionToken(token.to_owned()))
}

/// Supply 32 bytes of fresh OS cryptographic randomness for each server start.
pub fn resolve_session_token(
    random: impl FnOnce() -> io::Result<[u8; 32]>,
) -> io::Result<SessionToken> {
    match env::var(TOKEN_ENV) {
        Ok(s) => resolve_session_token_from(Some(&s), random),
        Err(env::VarError::NotPresent) => resolve_session_token_from(None, random),
        Err(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid session token encoding",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_tokens_are_unpadded_and_file_failures_do_not_mint_a_replacement() -> io::Result<()> {
        let token = resolve_session_token_from(None, || Ok([255; 32]))?;
        assert_eq!(token.as_str(), format!("{}8", "_".repeat(42)));
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = env::temp_dir().join(format!(
            "amateras-launch-token-{}-{}-{}",
            std::process::id(),
            crate::cron::jobs_time::now_epoch(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir)?;
        let file = dir.join("token");
        let name = format!("file:{}", file.display());
        let read = || resolve_session_token_from(Some(&name), || panic!());
        assert!(read().is_err());
        fs::write(&file, "\u{feff} \u{1e} \n")?;
        assert!(read().is_err());
        fs::write(&file, "\u{feff} test \n")?;
        assert_eq!(read()?.as_str(), "test");
        fs::remove_dir_all(dir)
    }
}
