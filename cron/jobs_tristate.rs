//! Null inherits the scheduler default. Never coerce a string into a switch.
use serde_json::Value;
fn tristate(value: &Value, message: &'static str) -> Result<Option<bool>, &'static str> {
    match value {
        Value::Null => Ok(None),
        Value::Bool(v) => Ok(Some(*v)),
        _ => Err(message),
    }
}
pub fn normalize_catch_up(value: &Value) -> Result<Option<bool>, &'static str> {
    tristate(
        value,
        "catch_up must be true, false, or null (use the default).",
    )
}
pub fn normalize_wrap_response(value: &Value) -> Result<Option<bool>, &'static str> {
    tristate(
        value,
        "wrap_response must be true, false, or null (inherit cron.wrap_response).",
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_strings_and_numbers() {
        for parse in [normalize_catch_up, normalize_wrap_response] {
            assert_eq!(parse(&Value::Null), Ok(None));
            assert_eq!(parse(&false.into()), Ok(Some(false)));
            assert_eq!(parse(&true.into()), Ok(Some(true)));
            assert!(parse(&"false".into()).is_err());
            assert!(parse(&0.into()).is_err());
        }
    }
}
