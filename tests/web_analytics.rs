use amateras_agent::{
    agent::insights::UsageBreakdown,
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::analytics::{report, Analytics},
        web_server_app::{App, Request},
        web_server_profiles::merge_auxiliary,
    },
    persistence::sqlite::conversation::usage_analytics::{SQLiteUsageAnalytics, WebUsage},
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

const USAGE: &str = "/api/analytics/usage";
const MODELS: &str = "/api/analytics/models";
const NOW: f64 = 1_700_000_000.;
fn open() -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,model,started_at,input_tokens,output_tokens,
        cache_read_tokens,reasoning_tokens,billing_provider,estimated_cost_usd,actual_cost_usd,api_call_count,tool_call_count);
        CREATE TABLE session_model_usage(session_id,model,billing_provider,task,input_tokens,output_tokens,
        cache_read_tokens,reasoning_tokens,estimated_cost_usd,actual_cost_usd,api_call_count,last_seen);
        CREATE TABLE messages(session_id,body);").unwrap();
    db
}
fn session(db: &Connection, id: &str, model: &str, provider: &str, age: f64) {
    db.execute(
        "INSERT INTO sessions VALUES(?,?,?,?,10,5,2,?,0.9,0.7,3,4)",
        params![id, model, NOW - age, 20, provider],
    )
    .unwrap();
}
fn usage(db: &Connection, id: &str, model: &str, provider: &str, task: &str, n: i64) {
    db.execute(
        "INSERT INTO session_model_usage VALUES(?,?,?,?,?,2,3,4,0.1,0.05,1,?)",
        params![id, model, provider, task, n, NOW],
    )
    .unwrap();
}
fn recent() -> Connection {
    let db = open();
    session(&db, "private-id", "primary", "a", 20.);
    session(&db, "old", "expired", "b", 366. * 86400.);
    db
}
fn person(source: Source) -> Principal {
    Principal {
        user: "alice".into(),
        provider: "local".into(),
        profile: None,
        source,
        local_owner: false,
    }
}
fn call(db: &Connection, url: &str, p: Option<&Principal>) -> Result<Value, u16> {
    let origin = "https://app.example";
    let req = Request {
        method: "GET",
        target: url,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: p,
    };
    App::new(origin, "", 1_048_576, "webapp").unwrap().dispatch(
        req,
        &[][..],
        &Analytics {
            db,
            profile: "work",
            now: NOW,
        },
    )
}
fn get(db: &Connection, url: &str) -> Value {
    call(db, url, Some(&person(Source::Session))).unwrap()
}
mod web {
    use super::*;
    #[test]
    fn requires_user() {
        assert!(matches!(call(&recent(), USAGE, None), Err(401 | 403)))
    }
    #[test]
    fn bearer() {
        assert!(call(&recent(), MODELS, Some(&person(Source::Bearer))).is_ok())
    }
    #[test]
    fn native() {
        assert!(call(&recent(), USAGE, Some(&person(Source::Native))).is_ok())
    }
    #[test]
    fn foreign_principal() {
        let mut p = person(Source::Session);
        p.profile = Some("foreign".into());
        assert_eq!(call(&recent(), MODELS, Some(&p)), Err(403))
    }
    #[test]
    fn matching_principal() {
        let mut p = person(Source::Session);
        p.profile = Some("work".into());
        assert!(call(&recent(), MODELS, Some(&p)).is_ok())
    }
    #[test]
    fn current() {
        assert_eq!(
            get(&recent(), "/api/analytics/models?profile=current")["period_days"],
            30
        )
    }
    #[test]
    fn own() {
        assert_eq!(
            get(&recent(), "/api/analytics/usage?profile=work")["period_days"],
            30
        )
    }
    #[test]
    fn no_config_access() {
        assert_eq!(
            call(&recent(), "/api/config/raw", Some(&person(Source::Session))),
            Err(403)
        )
    }
    #[test]
    fn default_is_separate() {
        assert_eq!(
            call(
                &recent(),
                "/api/analytics/models?profile=default",
                Some(&person(Source::Session))
            ),
            Err(403)
        )
    }
    #[test]
    fn foreign_query() {
        assert_eq!(
            call(
                &recent(),
                "/api/analytics/usage?profile=other",
                Some(&person(Source::Session))
            ),
            Err(403)
        )
    }
    #[test]
    fn boundaries() {
        for days in [1, 365] {
            assert_eq!(
                get(&recent(), &format!("{USAGE}?days={days}"))["period_days"],
                days
            )
        }
    }
    #[test]
    fn invalid_days() {
        for days in ["-1", "0", "366", "1.2", "many", "100000000000000000000"] {
            assert_eq!(
                call(
                    &recent(),
                    &format!("{MODELS}?days={days}"),
                    Some(&person(Source::Session))
                ),
                Err(422)
            )
        }
    }
    #[test]
    fn missing_schema() {
        let db = Connection::open_in_memory().unwrap();
        assert_eq!(call(&db, USAGE, Some(&person(Source::Session))), Err(503));
        assert!(db.is_autocommit())
    }
    #[test]
    fn read_only() {
        let db = recent();
        db.execute_batch("PRAGMA query_only=1").unwrap();
        assert_eq!(get(&db, MODELS)["models"][0]["model"], "primary");
        assert!(db.is_autocommit())
    }
    #[test]
    fn no_nested_transaction() {
        let db = recent();
        db.execute_batch("BEGIN").unwrap();
        assert_eq!(call(&db, USAGE, Some(&person(Source::Session))), Err(503));
        assert!(!db.is_autocommit())
    }
}
mod queries {
    use super::*;
    #[test]
    fn no_rows() {
        let doc = get(&open(), USAGE);
        for k in ["daily", "by_model", "by_task", "tools"] {
            assert_eq!(doc[k], json!([]))
        }
        assert_eq!(doc["totals"]["total_sessions"], 0)
    }
    #[test]
    fn no_models() {
        let doc = get(&open(), MODELS);
        assert_eq!(doc["totals"]["distinct_models"], 0);
        assert_eq!(doc["models"], json!([]))
    }
    #[test]
    fn nonfinite() {
        let db = recent();
        for t in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            assert!(SQLiteUsageAnalytics::new(&db).web_usage(t, true).is_err())
        }
    }
    #[test]
    fn legacy() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE sessions(id,started_at,model);INSERT INTO sessions VALUES('x',1700000000,'m');").unwrap();
        let doc = get(&db, MODELS);
        assert_eq!(doc["models"][0]["provider"], "");
        assert_eq!(doc["models"][0]["tool_calls"], 0);
        assert_eq!(doc["models"][0]["avg_tokens_per_session"], 0.)
    }
    #[test]
    fn totals() {
        let doc = get(&recent(), USAGE);
        let t = &doc["totals"];
        assert_eq!(t["total_sessions"], 1);
        assert_eq!(t["total_input"], 20);
        assert_eq!(t["total_output"], 10);
        assert_eq!(t["total_cache_read"], 5);
        assert_eq!(t["total_reasoning"], 2);
        assert_eq!(t["total_estimated_cost"], 0.9);
        assert_eq!(t["total_actual_cost"], 0.7);
        assert_eq!(t["total_api_calls"], 3)
    }
    #[test]
    fn cutoff() {
        let db = recent();
        session(&db, "at", "m", "p", 86400.);
        session(&db, "near", "c", "s", 86399.);
        assert_eq!(
            get(&db, "/api/analytics/usage?days=1")["totals"]["total_sessions"],
            2
        );
        assert_eq!(
            get(&db, "/api/analytics/models?days=2")["totals"]["total_sessions"],
            3
        )
    }
    #[test]
    fn day_order() {
        let db = recent();
        session(&db, "b", "m", "b", 3. * 86400.);
        let doc = get(&db, USAGE);
        let days = doc["daily"].as_array().unwrap();
        assert_eq!(days.len(), 2);
        assert!(days[0]["day"].as_str() < days[1]["day"].as_str())
    }
    #[test]
    fn by_model() {
        let db = recent();
        session(&db, "b", "primary", "b", 20.);
        let doc = get(&db, USAGE);
        let rows = doc["by_model"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["sessions"], 2);
        assert_eq!(rows[0]["input_tokens"], 40);
        assert_eq!(rows[0]["api_calls"], 6)
    }
    #[test]
    fn separate_providers() {
        let db = recent();
        session(&db, "b", "primary", "b", 20.);
        let doc = get(&db, MODELS);
        assert_eq!(doc["models"].as_array().unwrap().len(), 2);
        assert_eq!(doc["totals"]["distinct_models"], 1)
    }
    #[test]
    fn same_provider() {
        let db = recent();
        session(&db, "b", "primary", "a", 10.);
        let doc = get(&db, MODELS);
        let row = &doc["models"][0];
        assert_eq!(row["sessions"], 2);
        assert_eq!(row["avg_tokens_per_session"], 30.);
        assert_eq!(row["last_used_at"], NOW - 10.);
        assert_eq!(row["tool_calls"], 8)
    }
    #[test]
    fn model_filter() {
        let db = recent();
        session(&db, "b", "", "b", 10.);
        assert_eq!(get(&db, MODELS)["totals"]["total_sessions"], 1);
        assert_eq!(get(&db, USAGE)["totals"]["total_sessions"], 2)
    }
    #[test]
    fn privacy() {
        let db = recent();
        for path in [USAGE, MODELS] {
            let raw = get(&db, path).to_string();
            for private in ["private-id", "expired", "session_id", "billing_provider"] {
                assert!(!raw.contains(private))
            }
        }
    }
    #[test]
    fn switching() {
        let db = recent();
        usage(&db, "private-id", "primary", "a", "", 6);
        usage(&db, "private-id", "later", "b", "", 13);
        let doc = get(&db, MODELS);
        let rows = &doc["models"];
        assert_eq!(rows[0]["model"], "later");
        assert_eq!(rows[0]["tool_calls"], 0);
        assert_eq!(rows[1]["model"], "primary");
        assert_eq!(rows[1]["tool_calls"], 4);
        assert_eq!(rows[1]["input_tokens"], 6);
        assert_eq!(doc["totals"]["total_input"], 20)
    }
    #[test]
    fn orphan() {
        let db = recent();
        usage(&db, "unknown", "ghost", "p", "", 99);
        usage(&db, "old", "expired", "p", "vision", 99);
        assert_eq!(get(&db, MODELS)["models"][0]["model"], "primary");
        assert_eq!(get(&db, USAGE)["by_task"], json!([]))
    }
    #[test]
    fn auxiliary() {
        let db = recent();
        usage(&db, "private-id", "vision", "p", "image", 99);
        let doc = get(&db, USAGE);
        let m = &doc["by_model"][0];
        assert_eq!(m["model"], "vision");
        assert_eq!(m["sessions"], 0);
        assert_eq!(m["aux_tasks"][0]["task"], "image");
        assert_eq!(doc["by_task"][0]["input_tokens"], 99);
        assert_eq!(doc["totals"]["total_input"], 20)
    }
    #[test]
    fn auxiliary_cards() {
        let db = recent();
        usage(&db, "private-id", "vision", "p", "image", 99);
        let doc = get(&db, MODELS);
        let m = &doc["models"][0];
        assert_eq!(doc["totals"]["distinct_models"], 2);
        assert_eq!(m["model"], "vision");
        assert_eq!(m["sessions"], 1);
        assert_eq!(m["api_calls"], 1);
        assert_eq!(m["last_used_at"], NOW)
    }
    #[test]
    fn same_route() {
        let db = recent();
        usage(&db, "private-id", "primary", "a", "summary", 7);
        let doc = get(&db, MODELS);
        let m = &doc["models"][0];
        assert_eq!(m["sessions"], 1);
        assert_eq!(m["api_calls"], 4);
        assert_eq!(m["cache_read_tokens"], 8);
        assert_eq!(m["reasoning_tokens"], 6);
        assert_eq!(m["actual_cost"], 0.7);
        assert_eq!(m["estimated_cost"], 1.);
        assert_eq!(m["avg_tokens_per_session"], 39.)
    }
}
mod merge {
    use super::*;
    fn model(route: &str, n: u64) -> Value {
        json!({"billing_provider":route,"model":"m","sessions":2,"input_tokens":n,"last_used_at":10})
    }
    fn render(rows: Vec<Value>, tools: Vec<Value>, aux: Vec<Value>) -> Value {
        report(
            WebUsage {
                routes: rows,
                tools_by_route: tools,
                auxiliary: aux,
                ..Default::default()
            },
            30,
            true,
        )["models"]
            .take()
    }
    #[test]
    fn single_provider() {
        let mut empty = model("", 0);
        empty["last_used_at"] = 20.into();
        let v = render(vec![empty, model("p", 16)], vec![], vec![]);
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["sessions"], 4);
        assert_eq!(v[0]["avg_tokens_per_session"], 4.);
        assert_eq!(v[0]["last_used_at"], 20)
    }
    #[test]
    fn ambiguous() {
        let v = render(
            vec![model("", 0), model("a", 3), model("b", 1)],
            vec![],
            vec![],
        );
        assert_eq!(v.as_array().unwrap().len(), 3);
        assert_eq!(v[2]["provider"], "")
    }
    #[test]
    fn no_provider() {
        let v = render(vec![model("", 0)], vec![], vec![]);
        assert_eq!(v[0]["sessions"], 2)
    }
    #[test]
    fn activity_is_preserved() {
        for k in [
            "api_calls",
            "tool_calls",
            "actual_cost",
            "estimated_cost",
            "cache_read_tokens",
            "reasoning_tokens",
            "output_tokens",
            "input_tokens",
        ] {
            let mut row = model("", 0);
            row[k] = 1.into();
            let v = render(vec![row, model("p", 8)], vec![], vec![]);
            assert_eq!(v.as_array().unwrap().len(), 2, "{k}");
        }
    }
    #[test]
    fn tool_route() {
        let mut row = model("b", 0);
        row["tool_calls"] = 3.into();
        let v = render(vec![model("a", 5), model("b", 2)], vec![row], vec![]);
        assert_eq!(v[0]["tool_calls"], 0);
        assert_eq!(v[1]["tool_calls"], 3)
    }
    #[test]
    fn tool_fallback() {
        let mut row = model("", 0);
        row["tool_calls"] = 3.into();
        let v = render(vec![model("a", 6), model("b", 3)], vec![row], vec![]);
        assert_eq!(v[0]["tool_calls"], 3);
        assert_eq!(v[1]["tool_calls"], 0)
    }
    #[test]
    fn unknown_tool_model() {
        let v = render(
            vec![model("a", 6)],
            vec![json!({"model":"z","tool_calls":8})],
            vec![],
        );
        assert_eq!(v[0]["tool_calls"], 0)
    }
    #[test]
    fn projection() {
        let mut row = model("p", 10);
        row["private"] = true.into();
        let v = render(vec![row], vec![], vec![]);
        assert!(v[0].get("private").is_none());
        assert_eq!(v[0]["capabilities"], json!({}))
    }
    #[test]
    fn multiple_aux() {
        let v = render(vec![], vec![], vec![model("a", 3), model("a", 5)]);
        assert_eq!(v[0]["sessions"], 2);
        assert_eq!(v[0]["input_tokens"], 8)
    }
    #[test]
    fn aux_sort() {
        let v = render(
            vec![model("a", 5), model("b", 1)],
            vec![],
            vec![model("b", 10)],
        );
        assert_eq!(v[0]["provider"], "b");
        assert_eq!(v[0]["input_tokens"], 11)
    }
    #[test]
    fn zero_sessions() {
        let v = render(vec![], vec![], vec![json!({"input_tokens":9})]);
        assert_eq!(v[0]["avg_tokens_per_session"], 0.);
        assert_eq!(v[0]["model"], "unknown")
    }
    #[test]
    fn task_names() {
        let (models, tasks) = merge_auxiliary(
            vec![],
            &[
                json!({"model":"a","task":"image","input_tokens":10}),
                json!({"model":"b","task":"image","output_tokens":3}),
                json!({"model":"b","task":"image","input_tokens":2}),
                json!({"model":"b","task":"summary","input_tokens":7}),
            ],
        );
        assert_eq!(models[0]["model"], "b");
        assert_eq!(tasks[0]["models"], json!(["a", "b"]));
        assert_eq!(tasks[0]["input_tokens"], 12);
        assert_eq!(tasks[1]["task"], "summary")
    }
    #[test]
    fn task_defaults() {
        let (models, tasks) = merge_auxiliary(vec![], &[json!({})]);
        assert_eq!(models[0]["model"], "unknown");
        assert_eq!(tasks[0]["models"], json!(["unknown"]));
        assert_eq!(tasks[0]["task"], "")
    }
}
mod insights {
    use super::*;
    fn assistant(name: &str, args: Value) -> Value {
        json!({"role":"assistant","timestamp":5,"tool_calls":[{"function":{"name":name,"arguments":args}}]})
    }
    fn summarize(rows: &[Value]) -> Value {
        let mut counts = UsageBreakdown::default();
        for row in rows {
            counts.push("s", row)
        }
        counts.finish()
    }
    #[test]
    fn empty() {
        let v = summarize(&[]);
        assert_eq!(v["tools"], json!([]));
        assert_eq!(v["skills"]["summary"]["total_skill_actions"], 0)
    }
    #[test]
    fn from_results() {
        let v = summarize(&[
            json!({"role":"tool","name":"x"}),
            json!({"role":"tool","tool_name":"x"}),
        ]);
        assert_eq!(v["tools"][0]["count"], 2)
    }
    #[test]
    fn same_session() {
        let v = summarize(&[
            assistant("x", Value::Null),
            json!({"role":"tool","name":"x"}),
        ]);
        assert_eq!(v["tools"][0]["count"], 1)
    }
    #[test]
    fn different_sessions() {
        let mut counts = UsageBreakdown::default();
        counts.push("a", &assistant("x", Value::Null));
        counts.push("b", &json!({"role":"tool","name":"x"}));
        assert_eq!(counts.finish()["tools"][0]["count"], 2)
    }
    #[test]
    fn frequency() {
        let x = assistant("x", Value::Null);
        let y = assistant("y", Value::Null);
        let v = summarize(&[y, x.clone(), x.clone(), x]);
        assert_eq!(v["tools"][0]["tool"], "x");
        assert_eq!(v["tools"][0]["percentage"], 75.);
        assert_eq!(v["tools"][1]["percentage"], 25.)
    }
    #[test]
    fn malformed() {
        let v = summarize(&[
            json!({"role":"assistant","tool_calls":"["}),
            json!({"role":"assistant","tool_calls":[null,{},false]}),
            json!({"role":"tool","name":" "}),
        ]);
        assert_eq!(v["tools"], json!([]))
    }
    #[test]
    fn malformed_arguments() {
        let v = summarize(&[assistant("skill_view", json!("{"))]);
        assert_eq!(v["tools"][0]["count"], 1);
        assert_eq!(v["skills"]["top_skills"], json!([]))
    }
    #[test]
    fn encoded_calls() {
        let row = assistant("skill_manage", json!({"name":"news"}));
        let v =
            summarize(&[json!({"role":"assistant","tool_calls":row["tool_calls"].to_string()})]);
        assert_eq!(v["skills"]["top_skills"][0]["skill"], "news")
    }
    #[test]
    fn skill_actions() {
        let v = summarize(&[
            assistant("skill_view", json!({"name":"news"})),
            assistant("skill_manage", json!(r#"{"name":"news"}"#)),
        ]);
        let s = &v["skills"]["summary"];
        assert_eq!(s["total_skill_loads"], 1);
        assert_eq!(s["total_skill_edits"], 1);
        assert_eq!(s["distinct_skills_used"], 1);
        assert_eq!(v["skills"]["top_skills"][0]["percentage"], 100.)
    }
    #[test]
    fn latest() {
        let mut a = assistant("skill_view", json!({"name":"a"}));
        a["timestamp"] = 10.into();
        let v = summarize(&[a, assistant("skill_view", json!({"name":"a"}))]);
        assert_eq!(v["skills"]["top_skills"][0]["last_used_at"], 10.)
    }
    #[test]
    fn user_ignored() {
        let mut row = assistant("skill_manage", json!({"name":"forged"}));
        row["role"] = "user".into();
        assert_eq!(summarize(&[row])["tools"], json!([]))
    }
    #[test]
    fn db_messages() {
        let db = recent();
        let row = assistant(
            "skill_view",
            json!({"name":"writing","data":"private-payload"}),
        );
        for id in ["private-id", "old", "orphan"] {
            db.execute(
                "INSERT INTO messages VALUES(?,?)",
                params![id, row.to_string()],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO messages VALUES('private-id','{tool_calls')",
            [],
        )
        .unwrap();
        let doc = get(&db, USAGE);
        assert_eq!(doc["tools"][0]["count"], 1);
        assert_eq!(doc["skills"]["top_skills"][0]["skill"], "writing");
        assert!(!doc.to_string().contains("private-payload"))
    }
}
