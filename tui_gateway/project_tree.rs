//! Project sidebar from already authorized session rows. No filesystem discovery.
use super::project_tree_paging::{id, order, slice, timestamp};
use crate::gateway::session_controls::{text, ControlResult};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
fn folders(project: &Value) -> Vec<&str> {
    project["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["path"].as_str())
        .collect()
}
fn owner<'a>(projects: &'a [Value], row: &Value) -> Option<&'a str> {
    if let Some(key) = row["project_id"].as_str().filter(|s| !s.is_empty()) {
        return projects.iter().find(|p| id(p) == key).map(id);
    }
    let cwd = Path::new(row["cwd"].as_str()?);
    projects
        .iter()
        .flat_map(|project| {
            folders(project)
                .into_iter()
                .map(move |path| (id(project), path))
        })
        .filter(|(_, path)| cwd.starts_with(path))
        .max_by_key(|(_, path)| path.len())
        .map(|(key, _)| key)
}
fn repos(rows: &[Value], page: &[Value], hydrate: bool) -> Vec<Value> {
    let mut groups = BTreeMap::new();
    for row in rows {
        let root = row["git_repo_root"]
            .as_str()
            .or_else(|| row["cwd"].as_str())
            .unwrap_or_default();
        let branch = row["git_branch"].as_str().unwrap_or_default();
        groups
            .entry(root)
            .or_insert_with(BTreeMap::new)
            .entry(branch)
            .or_insert_with(Vec::new)
            .push(row)
    }
    let selected: BTreeSet<_> = page.iter().map(id).collect();
    groups.into_iter().map(|(root,branches)|{
let count:usize=branches.values().map(Vec::len).sum();
let label=Path::new(root).file_name().and_then(|s|s.to_str()).unwrap_or("Workspace");
let lanes=branches.into_iter().map(|(branch,items)|{
let shown:Vec<_>=items.iter().filter(|v|hydrate&&selected.contains(id(v))).collect();
json!({"id":format!("{root}#{branch}"),"label":if branch.is_empty(){label}else{branch},"path":root,"isMain":branch.is_empty(),"isGit":items[0]["git_repo_root"].is_string(),"isKanban":false,"sessionCount":items.len(),"sessions":shown})
}).collect::<Vec<_>>();
json!({"id":root,"path":root,"label":label,"groups":lanes,"sessionCount":count})
}).collect()
}
fn node(project: &Value, rows: &[Value], params: &Value, lanes: bool) -> ControlResult {
    let key = text(&project["id"])?;
    let page = slice(key, rows, params, lanes)?;
    let ids: Vec<_> = page
        .rows
        .iter()
        .chain(page.shelf.iter().copied())
        .map(id)
        .collect();
    let tokens = rows
        .iter()
        .flat_map(|r| [&r["input_tokens"], &r["output_tokens"]])
        .filter_map(Value::as_u64)
        .fold(0u64, u64::saturating_add);
    let cost: f64 = rows
        .iter()
        .filter_map(|r| {
            r["actual_cost_usd"]
                .as_f64()
                .or_else(|| r["estimated_cost_usd"].as_f64())
        })
        .sum();
    let preview = if lanes { &[][..] } else { page.rows };
    Ok(
        json!({"id":key,"label":project["name"],"path":project["primary_path"],"color":project["color"],"icon":project["icon"],"folders":folders(project),"sessionCount":rows.len(),"lastActive":rows.first().map_or(0.,timestamp),"totalTokens":tokens,"totalCostUsd":cost,"repos":repos(rows,page.rows,lanes),"previewSessions":preview,"sessionIds":ids,"hasMore":page.next.is_some(),"nextCursor":page.next,"shelfSessions":page.shelf}),
    )
}
pub fn build(
    projects: &[Value],
    active: Option<String>,
    sessions: &[Value],
    p: &Value,
) -> ControlResult {
    let mut grouped: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut sorted = sessions.to_vec();
    order(&mut sorted);
    let limit = p["session_limit"].as_u64().unwrap_or(u64::MAX) as usize;
    for row in sorted
        .into_iter()
        .filter(|r| r["archived"] != true)
        .take(limit)
    {
        if let Some(key) = owner(projects, &row) {
            if seen.insert(text(&row["id"])?.to_owned()) {
                grouped.entry(key).or_default().push(row)
            }
        }
    }
    let mut nodes = Vec::new();
    for project in projects {
        let key = id(project);
        if p["project_id"].as_str().is_some_and(|s| s != key) {
            continue;
        }
        let rows = grouped.get(key).map(Vec::as_slice).unwrap_or_default();
        nodes.push(node(project, rows, p, p["project_id"].is_string())?)
    }
    if p["project_id"].is_string() {
        return Ok(json!({"project":nodes.pop()}));
    }
    Ok(json!({"projects":nodes,"active_id":active,"scoped_session_ids":seen}))
}
