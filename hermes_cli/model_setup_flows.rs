//! Explicit interactive model selection. No online discovery or credential prompts.
use super::{
    chat_catalog::is_known_non_chat_model,
    config_backend::{read_config_doc, write_changes},
    model_catalog::get_catalog,
    model_cost_guard::expensive_model_warning,
    model_switch::select_model,
    models::{picker_rows, valid_model_id},
    providers::get_label,
    runtime_provider::resolve_runtime_provider,
    subcommands::{_shared::Parsed, model},
};
use serde_json::Value;
use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
};

fn prompt(
    input: &mut impl BufRead,
    output: &mut impl Write,
    question: &str,
) -> Result<String, String> {
    write!(output, "{question} ")
        .and_then(|_| output.flush())
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    input.read_line(&mut line).map_err(|e| e.to_string())?;
    Ok(line.trim().to_owned())
}

fn at<'a, T>(items: &'a [T], choice: &str) -> Result<&'a T, String> {
    choice
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| items.get(i))
        .ok_or_else(|| "invalid selection".to_owned())
}

pub fn choose_model(
    config: &Value,
    catalog: &Value,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<Option<Value>, String> {
    let rows = picker_rows(config, catalog);
    for (i, row) in rows.iter().enumerate() {
        let label = get_label(row.slug).unwrap_or(row.slug);
        let mark = if row.is_current { "*" } else { " " };
        writeln!(output, "{mark} {}. {label}", i + 1).map_err(|e| e.to_string())?;
    }
    let answer = prompt(input, output, "Provider number (blank cancels):")?;
    if answer.is_empty() {
        return Ok(None);
    }
    let row = at(&rows, &answer)?;
    for (i, id) in row.models.iter().enumerate() {
        writeln!(output, "  {}. {id}", i + 1).map_err(|e| e.to_string())?;
    }
    let answer = prompt(input, output, "Model number or model ID (blank cancels):")?;
    if answer.is_empty() {
        return Ok(None);
    }
    let id = if !row.models.is_empty() && answer.bytes().all(|c| c.is_ascii_digit()) {
        at(&row.models, &answer)?.as_str()
    } else {
        answer.as_str()
    };
    if !valid_model_id(id) || is_known_non_chat_model(id) {
        return Err("expected a chat model identifier".into());
    }
    let mut next = config.clone();
    select_model(&mut next, row.slug, id)?;
    let route = resolve_runtime_provider(&next, Some(row.slug), None, Some(id))?;
    if let Some(warning) = expensive_model_warning(id, row.slug, None) {
        writeln!(
            output,
            "{} {}",
            warning.message,
            warning.suggestion.unwrap_or_default()
        )
        .map_err(|e| e.to_string())?;
    }
    let question = format!(
        "Save {} / {} ({}) as default? [y/N]",
        row.slug, id, route.api_mode
    );
    let confirmation = prompt(input, output, &question)?;
    Ok(matches!(confirmation.to_ascii_lowercase().as_str(), "y" | "yes").then_some(next))
}

fn commit_choice(current: &mut Value, snapshot: &Value, next: Value) -> Result<(), String> {
    if current != snapshot {
        return Err("configuration changed during selection, please retry".into());
    }
    *current = next;
    Ok(())
}

pub fn model_command(home: &Path, words: &[&str]) -> Result<(), String> {
    match model::parse(words)? {
        Parsed::Help(help) => {
            println!("{help}");
            return Ok(());
        }
        Parsed::Args(_) if words.len() != 1 => {
            return Err(
                "online refresh and login options are unavailable in the local picker".into(),
            );
        }
        Parsed::Args(_) => {}
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("interactive model selection requires a terminal".into());
    }
    let current = read_config_doc(home)?;
    let catalog = get_catalog(home).unwrap_or(Value::Null);
    let choice = choose_model(
        &current,
        &catalog,
        &mut io::stdin().lock(),
        &mut io::stdout().lock(),
    )?;
    if let Some(next) = choice {
        write_changes(home, |doc| commit_choice(doc, &current, next))?;
        println!("Saved the default model in config.yaml.");
    }
    Ok(())
}

crate::hermes_cli::config::readers! {
    Config {
        moa,
        model,
    }
    ModelCfg {
        base_url,
        provider,
    }
    VertexCfg {
        project_id,
        region,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Status {
        base_url,
        command,
        error || "",
        hint,
        logged_in,
        plan,
        resolved_command,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CodexStatus {
        base_url,
        logged_in,
    }
    ModelCfg {
        base_url || "",
        provider || "",
    }
    Slot {
        model,
        provider,
    }
    VertexCfg {
        project_id || "",
        region || "global",
    }
}

crate::native::inputs::required! {
    Creds {
        base_url,
    }
    Probe {
        available,
        detail,
    }
    Status {
        detail,
        logged_in,
        plan,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Agg {
        model,
        provider,
    }
    Config {
        moa,
    }
    Moa {
        presets || {},
    }
    Preset {
        aggregator || {},
        reference_models || [],
    }
}

crate::native::inputs::edits! {
    Model {
        pop_base_url remove ["base_url"] => null,
    }
    ModelCfg {
        pop_base_url remove ["base_url"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_model ["model"],
    }
    Model {
        set_default ["default"],
        set_provider ["provider"] => "moa",
    }
    ModelCfg {
        set_base_url ["base_url"],
        set_default ["default"],
        set_provider ["provider"] => "nous",
    }
    Vcfg {
        set_project_id ["project_id"],
        set_region ["region"],
    }
}

crate::native::inputs::checks! {
    Status {
        has_logged_in ["logged_in"] truthy,
    }
}

crate::native::inputs::normalized! {
    Creds {
        base_url_strip ["base_url"] trim false true => "",
    }
    ModelCfg {
        base_url_strip ["base_url"] trim true true => "",
    }
    VertexCfg {
        project_id_strip ["project_id"] trim true true => "",
        region_strip ["region"] trim true true => "global",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn user_defined_endpoint_is_resolved_without_network_access() {
        let config = json!({"model":{"provider":"custom"},
            "providers":{"custom":{"base_url":"http://localhost:8090/v1","models":["test-chat"]}}});
        let saved = choose_model(
            &config,
            &Value::Null,
            &mut &b"1\n1\ny\n"[..],
            &mut Vec::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(saved["model"]["default"], "test-chat");
        assert_eq!(saved["providers"], config["providers"]);
    }

    #[test]
    fn cancellation_never_returns_an_edit_or_prints_credentials() {
        let config = json!({"model":{"provider":"anthropic","api_key":"secret-input"}});
        let mut output = Vec::new();
        let result = choose_model(&config, &Value::Null, &mut &b"\n"[..], &mut output).unwrap();
        assert!(result.is_none());
        assert!(!String::from_utf8(output).unwrap().contains("secret-input"));
    }

    #[test]
    fn confirmation_and_compare_before_save() {
        let before = json!({"model":{"provider":"anthropic"},"display":{"bell":true}});
        let next = choose_model(
            &before,
            &Value::Null,
            &mut &b"1\n1\ny\n"[..],
            &mut Vec::new(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(next["model"]["provider"], "anthropic");
        assert!(next["model"]["default"].is_string());
        let mut changed = before.clone();
        changed["display"]["bell"] = json!(false);
        assert!(commit_choice(&mut changed, &before, next).is_err());
        assert_eq!(changed["display"]["bell"], false);
    }
}
