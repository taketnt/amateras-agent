//! Resolve only a client already configured and selected by the local host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryArm {
    Vertex,
    Bedrock,
    Plugin,
}

pub fn registry_arm(auth_type: &str) -> Option<RegistryArm> {
    match auth_type {
        "vertex" => Some(RegistryArm::Vertex),
        "aws_sdk" => Some(RegistryArm::Bedrock),
        "oauth_device_code" | "oauth_external" => Some(RegistryArm::Plugin),
        _ => None,
    }
}

pub struct ResolveRequest<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub auth_type: &'a str,
    pub raw_codex: bool,
}

pub fn resolve_registry_branch<T>(
    req: &ResolveRequest<'_>,
    approved: &[&str],
    lookup: impl FnOnce(RegistryArm, &str, &str, bool) -> Option<(T, String)>,
) -> Option<(T, String)> {
    let provider = req.provider.trim().to_ascii_lowercase();
    if provider.is_empty()
        || provider.starts_with("nous")
        || !approved
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&provider))
    {
        return None;
    }
    let arm = registry_arm(req.auth_type)?;
    lookup(
        arm,
        &provider,
        req.model,
        arm == RegistryArm::Bedrock && req.raw_codex,
    )
}
