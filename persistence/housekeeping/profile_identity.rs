//! One transaction per profile operation. The identity that issued a receipt
//! stays fixed when session keys and payload owners move to another profile.
use super::super::core::errors::PersistenceError;
use std::{collections::BTreeMap, fmt};

pub fn profile_namespace(profile: &str) -> String {
    let key = match profile.trim() {
        "" | "default" => "main",
        "main" => "main~",
        s => s,
    };
    format!("agent:{key}:")
}

/// Match only at path boundaries in the original text. Longest wins, with
/// the last replacement used for duplicate sources. Never rescan replacements.
pub fn rehome_text(text: &str, pairs: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let remaining = &text[i..];
        if !text[..i]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '~' | '-'))
        {
            if let Some((old, new)) = pairs
                .iter()
                .filter(|(old, _)| !old.is_empty() && remaining.starts_with(old))
                .max_by_key(|(old, _)| old.len())
            {
                out.push_str(new);
                i += old.len();
                continue;
            }
        }
        let c = remaining.chars().next().unwrap();
        out.push(c);
        i += c.len_utf8();
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileIdentityCollision {
    pub new_name: String,
    pub message: String,
}
impl fmt::Display for ProfileIdentityCollision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ProfileIdentityCollision {}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RekeyError {
    Collision(ProfileIdentityCollision),
    Store(PersistenceError),
}
impl From<PersistenceError> for RekeyError {
    fn from(e: PersistenceError) -> Self {
        Self::Store(e)
    }
}

macro_rules! counts{
    ($name:ident,$($field:ident),+ $(,)?)=>{
        #[derive(Debug,Clone,Default,PartialEq,Eq)]
        pub struct $name{$(pub $field:Option<u64>,)+}
        impl $name{
            pub fn as_dict(&self)->BTreeMap<&'static str,u64>{
                let mut present=BTreeMap::new();
                $(if let Some(n)=self.$field{present.insert(stringify!($field),n);})+
                present
            }
        }
    };
}
counts!(
    ProfileRekeyCounts,
    sessions_profile_name,
    gateway_heartbeats_profile,
    sessions_session_key,
    sessions_origin_json,
    delivery_obligations_adapter_profile,
    delivery_obligations_session_key,
    gateway_routing,
    api_binding_receipts,
    local_policy_receipts,
);
counts!(
    ProfilePurgeCounts,
    gateway_routing,
    gateway_heartbeats,
    delivery_obligations
);

pub trait ProfileIdentityRepository {
    /// Trim names. Empty or equal names do nothing. Check collisions before
    /// changing any owner tags, namespace prefixes, origins or receipts.
    fn rekey_profile(
        &mut self,
        old_name: &str,
        new_name: &str,
    ) -> Result<ProfileRekeyCounts, RekeyError>;
    /// Rewrite message content, replay copies and frozen credential references.
    fn rehome_paths(
        &mut self,
        prefixes: &BTreeMap<String, String>,
        homes: Option<&BTreeMap<String, String>>,
    ) -> Result<u64, PersistenceError>;
    /// Keep sessions and delivered history. Only a full purge removes
    /// heartbeats and abandons pending deliveries.
    fn purge_profile(
        &mut self,
        profile: &str,
        routes_only: bool,
    ) -> Result<ProfilePurgeCounts, PersistenceError>;
}

#[cfg(test)]
mod tests {
    use super::super::super::core::keys::session_key_profile;
    use super::*;
    #[test]
    fn namespace_round_trip() {
        assert_eq!(profile_namespace(" "), "agent:main:");
        for name in ["main", "default", "日本"] {
            assert_eq!(
                session_key_profile(&profile_namespace(&format!(" {name} "))),
                Some(name)
            );
        }
    }
    #[test]
    fn moves_only_longest_path_at_original_boundary() {
        let pairs = [
            ("/old", "/new"),
            ("/old/media", "/写真"),
            ("/new", "/later"),
        ];
        assert_eq!(
            rehome_text(
                "file:///old/media/a /old /mirror/old ./old ~/old 名/old /new",
                &pairs
            ),
            "file:///写真/a /new /mirror/old ./old ~/old 名/old /later"
        );
        assert_eq!(rehome_text("x", &[("x", "1"), ("x", "2")]), "2");
    }
    #[test]
    fn counts_distinguish_absent_tables_from_zero() {
        let counts = ProfilePurgeCounts {
            gateway_routing: Some(0),
            ..Default::default()
        };
        assert_eq!(counts.as_dict(), BTreeMap::from([("gateway_routing", 0)]));
    }
}
