use super::skills_hub_models::SkillMeta;
use std::collections::BTreeSet;
pub const INDEX_TTL_SECONDS: u64 = 6 * 3600;
pub struct Index {
    pub url: String,
    pub etag: String,
    pub confirmed: u64,
    pub entries: Vec<SkillMeta>,
}
impl Index {
    pub fn fresh(&self, now: u64) -> bool {
        now.checked_sub(self.confirmed)
            .is_some_and(|n| n < INDEX_TTL_SECONDS)
    }
    pub fn confirm_unchanged(&mut self, url: &str, etag: &str, now: u64) -> bool {
        if self.url != url || etag.is_empty() || self.etag != etag || now < self.confirmed {
            return false;
        }
        self.confirmed = now;
        true
    }
    pub fn search(&self, q: &str, source: Option<&str>, limit: usize) -> Vec<&SkillMeta> {
        let mut seen = BTreeSet::new();
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .filter(|m| source.is_none_or(|s| s == m.source))
            .filter_map(|m| {
                let score = if m.source == "clawhub" {
                    super::skills_hub_clawhub::search_score(q, m)
                } else {
                    usize::from(m.matches_query(q))
                };
                (score > 0 && seen.insert((m.source.to_lowercase(), m.identifier.to_lowercase())))
                    .then_some((score, m))
            })
            .collect();
        if source == Some("clawhub") {
            hits.sort_by_key(|(n, _)| std::cmp::Reverse(*n))
        }
        hits.into_iter().take(limit).map(|(_, m)| m).collect()
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Validator {
        url: String,
        etag: String,
        at: f64,
        sha256: String,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Changed {
        body: serde_json::Map<String, serde_json::Value>,
        etag: String,
        url: String,
    }
}

pub fn matches_api_source_ids(value: &str) -> bool {
    matches!(value, "github" | "lobehub" | "well-known")
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        skills,
    }
}

pub const INDEX_MISS_FALLBACK_BUDGET: f64 = 8.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        at,
        etag,
        sha256,
        url,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Data {
        skills ["skills"],
    }
}
