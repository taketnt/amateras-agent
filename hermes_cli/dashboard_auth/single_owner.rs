use super::registry::Registry;
pub fn multi_account_providers(registry: &Registry) -> Vec<&str> {
    registry
        .entries()
        .filter_map(|(name, provider)| provider.multi_account().then_some(name))
        .collect()
}
pub fn multi_account_warning(registry: &Registry) -> Option<String> {
    let names = multi_account_providers(registry);
    (!names.is_empty()).then(|| {
        format!(
            "Accounts accepted by {} share one installation. Restrict access to its owner.",
            names.join(", ")
        )
    })
}
