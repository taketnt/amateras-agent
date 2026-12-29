//! Route admission is scoped to this request and never cached on the application.
use serde_json::{json, Value};

pub fn admitted_for_sensitive_route(check: impl FnOnce() -> Result<(), u16>) -> Result<bool, u16> {
    match check() {
        Ok(()) => Ok(true),
        Err(401) => Ok(false),
        Err(status) => Err(status),
    }
}

pub fn with_hosted_admission<T>(
    scope: &Value,
    authenticated: bool,
    app: impl FnOnce(&Value) -> T,
) -> Result<T, &'static str> {
    if !scope.is_object() {
        return Err("expected HTTP scope");
    }
    let mut scoped = scope.clone();
    let mut state = scope["state"].as_object().cloned().unwrap_or_default();
    state.insert("hosted_http_authenticated".into(), json!(authenticated));
    scoped["state"] = Value::Object(state);
    Ok(app(&scoped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_is_per_request_and_only_downgrades_401() {
        let scope = json!({"state":{"hosted_http_authenticated":true,"other":1}});
        assert_eq!(admitted_for_sensitive_route(|| Err(401)), Ok(false));
        assert_eq!(admitted_for_sensitive_route(|| Err(403)), Err(403));
        with_hosted_admission(&scope, false, |s| {
            assert_eq!(s["state"]["hosted_http_authenticated"], false);
            assert_eq!(s["state"]["other"], 1);
        })
        .unwrap();
        assert_eq!(scope["state"]["hosted_http_authenticated"], true);
    }
}
