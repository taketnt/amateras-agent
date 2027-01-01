use super::session_contract::{AuthorityRefusal, SessionResult};
use crate::persistence::{
    conversation::{
        lineage::LineageRepository,
        sessions::{workspace_key, SessionListEntry, SessionRepository},
    },
    core::identity::SessionId,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
pub struct PickerItem<'a> {
    pub row: &'a mut Value,
    pub root: SessionId,
    pub segment: SessionId,
    pub listed: Option<&'a SessionListEntry>,
}
fn unavailable<E>(_: E) -> AuthorityRefusal {
    AuthorityRefusal::new("storage_unavailable")
}
pub fn workspace_members(
    repo: &impl SessionRepository,
    ids: Vec<SessionId>,
    workspace: &str,
) -> SessionResult<HashSet<SessionId>> {
    repo.sessions_in_workspace(ids, workspace.into())
        .map_err(unavailable)
}
pub fn current_segments(
    lineage: &impl LineageRepository,
    ids: Vec<SessionId>,
) -> SessionResult<HashMap<SessionId, SessionId>> {
    lineage.current_segments(ids).map_err(unavailable)
}
pub fn fill_picker_fields(
    repo: &impl SessionRepository,
    items: &mut [PickerItem<'_>],
) -> SessionResult<()> {
    let facts = repo
        .picker_session_facts(
            items.iter().map(|i| i.root.clone()).collect(),
            items
                .iter()
                .filter(|i| i.listed.is_none())
                .map(|i| i.segment.clone())
                .collect(),
            items.iter().map(|i| i.segment.clone()).collect(),
        )
        .map_err(unavailable)?;
    apply_facts(items, &facts);
    Ok(())
}

fn apply_facts(
    items: &mut [PickerItem<'_>],
    facts: &crate::persistence::conversation::sessions::PickerFacts,
) {
    for item in items {
        let (preview, branch, last, pinned) = if let Some(e) = item.listed {
            (
                &e.preview,
                &e.session.git_branch,
                e.last_active,
                e.session.pinned,
            )
        } else if let Some(s) = facts.segments.get(&item.segment) {
            (&s.preview, &s.git_branch, s.last_active, s.pinned)
        } else {
            continue;
        };
        let first = facts.roots.get(&item.root);
        let cwd = first
            .and_then(|f| f.cwd.as_deref())
            .filter(|s| !s.is_empty());
        let location =
            json!({"cwd":cwd,"git_repo_root":first.and_then(|f|f.git_repo_root.as_ref())});
        item.row["preview"] = json!((!preview.is_empty()).then_some(preview));
        item.row["cwd"] = json!(cwd);
        item.row["workspace"] = json!(workspace_key(&location));
        item.row["git_branch"] = json!(branch.as_deref().filter(|s| !s.is_empty()));
        item.row["last_active_at"] = json!(last);
        item.row["pinned"] = json!(pinned);
        item.row["last_reply"] = json!(facts.last_replies.get(&item.segment));
    }
}
fn sid(row: &Value) -> Option<SessionId> {
    row["session_id"].as_str().map(SessionId::from)
}
pub fn live_picker_page(
    repo: &impl SessionRepository,
    lineage: &impl LineageRepository,
    mut sessions: Vec<Value>,
    limit: usize,
    workspace: Option<&str>,
    picker: bool,
) -> SessionResult<Vec<Value>> {
    if let Some(w) = workspace {
        let members = workspace_members(repo, sessions.iter().filter_map(sid).collect(), w)?;
        sessions.retain(|r| sid(r).is_some_and(|id| members.contains(&id)));
    }
    sessions.truncate(limit);
    if picker && !sessions.is_empty() {
        let segments = current_segments(lineage, sessions.iter().filter_map(sid).collect())?;
        let mut items: Vec<_> = sessions
            .iter_mut()
            .filter_map(|row| {
                let root = sid(row)?;
                let segment = segments.get(&root).unwrap_or(&root).clone();
                Some(PickerItem {
                    row,
                    root,
                    segment,
                    listed: None,
                })
            })
            .collect();
        fill_picker_fields(repo, &mut items)?;
    }
    Ok(sessions)
}

#[test]
fn picker_uses_root_location_and_segment_activity() {
    use crate::persistence::conversation::sessions::{PickerFacts, PickerRoot, PickerSegment};
    let root = SessionId::from("root");
    let tip = SessionId::from("tip");
    let facts = PickerFacts {
        roots: HashMap::from([(
            root.clone(),
            PickerRoot {
                cwd: Some("/repo/sub".into()),
                git_repo_root: Some("/repo".into()),
            },
        )]),
        segments: HashMap::from([(
            tip.clone(),
            PickerSegment {
                preview: "hi".into(),
                git_branch: Some("main".into()),
                pinned: true,
                last_active: Some(2.),
            },
        )]),
        last_replies: HashMap::from([(tip.clone(), Some("reply".into()))]),
    };
    let mut row = json!({});
    let mut stale = json!({"preview":"existing"});
    apply_facts(
        &mut [
            PickerItem {
                row: &mut row,
                root: root.clone(),
                segment: tip,
                listed: None,
            },
            PickerItem {
                row: &mut stale,
                root: root.clone(),
                segment: root,
                listed: None,
            },
        ],
        &facts,
    );
    assert_eq!(
        row,
        json!({"preview":"hi","cwd":"/repo/sub","workspace":"/repo","git_branch":"main","pinned":true,"last_active_at":2.0,"last_reply":"reply"})
    );
    assert_eq!(stale, json!({"preview":"existing"}));
}

crate::native::inputs::required! {
    Row {
        session_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Location {
        cwd || null,
    }
}
