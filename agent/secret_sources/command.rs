//! Only parse output supplied by the host. Never expand variables or execute a helper.
use super::base::{valid_name, ErrorKind, Values};
pub const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
pub fn parse_dotenv_map(bytes: &[u8]) -> Result<Values, ErrorKind> {
    if bytes.len() > MAX_OUTPUT_BYTES || bytes.contains(&0) {
        return Err(ErrorKind::InvalidReference);
    }
    let raw = std::str::from_utf8(bytes).map_err(|_| ErrorKind::InvalidReference)?;
    let entries: Values = crate::hermes_cli::dotenv_parser::parse_dotenv_text(raw)
        .into_iter()
        .filter(|(key, _)| valid_name(key))
        .filter_map(|(key, v)| Some((key, v?)))
        .collect();
    if entries.is_empty() {
        return Err(ErrorKind::EmptyValue);
    }
    Ok(entries)
}

crate::hermes_cli::config::readers! {
    Cfg {
        command,
    }
}
