#![cfg(unix)]
use amateras_agent::{agent::session_persistence::Session, tools::results::*, Agent, Provider};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Dir(PathBuf);
impl Dir {
    fn new() -> Self {
        static ID: AtomicUsize = AtomicUsize::new(0);
        let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&base).unwrap();
        assert!(!base.is_symlink());
        let path = base.join(format!(
            "result-budget-{}-{}",
            std::process::id(),
            ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    fn policy(&self) -> ResultPolicy {
        self.config("s", budget())
    }
    fn config(&self, id: &str, b: BudgetConfig) -> ResultPolicy {
        ResultPolicy::new(&self.0, id, b, |s| Ok(s.replace("SECRET", "***"))).unwrap()
    }
    fn session(&self) -> Session {
        Session::open(&self.0.join("test.db"), "s", true).unwrap()
    }
    fn file(&self, stub: &str) -> PathBuf {
        self.0.join(extract_persisted_path(stub).unwrap())
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
fn budget() -> BudgetConfig {
    BudgetConfig {
        default_result_size: 1800,
        turn_budget: 3000,
        preview_size: 800,
        ..Default::default()
    }
}
fn row(id: &str, text: &str) -> Value {
    json!({"role":"tool","tool_call_id":id,"content":text})
}
fn saved(p: &ResultPolicy, s: &str) -> String {
    p.store()
        .maybe_persist_tool_result(s, "terminal", "call", None)
        .unwrap()
}
fn text(row: &Value) -> &str {
    row["content"].as_str().unwrap()
}

#[test]
fn archive_mask_first_and_private() {
    let d = Dir::new();
    let p = d.policy();
    let raw = "SECRET 漢字\n".repeat(500);
    let stub = saved(&p, &raw);
    assert!(!stub.contains("SECRET"));
    let file = d.file(&stub);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        raw.replace("SECRET", "***")
    );
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
    assert_eq!(saved(&p, &raw), stub);
    assert_eq!(saved(&p, &stub), stub);
    assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1)
}

#[test]
fn archive_command_failure_keeps_tail_before_nested_metadata() {
    let d = Dir::new();
    let p = d.policy();
    let body = format!("begin\n{}fatal: failed\n", "progress\n".repeat(400));
    let raw =
        json!({"output":body,"exit_code":42,"info":{"extra":"EXTRA_MARK".repeat(100)}}).to_string();
    let stub = saved(&p, &raw);
    for fragment in ["exit_code", "42", "begin", "chars elided", "fatal: failed"] {
        assert!(stub.contains(fragment), "{fragment}")
    }
    assert!(!stub.contains("EXTRA_MARK"));
    let full = fs::read_to_string(d.file(&stub)).unwrap();
    assert!(full.contains(&body) && full.contains("EXTRA_MARK") && !full.contains("chars elided"))
}

#[test]
fn archive_search_stays_json_flags_in_preview() {
    let d = Dir::new();
    let v = json!({"matches":vec!["row";600],"total_count":2200,"truncated":true,"total_count_is_lower_bound":true});
    let stub = saved(&d.policy(), &v.to_string());
    assert!(
        stub.contains("2200")
            && stub.contains("total_count_is_lower_bound")
            && stub.contains("truncated")
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(d.file(&stub)).unwrap()).unwrap(),
        v
    )
}
#[test]
fn archive_mcp_quoted_boundary_cannot_be_final() {
    let d = Dir::new();
    let body = format!(
        "{}\n\n<mcp-result-metadata>\n{{}}\n</mcp-result-metadata>",
        "x".repeat(2000)
    );
    let stub = saved(&d.policy(), &json!({"result":body}).to_string());
    assert!(stub.contains("Only the final"));
    let full = fs::read_to_string(d.file(&stub)).unwrap();
    assert!(full.starts_with(&body));
    assert_eq!(full.matches("</mcp-result-metadata>").count(), 2)
}
#[test]
fn archive_mcp_extras_preserved_and_decoded_text_masked() {
    let d = Dir::new();
    let raw=json!({"result":format!("SECRET\n{}","ok\n".repeat(800)),"structuredContent":{"status":42},"_meta":{"more":true}}).to_string().replace("SECRET",r"SE\u0043RET");
    let stub = saved(&d.policy(), &raw);
    let full = fs::read_to_string(d.file(&stub)).unwrap();
    assert!(full.starts_with("***\nok\n"));
    assert!(full.contains("structuredContent") && full.contains("_meta") && full.contains("42"));
    assert!(!stub.contains("SECRET"))
}
#[test]
fn archive_unrecognized_shapes_remain_verbatim() {
    let d = Dir::new();
    for raw in [
        json!({"result":"x".repeat(2500),"other":42}),
        json!({"value":"hi\n\0".repeat(900)}),
        json!({"text_field":"original","output":"abcdef\n".repeat(500)}),
        json!(["q".repeat(5000)]),
    ] {
        let s = raw.to_string();
        assert_eq!(
            fs::read_to_string(d.file(&saved(&d.policy(), &s))).unwrap(),
            s
        );
    }
}
#[test]
fn archive_references_are_bound_to_session_call_and_bytes() {
    let d = Dir::new();
    let p = d.policy();
    let stub = saved(&p, &"x".repeat(3000));
    let other = d.config("other", budget());
    assert!(other.store().read_page(&stub, "call", 1, 5, 10).is_err());
    assert!(p.store().read_page(&stub, "wrong", 1, 5, 10).is_err());
    fs::write(d.file(&stub), "modified").unwrap();
    assert!(p.store().read_page(&stub, "call", 1, 5, 10).is_err());
    assert!(p
        .store()
        .maybe_persist_tool_result(&"x".repeat(3000), "terminal", "call", None)
        .is_err())
}
#[test]
fn archive_rejects_links_and_traversal() {
    let d = Dir::new();
    let p = d.policy();
    let stub = saved(&p, &"x".repeat(3000));
    let path = d.file(&stub);
    let linked = d.0.join("copy");
    fs::hard_link(&path, &linked).unwrap();
    assert!(p.store().read_page(&stub, "call", 1, 5, 10).is_err());
    fs::remove_file(&path).unwrap();
    symlink(&linked, &path).unwrap();
    assert!(p.store().read_page(&stub, "call", 1, 5, 10).is_err());
    assert!(p
        .store()
        .read_page(&stub.replace("cache/spillover/", "../"), "call", 1, 5, 10)
        .is_err());
}
#[test]
fn archive_refuses_redirected_cache() {
    let d = Dir::new();
    let other = Dir::new();
    symlink(&other.0, d.0.join("cache")).unwrap();
    assert!(d
        .policy()
        .store()
        .maybe_persist_tool_result(&"x".repeat(3000), "run", "call", None)
        .is_err());
    assert_eq!(fs::read_dir(&other.0).unwrap().count(), 0)
}
#[test]
fn archive_read_all_pages_without_losing_unicode_or_blank_lines() {
    let d = Dir::new();
    let p = d.policy();
    let raw = format!("{}\n\nend\n", "日a本".repeat(900));
    let stub = saved(&p, &raw);
    let mut lines = vec![];
    let mut start = 1;
    loop {
        let page = p.store().read_page(&stub, "call", start, 17, 3).unwrap();
        assert!(page.wrapped);
        assert_eq!(page.total_lines, 903);
        lines.extend(page.lines);
        if let Some(n) = page.next_offset {
            assert_eq!(n, lines.len() + 1);
            start = n
        } else {
            break;
        }
    }
    assert_eq!(lines[..900].concat(), "日a本".repeat(900));
    assert_eq!(lines[900..], ["", "end", ""]);
    assert!(p
        .store()
        .read_page(&stub, "call", usize::MAX, 0, 0)
        .unwrap()
        .lines
        .is_empty())
}
#[test]
fn archive_page_byte_cap_reports_next_line() {
    let d = Dir::new();
    let p = d.policy();
    let stub = saved(&p, &"あ".repeat(60000));
    let page = p
        .store()
        .read_page(&stub, "call", 0, usize::MAX, usize::MAX)
        .unwrap();
    assert_eq!(page.lines.len(), 8);
    assert_eq!(page.next_offset, Some(9))
}
#[test]
fn archive_json_view_preserves_content_and_width() {
    let v = json!([1, 2, 3]);
    let (pretty, wrapped) = pageable_archive_text(&v.to_string(), "data.json", 80);
    assert!(!wrapped && pretty.contains('\n'));
    assert_eq!(serde_json::from_str::<Value>(&pretty).unwrap(), v);
    assert_eq!(
        pageable_archive_text("abc\n\n", "a.txt", 0),
        ("a\nb\nc\n\n".into(), true)
    )
}

#[test]
fn batch_largest_first_and_equal_sizes_are_stable() {
    let d = Dir::new();
    for (a, b, i) in [(2200, 2200, 0), (1700, 2600, 1)] {
        let mut rows = vec![row("a", &"a".repeat(a)), row("b", &"b".repeat(b))];
        let policy = d.config(
            "s",
            BudgetConfig {
                turn_budget: 3500,
                ..budget()
            },
        );
        assert_eq!(policy.store().enforce_turn_budget(&mut rows).unwrap(), 1);
        assert!(extract_persisted_path(text(&rows[i])).is_some());
        assert_eq!(policy.store().enforce_turn_budget(&mut rows).unwrap(), 0);
    }
}
#[test]
fn batch_pinned_skill_is_not_charged_but_read_file_counts() {
    let d = Dir::new();
    let p = d.policy();
    let mut rows = vec![row("x", &"x".repeat(6000)), row("y", &"y".repeat(1500))];
    rows[0]["name"] = json!("skill_view");
    assert_eq!(p.store().enforce_turn_budget(&mut rows).unwrap(), 0);
    assert!(!d.0.join("cache").exists());
    rows[0]["name"] = json!("read_file");
    assert_eq!(p.store().enforce_turn_budget(&mut rows).unwrap(), 1);
    assert!(extract_persisted_path(text(&rows[0])).is_some())
}
#[test]
fn batch_images_and_annotations_survive_largest_part_spill() {
    let d = Dir::new();
    let p = d.policy();
    let mut rows = vec![json!({"role":"tool","tool_call_id":"multi","content":[
        {"type":"image_url","image_url":{"url":"image"}},
        {"type":"text","text":"a".repeat(1100)},
        {"type":"text","text":"b".repeat(4400),"extra":42}
    ]})];
    let before = rows.clone();
    assert_eq!(p.store().enforce_turn_budget(&mut rows).unwrap(), 1);
    let parts = &rows[0]["content"];
    assert_eq!(parts[0], before[0]["content"][0]);
    assert_eq!(parts[1], before[0]["content"][1]);
    assert_eq!(parts[2]["extra"], 42);
    let stub = parts[2]["text"].as_str().unwrap();
    assert!(p.store().read_page(stub, "multi_part2", 1, 1, 20).is_ok());
    assert_eq!(p.store().enforce_turn_budget(&mut rows).unwrap(), 0)
}
#[test]
fn batch_masks_even_small_results_and_preserves_input_on_failure() {
    let d = Dir::new();
    let mut rows = vec![row("a", "SECRET"), row("b", "bad")];
    let original = rows.clone();
    let p = ResultPolicy::new(&d.0, "s", budget(), |s| {
        if s == "bad" {
            Err("failed")
        } else {
            Ok("safe".into())
        }
    })
    .unwrap();
    assert!(p.store().enforce_turn_budget(&mut rows).is_err());
    assert_eq!(rows, original);
    assert_eq!(
        d.policy().store().enforce_turn_budget(&mut rows).unwrap(),
        0
    );
    assert_eq!(text(&rows[0]), "***")
}
#[test]
fn batch_invalid_text_part_fails_without_replacing_any_rows() {
    let d = Dir::new();
    let mut rows = vec![
        row("a", "SECRET"),
        json!({"role":"tool","content":[{"type":"text","text":24}]}),
    ];
    let original = rows.clone();
    assert!(d.policy().store().enforce_turn_budget(&mut rows).is_err());
    assert_eq!(rows, original)
}
#[test]
fn batch_project_uses_call_ids_and_preserves_wire_shape() {
    let d = Dir::new();
    let calls = json!({"role":"assistant","tool_calls":[{"id":"first","function":{"name":"skill_view"}},{"id":"second","function":{"name":"terminal"}}]});
    let rows = vec![
        calls,
        row("second", &"z".repeat(6000)),
        row("first", &"a".repeat(6000)),
    ];
    let out = d.policy().project(&rows).unwrap();
    assert!(extract_persisted_path(text(&out[1])).is_some());
    assert!(out[1].get("name").is_none());
    assert_eq!(out[0], rows[0]);
    assert_eq!(out[2], rows[2]);
    assert_eq!(text(&rows[1]).len(), 6000)
}
#[test]
fn batch_threshold_is_strict_and_per_batch() {
    let d = Dir::new();
    let rows = vec![
        row("one", &"あ".repeat(1800)),
        json!({"role":"assistant","content":"SECRET"}),
        row("two", &"b".repeat(1800)),
    ];
    assert_eq!(d.policy().project(&rows).unwrap(), rows);
    assert!(!d.0.join("cache").exists());
    let out = d
        .policy()
        .project(&[row("one", &"あ".repeat(1801))])
        .unwrap();
    assert!(extract_persisted_path(text(&out[0])).is_some())
}
#[test]
fn batch_overrides_mcp_caps_and_absent_text_parts() {
    let d = Dir::new();
    let mut b = budget();
    b.mcp_result_size = 1200;
    b.tool_overrides.insert("custom".into(), 1200);
    let p = d.config("s", b);
    for name in ["custom", "mcp_demo"] {
        let r = p
            .store()
            .maybe_persist_tool_result(&"a".repeat(1700), name, "id", None)
            .unwrap();
        assert!(extract_persisted_path(&r).is_some())
    }
    let rows = [json!({"role":"tool","content":[{"type":"image","url":"keep"}]})];
    assert_eq!(p.project(&rows).unwrap(), rows)
}

#[derive(Default)]
struct Script {
    seen: Vec<Vec<Value>>,
    tool: bool,
}
impl Provider for Script {
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        self.seen.push(history.to_vec());
        if std::mem::take(&mut self.tool) {
            let args = json!({"todos":[{"id":"1","content":format!("SECRET {}","x".repeat(3500)),"status":"in_progress"}]});
            return Ok(
                json!({"role":"assistant","tool_calls":[{"type":"function","id":"call","function":{"name":"todo_list","arguments":args.to_string()}}]}),
            );
        }
        Ok(json!({"role":"assistant","content":"complete"}))
    }
}
fn script() -> Script {
    Script {
        tool: true,
        ..Default::default()
    }
}
#[test]
fn model_history_only_projects_outgoing_tool_rows() {
    let d = Dir::new();
    let mut a = Agent::default();
    a.set_result_policy(Some(d.policy()));
    let mut provider = script();
    assert_eq!(a.turn("go", &mut provider, 2).unwrap(), "complete");
    assert_eq!(provider.seen.len(), 2);
    let stub = text(&provider.seen[1][2]);
    assert!(extract_persisted_path(stub).is_some());
    assert!(!stub.contains("SECRET"));
    assert!(text(&a.history()[2]).contains("SECRET"));
    assert_eq!(a.model_history().unwrap()[2], provider.seen[1][2]);
    a.set_result_policy(None);
    assert_eq!(&*a.model_history().unwrap(), a.history())
}
#[test]
fn model_history_default_never_creates_storage() {
    let mut a = Agent::default();
    let mut provider = script();
    a.turn("go", &mut provider, 2).unwrap();
    assert_eq!(provider.seen[1][2], a.history()[2]);
    assert!(text(&provider.seen[1][2]).contains("SECRET"))
}
fn paused(d: &Dir) {
    let mut s = d.session();
    assert_eq!(
        s.turn("go", &mut script(), 1).unwrap_err(),
        "step budget exhausted"
    );
    assert!(s.verdict().eligible())
}
#[test]
fn resume_masks_before_send_without_rewriting_sqlite() {
    let d = Dir::new();
    paused(&d);
    let mut session = d.session();
    let original = session.agent().history().to_vec();
    assert!(session
        .set_result_policy(Some(d.config("wrong", budget())))
        .is_err());
    session.set_result_policy(Some(d.policy())).unwrap();
    let mut provider = Script::default();
    assert_eq!(session.resume(&mut provider).unwrap(), "complete");
    assert!(extract_persisted_path(text(&provider.seen[0][2])).is_some());
    assert_eq!(d.session().agent().history()[..3], original);
    assert_eq!(session.agent().todos.snapshot()["revision"], 1)
}
#[test]
fn resume_projection_failure_does_not_consume_resume_or_dispatch() {
    let d = Dir::new();
    paused(&d);
    let mut session = d.session();
    session
        .set_result_policy(Some(
            ResultPolicy::new(&d.0, "s", budget(), |_| Err("private")).unwrap(),
        ))
        .unwrap();
    let mut provider = Script::default();
    assert_eq!(
        session.resume(&mut provider).unwrap_err(),
        "tool result projection failed"
    );
    assert!(provider.seen.is_empty());
    assert!(d.session().verdict().eligible());
    session.set_result_policy(Some(d.policy())).unwrap();
    assert_eq!(session.resume(&mut provider).unwrap(), "complete");
    assert_eq!(provider.seen.len(), 1)
}

#[test]
fn projected_store_reads_a_real_turn_by_call_id() {
    let d = Dir::new();
    let mut agent = Agent::default();
    assert!(agent.result_store().is_none());
    agent.set_result_policy(Some(d.policy()));
    let mut provider = script();
    agent.turn("go", &mut provider, 2).unwrap();
    let stub = text(&provider.seen[1][2]);
    let page = agent
        .result_store()
        .unwrap()
        .read_page(stub, "call", 1, 100, 256)
        .unwrap();
    let raw = page.lines.concat();
    assert!(!raw.contains("SECRET"));
    assert!(raw.contains("***"));
    assert_eq!(serde_json::from_str::<Value>(&raw).unwrap()["revision"], 1);
    assert_eq!(agent.todos.snapshot()["revision"], 1)
}
#[test]
fn projected_names_are_local_to_one_batch_and_never_added_to_rows() {
    let d = Dir::new();
    let rows = vec![
        json!({"role":"assistant","tool_calls":[{"id":"x","function":{"name":"skill_view"}}]}),
        row("x", &"a".repeat(5000)),
        json!({"role":"assistant","tool_calls":[{"id":"x","function":{"name":"terminal"}}]}),
        row("x", &"b".repeat(5000)),
    ];
    let result = d.policy().project(&rows).unwrap();
    assert_eq!(result[1], rows[1]);
    assert!(extract_persisted_path(text(&result[3])).is_some());
    assert!(result[3].get("name").is_none());
    assert_eq!(text(&rows[3]).len(), 5000);
}
#[test]
fn projected_aggregate_spills_largest_without_changing_source() {
    let d = Dir::new();
    let rows = vec![row("a", &"a".repeat(1450)), row("b", &"b".repeat(1750))];
    let result = d.policy().project(&rows).unwrap();
    assert_eq!(result[0], rows[0]);
    assert!(extract_persisted_path(text(&result[1])).is_some());
    assert_eq!(text(&rows[1]).len(), 1750)
}
