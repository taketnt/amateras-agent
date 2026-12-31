//! Text-only local single query. The provider reads a single JSON reply on stdin.
use super::{
    oneshot,
    turn_exit::{turn_exit_code, CredentialFlags},
};
use crate::{
    agent::session_persistence::Session, amateras_constants::state_db, native::stdio::Stdio, Agent,
    Provider,
};
use serde_json::{json, Value};
use std::path::Path;

pub fn single_query_exit_code(result: &Value, worker: bool, flags: CredentialFlags) -> i32 {
    turn_exit_code(result, worker, flags)
}

#[derive(Default)]
struct Options<'a> {
    prompt: &'a str,
    session: Option<&'a str>,
    quiet: bool,
    usage: Option<&'a Path>,
}

fn parse<'a>(words: &[&'a str]) -> Result<Options<'a>, &'static str> {
    let mut args = words.iter().copied();
    let mut options = Options::default();
    while let Some(word) = args.next() {
        match word {
            "--quiet" => options.quiet = true,
            "--oneshot" => (),
            "--session" if options.session.is_none() => {
                options.session = Some(
                    args.next()
                        .filter(|s| !s.trim().is_empty() && !s.starts_with('-'))
                        .ok_or("missing session ID")?,
                );
            }
            "--usage-file" if options.usage.is_none() => {
                let file = args
                    .next()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or("missing usage file")?;
                options.usage = Some(Path::new(file));
            }
            "--" if options.prompt.is_empty() => {
                options.prompt = args.next().ok_or("missing query")?;
                if args.next().is_some() {
                    return Err("expected one query");
                }
            }
            value
                if !value.starts_with('-')
                    && options.prompt.is_empty()
                    && !value.trim().is_empty() =>
            {
                options.prompt = value;
            }
            _ => {
                return Err(
                    "expected -q PROMPT [--session ID] [--quiet] [--oneshot] [--usage-file PATH]",
                )
            }
        }
    }
    if options.prompt.trim().is_empty() {
        return Err("missing query");
    }
    Ok(options)
}

struct OneReply<'a, P> {
    provider: &'a mut P,
    calls: usize,
    partial: bool,
}

impl<P: Provider> Provider for OneReply<'_, P> {
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        self.complete_interruptible(
            history,
            &crate::agent::interrupt_control::InterruptControl::default(),
        )
    }
    fn complete_interruptible(
        &mut self,
        history: &[Value],
        control: &crate::agent::interrupt_control::InterruptControl,
    ) -> Result<Value, String> {
        if self.calls != 0 {
            return Err("single query already answered".into());
        }
        self.calls += 1;
        let msg = self.provider.answer_only_interruptible(history, control)?;
        if !msg["tool_calls"].is_null() && !msg["tool_calls"].as_array().is_some_and(Vec::is_empty)
            || !msg["function_call"].is_null()
            || matches!(
                msg["finish_reason"].as_str(),
                Some("tool_calls" | "function_call")
            )
        {
            return Err("single query does not permit tools".into());
        }
        self.partial = matches!(msg["finish_reason"].as_str(), Some("length" | "incomplete"));
        Ok(msg)
    }
}

fn query(options: &Options<'_>, provider: &mut impl Provider) -> Result<String, String> {
    if let Some(id) = options.session {
        let limit = match std::env::var("AMATERAS_MAX_RESUME_MESSAGES") {
            Ok(s) => s
                .parse::<usize>()
                .map_err(|_| "invalid AMATERAS_MAX_RESUME_MESSAGES")?,
            Err(std::env::VarError::NotPresent) => 10_000,
            Err(_) => return Err("invalid AMATERAS_MAX_RESUME_MESSAGES".into()),
        };
        Session::open_with_limit(&state_db(true)?, id, true, limit)?.turn(
            options.prompt,
            provider,
            1,
        )
    } else {
        Agent::default().turn(options.prompt, provider, 1)
    }
}

pub fn run(words: &[&str]) -> Result<String, (i32, String)> {
    let options = parse(words).map_err(|e| (2, e.to_string()))?;
    let mut stdio = Stdio::terminal(options.quiet);
    let mut provider = OneReply {
        provider: &mut stdio,
        calls: 0,
        partial: false,
    };
    let outcome = query(&options, &mut provider);
    let response = outcome.as_ref().ok().map(String::as_str);
    let result = json!({
        "completed":outcome.is_ok() && !provider.partial,
        "failed":outcome.is_err(), "partial":provider.partial,
        "interrupted":outcome.as_ref().err().is_some_and(|e| e=="turn interrupted"),
        "api_calls":provider.calls, "session_id":options.session, "provider":"stdio",
    });
    let code = oneshot::oneshot_exit_code(response, &result);
    if let Some(path) = options.usage {
        if oneshot::write_usage_file(
            path,
            &result,
            outcome.as_ref().err().map(|_| "local query failed"),
        )
        .is_err()
        {
            eprintln!("unable to write usage file");
        }
    }
    let answer = outcome.map_err(|e| (code, e))?;
    if code != 0 {
        return Err((
            code,
            if answer.is_empty() {
                "empty reply".into()
            } else {
                answer
            },
        ));
    }
    Ok(if options.quiet {
        answer
    } else {
        json!({"answer":answer}).to_string()
    })
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_KANBAN_GOAL_MODE", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_RUN_ID", InputType::Text, None),
        Input::new("AMATERAS_KANBAN_TASK", InputType::Text, None),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(Value);
    impl Provider for Fake {
        fn complete(&mut self, _: &[Value]) -> Result<Value, String> {
            panic!("must use answer_only")
        }
        fn answer_only(&mut self, _: &[Value]) -> Result<Value, String> {
            Ok(self.0.clone())
        }
    }

    #[test]
    fn text_only_one_reply() {
        let opts = parse(&["hello", "--quiet"]).unwrap();
        let mut fake = Fake(json!({"role":"assistant","content":"ok"}));
        let mut provider = OneReply {
            provider: &mut fake,
            calls: 0,
            partial: false,
        };
        assert_eq!(query(&opts, &mut provider).unwrap(), "ok");
        assert!(provider.complete(&[]).is_err());
        assert_eq!(provider.calls, 1);
    }

    #[test]
    fn refuse_tools_or_provider_switch() {
        assert!(parse(&["hello", "--provider", "other"]).is_err());
        let mut fake = Fake(json!({"role":"assistant","tool_calls":[{}]}));
        let mut provider = OneReply {
            provider: &mut fake,
            calls: 0,
            partial: false,
        };
        assert!(provider.complete(&[]).is_err());
    }
}
