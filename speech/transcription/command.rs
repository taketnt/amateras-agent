use crate::speech::command_provider::{
    command_output_format, command_timeout, render_command_template,
};
use crate::utils::booleans::parse_bool;
use serde_json::Value;
use std::path::Path;
pub const COMMAND_STT_OUTPUT_FORMATS: &[&str] = &["txt", "json", "srt", "vtt"];
pub const BUILTIN_STT_PROVIDERS: &[&str] = &[
    "local",
    "local_command",
    "groq",
    "openai",
    "mistral",
    "xai",
    "elevenlabs",
    "deepinfra",
    "gemini",
];
pub struct CommandPlan {
    pub rendered: String,
    pub timeout_seconds: f64,
    pub output_path: std::path::PathBuf,
    pub normalize: bool,
}
pub fn read_command_stt_output(
    output: Option<&[u8]>,
    stdout: &str,
) -> Result<String, &'static str> {
    let content = String::from_utf8_lossy(output.unwrap_or_default());
    let content = content.strip_prefix('\u{feff}').unwrap_or(&content).trim();
    if !content.is_empty() {
        Ok(content.into())
    } else if !stdout.trim().is_empty() {
        Ok(stdout.trim().into())
    } else {
        Err("Command STT provider produced no output")
    }
}
pub fn enforce_prompt_length_limit<'a>(
    prompt: &'a str,
    provider: &str,
    chars_per_token: usize,
) -> &'a str {
    if !matches!(provider, "local" | "openai" | "groq" | "deepinfra") {
        return prompt;
    }
    let cap = 224usize.saturating_mul(chars_per_token);
    let skip = prompt.chars().count().saturating_sub(cap);
    &prompt[prompt
        .char_indices()
        .nth(skip)
        .map_or(prompt.len(), |(i, _)| i)..]
}
pub fn apply_overrides(hooks: &[Value], options: &mut Value) {
    if !options.is_object() {
        return;
    }
    for hook in hooks {
        for key in ["model", "language", "prompt"] {
            if hook[key].is_string() {
                options[key] = hook[key].clone()
            }
        }
    }
}
pub fn command_plan(
    cfg: &Value,
    prepared_input: &Path,
    output_dir: &Path,
    approved: bool,
) -> Result<CommandPlan, &'static str> {
    if !approved {
        return Err("Command provider not authorized");
    }
    let template = cfg["command"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("Missing command")?;
    let fmt = command_output_format(cfg, COMMAND_STT_OUTPUT_FORMATS, "txt");
    let output_path = output_dir.join(format!("transcript.{fmt}"));
    let rendered = render_command_template(
        template,
        &[
            (
                "input_path",
                prepared_input.to_str().ok_or("Invalid audio path")?,
            ),
            (
                "output_path",
                output_path.to_str().ok_or("Invalid output path")?,
            ),
            (
                "output_dir",
                output_dir.to_str().ok_or("Invalid output directory")?,
            ),
            ("format", fmt.as_str()),
            (
                "language",
                cfg["language"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("en"),
            ),
            ("model", cfg["model"].as_str().unwrap_or("")),
        ],
        cfg!(windows),
    )?;
    Ok(CommandPlan {
        rendered,
        timeout_seconds: command_timeout(cfg, 300.),
        output_path,
        normalize: parse_bool(&cfg["normalize"], false),
    })
}
