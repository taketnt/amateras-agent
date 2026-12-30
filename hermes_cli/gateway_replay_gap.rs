//! Resume a viewer without splicing output across an event-stream gap.
use serde_json::Value;

pub const RESUMED: &str = "[output resumed]";

pub fn pending_status<'a>(pending: &'a Value, admission: &str) -> Option<&'a str> {
    pending
        .as_array()?
        .iter()
        .find(|row| row["admission_id"] == admission)?["status"]
        .as_str()
}

/// None means the terminal receipt lacks the required result.
pub fn settled(receipt: &Value) -> Option<bool> {
    if receipt["status"] != "terminal" {
        return Some(false);
    }
    let stopped = matches!(
        receipt["outcome"].as_str(),
        Some("cancelled" | "interrupted" | "failed")
    );
    (stopped || receipt.get("result").is_some()).then_some(true)
}

pub fn owed_reply(shown: &str, final_text: &str) -> String {
    let head = shown.strip_prefix("\n\n").unwrap_or(shown);
    final_text
        .strip_prefix(head)
        .or_else(|| {
            final_text.strip_prefix(head.trim_end_matches(super::input_sanitize::whitespace))
        })
        .map(str::to_owned)
        .unwrap_or_else(|| format!("\n{RESUMED}\n{final_text}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminal_requires_result_unless_stopped() {
        let mut r = json!({"status":"started","admission_id":"x"});
        assert_eq!(pending_status(&json!([r]), "x"), Some("started"));
        assert_eq!(settled(&r), Some(false));
        r["status"] = json!("terminal");
        assert_eq!(settled(&r), None);
        r["outcome"] = json!("interrupted");
        assert_eq!(settled(&r), Some(true));
        r["outcome"] = json!("completed");
        r["result"] = Value::Null;
        assert_eq!(settled(&r), Some(true));
    }

    #[test]
    fn exact_before_trimmed_or_restart() {
        assert_eq!(owed_reply("\n\n日 ", "日 本"), "本");
        assert_eq!(owed_reply("\n\n日 ", "日本"), "本");
        assert_eq!(owed_reply("日", "本"), "\n[output resumed]\n本");
        assert_eq!(owed_reply("\n\n日", "日"), "");
    }
}

#[test]
fn replay_ignores_trailing_record_separators_only_after_exact_match() {
    assert_eq!(owed_reply("\n\n既読\u{1e}", "既読続き"), "続き");
    assert_eq!(owed_reply("既読\u{1e}", "既読\u{1e}続き"), "続き");
}
