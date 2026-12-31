use super::dashboard_auth::request_utils::Origin;
pub fn check_origin(expected: &Origin, host: &str, origin: Option<&str>) -> Result<(), u16> {
    if !expected.matches_host(host)
        || origin.is_some_and(|raw| Origin::parse(raw).as_ref() != Some(expected))
    {
        return Err(403);
    }
    Ok(())
}
