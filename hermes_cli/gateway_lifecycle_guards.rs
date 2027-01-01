//! Refuse cross-installation operations and unconfirmed interruption.
use crate::gateway::{
    control_socket::{query_gateway_control_response, DEFAULT_CLIENT_TIMEOUT},
    status::{pid_from_record, read_json_file},
};
use serde_json::{json, Value};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const INTERRUPT_FLAG: &str = "--yes";

pub trait LifecycleHost {
    /// Validate service ownership and the pinned home before any adoption or operation.
    fn owns_service(&self, home: &Path) -> bool;
    fn authorize(&self, home: &Path, verb: &str, profile: Option<&str>) -> bool;
    fn exchange(
        &self,
        home: &Path,
        request: &[u8],
        timeout: Duration,
    ) -> io::Result<Option<Vec<u8>>>;
    fn fresh_live_writer(&self, pid: u32, status: &Value) -> bool;
    fn describe(&self, home: &Path, work: &Value) -> String;
    fn request_restart_once_idle(&self, home: &Path) -> bool;
    fn confirm(&self, lines: &[String], question: &str) -> bool;
}

pub fn candidate_homes(
    current: &Path,
    system_unit: Option<&Path>,
    owner: Option<&Path>,
) -> Vec<PathBuf> {
    let mut homes = Vec::new();
    for path in [system_unit, Some(current), owner].into_iter().flatten() {
        if !homes.iter().any(|p: &PathBuf| p.as_path() == path) {
            homes.push(path.to_owned());
        }
    }
    homes
}

pub fn live_work(host: &impl LifecycleHost, home: &Path, profile: Option<&str>) -> Option<Value> {
    if !host.owns_service(home) || !host.authorize(home, "active-work", profile) {
        return None;
    }
    let params = profile.map_or_else(|| json!({}), |name| json!({"profile":name}));
    let reply = query_gateway_control_response(
        "active-work",
        &params,
        DEFAULT_CLIENT_TIMEOUT,
        |bytes, budget| host.exchange(home, bytes, budget),
    )
    .0;
    if let Some(work) = reply.filter(|v| v["active_work"].is_array()) {
        return Some(work);
    }
    if profile.is_some() {
        return None;
    }
    let path = home.join("gateway_state.json");
    if path.is_symlink() {
        return None;
    }
    let record = read_json_file(&path, false)?;
    if !host.fresh_live_writer(pid_from_record(&record)?, &record) {
        return None;
    }
    let work = record["active_work"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Some(json!({"active_agents":count(&record),"active_work":work}))
}

fn count(record: &Value) -> u64 {
    let value = &record["active_agents"];
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .unwrap_or(0)
}

fn work_lines(
    verb: &str,
    work: &Value,
    hint: &str,
    describe: impl Fn(&Value) -> String,
) -> Vec<String> {
    let units: Vec<_> = work["active_work"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v.is_object())
        .collect();
    let n = count(work).max(units.len() as u64);
    if n == 0 {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "Refusing to {verb} the gateway: {n} live session(s) would be interrupted."
    )];
    for unit in units {
        lines.push(format!("  • {}", describe(unit)));
    }
    if lines.len() == 1 {
        lines.push(format!(
            "  • {n} active agent run(s) (this gateway does not name them)"
        ));
    }
    lines.push("  Let them finish, or interrupt them deliberately:".into());
    lines.push(format!("    {hint}   # interrupts {n} live session(s)"));
    lines
}

#[derive(Default)]
pub struct Options<'a> {
    pub profile: Option<&'a str>,
    pub interrupt: bool,
    pub when_idle: bool,
    pub all: bool,
    pub interactive: bool,
}

#[derive(Debug, PartialEq)]
pub enum Decision {
    Proceed(Vec<String>),
    Deferred,
    Refused(Vec<String>),
}

#[cfg(feature = "extended")]
#[path = "gateway_lifecycle_guards.patch.rs"]
mod patch;
#[cfg(feature = "extended")]
use patch::refusal_lines;

#[cfg(not(feature = "extended"))]
fn refusal_lines(replies: &[(&Path, Vec<String>)]) -> Vec<String> {
    replies
        .first()
        .map(|(_, lines)| lines.clone())
        .unwrap_or_default()
}

pub fn refuse_while_sessions_live(
    host: &impl LifecycleHost,
    homes: &[PathBuf],
    verb: &str,
    opts: &Options<'_>,
) -> Decision {
    if !matches!(verb, "stop" | "restart")
        || homes.is_empty()
        || (opts.profile.is_some() && homes.len() != 1)
        || homes.iter().any(|home| {
            !host.owns_service(home)
                || !host.authorize(home, verb, opts.profile)
                || !host.authorize(home, "active-work", opts.profile)
        })
    {
        return Decision::Refused(vec!["permission_denied".into()]);
    }
    let prefix = opts.profile.map(|p| format!(" -p {p}")).unwrap_or_default();
    let hint = format!("amateras{prefix} gateway {verb} {INTERRUPT_FLAG}");
    let mut replies = Vec::new();
    for home in homes {
        if let Some(work) = live_work(host, home, opts.profile) {
            let lines = work_lines(verb, &work, &hint, |unit| host.describe(home, unit));
            replies.push((home.as_path(), lines));
        }
    }
    let mut lines = refusal_lines(&replies);
    if lines.is_empty() {
        return Decision::Proceed(Vec::new());
    }
    let busy: Vec<_> = replies.iter().filter(|(_, l)| !l.is_empty()).collect();
    if opts.interrupt {
        lines.retain(|s| !s.starts_with("  Let them") && !s.starts_with("    amateras"));
        for line in &mut lines {
            *line = line.replace(
                &format!("Refusing to {verb} the gateway"),
                &format!("--yes: {verb} proceeds"),
            );
        }
        return Decision::Proceed(lines);
    }
    if verb == "restart"
        && opts.profile.is_none()
        && opts.when_idle
        && !opts.all
        && busy.len() == 1
        && host.authorize(busy[0].0, "restart-when-idle", None)
        && host.request_restart_once_idle(busy[0].0)
    {
        return Decision::Deferred;
    }
    if opts.interactive && host.confirm(&lines, &format!("Interrupt them and {verb} the gateway?"))
    {
        return Decision::Proceed(Vec::new());
    }
    Decision::Refused(lines)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        active_agents,
        active_work,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        active_work,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Work {
        active_agents || 0,
        active_work,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiple_replies_use_the_selected_policy() {
        let replies = [
            (Path::new("first"), vec![]),
            (Path::new("second"), vec!["busy".into()]),
        ];
        #[cfg(feature = "extended")]
        assert_eq!(refusal_lines(&replies), ["busy"]);
        #[cfg(not(feature = "extended"))]
        assert!(refusal_lines(&replies).is_empty());
    }

    #[test]
    fn candidate_order_and_deduplication() {
        let a = Path::new("/a");
        let b = Path::new("/b");
        assert_eq!(
            candidate_homes(a, Some(b), Some(a)),
            vec![b.to_owned(), a.to_owned()]
        );
    }

    #[test]
    fn named_and_legacy_work() {
        let data = json!({"active_agents":"2","active_work":[null,{"name":"job"}]});
        let lines = work_lines("stop", &data, "cmd", |_| "job".into());
        assert!(lines[0].contains("2 live"));
        assert_eq!(lines[1], "  • job");
        assert!(work_lines("stop", &json!({}), "", |_| String::new()).is_empty());
    }
}
