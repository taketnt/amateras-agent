use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub fn plain_text(value: &str, limit: usize, empty: bool) -> Result<&str, &'static str> {
    if (!empty && value.is_empty()) || value.chars().count() > limit {
        return Err("Invalid catalog text.");
    }
    if value.chars().any(char::is_control) {
        return Err("Control characters are not permitted.");
    }
    Ok(value)
}
pub fn valid_name(name: &str) -> bool {
    name.len() <= 48
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
pub fn source_id(plugin_key: &str, name: &str) -> Result<String, &'static str> {
    plain_text(plugin_key, 1024, false)?;
    if plugin_key.len() > 1024 {
        return Err("Plugin key is too long.");
    }
    if !valid_name(name) {
        return Err("Catalog name must be an exact lowercase identifier.");
    }
    Ok(format!(
        "plugin.{:x}.{name}",
        Sha256::digest(plugin_key.as_bytes())
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub name: String,
    pub label: String,
    pub implementation_revision: String,
}
impl Descriptor {
    pub fn from_wire(value: &Value) -> Result<Self, &'static str> {
        let bad = "Invalid catalog descriptor.";
        let obj = value.as_object().ok_or(bad)?;
        if obj.len() != 4 || !obj.contains_key("schema_version") {
            return Err(bad);
        }
        if value["schema_version"].as_u64() != Some(1) {
            return Err("Unsupported catalog descriptor.");
        }
        let name = value["name"].as_str().ok_or(bad)?;
        source_id("validation", name)?;
        Ok(Self {
            name: name.into(),
            label: plain_text(value["label"].as_str().ok_or(bad)?, 80, false)?.into(),
            implementation_revision: plain_text(
                value["implementation_revision"].as_str().ok_or(bad)?,
                256,
                false,
            )?
            .into(),
        })
    }
    pub fn to_wire(&self) -> Value {
        json!({"schema_version":1,"name":self.name,"label":self.label,"implementation_revision":self.implementation_revision})
    }
}
/// A static descriptor is supplied independently of executable provider methods.
pub fn describe(metadata: &Value) -> Result<Descriptor, &'static str> {
    Descriptor::from_wire(metadata)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_identity() {
        assert_eq!(
            source_id("abc", "x").unwrap(),
            "plugin.ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad.x"
        );
        assert!(source_id(&"あ".repeat(342), "x").is_err());
        assert!(source_id("abc", "X").is_err());
        assert!(plain_text("a\u{85}", 80, false).is_err());
    }
}
