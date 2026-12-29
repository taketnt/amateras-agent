//! Map only configuration backend failures to the gateway's unavailable response.
use serde_json::{json, Value};
pub fn config_unavailable(code: &str) -> (u16, Value) {
    (
        503,
        json!({"error":{"message":code,"type":"server_error","code":"config_backend_unavailable"}}),
    )
}
pub fn config_unavailable_middleware<T, E>(
    result: Result<T, E>,
    backend_code: impl FnOnce(&E) -> Option<&str>,
) -> Result<T, Result<(u16, Value), E>> {
    match result {
        Ok(v) => Ok(v),
        Err(err) => {
            if let Some(code) = backend_code(&err) {
                Err(Ok(config_unavailable(code)))
            } else {
                Err(Err(err))
            }
        }
    }
}

/// Scope a backend outage to this request, leaving all other errors with the caller.
pub async fn guard_request<T, E>(
    handler: impl std::future::Future<Output = Result<T, E>>,
    backend_code: impl FnOnce(&E) -> Option<&str>,
) -> Result<T, Result<(u16, Value), E>> {
    config_unavailable_middleware(handler.await, backend_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    enum Failure {
        Backend(String),
        Other(u16),
    }
    fn classify(error: &Failure) -> Option<&str> {
        match error {
            Failure::Backend(code) => Some(code.as_str()),
            Failure::Other(_) => None,
        }
    }

    #[test]
    fn outage_does_not_change_success_or_unrelated_failure() {
        let guard = |r: Result<u8, Failure>| config_unavailable_middleware(r, classify);
        assert_eq!(
            guard(Err(Failure::Backend("設定 unavailable".into()))),
            Err(Ok((
                503,
                json!({
                    "error":{"message":"設定 unavailable","type":"server_error","code":"config_backend_unavailable"}
                })
            )))
        );
        assert_eq!(guard(Ok(7)), Ok(7));
        assert_eq!(
            guard(Err(Failure::Other(503))),
            Err(Err(Failure::Other(503)))
        );
    }

    #[test]
    fn successful_handlers_skip_error_inspection() {
        let value =
            config_unavailable_middleware(Ok::<_, Failure>(42), |_| panic!("unexpected lookup"));
        assert_eq!(value, Ok(42));
    }
}
