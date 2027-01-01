//! Human review of staged memory and skill writes.
use crate::approval::write_approval::{self as wa, MEMORY, SKILLS};
use serde_json::{json, Value};
use std::path::Path;

/// The host serializes mutations for the profile until Lease drops. Authorization
/// must come from an authenticated user reviewing the exact operation and record.
pub trait ReviewHost {
    type Lease;
    fn acquire(&mut self, home: &Path, subsystem: &str) -> Result<Self::Lease, String>;
    fn authorize(&mut self, subsystem: &str, action: &str, record: &Value) -> bool;
    fn set_mode(&mut self, subsystem: &str, enabled: bool) -> Result<bool, String>;
    fn read_skill(&mut self, name: &str, file: &str) -> Result<Option<String>, String>;
    /// Resolve display aliases, categories and frontmatter names against the live queue.
    fn destination_pending(
        &mut self,
        dest: &str,
        others: &[Value],
    ) -> Result<Option<String>, String>;
    /// Apply idempotently by record ID and check the pinned entry against the live store.
    fn apply(&mut self, subsystem: &str, record: &Value) -> Result<Value, String>;
}

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn operations(p: &Value) -> &[Value] {
    p["operations"]
        .as_array()
        .filter(|ops| !ops.is_empty())
        .map(Vec::as_slice)
        .unwrap_or_else(|| std::slice::from_ref(p))
}

fn destructive(p: &Value) -> impl Iterator<Item = (&str, &str)> {
    operations(p).iter().filter_map(|op| {
        let action = match field(op, "action") {
            "patch" => "patches",
            "remove" => "removes",
            "replace" => "replaces",
            _ => return None,
        };
        Some((action, field(op, "matched_entry")))
    })
}

fn pending(sub: &str, rows: &[Value]) -> String {
    if rows.is_empty() {
        return format!("No pending {sub} writes.");
    }
    let mut out = format!("Pending {sub} writes ({}):", rows.len());
    for r in rows {
        let tag = if r["origin"] == "background_review" {
            " [auto]"
        } else {
            ""
        };
        out.push_str(&format!(
            "\n  {}{tag}  {}",
            field(r, "id"),
            field(r, "summary")
        ));
        if sub == MEMORY {
            for (action, entry) in destructive(&r["payload"]) {
                if entry.is_empty() {
                    out.push_str(
                        "\n      unpinned legacy target — reject and recreate before approving",
                    );
                } else {
                    out.push_str(&format!("\n      {action} entry: {entry}"));
                }
            }
        }
    }
    out.push_str(&format!(
        "\n\nApply: /{sub} approve <id>   Reject: /{sub} reject <id>"
    ));
    if sub == SKILLS {
        out.push_str("\nReview full diff: /skills diff <id>");
    }
    out
}

fn changed_entries<'a>(result: &'a Value, kind: &str) -> Vec<&'a str> {
    let mut out = vec![];
    let mut one = result.get(format!("{kind}_entry")).and_then(Value::as_str);
    if one.is_none() && kind == "patched" {
        one = result["patched_entry_before"].as_str();
    }
    if let Some(s) = one.filter(|v| !v.is_empty()) {
        out.push(s);
    }
    if let Some(map) = result
        .get(format!("{kind}_entries"))
        .and_then(Value::as_object)
    {
        let mut items: Vec<_> = map.iter().collect();
        items.sort_by_key(|(k, _)| k.parse::<usize>().unwrap_or(usize::MAX));
        out.extend(items.into_iter().filter_map(|(_, v)| v.as_str()));
    }
    out
}

fn queue(home: &Path, sub: &str) -> Result<Vec<Value>, String> {
    wa::list_pending(home, sub).map_err(|e| e.to_string())
}

fn review_one(
    host: &mut impl ReviewHost,
    home: &Path,
    sub: &str,
    r: &Value,
    reject: bool,
) -> Result<Value, String> {
    let id = field(r, "id");
    if !host.authorize(sub, if reject { "reject" } else { "approve" }, r) {
        return Err("authorization declined".into());
    }
    if wa::get_pending(home, sub, id).as_ref() != Some(r) {
        return Err("pending record changed".into());
    }
    let p = &r["payload"];
    let result = if reject {
        Value::Null
    } else {
        if sub == MEMORY && destructive(p).any(|(_, entry)| entry.is_empty()) {
            return Err("unpinned legacy target — reject and recreate before approving".into());
        }
        if sub == SKILLS {
            for op in operations(p).iter().filter(|op| op["action"] == "delete") {
                let dest = field(op, "absorbed_into").trim();
                if !dest.is_empty() {
                    let mut others = queue(home, sub)?;
                    others.retain(|row| row["id"] != id);
                    if let Some(conflict) = host.destination_pending(dest, &others)? {
                        return Err(format!("Kept the source skill. Review pending write {conflict} to '{dest}' first."));
                    }
                }
            }
        }
        let result = host.apply(sub, r)?;
        if result["success"] != true {
            return Err(field(&result, "error").to_owned());
        }
        result
    };
    if !wa::discard_pending(home, sub, id).map_err(|e| e.to_string())? {
        return Err("pending record could not be retired".into());
    }
    Ok(result)
}

pub fn handle_pending_subcommand(
    home: &Path,
    config: &Value,
    sub: &str,
    args: &[&str],
    host: &mut impl ReviewHost,
) -> Result<Option<String>, String> {
    if !matches!(sub, MEMORY | SKILLS) {
        return Ok(None);
    }
    let state = || match wa::write_approval_enabled(config, sub) {
        Some(true) => "on",
        Some(false) => "off",
        None => "unset",
    };
    let Some(cmd) = args.first() else {
        return Ok(Some(format!(
            "{sub}.write_approval = {}\n\n{}",
            state(),
            pending(sub, &queue(home, sub)?)
        )));
    };
    let command = cmd.to_ascii_lowercase();
    let target = args.get(1).copied();
    let reject = match command.as_str() {
        "pending" => return Ok(Some(pending(sub, &queue(home, sub)?))),
        "diff" if sub == SKILLS => {
            let Some(id) = target else {
                return Ok(Some("Usage: /skills diff <id>".into()));
            };
            let Some(row) = wa::get_pending(home, sub, id) else {
                return Ok(Some(format!("No pending skill write with id '{id}'.")));
            };
            let diff = wa::skill_pending_diff(&row, |name, file| host.read_skill(name, file))?;
            return Ok(Some(format!(
                "# Pending skill write {id}: {}\n\n{diff}",
                field(&row, "summary")
            )));
        }
        "approval" | "mode" => {
            let Some(s) = target else {
                return Ok(Some(format!(
                    "{sub}.write_approval = {}\nSet with: /{sub} approval <on|off>",
                    state()
                )));
            };
            let enabled = match s.trim().to_ascii_lowercase().as_str() {
                "on" | "true" | "yes" | "1" | "enable" | "enabled" => true,
                "off" | "false" | "no" | "0" | "disable" | "disabled" => false,
                _ => return Ok(Some(format!("Invalid value '{s}'. Use: on or off."))),
            };
            let _lease = host.acquire(home, sub)?;
            if !host.authorize(sub, "mode", &json!({"enabled":enabled}))
                || !host.set_mode(sub, enabled)?
            {
                return Ok(Some(format!("{sub}.write_approval was not changed.")));
            }
            let label = if enabled { "on" } else { "off" };
            return Ok(Some(format!("{sub}.write_approval set to '{label}'.")));
        }
        "approve" | "apply" => false,
        "reject" | "deny" | "drop" => true,
        _ => return Ok(None),
    };
    let Some(id) = target else {
        return Ok(Some(format!(
            "Usage: /{sub} approve|reject <id>  (or 'all')"
        )));
    };
    let _lease = host.acquire(home, sub)?;
    let mut rows = queue(home, sub)?;
    if rows.is_empty() && !reject {
        return Ok(Some(pending(sub, &rows)));
    }
    let all = id.eq_ignore_ascii_case("all");
    if !all {
        rows.retain(|r| r["id"] == id);
        if rows.is_empty() {
            return Ok(Some(format!("No pending {sub} write with id '{id}'.")));
        }
    }
    let mut successes = 0;
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let mut changes = [vec![], vec![], vec![]];
    for row in rows {
        let key = field(&row, "id");
        match review_one(host, home, sub, &row, reject) {
            Ok(result) => {
                successes += 1;
                let warning = field(&result, "cron_warning");
                if !warning.is_empty() {
                    warnings.push(format!("{key}: {warning}"));
                }
                for (group, kind) in changes.iter_mut().zip(["replaced", "patched", "removed"]) {
                    for text in changed_entries(&result, kind) {
                        group.push(format!("  {key}: {text}"));
                    }
                }
            }
            Err(e) => failures.push(format!("  {key}: {e}")),
        }
    }
    let first = if !reject {
        format!("Approved {successes} {sub} write(s).")
    } else if !all && successes == 1 {
        format!("Rejected pending {sub} write '{id}'.")
    } else {
        format!("Rejected {successes} pending {sub} write(s).")
    };
    let mut out = vec![first];
    out.extend(warnings);
    for (group, label) in changes.into_iter().zip([
        "Overwrote entire entry (re-add anything you still need):",
        "Patched entry (as it was before the edit):",
        "Removed entry (re-add anything you still need):",
    ]) {
        if !group.is_empty() {
            out.push(label.into());
            out.extend(group);
        }
    }
    if !failures.is_empty() {
        out.push("Failed:".into());
        out.extend(failures);
    }
    Ok(Some(out.join("\n")))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        cron_warning,
        error => "",
        patched_entry_before,
        success,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Rec {
        origin => "foreground",
        payload => {},
        summary => "",
    }
}

crate::native::inputs::required! {
    Found {
        path,
    }
    Op {
        action,
        matched_entry,
    }
    Rec {
        id,
    }
    Record {
        id,
        payload,
    }
    Result {
        cron_warning,
    }
    Target {
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Metadata {
        name,
    }
    Op {
        action,
        category,
        content || "",
        matched_entry,
        name,
    }
    Payload {
        absorbed_into || "",
        action,
        name,
        operations,
    }
}

crate::native::inputs::checks! {
    Op {
        action_is_create ["action"] eq => "create",
    }
    Payload {
        action_is_delete ["action"] eq => "delete",
    }
    Result {
        has_cron_warning ["cron_warning"] truthy,
    }
}

crate::native::inputs::normalized! {
    Payload {
        absorbed_into_strip ["absorbed_into"] trim false true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_entries_are_ordered_numerically() {
        let result =
            json!({"patched_entry_before":"first","patched_entries":{"10":"last","2":"second"}});
        assert_eq!(
            changed_entries(&result, "patched"),
            ["first", "second", "last"]
        );
    }

    #[test]
    fn memory_review_shows_full_target_and_missing_pins() {
        let rows = [
            json!({"id":"12345678","origin":"background_review","payload":{"operations":[
            {"action":"replace","matched_entry":"full text"},{"action":"remove"}]}}),
        ];
        let text = pending(MEMORY, &rows);
        assert!(text.contains("[auto]") && text.contains("full text") && text.contains("unpinned"));
    }
}
