//! A checkpoint list is newest first. Digit-only hashes remain valid references.
use serde_json::Value;

pub fn resolve_checkpoint_ref(checkpoints: &[Value], reference: &str) -> Result<String, String> {
    let token = reference.trim();
    if !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()) {
        if !token.starts_with('0') {
            if let Some(row) = token
                .parse::<usize>()
                .ok()
                .and_then(|n| checkpoints.get(n - 1))
            {
                return Ok(row["hash"].as_str().unwrap_or(token).to_owned());
            }
        }
        if token.len() < 4 {
            return Err(format!(
                "Invalid checkpoint number. Use 1-{}.",
                checkpoints.len()
            ));
        }
    }
    Ok(token.to_owned())
}

pub const MIN_HASH: usize = 4;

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
}
