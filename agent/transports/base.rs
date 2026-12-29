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
    fn map_finish_reason(&self, raw_reason: &str) -> String {
        raw_reason.to_owned()
    }
}
