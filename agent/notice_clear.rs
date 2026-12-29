//! The driver chooses a callback signature once at registration. Never retry a failed delivery.
use serde_json::Value;
pub type Legacy<'a, E> = dyn FnMut(&str) -> Result<(), E> + 'a;
pub type Scoped<'a, E> = dyn FnMut(&str, Option<&Value>) -> Result<(), E> + 'a;

pub enum NoticeClearCallback<'a, E> {
    Legacy(&'a mut Legacy<'a, E>),
    Scoped(&'a mut Scoped<'a, E>),
}

pub fn deliver_notice_clear<E>(
    callback: &mut NoticeClearCallback<'_, E>,
    key: &str,
    scope: Option<&Value>,
) -> Result<(), E> {
    match callback {
        NoticeClearCallback::Legacy(f) => f(key),
        NoticeClearCallback::Scoped(f) => f(key, scope.filter(|v| !v.is_null())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn driver_errors_do_not_trigger_a_second_delivery() {
        let mut calls = 0;
        let scope = json!({"session":"s"});
        let mut scoped = |key: &str, s: Option<&Value>| {
            calls += 1;
            assert_eq!(key, "notice");
            assert_eq!(s, Some(&scope));
            Err("delivery failed")
        };
        let result = deliver_notice_clear(
            &mut NoticeClearCallback::Scoped(&mut scoped),
            "notice",
            Some(&scope),
        );
        assert_eq!(result, Err("delivery failed"));
        assert_eq!(calls, 1);
        let mut legacy = |key: &str| -> Result<(), ()> {
            assert_eq!(key, "notice");
            Ok(())
        };
        deliver_notice_clear(
            &mut NoticeClearCallback::Legacy(&mut legacy),
            "notice",
            Some(&scope),
        )
        .unwrap();
    }
}
