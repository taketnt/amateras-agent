//! Read-only catalog. The caller supplies repositories for one authorized profile.
use super::session::{
    normalize_cwd_for_compare, parse_model_config, session_info, updated_at_sort_key,
};
use crate::persistence::{
    authority::bindings::SessionBindingRepository,
    conversation::{
        lineage::LineageRepository,
        sessions::{SessionQuery, SessionRepository, SessionWindow},
    },
    core::identity::SessionId,
};
use serde_json::Value;
use std::collections::BTreeMap;
pub type Owners = BTreeMap<String, String>;
pub fn read_catalog_rows<R: SessionRepository>(
    repo: &R,
    include_local: bool,
) -> Result<Vec<Value>, R::Error> {
    let query = SessionQuery {
        sources: Some(vec!["acp".into()]),
        local_created_sources: include_local.then(|| vec!["acp".into()]),
        ..Default::default()
    };
    Ok(repo
        .list_sessions(
            query,
            SessionWindow {
                limit: Some(1000),
                offset: 0,
            },
            false,
            true,
        )?
        .into_iter()
        .map(|row| row.as_list_row())
        .collect())
}
pub fn read_local_owners(repo: &impl SessionBindingRepository) -> Result<Owners, &'static str> {
    let mut owners = Owners::new();
    for entry in repo.list_lineages().map_err(|_| "lineage unavailable")? {
        for physical in entry.lineage {
            if owners
                .insert(physical.0, entry.owner.0.clone())
                .is_some_and(|id| id != entry.owner.0)
            {
                return Err("conflicting lineage owner");
            }
        }
    }
    Ok(owners)
}
pub fn logical_session_id<R: LineageRepository>(
    repo: &R,
    owners: &Owners,
    sid: &str,
) -> Result<String, R::Error> {
    let lineage = repo.lineage(SessionId(sid.into()))?;
    let root = lineage.first().map_or(sid, |id| id.0.as_str());
    Ok(owners.get(root).cloned().unwrap_or_else(|| root.into()))
}
pub fn catalog_sessions(rows: &[Value], owners: &Owners, cwd: Option<&str>) -> Vec<Value> {
    let filter = cwd.filter(|s| !s.is_empty()).map(normalize_cwd_for_compare);
    let mut results = BTreeMap::<String, Value>::new();
    for row in rows {
        let Some(root) = row["_lineage_root_id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| row["id"].as_str())
        else {
            continue;
        };
        let id = owners.get(root).map_or(root, String::as_str);
        let count = row["message_count"]
            .as_i64()
            .or_else(|| row["message_count"].as_str()?.parse().ok())
            .unwrap_or(0);
        if id.is_empty() || count <= 0 {
            continue;
        }
        let cfg = parse_model_config(&row["model_config"]);
        let path = row["cwd"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| cfg["cwd"].as_str())
            .unwrap_or(".");
        if filter
            .as_ref()
            .is_some_and(|p| *p != normalize_cwd_for_compare(path))
        {
            continue;
        }
        let updated = if row["last_active"].is_null() {
            &row["started_at"]
        } else {
            &row["last_active"]
        };
        let info = session_info(
            id,
            path,
            row["model"].as_str().unwrap_or(""),
            count,
            row["title"].as_str().unwrap_or(""),
            row["preview"].as_str().unwrap_or(""),
            updated,
        );
        if !results.get(id).is_some_and(|old| {
            updated_at_sort_key(&old["updated_at"]) >= updated_at_sort_key(&info["updated_at"])
        }) {
            results.insert(id.to_owned(), info);
        }
    }
    let mut rows = results.into_values().collect::<Vec<_>>();
    rows.sort_by(|a, b| {
        updated_at_sort_key(&b["updated_at"]).total_cmp(&updated_at_sort_key(&a["updated_at"]))
    });
    rows
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        updated_at,
    }
    Row {
        cwd,
        last_active,
        lineage_root_id ["_lineage_root_id"],
        message_count || 0,
        model || "",
        model_config,
        preview,
        started_at,
        title,
        updated_at,
    }
}

crate::native::inputs::required! {
    Row {
        id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Row {
        last_active_or_started_at ["last_active", "started_at"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Held {
        updated_at,
    }
}
