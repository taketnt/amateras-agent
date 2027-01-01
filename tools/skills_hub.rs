//! Catalog operations on data provided by the caller. Never contact a registry.
pub use super::{
    skills_hub_models::{Files, SkillMeta},
    skills_hub_search::Index,
};
use serde_json::Value;
pub fn local_matches(row: &Value, query: &str) -> bool {
    SkillMeta::from_row("local", row).is_some_and(|m| m.matches_query(query))
}
pub fn parse_index(source: &str, rows: &Value) -> Result<Vec<SkillMeta>, &'static str> {
    let rows = rows.as_array().ok_or("invalid skill index")?;
    rows.iter()
        .map(|v| SkillMeta::from_row(source, v).ok_or("invalid skill entry"))
        .collect()
}

pub const ORDERED_CREDENTIAL_HEADERS: &[&str] = &["authorization", "proxy-authorization", "cookie"];

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        taps => [],
    }
    Entry {
        identifier,
        source,
    }
}

pub const INDEX_CACHE_TTL: usize = 3600;
pub const MAX_SKILL_FETCH_REDIRECTS: usize = 5;
pub const DEFAULT_HTTP_TIMEOUT: usize = 20;

crate::native::inputs::required! {
    Blocked {
        host,
        rule,
    }
    Entry {
        identifier,
    }
}

crate::native::inputs::edits! {
    Data {
        setdefault_installed insert ["installed"] => {},
        setdefault_taps insert ["taps"] => [],
    }
}

crate::native::inputs::assign! {
    Data {
        set_taps ["taps"],
    }
}

crate::native::inputs::checks! {
    Entry {
        source_is_clawhub ["source"] eq => "clawhub",
    }
}
