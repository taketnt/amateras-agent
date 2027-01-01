//! Inspect project recipes without executing project-controlled text.
//! An embedding application can supply its own authorized verification host.
use super::subcommands::{_shared::Parsed, verify};
use crate::agent::{
    coding_context::verify_commands,
    verification_evidence::record_verify_run,
    verify::{
        environment::{load_or_detect, manifest_path, save_manifest},
        runner::{run_verify, Host, Options},
    },
};
use serde_json::{json, Value};
use std::path::Path;

type Output = Result<String, (i32, String)>;

fn add_commands(recipe: &mut Value, commands: Vec<String>) {
    let mut existing = std::collections::BTreeSet::new();
    for key in ["bootstrap", "build", "test"] {
        for v in recipe[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            existing.insert(v.trim().to_owned());
        }
    }
    if let Some(tests) = recipe["test"].as_array_mut() {
        for s in commands {
            let cmd = s.trim();
            if !cmd.is_empty() && existing.insert(cmd.to_owned()) {
                tests.push(json!(cmd));
            }
        }
    }
}

fn human(recipe: &Value, result: &Value, source: &str) -> String {
    let mut lines = vec![format!(
        "Recipe: {} ({}) — source: {source}",
        recipe["name"].as_str().unwrap_or_default(),
        recipe["kind"].as_str().unwrap_or_default()
    )];
    let mut failed = vec![];
    for p in result["phases"].as_array().into_iter().flatten() {
        let status = if p["ok"] == true {
            "PASS"
        } else if p["timedOut"] == true {
            "TIMEOUT"
        } else {
            "FAIL"
        };
        let phase = p["phase"].as_str().unwrap_or_default();
        lines.push(format!(
            "  {phase:<10}  {status:<7}  {:6.1}s  {}",
            p["duration"].as_f64().unwrap_or_default(),
            p["command"].as_str().unwrap_or_default()
        ));
        if p["ok"] != true {
            failed.push(format!(
                "--- output tail: {phase} ---\n{}",
                p["outputTail"].as_str().unwrap_or_default()
            ));
        }
    }
    let ready = &result["readiness"];
    if !ready.is_null() {
        lines.push(format!(
            "Readiness: {} -> {}",
            ready["url"].as_str().unwrap_or_default(),
            if ready["ready"] == true {
                "ready"
            } else {
                ready["error"].as_str().unwrap_or("timeout")
            }
        ));
    }
    lines.push(
        (if result["ok"] == true {
            "Result: OK"
        } else {
            "Result: FAILED"
        })
        .to_owned(),
    );
    lines.extend(failed);
    lines.join("\n")
}

pub fn run_with_host(words: &[&str], host: &mut impl Host) -> Output {
    let argv = std::iter::once("verify")
        .chain(words.iter().copied())
        .collect::<Vec<_>>();
    let args = match verify::parse(&argv).map_err(|e| (2, e))? {
        Parsed::Help(s) => return Ok(s),
        Parsed::Args(args) => args,
    };
    let root = Path::new(args["path"].as_str().unwrap_or("."))
        .canonicalize()
        .map_err(|e| (2, e.to_string()))?;
    if !root.is_dir() {
        return Err((2, "Expected a project directory".into()));
    }
    let as_json = args["json"] == true;
    let Some((mut recipe, source)) = load_or_detect(&root) else {
        return Err((
            1,
            if as_json {
                json!({"ok":false,"error":"no-recipe","root":root}).to_string()
            } else {
                format!(
                    "No recognizable project. Create {} to define a recipe.",
                    manifest_path(&root).display()
                )
            },
        ));
    };
    if source == "detected" {
        add_commands(&mut recipe, verify_commands(&root));
    }
    if !args["port"].is_null() {
        let port = args["port"]
            .as_u64()
            .filter(|v| (1..=65535).contains(v))
            .ok_or_else(|| (2, "Port must be in 1..=65535".into()))?;
        recipe["port"] = json!(port);
    }
    let mut prefix = String::new();
    if args["save"] == true {
        let file = save_manifest(&root, &recipe).map_err(|e| (1, e.to_string()))?;
        if !as_json {
            prefix = format!("Saved manifest: {}\n", file.display());
        }
    }
    if args["detect_only"] == true {
        let doc = json!({"source":source,"recipe":recipe});
        return Ok(if as_json {
            doc.to_string()
        } else {
            format!("{prefix}{doc:#}")
        });
    }
    let phases: Vec<_> = args["phase"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let opts = Options {
        phases: &phases,
        skip_start: args["skip_start"] == true,
        timeout: args["timeout"].as_f64().unwrap_or(600.0),
        ready_timeout: args["ready_timeout"].as_f64().unwrap_or(60.0),
    };
    let mut result = run_verify(&root, &recipe, &opts, host).map_err(|e| (1, e))?;
    result["source"] = json!(source);
    let ok = result["ok"] == true;
    let scope = if phases.is_empty() && !opts.skip_start {
        "full"
    } else {
        "targeted"
    };
    let mut tails: Vec<_> = result["phases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["outputTail"].as_str().is_some_and(|s| !s.is_empty()))
        .map(|p| {
            format!(
                "[{}] {}\n{}",
                p["phase"].as_str().unwrap_or_default(),
                p["command"].as_str().unwrap_or_default(),
                p["outputTail"].as_str().unwrap_or_default()
            )
        })
        .collect();
    if !result["readiness"].is_null() {
        tails.push(format!("[start] ready={}", result["readiness"]["ready"]));
    }
    let _ = record_verify_run(
        &root,
        std::env::var("AMATERAS_SESSION_ID").ok().as_deref(),
        ok,
        scope,
        &tails.join("\n"),
    );
    let out = if as_json {
        result.to_string()
    } else {
        prefix + &human(&recipe, &result, source)
    };
    if ok {
        Ok(out)
    } else {
        Err((1, out))
    }
}

pub fn run(words: &[&str]) -> Output {
    struct DetectOnly;
    impl Host for DetectOnly {
        fn compose_inactive(&self, _: &Path) -> bool {
            false
        }
        fn execute(
            &mut self,
            _: &Path,
            _: &str,
            _: &str,
            _: f64,
        ) -> Result<crate::agent::verify::runner::Phase, String> {
            Err("An authorized project runner is required. Use --detect-only to inspect.".into())
        }
        fn readiness(&mut self, _: &Path, _: &Value, _: f64) -> Result<Value, String> {
            Err("An authorized service runner is required. Use --detect-only to inspect.".into())
        }
    }
    run_with_host(words, &mut DetectOnly)
}

#[test]
fn merges_only_new_commands() {
    let mut recipe = json!({"bootstrap":["init"],"build":["compile"],"test":[]});
    add_commands(
        &mut recipe,
        vec![
            "init".into(),
            " compile ".into(),
            "check".into(),
            "check".into(),
        ],
    );
    assert_eq!(recipe["test"], json!(["check"]));
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_SESSION_ID", InputType::Text, None)]
};

crate::native::inputs::assign! {
    Payload {
        set_source ["source"],
    }
}
