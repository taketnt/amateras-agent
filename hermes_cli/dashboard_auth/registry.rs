use super::base::Principal;
use std::collections::BTreeMap;
pub trait Verifier: Send + Sync {
    fn verify(&self, opaque: &str) -> Result<Principal, u16>;
    fn multi_account(&self) -> bool {
        false
    }
}
#[derive(Default)]
pub struct Registry(BTreeMap<String, Box<dyn Verifier>>);
impl Registry {
    pub fn register(&mut self, name: &str, verifier: Box<dyn Verifier>) -> Result<(), u16> {
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        {
            return Err(400);
        }
        if self.0.contains_key(name) {
            return Err(409);
        }
        self.0.insert(name.into(), verifier);
        Ok(())
    }
    pub fn verify(&self, name: &str, credential: &str) -> Result<Principal, u16> {
        if credential.is_empty() {
            return Err(401);
        }
        let user = self.0.get(name).ok_or(401u16)?.verify(credential)?;
        if !user.valid() || user.provider != name {
            return Err(401);
        }
        Ok(user)
    }
    pub fn entries(&self) -> impl Iterator<Item = (&str, &dyn Verifier)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_ref()))
    }
}
