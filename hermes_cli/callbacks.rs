//! Interactive secret capture. Only metadata may leave the local prompt.
use super::cli_output::Terminal;
use serde_json::{json, Value};
use std::{
    io,
    sync::mpsc::{self, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

pub trait SecretUi {
    fn begin(
        &mut self,
        name: &str,
        prompt: &str,
        metadata: &Value,
        reply: Sender<String>,
        deadline: Instant,
    );
    fn ring_bell(&mut self, name: &str);
    fn clear_input(&mut self);
    fn invalidate(&mut self);
    fn finish(&mut self);
}

pub enum Input<'a> {
    Terminal(&'a mut dyn Terminal),
    App(&'a mut dyn SecretUi),
}

fn skipped(name: &str, reason: &str, message: &str) -> Value {
    json!({
        "success": true, "reason": reason, "stored_as": name, "validated": false,
        "skipped": true, "message": message
    })
}

fn capture(
    input: Input<'_>,
    name: &str,
    prompt: &str,
    metadata: &Value,
    timeout: Duration,
) -> Result<Option<String>, &'static str> {
    match input {
        Input::Terminal(terminal) => {
            let prompt = format!("{prompt} (hidden, ESC or empty Enter to skip): ");
            match terminal.masked(&prompt) {
                Ok(value) => Ok(Some(value)),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::UnexpectedEof | io::ErrorKind::Interrupted
                    ) =>
                {
                    Ok(Some(String::new()))
                }
                Err(_) => Err("Masked input unavailable."),
            }
        }
        Input::App(ui) => {
            let (reply, receiver) = mpsc::channel();
            let deadline = Instant::now() + timeout;
            ui.begin(name, prompt, metadata, reply, deadline);
            ui.ring_bell(name);
            ui.clear_input();
            ui.invalidate();
            let value = loop {
                let wait = deadline.saturating_duration_since(Instant::now());
                if wait.is_zero() {
                    break None;
                }
                match receiver.recv_timeout(wait.min(Duration::from_secs(1))) {
                    Ok(value) => break Some(value),
                    Err(RecvTimeoutError::Timeout) => ui.invalidate(),
                    Err(RecvTimeoutError::Disconnected) => break Some(String::new()),
                }
            };
            ui.finish();
            if value.is_none() {
                ui.clear_input();
            }
            ui.invalidate();
            Ok(value)
        }
    }
}

/// The local store must enforce its key denylist, locks and file permissions.
/// Its only successful return value is the validation flag, never the secret.
pub fn prompt_for_secret(
    input: Input<'_>,
    var_name: &str,
    prompt: &str,
    metadata: Option<&Value>,
    save_secure: impl FnOnce(&str, &str) -> io::Result<bool>,
) -> Result<Value, &'static str> {
    let mut bytes = var_name.bytes();
    if !bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        || !bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
        || var_name.starts_with("HERMES_")
    {
        return Err("Unsupported secret key.");
    }
    let empty = json!({});
    let value = capture(
        input,
        var_name,
        prompt,
        metadata.unwrap_or(&empty),
        Duration::from_secs(120),
    )?;
    let Some(value) = value else {
        return Ok(skipped(
            var_name,
            "timeout",
            "Secret setup timed out and was skipped.",
        ));
    };
    if value.is_empty() {
        return Ok(skipped(var_name, "cancelled", "Secret setup was skipped."));
    }
    let validated = save_secure(var_name, &value)
        .map_err(|_| "Local secret storage refused or unavailable.")?;
    Ok(json!({
        "success": true, "stored_as": var_name, "validated": validated, "skipped": false,
        "message": "Secret stored securely. The secret value was not exposed to the model."
    }))
}

#[cfg(test)]
mod tests {
    use super::super::secret_prompt::{Keyboard, MaskedTerminal};
    use super::*;

    #[test]
    fn result_and_terminal_do_not_include_secret_contents() {
        let mut terminal = MaskedTerminal {
            keys: "example-input\n".chars().map(Ok),
            output: Vec::new(),
            keyboard: Keyboard::Posix,
        };
        let result = prompt_for_secret(
            Input::Terminal(&mut terminal),
            "KEY",
            "Enter",
            None,
            |_, value| {
                assert_eq!(value, "example-input");
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(result["skipped"], false);
        assert!(!result.to_string().contains("example-input"));
        assert!(!String::from_utf8(terminal.output)
            .unwrap()
            .contains("example-input"));
    }

    #[test]
    fn timeout_resets_prompt_and_drops_the_draft() {
        #[derive(Default)]
        struct Ui(usize, bool);
        impl SecretUi for Ui {
            fn begin(&mut self, _: &str, _: &str, _: &Value, _: Sender<String>, _: Instant) {}
            fn ring_bell(&mut self, _: &str) {}
            fn clear_input(&mut self) {
                self.0 += 1;
            }
            fn invalidate(&mut self) {}
            fn finish(&mut self) {
                self.1 = true;
            }
        }
        let mut ui = Ui::default();
        assert!(
            capture(Input::App(&mut ui), "KEY", "", &Value::Null, Duration::ZERO)
                .unwrap()
                .is_none()
        );
        assert_eq!((ui.0, ui.1), (2, true));
    }
}
