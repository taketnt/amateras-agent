//! Identify simple macOS open requests. Window-management actions require separate host consent.
use crate::approval::detection::shell_tokens::shell_tokens_with_spans;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenRequest {
    pub application: Option<String>,
    pub file: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaiseStep {
    Activate,
    SetFront,
    Reopen,
    RestoreWindow,
    Report,
}
impl OpenRequest {
    pub fn raise_plan(&self) -> &'static [RaiseStep] {
        use RaiseStep::*;
        &[Activate, SetFront, Reopen, RestoreWindow, Activate, Report]
    }
}
pub fn transform_macos_open_command(command: &str, system: &str) -> Option<OpenRequest> {
    if system != "Darwin"
        || command.contains([
            '\n', '\r', '\0', '$', '\x60', ';', '|', '&', '<', '>', '(', ')',
        ])
    {
        return None;
    }
    let words = shell_tokens_with_spans(command, 0).ok()?;
    if !command.get(words.last()?.end..)?.trim().is_empty() {
        return None;
    }
    let values = words.iter().map(|w| w.value.as_str()).collect::<Vec<_>>();
    let (app, file) = match values.as_slice() {
        ["open", file] => (None, *file),
        ["open", "-a", app, file] if !app.trim().is_empty() && !app.starts_with('-') => {
            (Some((*app).to_owned()), *file)
        }
        _ => return None,
    };
    if file.is_empty() || file.starts_with('-') || file.contains("://") {
        return None;
    }
    Some(OpenRequest {
        application: app,
        file: file.to_owned(),
    })
}
