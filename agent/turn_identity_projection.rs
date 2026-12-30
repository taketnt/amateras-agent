use serde_json::Value;

pub struct WorkerSnapshot(pub Vec<Value>);
pub struct Selected {
    pub candidate: Vec<Value>,
    pub in_place: bool,
}

fn turn_row_index(rows: &[Value], uid: &str) -> Option<usize> {
    rows.iter().rposition(|m| {
        m["role"] == "user"
            && (m["message_uid"] == uid
                || m["_absorbed_message_uids"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == uid)))
    })
}

/// The engine explicitly reports in-place selection; it receives a private copy.
pub fn compress_keeping_turn<E>(
    messages: &[Value],
    snapshot: Option<&WorkerSnapshot>,
    staged: Option<&str>,
    token: Option<&str>,
    current: Option<&str>,
    mut compress: impl FnMut(Vec<Value>) -> Result<Selected, E>,
    excerpt: impl FnOnce(&mut [Value]),
) -> Result<Selected, E> {
    let source = snapshot.map_or(messages, |w| w.0.as_slice());
    let first = compress(source.to_vec())?;
    let Some(uid) = staged.filter(|u| !u.is_empty()) else {
        return Ok(first);
    };
    if token.unwrap_or_default().is_empty() || token != current || first.candidate.is_empty() {
        return Ok(first);
    }
    let Some(start) = turn_row_index(source, uid) else {
        return Ok(first);
    };
    if turn_row_index(&first.candidate, uid).is_some()
        || (start + 1 < source.len()
            && first
                .candidate
                .iter()
                .any(|m| m["message_uid"].as_str().is_some_and(|v| !v.is_empty())))
    {
        return Ok(first);
    }
    let mut candidate = if start == 0 {
        Vec::new()
    } else {
        compress(source[..start].to_vec())?.candidate
    };
    if start == 0 || !candidate.is_empty() {
        let mut tail = source[start..].to_vec();
        if tail.len() > 1 {
            excerpt(&mut tail);
        }
        candidate.extend(tail);
    }
    Ok(Selected {
        candidate,
        in_place: false,
    })
}
pub fn record_selection(attempt: Option<&mut bool>, selected: Selected) -> Vec<Value> {
    if let Some(flag) = attempt {
        *flag = selected.in_place;
    }
    selected.candidate
}
pub fn publish_selected_candidate(
    messages: &mut Vec<Value>,
    selected: Selected,
    worker_snapshot: bool,
) -> Vec<Value> {
    if !worker_snapshot && selected.in_place {
        messages.clone_from(&selected.candidate);
    }
    selected.candidate
}

#[test]
fn projection_recovers_absorbed_turn_without_mutating_worker() {
    use serde_json::json;
    let mut rows = vec![
        json!({"role":"system"}),
        json!({"role":"user","_absorbed_message_uids":["u"]}),
        json!({"role":"tool","content":"long"}),
    ];
    let snapshot = WorkerSnapshot(rows.clone());
    let mut lengths = vec![];
    let selected = compress_keeping_turn(
        &[],
        Some(&snapshot),
        Some("u"),
        Some("t"),
        Some("t"),
        |v| {
            lengths.push(v.len());
            Ok::<_, ()>(Selected {
                candidate: vec![json!({"role":"summary"})],
                in_place: true,
            })
        },
        |tail| tail[1]["content"] = json!("short"),
    )
    .unwrap();
    assert_eq!(lengths, [3, 1]);
    assert_eq!(selected.candidate[2]["content"], "short");
    assert_eq!(snapshot.0, rows);
    let mut flag = true;
    let candidate = record_selection(Some(&mut flag), selected);
    assert!(!flag);
    publish_selected_candidate(
        &mut rows,
        Selected {
            candidate: candidate.clone(),
            in_place: true,
        },
        true,
    );
    assert_eq!(snapshot.0, rows);
    publish_selected_candidate(
        &mut rows,
        Selected {
            candidate: candidate.clone(),
            in_place: true,
        },
        false,
    );
    assert_eq!(rows, candidate);
}
