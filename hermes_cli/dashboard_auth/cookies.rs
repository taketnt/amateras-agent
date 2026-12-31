use super::prefix::normalise_prefix;
pub const ACCESS: &str = "amateras_session_at";
pub const REFRESH: &str = "amateras_session_rt";
pub const PROVIDER: &str = "amateras_session_provider";
pub fn name(bare: &str, https: bool, prefix: &str) -> String {
    let qualifier = if !https {
        ""
    } else if prefix.is_empty() {
        "__Host-"
    } else {
        "__Secure-"
    };
    format!("{qualifier}{bare}")
}
pub fn session_cookie(
    bare: &str,
    value: &str,
    https: bool,
    prefix: &str,
    max_age: u64,
) -> Result<String, u16> {
    let prefix = normalise_prefix(prefix)?;
    if !matches!(bare, ACCESS | REFRESH | PROVIDER)
        || !value
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b";,\"\\".contains(&b))
    {
        return Err(400);
    }
    let key = name(bare, https, &prefix);
    let path = if prefix.is_empty() { "/" } else { &prefix };
    let secure = if https { "; Secure" } else { "" };
    Ok(format!(
        "{key}={value}; Path={path}; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}"
    ))
}
pub fn read<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    let mut values = raw
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(k, _)| *k == name);
    let value = values.next()?.1;
    (!value.is_empty() && values.next().is_none()).then_some(value)
}
