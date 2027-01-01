//! Restore only local backends confirmed by the caller's inventory.
use crate::utils::files::atomic_json_write;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub pid: u64,
    pub home: Option<PathBuf>,
    pub argv: Vec<String>,
}

fn candidate(root: &Path, entry: &Value) -> Option<Candidate> {
    let purpose = entry["purpose"].as_str()?;
    let port = u16::try_from(entry["port"].as_u64()?).ok()?;
    if port == 0 || !matches!(purpose, "serve" | "dashboard") {
        return None;
    }
    let mut argv = vec![root.join("amateras").to_str()?.to_owned()];
    if let Some(profile) = entry["profile"]
        .as_str()
        .filter(|p| !p.is_empty() && *p != "default")
    {
        argv.extend(["--profile".into(), profile.into()]);
    }
    argv.push(purpose.into());
    if let Some(host) = entry["host"].as_str().filter(|h| !h.is_empty()) {
        argv.extend(["--host".into(), host.into()]);
    }
    argv.extend(["--port".into(), port.to_string()]);
    Some(Candidate {
        pid: entry["pid"].as_u64().unwrap_or_default(),
        home: entry["amateras_home"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        argv,
    })
}

pub trait ResumeHost {
    fn authorize(&self, candidate: &Candidate, own_home: Option<&Path>) -> bool;
    fn respawn(&mut self, commands: &[Candidate]) -> Result<usize, String>;
}

pub fn resume(request: &Value, host: &mut impl ResumeHost) -> Result<bool, String> {
    let root = Path::new(
        request["root"]
            .as_str()
            .ok_or("missing installation root")?,
    );
    let token = request["stopped_serves"]
        .as_object()
        .ok_or("missing stop record")?;
    if token.get("pending").and_then(Value::as_bool) != Some(true) {
        return Ok(true);
    }
    let own = request["home"].as_str().map(Path::new);
    let entries = match token.get("entries") {
        None | Some(Value::Null) => return Ok(true),
        Some(v) => v.as_array().ok_or("invalid entries")?,
    };
    let commands: Vec<_> = entries
        .iter()
        .filter_map(|entry| candidate(root, entry))
        .filter(|c| host.authorize(c, own))
        .collect();
    let failed = if commands.is_empty() {
        0
    } else {
        host.respawn(&commands)?
    };
    Ok(failed == 0 && commands.len() == entries.len())
}

pub fn main(context: &Path, result: &Path, host: &mut impl ResumeHost) -> i32 {
    let outcome = std::fs::read_to_string(context)
        .map_err(|e| e.to_string())
        .and_then(|s| {
            serde_json::from_str(s.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())
        })
        .and_then(|request| resume(&request, host));
    let handled = json!({"serves_handled":outcome.is_ok()});
    if atomic_json_write(result, &handled).is_err() || outcome != Ok(true) {
        return 1;
    }
    0
}

crate::native::inputs::fields! {
    Request {
        home,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        host,
        pid => 0,
        port,
        profile,
        purpose,
    }
}

crate::native::inputs::required! {
    Entry {
        host,
        purpose,
    }
    Request {
        root,
        stopped_serves,
    }
}

crate::native::inputs::checks! {
    Entry {
        has_host ["host"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_disallowed_entries_do_not_spawn() {
        struct Host;
        impl ResumeHost for Host {
            fn authorize(&self, c: &Candidate, _: Option<&Path>) -> bool {
                assert_eq!(c.pid, 4);
                false
            }

            fn respawn(&mut self, _: &[Candidate]) -> Result<usize, String> {
                panic!("unapproved respawn")
            }
        }
        let input = json!({"root":"/app","stopped_serves":{"pending":true,"entries":[
            {"purpose":"serve","port":0},{"purpose":"serve","port":true},
            {"purpose":"gateway","port":9000},{"purpose":"serve","port":8888,"pid":4}
        ]}});
        assert_eq!(resume(&input, &mut Host), Ok(false));
    }
}
