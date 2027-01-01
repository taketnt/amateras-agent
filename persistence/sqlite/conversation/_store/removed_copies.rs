use std::collections::{BTreeSet, HashMap, HashSet};
#[derive(Debug, Clone, Hash, Eq, PartialEq)]
pub enum CopyKey {
    Digest(Vec<u8>),
    Unidentified(Vec<u8>),
    Numbered(Vec<u8>, usize),
}

#[derive(Default)]
pub struct DigestCopies {
    pub removed: HashMap<Vec<u8>, bool>,
    segments: HashMap<String, BTreeSet<String>>,
    numbers: HashMap<(Vec<u8>, String), usize>,
    taken: HashMap<(String, Vec<u8>), HashSet<usize>>,
    next_free: HashMap<(Vec<u8>, BTreeSet<String>), usize>,
}
impl DigestCopies {
    pub fn reserve_carried<'a>(&mut self, rows: impl IntoIterator<Item = (&'a str, &'a str)>) {
        self.segments.clear();
        for (uid, segment) in rows {
            if !uid.is_empty() {
                self.segments
                    .entry(uid.into())
                    .or_default()
                    .insert(segment.into());
            }
        }
    }
    pub fn copies(
        &mut self,
        digest: &[u8],
        segment: &str,
        uid: Option<&str>,
        gone: bool,
    ) -> Vec<CopyKey> {
        self.removed.insert(digest.to_owned(), gone);
        let anonymous = CopyKey::Unidentified(digest.to_owned());
        let Some(uid) = uid.filter(|v| !v.is_empty()) else {
            return vec![CopyKey::Digest(digest.to_owned()), anonymous];
        };
        let key = (digest.to_owned(), uid.to_owned());
        let n = if let Some(n) = self.numbers.get(&key) {
            *n
        } else {
            let destinations = self
                .segments
                .get(uid)
                .cloned()
                .unwrap_or_else(|| BTreeSet::from([segment.to_owned()]));
            let next = self
                .next_free
                .entry((digest.to_owned(), destinations.clone()))
                .or_default();
            while destinations.iter().any(|s| {
                self.taken
                    .get(&(s.clone(), digest.to_owned()))
                    .is_some_and(|set| set.contains(next))
            }) {
                *next += 1;
            }
            let n = *next;
            *next += 1;
            for s in destinations {
                self.taken
                    .entry((s, digest.to_owned()))
                    .or_default()
                    .insert(n);
            }
            self.numbers.insert(key, n);
            n
        };
        self.taken
            .entry((segment.into(), digest.to_owned()))
            .or_default()
            .insert(n);
        let numbered = CopyKey::Numbered(digest.to_owned(), n);
        if gone {
            vec![numbered]
        } else {
            vec![numbered, anonymous]
        }
    }
}

crate::native::inputs::required! {
    Row {
        message_uid,
        timestamp,
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn carried_ids_reserve_slots_before_equal_messages() {
        let mut copies = DigestCopies::default();
        copies.reserve_carried([("carry", "a"), ("carry", "b")]);
        let digest = b"text";
        let parent = copies.copies(digest, "a", Some("carry"), false);
        let extra = copies.copies(digest, "b", Some("extra"), false);
        assert_ne!(parent[0], extra[0]);
        assert_eq!(copies.copies(digest, "b", Some("carry"), true), parent[..1]);
        assert!(copies.removed[digest.as_slice()]);
        assert_eq!(
            copies.copies(digest, "c", None, false),
            vec![CopyKey::Digest(digest.to_vec()), parent[1].clone()]
        );
        assert!(!copies.removed[digest.as_slice()]);
    }
}
