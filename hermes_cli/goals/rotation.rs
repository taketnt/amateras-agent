//! Follow compression moves while protecting a decision with the exact observed row.
use crate::persistence::{
    conversation::lineage::LineageRepository,
    core::identity::SessionId,
    housekeeping::state_meta::{MetaKey, StateMetaRepository},
    sqlite::{
        conversation::lineage::SQLiteLineageRepository,
        housekeeping::state_meta::SQLiteStateMetaRepository,
    },
};
use serde_json::Value;
const MAX_HOPS: usize = 16;
pub type Result<T> = std::result::Result<T, &'static str>;
pub trait Rows {
    fn read(&mut self, key: &str) -> Result<Option<String>>;
    fn tip(&self, id: &str) -> Option<String>;
    fn replace(&mut self, key: &str, raw: &str, next: &str) -> Result<bool>;
}
pub struct SqlRows<'a> {
    pub db: &'a mut rusqlite::Connection,
    pub read_only: bool,
}
impl Rows for SqlRows<'_> {
    fn read(&mut self, key: &str) -> Result<Option<String>> {
        SQLiteStateMetaRepository::new(self.db, self.read_only)
            .get(MetaKey::new(key)?)
            .map_err(|_| "state read failed")
    }
    fn tip(&self, id: &str) -> Option<String> {
        SQLiteLineageRepository::new(self.db)
            .tip(SessionId(id.into()))
            .ok()
            .map(|v| v.0)
    }
    fn replace(&mut self, key: &str, raw: &str, next: &str) -> Result<bool> {
        SQLiteStateMetaRepository::new(self.db, self.read_only)
            .replace(MetaKey::new(key)?, raw, next)
            .map_err(|_| "conditional write failed")
    }
}
pub fn moved_by_compression(db: &impl Rows, id: &str) -> Option<String> {
    db.tip(id).filter(|v| !v.is_empty() && v != id)
}
pub fn locate(
    db: &mut impl Rows,
    id: &str,
    key: impl Fn(&str) -> String,
    matches: impl Fn(&str) -> bool,
) -> Result<Option<(String, String)>> {
    let mut sid = id.to_owned();
    for _ in 0..MAX_HOPS {
        if let Some(raw) = db.read(&key(&sid))?.filter(|s| !s.is_empty() && matches(s)) {
            return Ok(Some((sid, raw)));
        }
        let Some(next) = moved_by_compression(db, &sid) else {
            return Ok(None);
        };
        sid = next;
    }
    Ok(None)
}
pub fn claimed_write<R: Rows>(
    db: &mut R,
    id: &str,
    key: impl Fn(&str) -> String,
    matches: impl Fn(&str) -> bool,
    mut write: impl FnMut(&mut R, &str, &str) -> Result<bool>,
) -> Result<Option<String>> {
    let mut sid = id.to_owned();
    for _ in 0..MAX_HOPS {
        let Some((found, raw)) = locate(db, &sid, &key, &matches)? else {
            return Ok(None);
        };
        if write(db, &found, &raw)? {
            return Ok(Some(found));
        }
        if moved_by_compression(db, &found).is_none() {
            return Ok(None);
        }
        sid = found;
    }
    Ok(None)
}
pub fn live_session(db: &mut impl Rows, id: &str, key: impl Fn(&str) -> String) -> Result<String> {
    let archived = db.read(&key(id))?.is_none_or(|raw| {
        serde_json::from_str::<Value>(&raw).is_ok_and(|v| v["status"] == "cleared")
    });
    if archived {
        if let Some(next) = moved_by_compression(db, id) {
            if db.read(&key(&next))?.is_some() {
                return Ok(next);
            }
        }
    }
    Ok(id.into())
}
pub fn matches_snapshot<'a>(
    decode: impl Fn(&str) -> Option<Value> + 'a,
    judged: &'a Value,
) -> impl Fn(&str) -> bool + 'a {
    move |raw| decode(raw).as_ref() == Some(judged)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Store {
        row: std::collections::HashMap<String, String>,
        tip: std::collections::HashMap<String, String>,
    }
    impl Rows for Store {
        fn read(&mut self, k: &str) -> Result<Option<String>> {
            Ok(self.row.get(k).cloned())
        }
        fn tip(&self, k: &str) -> Option<String> {
            self.tip.get(k).cloned()
        }
        fn replace(&mut self, k: &str, old: &str, v: &str) -> Result<bool> {
            if self.row.get(k).is_some_and(|r| r == old) {
                self.row.insert(k.into(), v.into());
                Ok(true)
            } else {
                Ok(false)
            }
        }
    }
    #[test]
    fn race_during_write() {
        let mut db = Store::default();
        db.row.insert("a".into(), "original".into());
        let landed = claimed_write(
            &mut db,
            "a",
            str::to_owned,
            |s| s == "original",
            |db, sid, raw| {
                if sid == "a" {
                    db.tip.insert("a".into(), "b".into());
                    db.row.insert("b".into(), raw.into());
                    db.row.remove("a");
                }
                db.replace(sid, raw, "changed")
            },
        )
        .unwrap();
        assert_eq!(landed.as_deref(), Some("b"));
        assert_eq!(live_session(&mut db, "a", str::to_owned).unwrap(), "b");
        assert!(locate(&mut db, "a", str::to_owned, |s| s == "original")
            .unwrap()
            .is_none());
        db.tip.insert("b".into(), "a".into());
        assert!(locate(&mut db, "a", str::to_owned, |_| false)
            .unwrap()
            .is_none());
    }
}
