pub const PROTOCOL: &str = "hermes-gateway-v1";
pub trait Request: serde::Serialize {
    const METHOD: &'static str;
}
