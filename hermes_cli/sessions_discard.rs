//! Acknowledge fenced, lost turns. Never remove their transcript or resubmit their input.
use crate::{
    gateway::{
        session_authority::{AuthorityHost, SessionAuthority},
        session_contract::{SessionActor, SessionRef, SessionResult},
    },
    persistence::authority::admissions::AdmissionRepository,
};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct DiscardArgs {
    pub session: String,
    pub admission: Vec<String>,
    pub yes: bool,
}
pub fn parse_discard_args(words: &[&str]) -> Result<DiscardArgs, String> {
    let mut args = DiscardArgs::default();
    let mut words = words.iter().copied();
    let mut flags = true;
    while let Some(word) = words.next() {
        match word {
            "--" if flags => flags = false,
            "--yes" | "-y" if flags => args.yes = true,
            "--admission" if flags => {
                let id = words
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or("Expected admission ID")?;
                args.admission.push(id.into());
            }
            s if flags && s.starts_with("--admission=") && s.len() > 12 => {
                args.admission.push(s[12..].into())
            }
            s if flags && s.starts_with('-') => return Err(format!("Unknown option {s}")),
            s if args.session.is_empty() => args.session = s.into(),
            _ => return Err("Expected one session ID or title".into()),
        }
    }
    if args.session.trim().is_empty() {
        return Err("Expected session ID or title".into());
    }
    Ok(args)
}
pub trait DiscardHost {
    /// Resume via the authenticated session.resume operation in this actor's profile.
    fn resume(&mut self, actor: &SessionActor, field: &str, name: &str) -> Result<Value, String>;
    fn interactive(&self) -> bool;
    fn prompt(&mut self, message: &str) -> Option<String>;
    fn output(&mut self, message: &str, stderr: bool);
}
fn resume(host: &mut impl DiscardHost, actor: &SessionActor, name: &str) -> Result<Value, String> {
    for key in ["session_id", "title"] {
        match host.resume(actor, key, name) {
            Err(e) if e == "not_found" => continue,
            result => return result,
        }
    }
    Err(format!("No session found matching '{name}'. Use 'amateras sessions list' to see available sessions."))
}
#[derive(Debug, PartialEq, Eq)]
pub struct LostTurn {
    pub admission_id: String,
    pub generation: i64,
}
pub fn select_unknown(
    snapshot: &Value,
    admissions: &[String],
) -> Result<(String, Vec<LostTurn>), String> {
    let id = ["session_id", "stored_session_id"]
        .into_iter()
        .find_map(|k| snapshot[k].as_str().filter(|s| !s.is_empty()))
        .ok_or("Missing session ID")?;
    let mut missing: BTreeSet<_> = admissions.iter().map(String::as_str).collect();
    let mut seen = BTreeSet::new();
    let mut chosen = vec![];
    if let Some(rows) = snapshot.get("pending") {
        for row in rows.as_array().ok_or("Invalid pending admissions")? {
            if row["status"] != "unknown" {
                continue;
            }
            let admission = row["admission_id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Missing admission ID")?;
            if !seen.insert(admission) {
                return Err("Duplicate pending admission".into());
            }
            if !admissions.is_empty() && !missing.remove(admission) {
                continue;
            }
            let generation = row
                .get("execution_generation")
                .or_else(|| row.get("generation"))
                .and_then(Value::as_i64)
                .filter(|g| *g >= 0)
                .ok_or("Missing execution generation")?;
            chosen.push(LostTurn {
                admission_id: admission.into(),
                generation,
            });
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "Not an unknown (lost) admission of this session: {}",
            missing.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    Ok((id.into(), chosen))
}
fn confirm(host: &mut impl DiscardHost, id: &str, turns: &[LostTurn]) -> bool {
    host.output(
        &format!(
            "Discard {} lost turn(s) on session {id}? They are acknowledged, not replayed.",
            turns.len()
        ),
        false,
    );
    for row in turns {
        host.output(&format!("  {}", row.admission_id), false);
    }
    host.prompt("Proceed? [y/N] ")
        .is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
}
fn discard(
    host: &mut impl DiscardHost,
    actor: &SessionActor,
    args: &DiscardArgs,
    mut resolve: impl FnMut(&SessionRef, &LostTurn) -> SessionResult<()>,
) -> Result<i32, String> {
    let snapshot = resume(host, actor, &args.session)?;
    let (id, chosen) = select_unknown(&snapshot, &args.admission)?;
    let target = SessionRef {
        profile_id: actor.profile_id.clone(),
        session_id: id.clone(),
    };
    if snapshot["profile_id"]
        .as_str()
        .is_some_and(|s| s != actor.profile_id)
    {
        return Err("Profile mismatch".into());
    }
    if chosen.is_empty() {
        host.output(
            &format!("Nothing to discard: session {id} has no unknown admission."),
            false,
        );
        return Ok(0);
    }
    actor
        .require(&target, "session:control")
        .map_err(|e| e.reason.to_string())?;
    if !args.yes {
        if !host.interactive() {
            host.output(
                "Refusing to discard without confirmation on a non-interactive stdin. Pass --yes.",
                true,
            );
            return Ok(2);
        }
        if !confirm(host, &id, &chosen) {
            host.output("Cancelled. Nothing was discarded.", false);
            return Ok(1);
        }
    }
    for row in chosen {
        resolve(&target, &row).map_err(|e| e.reason.to_string())?;
        host.output(&format!("Discarded {}", row.admission_id), false);
    }
    Ok(0)
}
pub fn cmd_discard<R: AdmissionRepository, H: AuthorityHost>(
    authority: &SessionAuthority<'_, R, H>,
    actor: &SessionActor,
    args: &DiscardArgs,
    host: &mut impl DiscardHost,
) -> i32 {
    match discard(host, actor, args, |target, row| {
        authority
            .resolve_unknown(actor, target, &row.admission_id, row.generation)
            .map(|_| ())
    }) {
        Ok(code) => code,
        Err(e) => {
            host.output(&format!("Error: {e}"), true);
            1
        }
    }
}
crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        status,
    }
    Snapshot {
        pending => [],
        session_id,
    }
}

crate::native::inputs::required! {
    Row {
        admission_id,
        execution_generation,
    }
    Snapshot {
        stored_session_id,
    }
}

crate::native::inputs::checks! {
    Row {
        status_is_unknown ["status"] eq => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn select_only_lost_generations() {
        let args = parse_discard_args(&["s", "--admission", "x", "--admission=x", "-y"]).unwrap();
        assert!(args.yes);
        assert_eq!(args.admission.len(), 2);
        let snapshot = json!({"stored_session_id":"s","pending":[{"admission_id":"x","status":"unknown","execution_generation":4},{"admission_id":"y","status":"started"}]});
        let (_, rows) = select_unknown(&snapshot, &args.admission).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].generation, 4);
        assert!(select_unknown(&snapshot, &["x".into(), "y".into()]).is_err());
        assert!(select_unknown(
            &json!({"session_id":"s","pending":[{"status":"unknown","admission_id":"x"}]}),
            &[]
        )
        .is_err());
    }
}
