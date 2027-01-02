//! A checkpoint list is newest first. Digit-only hashes remain valid references.
use crate::utils::text::{decimal, whitespace};
use serde_json::Value;

const MIN_HASH: usize = 4;

/// Python's `str.isdigit`: decimal digits plus the characters Unicode gives a digit value without
/// making them decimal (superscripts, circled and parenthesized digits, and similar).
fn is_digit(c: char) -> bool {
    decimal(c).is_some()
        || matches!(c as u32,
            0xb2 | 0xb3 | 0xb9
            | 0x1369..=0x1371
            | 0x19da
            | 0x2070
            | 0x2074..=0x2079
            | 0x2080..=0x2089
            | 0x2460..=0x2468
            | 0x2474..=0x247c
            | 0x2488..=0x2490
            | 0x24ea
            | 0x24f5..=0x24fd
            | 0x24ff
            | 0x2776..=0x277e
            | 0x2780..=0x2788
            | 0x278a..=0x2792
            | 0x10a40..=0x10a43
            | 0x10e60..=0x10e68
            | 0x11052..=0x1105a
            | 0x1f100..=0x1f10a)
}

pub fn resolve_checkpoint_ref(checkpoints: &[Value], reference: &str) -> Result<String, String> {
    let token = reference.trim_matches(whitespace);
    let digits = !token.is_empty() && token.chars().all(is_digit);
    if digits && !token.starts_with('0') {
        // `int()` accepts decimal digits of any script; other digits raise its ValueError.
        let Some(ascii) = token
            .chars()
            .map(|c| decimal(c).map(|d| char::from(b'0' + d as u8)))
            .collect::<Option<String>>()
        else {
            return Err(format!("invalid literal for int() with base 10: '{token}'"));
        };
        let number = match ascii.trim_start_matches('0') {
            "" => "0",
            rest => rest,
        };
        if number.len() <= 20 {
            if let Some(n) = number
                .parse::<usize>()
                .ok()
                .filter(|n| *n <= checkpoints.len())
            {
                // A non-ASCII zero is not caught by the leading-zero test: index -1 is the oldest.
                let row = match n.checked_sub(1) {
                    Some(i) => &checkpoints[i],
                    None => checkpoints.last().ok_or("list index out of range")?,
                };
                return Ok(match row.get("hash") {
                    None => token.to_owned(),
                    Some(Value::String(hash)) => hash.clone(),
                    Some(other) => other.to_string(),
                });
            }
        }
    }
    if digits && token.chars().count() < MIN_HASH {
        return Err(format!(
            "Invalid checkpoint number. Use 1-{}.",
            checkpoints.len()
        ));
    }
    Ok(token.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_valid_list_numbers_take_precedence() {
        let rows = [json!({"hash":"0123"}), json!({})];
        assert_eq!(resolve_checkpoint_ref(&rows, " 1 ").unwrap(), "0123");
        assert_eq!(resolve_checkpoint_ref(&rows, "2").unwrap(), "2");
        for reference in ["0001", "1234", "bcde", "", "123456789012345678901234567890"] {
            assert_eq!(resolve_checkpoint_ref(&rows, reference).unwrap(), reference);
        }
        for reference in ["0", "01", "3", "999"] {
            assert_eq!(
                resolve_checkpoint_ref(&rows, reference).unwrap_err(),
                "Invalid checkpoint number. Use 1-2."
            );
        }
    }

    #[test]
    fn unicode_digits_follow_python_isdigit_and_int() {
        let rows = [json!({"hash":"new"}), json!({"hash":"old"})];
        assert_eq!(
            resolve_checkpoint_ref(&rows, "\u{1f}１\u{1c}").unwrap(),
            "new"
        );
        // "０" is not an ASCII leading zero, so int() gives 0 and the list index wraps to the end.
        assert_eq!(resolve_checkpoint_ref(&rows, "０").unwrap(), "old");
        assert_eq!(resolve_checkpoint_ref(&rows, "０００").unwrap(), "old");
        assert_eq!(
            resolve_checkpoint_ref(&[], "０").unwrap_err(),
            "list index out of range"
        );
        assert_eq!(
            resolve_checkpoint_ref(&rows, "٣").unwrap_err(),
            "Invalid checkpoint number. Use 1-2."
        );
        assert_eq!(
            resolve_checkpoint_ref(&rows, "²").unwrap_err(),
            "invalid literal for int() with base 10: '²'"
        );
        // A leading ASCII zero makes a digit-only string a hash once it is long enough.
        assert_eq!(resolve_checkpoint_ref(&rows, "0²²²").unwrap(), "0²²²");
        assert_eq!(
            resolve_checkpoint_ref(&rows, "0²").unwrap_err(),
            "Invalid checkpoint number. Use 1-2."
        );
        assert_eq!(
            resolve_checkpoint_ref(&[json!({"hash": 7})], "1").unwrap(),
            "7"
        );
    }
}
