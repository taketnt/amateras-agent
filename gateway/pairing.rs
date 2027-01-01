//! Profile-scoped pairing. Only the operator interface may call approve or revoke.
use super::platform_registry::SUPPORTED;
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;
pub const ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const CODE_LENGTH: usize = 8;
pub const CODE_TTL_SECONDS: i64 = 3600;
pub const RATE_LIMIT_SECONDS: i64 = 600;
pub const MAX_PENDING_PER_PLATFORM: i64 = 3;
pub const MAX_FAILED_ATTEMPTS: i64 = 5;
pub const LOCKOUT_SECONDS: i64 = 3600;
pub const DECLINE_DEDUPE_SECONDS: i64 = 86400;
type Result<T> = rusqlite::Result<T>;
pub struct PairingStore {
    profile: String,
    db: Connection,
}
fn valid(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value != "*"
        && !value.chars().any(char::is_control)
}
fn check(platform: &str, user: &str, now: i64) -> Result<()> {
    if platform == "api_server"
        || !SUPPORTED.contains(&platform)
        || !valid(user)
        || !(0..=i64::MAX - DECLINE_DEDUPE_SECONDS).contains(&now)
    {
        return Err(rusqlite::Error::InvalidQuery);
    }
    Ok(())
}
fn digest(salt: &[u8], code: &str) -> Vec<u8> {
    Sha256::new()
        .chain_update(salt)
        .chain_update(code.as_bytes())
        .finalize()
        .to_vec()
}
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
fn cleanup(tx: &Transaction<'_>, profile: &str, now: i64) -> Result<()> {
    tx.execute(
        "DELETE FROM pairing_pending WHERE profile=?1 AND (created<?2 OR created>?3)",
        params![profile, now - CODE_TTL_SECONDS, now],
    )?;
    tx.execute("DELETE FROM pairing_sender WHERE profile=?1 AND COALESCE(issued,-1)<?2 AND COALESCE(declined,-1)<?3",
        params![profile,now-RATE_LIMIT_SECONDS,now-DECLINE_DEDUPE_SECONDS])?;
    Ok(())
}
fn locked(tx: &Transaction<'_>, profile: &str, platform: &str, now: i64) -> Result<bool> {
    tx.query_row("SELECT EXISTS(SELECT 1 FROM pairing_limits WHERE profile=?1 AND platform=?2 AND until_ts>?3)",params![profile,platform,now],|r|r.get(0))
}
pub fn looks_like_request_id(s: &str) -> bool {
    s.trim().len() == 16 && s.trim().bytes().all(|b| b.is_ascii_hexdigit())
}
impl PairingStore {
    pub fn open(home: &Path, profile: &str) -> Result<Self> {
        if !home.is_absolute()
            || home.canonicalize().ok().as_deref() != Some(home)
            || !valid(profile)
        {
            return Err(rusqlite::Error::InvalidPath(home.to_owned()));
        }
        let dir = home.join("platforms/pairing");
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&dir)
            .map_err(|_| rusqlite::Error::InvalidPath(dir.clone()))?;
        let path = dir.join("pairing.sqlite3");
        if dir.canonicalize().ok().as_ref() != Some(&dir) || path.is_symlink() {
            return Err(rusqlite::Error::InvalidPath(path));
        }
        Self::new(Connection::open(path)?, profile)
    }
    pub fn new(db: Connection, profile: &str) -> Result<Self> {
        if !valid(profile) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.execute_batch("
        CREATE TABLE IF NOT EXISTS pairing_pending(profile TEXT,platform TEXT,request TEXT,salt BLOB NOT NULL,digest BLOB NOT NULL,
          uid TEXT NOT NULL,name TEXT NOT NULL,created INTEGER NOT NULL,PRIMARY KEY(profile,platform,request));
        CREATE TABLE IF NOT EXISTS pairing_approved(profile TEXT,platform TEXT,uid TEXT,name TEXT NOT NULL,approved INTEGER NOT NULL,
          PRIMARY KEY(profile,platform,uid));
        CREATE TABLE IF NOT EXISTS pairing_sender(profile TEXT,platform TEXT,uid TEXT,issued INTEGER,declined INTEGER,
          PRIMARY KEY(profile,platform,uid));
        CREATE TABLE IF NOT EXISTS pairing_limits(profile TEXT,platform TEXT,failures INTEGER NOT NULL,until_ts INTEGER NOT NULL,
          PRIMARY KEY(profile,platform));")?;
        Ok(Self {
            db,
            profile: profile.to_owned(),
        })
    }
    pub fn profile(&self) -> &str {
        &self.profile
    }
    pub fn is_approved(&self, platform: &str, user: &str) -> Result<bool> {
        check(platform, user, 0)?;
        self.db.query_row("SELECT EXISTS(SELECT 1 FROM pairing_approved WHERE profile=?1 AND platform=?2 AND uid=?3)",
            params![self.profile,platform,user],|r|r.get(0))
    }
    /// The random source must be supplied by the trusted host's OS CSPRNG.
    pub fn generate_code_with(
        &mut self,
        platform: &str,
        user: &str,
        name: &str,
        now: i64,
        random: impl FnOnce(&mut [u8; 32]) -> std::io::Result<()>,
    ) -> Result<Option<String>> {
        check(platform, user, now)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let profile = self.profile.as_str();
        cleanup(&tx, profile, now)?;
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM pairing_pending WHERE profile=?1 AND platform=?2",
            params![profile, platform],
            |r| r.get(0),
        )?;
        let recent:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pairing_sender WHERE profile=?1 AND platform=?2 AND uid=?3 AND issued>?4)",
            params![profile,platform,user,now-RATE_LIMIT_SECONDS],|r|r.get(0))?;
        if count >= MAX_PENDING_PER_PLATFORM || recent || locked(&tx, profile, platform, now)? {
            tx.commit()?;
            return Ok(None);
        }
        let mut bytes = [0_u8; 32];
        random(&mut bytes).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let code: String = bytes[..CODE_LENGTH]
            .iter()
            .map(|b| ALPHABET[(*b & 31) as usize] as char)
            .collect();
        let salt = &bytes[8..24];
        let mut id_bytes = [0; 8];
        id_bytes.copy_from_slice(&bytes[24..]);
        let id = format!("{:016x}", u64::from_be_bytes(id_bytes));
        tx.execute("INSERT INTO pairing_pending(profile,platform,request,salt,digest,uid,name,created) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![profile,platform,id,salt,digest(salt,&code),user,name,now])?;
        tx.execute(
            "INSERT INTO pairing_sender(profile,platform,uid,issued) VALUES(?1,?2,?3,?4)
            ON CONFLICT(profile,platform,uid) DO UPDATE SET issued=excluded.issued",
            params![profile, platform, user, now],
        )?;
        tx.commit()?;
        Ok(Some(code))
    }
    #[cfg(unix)]
    pub fn generate_code(
        &mut self,
        platform: &str,
        user: &str,
        name: &str,
        now: i64,
    ) -> Result<Option<String>> {
        use std::io::Read;
        self.generate_code_with(platform, user, name, now, |bytes| {
            std::fs::File::open("/dev/urandom")?.read_exact(bytes)
        })
    }
    pub fn approve_code(&mut self, platform: &str, code: &str, now: i64) -> Result<Option<Value>> {
        let code = code
            .split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase();
        self.approve(platform, &code, false, now)
    }
    pub fn approve_request(&mut self, platform: &str, id: &str, now: i64) -> Result<Option<Value>> {
        if !looks_like_request_id(id) {
            return Ok(None);
        }
        self.approve(platform, &id.trim().to_ascii_lowercase(), true, now)
    }
    fn approve(
        &mut self,
        platform: &str,
        input: &str,
        by_id: bool,
        now: i64,
    ) -> Result<Option<Value>> {
        check(platform, "operator", now)?;
        let profile = self.profile.as_str();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        cleanup(&tx, profile, now)?;
        if !by_id && locked(&tx, profile, platform, now)? {
            tx.commit()?;
            return Ok(None);
        }
        let mut matched = None;
        {
            let mut stmt=tx.prepare("SELECT request,salt,digest,uid,name FROM pairing_pending WHERE profile=?1 AND platform=?2")?;
            let mut rows = stmt.query(params![profile, platform])?;
            while let Some(row) = rows.next()? {
                let request: String = row.get(0)?;
                let salt: Vec<u8> = row.get(1)?;
                let hash: Vec<u8> = row.get(2)?;
                if salt.len() != 16 || hash.len() != 32 {
                    continue;
                }
                let ok = if by_id {
                    same(input.as_bytes(), request.as_bytes())
                } else {
                    same(&digest(&salt, input), &hash)
                };
                if ok {
                    if matched.is_some() {
                        return Err(rusqlite::Error::InvalidQuery);
                    }
                    matched = Some((request, row.get::<_, String>(3)?, row.get::<_, String>(4)?));
                }
            }
        }
        if let Some((request, user, name)) = matched {
            check(platform, &user, now)?;
            tx.execute(
                "DELETE FROM pairing_pending WHERE profile=?1 AND platform=?2 AND request=?3",
                params![profile, platform, request],
            )?;
            tx.execute(
                "UPDATE pairing_limits SET failures=0 WHERE profile=?1 AND platform=?2",
                params![profile, platform],
            )?;
            tx.execute("INSERT INTO pairing_approved VALUES(?1,?2,?3,?4,?5) ON CONFLICT(profile,platform,uid)
                DO UPDATE SET name=excluded.name,approved=excluded.approved",params![profile,platform,user,name,now])?;
            tx.commit()?;
            return Ok(Some(json!({"user_id":user,"user_name":name})));
        }
        if !by_id {
            tx.execute("INSERT INTO pairing_limits VALUES(?1,?2,1,0) ON CONFLICT(profile,platform) DO UPDATE SET
                failures=CASE WHEN failures+1>=?3 THEN 0 ELSE failures+1 END,
                until_ts=CASE WHEN failures+1>=?3 THEN ?4 ELSE until_ts END",params![profile,platform,MAX_FAILED_ATTEMPTS,now+LOCKOUT_SECONDS])?;
        }
        tx.commit()?;
        Ok(None)
    }
    pub fn revoke(&mut self, platform: &str, user: &str) -> Result<bool> {
        check(platform, user, 0)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let removed = tx.execute(
            "DELETE FROM pairing_approved WHERE profile=?1 AND platform=?2 AND uid=?3",
            params![self.profile, platform, user],
        )?;
        tx.execute(
            "DELETE FROM pairing_pending WHERE profile=?1 AND platform=?2 AND uid=?3",
            params![self.profile, platform, user],
        )?;
        tx.commit()?;
        Ok(removed > 0)
    }
    pub fn clear_pending(&mut self, platform: Option<&str>) -> Result<usize> {
        self.db.execute(
            "DELETE FROM pairing_pending WHERE profile=?1 AND (?2 IS NULL OR platform=?2)",
            params![self.profile, platform],
        )
    }
    pub fn list_pending(&self, platform: Option<&str>, now: i64) -> Result<Vec<Value>> {
        let mut stmt = self.db.prepare(
            "SELECT platform,request,uid,name,created FROM pairing_pending WHERE profile=?1 AND
            (?2 IS NULL OR platform=?2) AND created BETWEEN ?3 AND ?4 ORDER BY created,request",
        )?;
        let rows=stmt.query_map(params![self.profile,platform,now.saturating_sub(CODE_TTL_SECONDS),now],|r|Ok(json!({"platform":r.get::<_,String>(0)?,
            "request_id":r.get::<_,String>(1)?,"user_id":r.get::<_,String>(2)?,"user_name":r.get::<_,String>(3)?,"age_minutes":(now-r.get::<_,i64>(4)?)/60})))?;
        rows.collect()
    }
    pub fn list_approved(&self, platform: Option<&str>) -> Result<Vec<Value>> {
        let mut stmt=self.db.prepare("SELECT platform,uid,name,approved FROM pairing_approved WHERE profile=?1 AND (?2 IS NULL OR platform=?2) ORDER BY platform,uid")?;
        let rows=stmt.query_map(params![self.profile,platform],|r|Ok(json!({"platform":r.get::<_,String>(0)?,
            "user_id":r.get::<_,String>(1)?,"user_name":r.get::<_,String>(2)?,"approved_at":r.get::<_,i64>(3)?})))?;
        rows.collect()
    }
    pub fn record_decline(&self, platform: &str, user: &str, now: i64) -> Result<()> {
        check(platform, user, now)?;
        self.db.execute(
            "INSERT INTO pairing_sender(profile,platform,uid,declined) VALUES(?1,?2,?3,?4)
            ON CONFLICT(profile,platform,uid) DO UPDATE SET declined=excluded.declined",
            params![self.profile, platform, user, now],
        )?;
        Ok(())
    }
    pub fn has_recent_decline(&self, platform: &str, user: &str, now: i64) -> Result<bool> {
        check(platform, user, now)?;
        let stamp: Option<i64> = self
            .db
            .query_row(
                "SELECT declined FROM pairing_sender WHERE profile=?1 AND platform=?2 AND uid=?3
            AND declined IS NOT NULL",
                params![self.profile, platform, user],
                |r| r.get(0),
            )
            .optional()?;
        Ok(stamp.is_some_and(|at| at > now - DECLINE_DEDUPE_SECONDS))
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        user_id => "",
    }
    Info {
        created_at,
        hash,
        salt,
        user_id => "",
        user_name => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    MatchedEntry {
        user_name => "",
    }
}

crate::native::inputs::required! {
    Entry {
        hash,
        salt,
    }
    MatchedEntry {
        user_id,
    }
    Result {
        user_id,
        user_name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Entry {
        hash ["hash"],
        salt ["salt"],
    }
}
