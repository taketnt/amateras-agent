//! Shared bot-desktop/lease.json. The host holds the profile's lease.lock across the commit.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};
pub const HUMAN: &str = "human";
pub const AGENT: &str = "agent";
#[derive(Clone, Debug, PartialEq)]
pub struct Lease {
    holder: String,
    viewer_id: Option<String>,
    pub epoch: i64,
    pub since: f64,
    pub reason: String,
}
impl Lease {
    pub fn human_holds(&self) -> bool {
        self.holder == HUMAN
    }
    pub fn viewer_may_send_input(&self, viewer: &str) -> bool {
        !viewer.is_empty() && self.human_holds() && self.viewer_id.as_deref() == Some(viewer)
    }
    pub fn assert_agent_may_act(&self) -> Result<(), &'static str> {
        if self.holder != AGENT {
            return Err("desktop under human control");
        }
        Ok(())
    }
    pub fn public_view(&self) -> Value {
        let hash = self
            .viewer_id
            .as_deref()
            .map(|id| format!("{:x}", Sha256::digest(id.as_bytes()))[..12].to_owned());
        json!({"holder":self.holder,"viewer_id":null,"viewer_hash":hash,
            "since":self.since,"epoch":self.epoch,"reason":self.reason})
    }
}
pub fn lease_path(home: &Path) -> PathBuf {
    home.join("bot-desktop").join("lease.json")
}
impl Lease {
    fn initial(now: f64) -> Self {
        Self {
            holder: AGENT.into(),
            viewer_id: None,
            epoch: 0,
            since: now,
            reason: String::new(),
        }
    }
    fn unavailable(now: f64, why: &str) -> Self {
        Self {
            holder: HUMAN.into(),
            viewer_id: None,
            epoch: 0,
            since: now,
            reason: why.into(),
        }
    }
    pub fn as_dict(&self) -> Value {
        json!({"holder":self.holder,"viewer_id":self.viewer_id,"since":self.since,"reason":self.reason,"epoch":self.epoch})
    }
    pub fn parse(raw: &str, now: f64) -> Option<Self> {
        let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
        let holder = value["holder"].as_str()?;
        if !matches!(holder, AGENT | HUMAN) {
            return None;
        }
        let viewer_id = match &value["viewer_id"] {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Null => None,
            _ => return None,
        };
        let epoch = match value.get("epoch") {
            Some(v) => v.as_i64()?,
            None => 0,
        };
        let since = match value.get("since") {
            Some(v) => v.as_f64()?,
            None => now,
        };
        if epoch < 0 || !since.is_finite() || (holder == HUMAN) != viewer_id.is_some() {
            return None;
        }
        Some(Self {
            holder: holder.into(),
            viewer_id,
            epoch,
            since,
            reason: value["reason"].as_str().unwrap_or("").into(),
        })
    }
}
pub fn get(home: &Path, now: f64) -> Lease {
    if !home.is_absolute() || !now.is_finite() {
        return Lease::unavailable(0., "lease file unreadable");
    }
    let path = lease_path(home);
    if path.is_symlink() || home.join("bot-desktop").is_symlink() {
        return Lease::unavailable(now, "lease file unreadable");
    }
    match fs::read_to_string(path) {
        Ok(raw) => {
            Lease::parse(&raw, now).unwrap_or_else(|| Lease::unavailable(now, "lease file corrupt"))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Lease::initial(now),
        Err(_) => Lease::unavailable(now, "lease file unreadable"),
    }
}
pub(super) fn private_dir(home: &Path) -> io::Result<PathBuf> {
    if !home.is_absolute() || !home.is_dir() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let dir = home.join("bot-desktop");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(e) = builder.create(&dir) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(e);
        }
    }
    if !fs::symlink_metadata(&dir)?.file_type().is_dir() {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(dir)
}
fn save(path: &Path, lease: &Lease) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    let done = (|| {
        file.write_all(lease.as_dict().to_string().as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done
}
pub enum Change<'a> {
    Acquire {
        viewer: &'a str,
        reason: &'a str,
    },
    Release {
        viewer: Option<&'a str>,
        unless_human: bool,
    },
}
/// The returned lock guard must hold the exclusive OS lock until dropped.
/// Hosts without file locking must refuse the request.
pub fn transition<G>(
    home: &Path,
    epoch: i64,
    now: f64,
    change: Change<'_>,
    approve: impl FnOnce(&Path, &Lease, &Change<'_>) -> bool,
    acquire_lock: impl FnOnce(&Path) -> io::Result<G>,
    notify: impl FnOnce(&Path, &Lease),
) -> Result<Lease, &'static str> {
    if !now.is_finite() {
        return Err("invalid lease time");
    }
    let snapshot = get(home, now);
    if snapshot.epoch != epoch {
        return Err("stale lease");
    }
    if !approve(home, &snapshot, &change) {
        return Err("permission denied");
    }
    let dir = private_dir(home).map_err(|_| "lease unavailable")?;
    let guard = acquire_lock(&dir.join("lease.lock")).map_err(|_| "lease locked")?;
    let mut lease = get(home, now);
    if lease != snapshot {
        return Err("stale lease");
    }
    if lease.human_holds() && lease.viewer_id.is_none() {
        return Err("unreadable lease");
    }
    match change {
        Change::Acquire { viewer, reason } => {
            if viewer.trim().is_empty() {
                return Err("missing viewer");
            }
            if lease.viewer_may_send_input(viewer) {
                return Ok(lease);
            }
            lease.holder = HUMAN.into();
            lease.viewer_id = Some(viewer.into());
            lease.reason = reason.into();
        }
        Change::Release {
            viewer,
            unless_human,
        } => {
            if !lease.human_holds()
                || unless_human
                || viewer.is_some_and(|id| !lease.viewer_may_send_input(id))
            {
                return Ok(lease);
            }
            lease.holder = AGENT.into();
            lease.viewer_id = None;
            lease.reason.clear();
        }
    }
    lease.epoch = lease.epoch.checked_add(1).ok_or("lease epoch exhausted")?;
    lease.since = now;
    save(&lease_path(home), &lease).map_err(|_| "lease unavailable")?;
    drop(guard);
    notify(home, &lease);
    Ok(lease)
}
crate::native::failure::named! {
    HumanHasControl: ["RuntimeError", "Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        holder,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn upstream_and_corrupt_records() {
        let record =
            json!({"holder":"human","viewer_id":"alice","epoch":2,"since":50.0,"reason":"input"});
        let lease = Lease::parse(&format!("\u{feff}{record}"), 60.).unwrap();
        assert_eq!(lease.as_dict(), record);
        assert!(lease.viewer_may_send_input("alice"));
        assert!(!lease.viewer_may_send_input("bob"));
        assert!(lease.public_view()["viewer_id"].is_null());
        assert!(lease.assert_agent_may_act().is_err());
        assert!(Lease::parse("{}", 0.).is_none());
        assert!(Lease::unavailable(0., "corrupt")
            .assert_agent_may_act()
            .is_err());
    }
    #[test]
    fn preserves_epoch_on_noop_and_rejects_old_release() {
        let home = std::env::temp_dir().join(format!(
            "amateras-lease-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&home).unwrap();
        let change = |epoch, user: &str| {
            transition(
                &home,
                epoch,
                10.,
                Change::Acquire {
                    viewer: user,
                    reason: "",
                },
                |_, _, _| true,
                |path| {
                    assert!(path.ends_with("lease.lock"));
                    Ok(())
                },
                |_, _| {},
            )
        };
        assert_eq!(change(0, "one").unwrap().epoch, 1);
        assert_eq!(change(1, "one").unwrap().epoch, 1);
        assert_eq!(change(1, "two").unwrap().epoch, 2);
        assert!(transition(
            &home,
            1,
            20.,
            Change::Release {
                viewer: Some("one"),
                unless_human: false
            },
            |_, _, _| true,
            |_| Ok(()),
            |_, _| {}
        )
        .is_err());
        assert!(get(&home, 30.).viewer_may_send_input("two"));
        fs::remove_dir_all(&home).unwrap();
    }
}
