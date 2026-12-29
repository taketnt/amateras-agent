//! Profile-scoped bookkeeping for core-owned keys and opaque string values.
use super::super::core::errors::PersistenceError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateMetaEntry {
    pub key: String,
    pub value: String,
}

/// Literal key or prefix. Blank strings containing whitespace remain valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetaKey<'a>(&'a str);
impl<'a> MetaKey<'a> {
    pub fn new(value: &'a str) -> Result<Self, &'static str> {
        if value.is_empty() {
            Err("empty state_meta key or prefix")
        } else {
            Ok(Self(value))
        }
    }
    pub fn as_str(self) -> &'a str {
        self.0
    }
    pub fn matches_prefix(self, key: &str) -> bool {
        key.as_bytes()
            .get(..self.0.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(self.0.as_bytes()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetaKeys<'a>(Vec<MetaKey<'a>>);
impl<'a> MetaKeys<'a> {
    pub fn new(keys: &[&'a str]) -> Result<Self, &'static str> {
        if keys.is_empty() {
            return Err("expected at least one state_meta key");
        }
        keys.iter()
            .map(|k| MetaKey::new(k))
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }
    pub fn as_slice(&self) -> &[MetaKey<'a>] {
        &self.0
    }
}

/// Read-only stores return PermanentStoreError on writes. Every read is scoped.
pub trait StateMetaRepository {
    fn get(&self, key: MetaKey<'_>) -> Result<Option<String>, PersistenceError>;
    /// One committed snapshot, preserving duplicates and absent values in order.
    fn get_many(&self, keys: &MetaKeys<'_>) -> Result<Vec<Option<String>>, PersistenceError>;
    /// Upsert without changing an existing key's position.
    fn set(&mut self, key: MetaKey<'_>, value: &str) -> Result<(), PersistenceError>;
    /// Atomic compare-and-set, false for an absent or mismatched key.
    fn replace(
        &mut self,
        key: MetaKey<'_>,
        expected: &str,
        value: &str,
    ) -> Result<bool, PersistenceError>;
    /// Encode the highest admission sequence inside the same write transaction.
    /// The encoder must be retry-safe and perform no I/O.
    fn set_at_admission_boundary(
        &mut self,
        key: MetaKey<'_>,
        encode: &dyn Fn(u64) -> String,
        expected: Option<&str>,
    ) -> Result<bool, PersistenceError>;
    /// First-insertion order. Match by MetaKey::matches_prefix.
    fn list_prefix(&self, prefix: MetaKey<'_>) -> Result<Vec<StateMetaEntry>, PersistenceError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefix_is_literal_and_only_ascii_letters_fold() {
        let prefix = MetaKey::new("LoOp:%_Å").unwrap();
        assert!(prefix.matches_prefix("LOOP:%_Å:日本語"));
        for name in ["loop:%_å", "loop:abÅ", "loop:", "other"] {
            assert!(!prefix.matches_prefix(name))
        }
        assert!(MetaKey::new("").is_err());
    }
    #[test]
    fn ordered_multi_get_rejects_empty_input() {
        assert!(MetaKeys::new(&[]).is_err());
        assert!(MetaKeys::new(&["x", ""]).is_err());
        let keys = MetaKeys::new(&["z", "a", "z"]).unwrap();
        assert_eq!(
            keys.as_slice()
                .iter()
                .map(|k| k.as_str())
                .collect::<Vec<_>>(),
            ["z", "a", "z"]
        );
    }
}
