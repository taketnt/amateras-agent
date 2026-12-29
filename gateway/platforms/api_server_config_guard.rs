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
