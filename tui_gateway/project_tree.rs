//! Group only the profile's already authorized session rows and repository
//! snapshot. Never probe a caller-provided path while rendering the sidebar.
use super::project_tree_paging::{id, order, slice, timestamp};
use crate::gateway::session_controls::{text, ControlResult};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const HOME: &str = "__no_project__";
fn field<'a>(row: &'a Value, k: &str) -> &'a str {
    row[k].as_str().unwrap_or_default().trim()
}
fn folders(project: &Value) -> impl Iterator<Item = &str> {
    project["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| field(f, "path"))
        .filter(|s| !s.is_empty())
}
fn components(path: &str) -> impl DoubleEndedIterator<Item = &str> {
    path.split(['/', '\\']).filter(|s| !s.is_empty())
}
fn base(path: &str) -> &str {
    components(path).next_back().unwrap_or(path)
}
pub(crate) fn path_key(path: &str) -> String {
    let key = components(path).collect::<Vec<_>>().join("/");
    if path.starts_with("//") || path.starts_with('\\') || path.as_bytes().get(1) == Some(&b':') {
        key.to_lowercase()
    } else {
        key
    }
}
#[derive(Default)]
struct FolderIndex<'a>(BTreeMap<String, &'a str>);
impl<'a> FolderIndex<'a> {
    fn new(projects: &[&'a Value]) -> Self {
        let mut index = Self::default();
        for p in projects {
            for f in folders(p) {
                let key = path_key(f);
                if !key.is_empty() {
                    index.0.entry(key).or_insert(id(p));
                }
            }
        }
        index
    }
    fn matched(&self, path: &str) -> Option<(&'a str, usize)> {
        let key = path_key(path);
        let mut rest = key.as_str();
        loop {
            if let Some(owner) = self.0.get(rest) {
                return Some((*owner, rest.split('/').count()));
            }
            rest = rest.rsplit_once('/')?.0;
        }
    }
    fn owner(&self, row: &Value) -> Option<&'a str> {
        let cwd = self.matched(field(row, "cwd"));
        let repo = self.matched(field(row, "git_repo_root"));
        match (cwd, repo) {
            (Some((_, d)), Some((id, n))) if n > d => Some(id),
            _ => cwd.or(repo).map(|(id, _)| id),
        }
    }
}
struct Placement {
    root: String,
    lane: String,
    label: String,
    path: String,
    main: bool,
    kanban: bool,
    git: bool,
}
fn placement(row: &Value) -> Option<Placement> {
    let root = field(row, "git_repo_root");
    let cwd = field(row, "cwd").trim_end_matches(['/', '\\']);
    let anchor = if cwd.is_empty() { root } else { cwd };
    if anchor.is_empty() {
        return None;
    }
    let name = base(anchor);
    if name.strip_prefix("t_").is_some_and(|v| {
        !v.is_empty()
            && v.bytes()
                .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
    }) {
        if let Some((dir, _)) = anchor.rsplit_once(['/', '\\']) {
            if base(dir) == ".worktrees" {
                let parent = if root.is_empty() {
                    dir.rsplit_once(['/', '\\'])?.0
                } else {
                    root
                };
                return Some(Placement {
                    root: parent.into(),
                    lane: "::kanban".into(),
                    label: "kanban".into(),
                    path: dir.into(),
                    main: false,
                    kanban: true,
                    git: true,
                });
            }
        }
    }
    if root.is_empty() {
        if let Some((repo, branch)) = name
            .rsplit_once("-wt-")
            .filter(|(a, b)| !a.is_empty() && !b.is_empty())
        {
            return Some(Placement {
                root: format!("{}{repo}", &anchor[..anchor.len() - name.len()]),
                lane: String::new(),
                label: branch.into(),
                path: anchor.into(),
                main: false,
                kanban: false,
                git: true,
            });
        }
    }
    let branch = field(row, "git_branch");
    let git = !root.is_empty();
    let branch = if !git || branch.is_empty() {
        "main"
    } else {
        branch
    };
    let root = if git { root } else { anchor };
    Some(Placement {
        root: root.into(),
        lane: format!("::branch::{branch}"),
        label: if git { branch } else { name }.into(),
        path: root.into(),
        main: true,
        kanban: false,
        git,
    })
}
fn disambiguate(nodes: &mut [Value]) {
    let mut buckets: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, n) in nodes.iter().enumerate() {
        if !field(n, "path").is_empty() {
            buckets.entry(field(n, "label").into()).or_default().push(i);
        }
    }
    for group in buckets.values().filter(|g| g.len() > 1) {
        let paths: Vec<Vec<String>> = group
            .iter()
            .map(|i| {
                components(field(&nodes[*i], "path"))
                    .map(str::to_owned)
                    .collect()
            })
            .collect();
        let depth = paths.iter().map(Vec::len).max().unwrap_or(0);
        for n in 2..=depth {
            let mut seen = BTreeSet::new();
            for (i, path) in group.iter().zip(&paths) {
                let label = path[path.len().saturating_sub(n)..].join("/");
                nodes[*i]["label"] = json!(label);
                seen.insert(label);
            }
            if seen.len() == group.len() {
                break;
            }
        }
    }
}
fn repo(root: &str, label: &str) -> Value {
    json!({"id":root,"label":label,"path":root,"groups":[],"sessionCount":0})
}
fn repos(project: &Value, rows: &[Value], page: &[Value], hydrate: bool) -> Vec<Value> {
    let mut groups = BTreeMap::new();
    let mut unplaced = Vec::new();
    for row in rows {
        let Some(p) = placement(row).filter(|_| id(project) != HOME) else {
            unplaced.push(row);
            continue;
        };
        let key = path_key(&p.root);
        let lane = if p.lane.is_empty() {
            path_key(&p.path)
        } else {
            format!("{key}{}", p.lane)
        };
        groups
            .entry(key)
            .or_insert_with(BTreeMap::new)
            .entry(lane)
            .or_insert_with(|| (p, Vec::new()))
            .1
            .push(row);
    }
    let selected: BTreeSet<_> = page.iter().map(id).collect();
    let shown = |items: Vec<&Value>| {
        items
            .into_iter()
            .filter(|s| hydrate && selected.contains(id(s)))
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut result = Vec::new();
    let mut roots = BTreeSet::new();
    for (key, lanes) in groups {
        roots.insert(key);
        let count: usize = lanes.values().map(|(_, v)| v.len()).sum();
        let mut lanes = lanes.into_values().collect::<Vec<_>>();
        lanes.sort_by_key(|(p, items)| {
            let label = p.label.to_lowercase();
            let trunk = p.main && matches!(label.as_str(), "main" | "master" | "trunk" | "develop");
            (
                !trunk,
                p.kanban,
                std::cmp::Reverse(timestamp(items[0]).max(0.).to_bits()),
                label,
            )
        });
        let root = &lanes[0].0.root;
        let mut node = repo(root, base(root));
        let mut groups=lanes.into_iter().map(|(p,items)|{
            let lane=if p.lane.is_empty(){p.path.clone()}else{format!("{}{}",p.root,p.lane)};
            json!({"id":lane,"label":p.label,"path":p.path,"isMain":p.main,"isKanban":p.kanban,"isGit":p.git,"sessionCount":items.len(),"sessions":shown(items)})
        }).collect::<Vec<_>>();
        disambiguate(&mut groups);
        node["groups"] = Value::Array(groups);
        node["sessionCount"] = json!(count);
        result.push(node);
    }
    for path in
        folders(project).chain((project["isAuto"] == true).then(|| field(project, "primary_path")))
    {
        let key = path_key(path);
        if !key.is_empty() && roots.insert(key) {
            result.push(repo(path, base(path)));
        }
    }
    disambiguate(&mut result);
    if !unplaced.is_empty() {
        let count = unplaced.len();
        result.push(json!({"id":HOME,"label":"Home","path":null,"sessionCount":count,"groups":[{"id":HOME,"label":"Home","path":null,"isMain":false,"isKanban":false,"isGit":false,"sessionCount":count,"sessions":shown(unplaced)}]}));
    }
    result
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
        json!({"id":key,"label":project["name"],"path":project["primary_path"],"color":project["color"],"icon":project["icon"],"folders":folders(project).collect::<Vec<_>>(),"sessionCount":rows.len(),"lastActive":rows.first().map_or(0.,timestamp),"totalTokens":tokens,"totalCostUsd":cost,"repos":repos(project,rows,page.rows,lanes),"previewSessions":preview,"sessionIds":ids,"hasMore":page.next.is_some(),"nextCursor":page.next,"shelfSessions":page.shelf}),
    )
}

fn visible(row: &Value) -> bool {
    row["archived"] != true
        && !matches!(
            field(row, "source"),
            "cron"
                | "kanban"
                | "oneshot"
                | "telegram"
                | "discord"
                | "slack"
                | "teams"
                | "mattermost"
                | "matrix"
                | "signal"
                | "whatsapp"
                | "whatsapp_cloud"
                | "bluebubbles"
                | "photon"
                | "homeassistant"
                | "email"
                | "sms"
                | "irc"
                | "line"
                | "simplex"
                | "buzz"
                | "ntfy"
                | "raft"
                | "webhook"
                | "api_server"
                | "googlechat"
                | "google_chat"
                | "weixin"
                | "wecom"
                | "qqbot"
                | "yuanbao"
                | "dingtalk"
                | "feishu"
        )
}
pub fn build(
    projects: &[Value],
    active: Option<String>,
    sessions: &[Value],
    p: &Value,
) -> ControlResult {
    build_with_repos(projects, active, sessions, &[], p, |_, _| true)
}
pub(super) fn build_with_repos(
    projects: &[Value],
    active: Option<String>,
    sessions: &[Value],
    discovered: &[Value],
    p: &Value,
    allow: impl Fn(&str, bool) -> bool,
) -> ControlResult {
    let target = p["project_id"].as_str();
    let projects = projects
        .iter()
        .filter(|v| v["archived"] != true)
        .collect::<Vec<_>>();
    let ids = projects.iter().map(|v| id(v)).collect::<BTreeSet<_>>();
    let index = FolderIndex::new(&projects);
    let mut ordered = sessions
        .iter()
        .filter(|r| visible(r))
        .cloned()
        .collect::<Vec<_>>();
    order(&mut ordered);
    let mut seen = BTreeSet::new();
    ordered.retain(|r| seen.insert(id(r).to_string()));
    let limit = p["session_limit"].as_u64().map(|v| v as usize);
    let truncated = target.is_none() && limit.is_some_and(|n| ordered.len() >= n);
    let mut explicit: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    let mut auto: BTreeMap<String, (Value, Vec<Value>)> = BTreeMap::new();
    let mut home = Vec::new();
    for row in ordered.into_iter().take(limit.unwrap_or(usize::MAX)) {
        text(&row["id"])?;
        if row["project_id"] == "" {
            home.push(row);
            continue;
        }
        if let Some(owner) = row["project_id"]
            .as_str()
            .filter(|v| ids.contains(v))
            .or_else(|| index.owner(&row))
        {
            explicit.entry(owner.to_owned()).or_default().push(row);
            continue;
        }
        if let Some(place) = placement(&row).filter(|v| {
            !path_key(&v.root).is_empty()
                && allow(&v.root, !field(&row, "git_repo_root").is_empty())
        }) {
            let root = place.root;
            auto.entry(path_key(&root))
                .or_insert_with(|| {
                    (
                        json!({"id":root,"name":base(&root),"primary_path":root,"isAuto":true}),
                        vec![],
                    )
                })
                .1
                .push(row);
        } else {
            home.push(row);
        }
    }
    for r in discovered {
        let root = field(r, "root");
        if path_key(root).is_empty() || !allow(root, true) || index.matched(root).is_some() {
            continue;
        }
        let label = if field(r, "label").is_empty() {
            base(root)
        } else {
            field(r, "label")
        };
        auto.entry(path_key(root)).or_insert_with(|| {
            (
                json!({"id":root,"name":label,"primary_path":root,"isAuto":true}),
                vec![],
            )
        });
    }
    let mut nodes = vec![];
    let lanes = target.is_some();
    if !home.is_empty() && target.is_none_or(|k| k == HOME) {
        let mut n = node(
            &json!({"id":HOME,"name":"Home"}),
            &home,
            p,
            lanes && target == Some(HOME),
        )?;
        n["isNoProject"] = json!(true);
        nodes.push(n);
    }
    for project in projects {
        if target.is_some_and(|k| k != id(project)) {
            continue;
        }
        let rows = explicit.remove(id(project)).unwrap_or_default();
        nodes.push(node(project, &rows, p, lanes)?);
    }
    let start = nodes.len();
    for (_, (project, rows)) in auto {
        let request = if target.is_some_and(|k| k != id(&project)) {
            &Value::Null
        } else {
            p
        };
        let mut n = node(
            &project,
            &rows,
            request,
            lanes && target == Some(id(&project)),
        )?;
        n["isAuto"] = json!(true);
        nodes.push(n);
    }
    disambiguate(&mut nodes[start..]);
    if let Some(k) = target {
        return Ok(json!({"project":nodes.into_iter().find(|n|id(n)==k)}));
    }
    if truncated {
        for n in &mut nodes {
            if n["hasMore"] == false {
                n["hasMore"] = Value::Null;
            }
        }
    }
    let scoped = nodes
        .iter()
        .flat_map(|n| n["sessionIds"].as_array().into_iter().flatten())
        .collect::<Vec<_>>();
    Ok(json!({"projects":nodes,"active_id":active,"scoped_session_ids":scoped}))
}

/// Build the compact WebApp tree. The RPC shelf and cursor describe a
/// single profile and cannot be used for a merged, multi-profile page.
pub(crate) fn web_tree(
    projects: &[Value],
    mut sessions: Vec<Value>,
    preview_limit: usize,
    session_limit: usize,
) -> ControlResult {
    sessions.retain(visible);
    order(&mut sessions);
    let mut seen = BTreeSet::new();
    sessions.retain(|row| seen.insert(id(row).to_owned()));
    sessions.truncate(session_limit);
    let mut tree = build(
        projects,
        None,
        &sessions,
        &json!({"preview_limit":preview_limit}),
    )?;
    if let Some(nodes) = tree["projects"].as_array_mut() {
        for node in nodes {
            if let Some(fields) = node.as_object_mut() {
                for key in ["sessionIds", "hasMore", "nextCursor", "shelfSessions"] {
                    fields.remove(key);
                }
            }
            if preview_limit == 0 {
                node["previewSessions"] = json!([])
            }
        }
    }
    tree["scoped_session_ids"] = json!(sessions.iter().map(id).collect::<Vec<_>>());
    Ok(tree)
}
