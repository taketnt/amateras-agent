//! Track changes to local secret names without importing their contents.
use std::collections::BTreeSet;
pub fn valid_env_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
pub fn profile_secret_names<'a>(input: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    input
        .into_iter()
        .filter(|s| valid_env_name(s))
        .map(str::to_ascii_uppercase)
        .collect()
}
#[derive(Default)]
pub struct SecretScope {
    generation: Option<u64>,
    names: BTreeSet<String>,
}
impl SecretScope {
    pub fn replace(
        &mut self,
        generation: u64,
        names: BTreeSet<String>,
    ) -> Result<(), &'static str> {
        if self.generation.is_some_and(|g| generation <= g)
            || names.iter().any(|n| !valid_env_name(n))
        {
            return Err("invalid secret scope");
        }
        self.generation = Some(generation);
        self.names = profile_secret_names(names.iter().map(String::as_str));
        Ok(())
    }
    pub fn blocked(&self, name: &str, generation: u64) -> bool {
        self.generation != Some(generation)
            || !valid_env_name(name)
            || self.names.contains(&name.to_ascii_uppercase())
    }
}
