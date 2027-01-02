use super::types::NormalizedResponse;
use serde_json::Value;
pub trait ProviderTransport: Send + Sync {
    fn api_mode(&self) -> &str;
    fn convert_messages(&self, messages: &[Value], params: &Value) -> Result<Value, String>;
    fn convert_tools(&self, tools: &[Value]) -> Result<Value, String>;
    fn build_kwargs(
        &self,
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        params: &Value,
    ) -> Result<Value, String>;
    fn normalize_response(&self, response: &Value) -> Result<NormalizedResponse, String>;
    fn validate_response(&self, _response: &Value) -> bool {
        true
    }
    fn extract_cache_stats(&self, _response: &Value) -> Option<Value> {
        None
    }
    /// `_STOP_REASON_MAP`: a transport that maps provider stop reasons returns its table.
    fn stop_reason_map(&self) -> Option<&'static [(&'static str, &'static str)]> {
        None
    }
    /// Map a provider stop reason via `stop_reason_map` (unknown -> "stop"); passthrough when no map.
    fn map_finish_reason(&self, raw_reason: &str) -> String {
        match self.stop_reason_map() {
            None => raw_reason.to_owned(),
            Some(map) => map
                .iter()
                .find(|(raw, _)| *raw == raw_reason)
                .map_or("stop", |(_, mapped)| *mapped)
                .to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Plain(Option<&'static [(&'static str, &'static str)]>);
    impl ProviderTransport for Plain {
        fn api_mode(&self) -> &str {
            "plain"
        }
        fn convert_messages(&self, _: &[Value], _: &Value) -> Result<Value, String> {
            Ok(Value::Null)
        }
        fn convert_tools(&self, _: &[Value]) -> Result<Value, String> {
            Ok(Value::Null)
        }
        fn build_kwargs(
            &self,
            _: &str,
            _: &[Value],
            _: Option<&[Value]>,
            _: &Value,
        ) -> Result<Value, String> {
            Ok(Value::Null)
        }
        fn normalize_response(&self, _: &Value) -> Result<NormalizedResponse, String> {
            Err("unused".into())
        }
        fn stop_reason_map(&self) -> Option<&'static [(&'static str, &'static str)]> {
            self.0
        }
    }

    #[test]
    fn defaults_accept_and_pass_through() {
        let plain = Plain(None);
        assert!(plain.validate_response(&Value::Null));
        assert_eq!(plain.extract_cache_stats(&Value::Null), None);
        assert_eq!(plain.map_finish_reason("end_turn"), "end_turn");
        let mapped = Plain(Some(&[("end_turn", "stop"), ("max_tokens", "length")]));
        assert_eq!(mapped.map_finish_reason("max_tokens"), "length");
        assert_eq!(mapped.map_finish_reason("odd"), "stop");
    }
}
