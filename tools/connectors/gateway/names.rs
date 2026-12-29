pub const CONNECTOR_NAME_PREFIX: &str = "connectors__";
pub const CONNECTOR_BATCH_SENTINEL: &str = "connectors__execute";
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectorName<'a> {
    pub raw: &'a str,
    pub connector: &'a str,
    pub tool: &'a str,
}
pub fn is_connector_name(name: &str) -> bool {
    name.starts_with(CONNECTOR_NAME_PREFIX)
}
pub fn parse_connector_name(raw: &str) -> Option<ConnectorName<'_>> {
    let (connector, tool) = raw.strip_prefix(CONNECTOR_NAME_PREFIX)?.split_once("__")?;
    if [connector, tool].iter().any(|s| {
        s.is_empty()
            || s.chars()
                .any(|c| c.is_whitespace() || c == '\u{feff}' || matches!(c, '\u{1c}'..='\u{1f}'))
    }) {
        return None;
    }
    Some(ConnectorName {
        raw,
        connector,
        tool,
    })
}
pub fn format_connector_name(connector: &str, tool: &str) -> String {
    let prefix = format!("{}_", connector.to_uppercase());
    format!(
        "{CONNECTOR_NAME_PREFIX}{connector}__{}",
        tool.strip_prefix(&prefix).unwrap_or(tool)
    )
}
pub fn vendor_slug_candidates(connector: &str, tool: &str) -> [String; 2] {
    [format!("{}_{tool}", connector.to_uppercase()), tool.into()]
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_only_first_two_delimiters() {
        let s = format_connector_name("x", "X_a__b");
        assert_eq!(parse_connector_name(&s).unwrap().tool, "a__b");
        assert!(parse_connector_name("connectors__x__a\u{feff}").is_none());
        assert!(parse_connector_name(CONNECTOR_BATCH_SENTINEL).is_none());
    }
}
