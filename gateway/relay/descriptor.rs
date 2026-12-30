use crate::gateway::{config::messaging, platforms::base_chunking::chunk_markdown_message};
use serde_json::{json, Value};
pub const CONTRACT_VERSION: u64 = 1;
pub const LEGACY_OPS: [&str; 4] = ["send", "edit", "typing", "follow_up"];

#[derive(Clone, Debug)]
pub struct CapabilityDescriptor(Value);
impl CapabilityDescriptor {
    pub fn from_json(data: &str) -> Result<Self, &'static str> {
        let raw: Value = serde_json::from_str(data).map_err(|_| "invalid descriptor")?;
        if raw["contract_version"] != CONTRACT_VERSION
            || !raw["platform"].as_str().is_some_and(messaging)
            || !matches!(raw["len_unit"].as_str(), Some("chars" | "utf16"))
            || raw.get("max_message_length").is_none()
        {
            return Err("unsupported relay contract");
        }
        let limit = &raw["max_message_length"];
        let max = limit
            .as_u64()
            .or_else(|| limit.as_str()?.trim().parse().ok())
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n > 0)
            .unwrap_or(4096);
        let ops: Vec<_> = raw["supported_ops"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .collect();
        let mut out = json!({"contract_version":CONTRACT_VERSION, "platform":raw["platform"],
            "len_unit":raw["len_unit"], "max_message_length":max, "supported_ops":ops});
        for k in ["label", "markdown_dialect", "emoji", "platform_hint"] {
            let fallback = match k {
                "emoji" => Some("🔌"),
                "platform_hint" => Some(""),
                _ => None,
            };
            out[k] = json!(raw[k]
                .as_str()
                .or(fallback)
                .ok_or("missing descriptor field")?);
        }
        for k in [
            "supports_edit",
            "supports_threads",
            "supports_draft_streaming",
            "supports_context",
            "pii_safe",
            "supports_inchannel_continuable",
            "supports_block_formatting",
        ] {
            let required = matches!(
                k,
                "supports_edit" | "supports_threads" | "supports_draft_streaming"
            );
            out[k] = json!(match raw.get(k) {
                Some(Value::Bool(flag)) => *flag,
                None if !required => false,
                _ => return Err("invalid capability flag"),
            });
        }
        Ok(Self(out))
    }
    pub fn as_value(&self) -> &Value {
        &self.0
    }
    pub fn to_json(&self) -> String {
        // Match the sorted handshake JSON, including separators outside strings.
        let mut fields = self
            .0
            .as_object()
            .expect("validated descriptor")
            .iter()
            .collect::<Vec<_>>();
        fields.sort_unstable_by_key(|(key, _)| *key);
        let pairs = fields
            .into_iter()
            .map(|(key, value)| {
                let encoded = match value {
                    Value::Array(ops) => format!(
                        "[{}]",
                        ops.iter()
                            .map(Value::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    _ => value.to_string(),
                };
                format!("{}: {encoded}", json!(key))
            })
            .collect::<Vec<_>>();
        format!("{{{}}}", pairs.join(", "))
    }
    pub fn supports_op(&self, op: &str) -> bool {
        match self.0["supported_ops"].as_array() {
            Some(ops) if !ops.is_empty() => ops.iter().any(|v| v == op),
            _ => LEGACY_OPS.contains(&op),
        }
    }
    pub fn chunks(&self, text: &str) -> Vec<String> {
        let max = self.0["max_message_length"].as_u64().unwrap_or(4096) as usize;
        let measure = |s: &str| {
            if self.0["len_unit"] == "utf16" {
                s.encode_utf16().count()
            } else {
                s.chars().count()
            }
        };
        chunk_markdown_message(text, max, Some(&measure))
    }
}

#[test]
fn descriptors_preserve_unicode_and_normalize_operations() {
    let mut raw = json!({"contract_version":1,"platform":"slack","label":"日本語","len_unit":"utf16","max_message_length":0,"supports_draft_streaming":false,"supports_edit":true,"supports_threads":true,"markdown_dialect":"slack","ignored":1});
    let legacy = CapabilityDescriptor::from_json(&raw.to_string()).unwrap();
    for op in LEGACY_OPS {
        assert!(legacy.supports_op(op));
    }
    assert!(!legacy.supports_op("custom"));
    assert_eq!(legacy.as_value()["max_message_length"], 4096);
    assert_eq!(legacy.as_value()["emoji"], "🔌");
    assert!(legacy.as_value().get("ignored").is_none());
    raw["supported_ops"] = json!(["edit", "", false, "typing"]);
    raw["max_message_length"] = json!(32);
    let d = CapabilityDescriptor::from_json(&raw.to_string()).unwrap();
    assert!(d.supports_op("edit"));
    assert!(!d.supports_op("send"));
    let wire = d.to_json();
    assert!(wire.contains(r#""supported_ops": ["edit", "typing"]"#));
    assert!(wire.contains("日本語"));
    assert_eq!(
        CapabilityDescriptor::from_json(&wire).unwrap().as_value(),
        d.as_value()
    );
}
