//! Adapt a slash command once using the signature declared by its host.
use serde_json::{Map, Value};

pub const SIDE_QUESTION_TOKEN: &str = "side_question_token";

#[derive(Clone, Copy)]
pub enum Parameter<'a> {
    PositionalOnly,
    PositionalOrKeyword(&'a str),
    KeywordOnly(&'a str),
    Args,
    Keywords,
}

pub fn invoke_plugin_command<T>(
    raw_args: &str,
    signature: Option<&[Parameter<'_>]>,
    context: &Map<String, Value>,
    issue_token: impl FnOnce() -> Option<Value>,
    handler: impl FnOnce(&str, Map<String, Value>) -> T,
) -> T {
    use Parameter::*;
    let Some(params) = signature else {
        return handler(raw_args, Map::new());
    };
    let (first, rest) = match params {
        [] | [KeywordOnly(_), ..] => (None, params),
        [PositionalOrKeyword(name), tail @ ..] => (Some(*name), tail),
        [_, tail @ ..] => (None, tail),
    };
    let accepts = |key: &str| {
        rest.iter()
            .any(|p| matches!(p, PositionalOrKeyword(k) | KeywordOnly(k) if *k == key))
    };
    let all = rest.iter().any(|p| matches!(p, Keywords));
    let mut kwargs = Map::new();
    for (key, value) in context {
        if Some(key.as_str()) != first && key != SIDE_QUESTION_TOKEN && (all || accepts(key)) {
            kwargs.insert(key.clone(), value.clone());
        }
    }
    if accepts(SIDE_QUESTION_TOKEN) {
        kwargs.insert(
            SIDE_QUESTION_TOKEN.into(),
            issue_token().unwrap_or_default(),
        );
    }
    handler(raw_args, kwargs)
}

#[cfg(test)]
mod tests {
    use super::Parameter::*;
    use super::*;
    use serde_json::json;

    #[test]
    fn wildcard_does_not_request_a_session_lease() {
        let input = json!({"source":"chat","session_id":"abc"});
        let result = invoke_plugin_command(
            "hello",
            Some(&[PositionalOrKeyword("source"), Keywords]),
            input.as_object().unwrap(),
            || panic!("implicit lease"),
            |args, values| {
                assert_eq!(args, "hello");
                assert_eq!(json!(values), json!({"session_id":"abc"}));
                Err::<(), _>("failure")
            },
        );
        assert_eq!(result, Err("failure"));
    }

    #[test]
    fn explicit_lease_and_opaque_handler() {
        let signature = [PositionalOnly, KeywordOnly(SIDE_QUESTION_TOKEN)];
        let values = invoke_plugin_command(
            "",
            Some(&signature),
            &Map::new(),
            || Some(json!("lease")),
            |_, values| values,
        );
        assert_eq!(values[SIDE_QUESTION_TOKEN], "lease");
        invoke_plugin_command("", None, &values, || panic!(), |_, v| assert!(v.is_empty()));
    }
}
