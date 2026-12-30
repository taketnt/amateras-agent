//! Parse arguments following "amateras slack".
use super::super::{
    commands::COMMAND_REGISTRY,
    commands_platforms::{slack_app_manifest, SLACK_REQUEST_URL},
    slack_cli::{slack_manifest_command, ManifestOptions, MessagingExperience, WriteTarget},
};
use std::io::{self, Write};

pub const HELP: &str = "\
Usage: amateras slack manifest [options]

Generate a Slack app manifest with native gateway slash commands.
  --write [PATH]                 Write to PATH or $AMATERAS_HOME/slack-manifest.json
  --name NAME                    Bot display name (default Amateras)
  --description TEXT             Bot description
  --long-description TEXT        App description (175 to 4000 characters)
  --long-description-file PATH   Read a UTF-8 app description from PATH
  --slashes-only                 Print the slash commands array
  --no-assistant                 Disable Assistant mode, use flat direct messages
  --agent-view                   Use Agent messaging. This change is irreversible
                                 after applying the manifest in Slack.
  -h, --help                     Show this help
";

fn value_arg(arg: &str) -> bool {
    let Some(raw) = arg.strip_prefix('-') else {
        return true;
    };
    if raw.is_empty() || arg.contains(' ') {
        return true;
    }
    let digits = |s: &str| {
        s.chars()
            .all(|c| super::super::input_sanitize::decimal(c).is_some())
    };
    raw.split_once('.').map_or_else(
        || digits(raw),
        |(whole, fraction)| digits(whole) && !fraction.is_empty() && digits(fraction),
    )
}

/// None selects the help text. Each flag accepts both --key=value and --key value.
pub fn build_slack_parser(args: &[String]) -> Result<Option<ManifestOptions>, String> {
    let Some((sub, rest)) = args.split_first() else {
        return Ok(None);
    };
    match sub.as_str() {
        "-h" | "--help" => return Ok(None),
        "manifest" => {}
        _ => return Err(format!("unknown Slack subcommand {sub}")),
    }
    let mut parsed = ManifestOptions::default();
    let mut args = rest.iter().map(String::as_str).peekable();
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        match flag {
            "--write" => {
                let value = inline.or_else(|| args.next_if(|s| value_arg(s)));
                parsed.write =
                    value.map_or(WriteTarget::DefaultFile, |s| WriteTarget::Path(s.into()));
            }
            "--name" | "--description" | "--long-description" | "--long-description-file" => {
                let value = inline
                    .or_else(|| args.next_if(|s| value_arg(s)))
                    .ok_or_else(|| format!("{flag} requires a value"))?
                    .to_owned();
                match flag {
                    "--name" => parsed.name = Some(value),
                    "--description" => parsed.description = Some(value),
                    "--long-description" => parsed.long_description = Some(value),
                    _ => parsed.long_description_file = Some(value),
                }
                if parsed.long_description.is_some() && parsed.long_description_file.is_some() {
                    return Err(
                        "--long-description and --long-description-file are mutually exclusive"
                            .into(),
                    );
                }
            }
            _ if inline.is_some() => return Err(format!("unexpected argument {arg}")),
            "--help" | "-h" => return Ok(None),
            "--slashes-only" => parsed.slashes_only = true,
            "--agent-view" | "--no-assistant" => {
                let mode = if flag == "--agent-view" {
                    MessagingExperience::Agent
                } else {
                    MessagingExperience::None
                };
                if parsed.messaging_experience != MessagingExperience::Assistant
                    && parsed.messaging_experience != mode
                {
                    return Err("--agent-view and --no-assistant are mutually exclusive".into());
                }
                parsed.messaging_experience = mode;
            }
            _ => return Err(format!("unexpected argument {arg}")),
        }
    }
    Ok(Some(parsed))
}

pub fn run(args: &[String]) -> Result<(), String> {
    let prefix = |err: String| format!("amateras slack manifest: {err}");
    let mut stdout = io::stdout().lock();
    let Some(parsed) = build_slack_parser(args).map_err(prefix)? else {
        return stdout.write_all(HELP.as_bytes()).map_err(|e| e.to_string());
    };
    let manifest = slack_app_manifest(COMMAND_REGISTRY, &[], &[], SLACK_REQUEST_URL);
    let slashes = manifest["features"]["slash_commands"]
        .as_array()
        .ok_or("invalid Slack manifest")?;
    slack_manifest_command(&parsed, slashes, &mut stdout, &mut io::stderr().lock()).map_err(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_defaults_and_exclusive_options() {
        let parse = |flags: &[&str]| {
            let mut args = vec!["manifest".to_owned()];
            args.extend(flags.iter().map(|s| s.to_string()));
            build_slack_parser(&args)
        };
        assert_eq!(parse(&[]).unwrap(), Some(ManifestOptions::default()));
        let args = parse(&["--write", "--name=bot", "--slashes-only", "--agent-view"])
            .unwrap()
            .unwrap();
        assert_eq!(args.name.as_deref(), Some("bot"));
        assert_eq!(args.write, WriteTarget::DefaultFile);
        assert_eq!(args.messaging_experience, MessagingExperience::Agent);
        assert!(args.slashes_only);
        let args = parse(&[
            "--write",
            "app.json",
            "--no-assistant",
            "--description",
            "short",
            "--long-description-file=doc",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(args.write, WriteTarget::Path("app.json".into()));
        assert_eq!(args.description.as_deref(), Some("short"));
        assert_eq!(args.long_description_file.as_deref(), Some("doc"));
        assert_eq!(args.messaging_experience, MessagingExperience::None);
        assert!(parse(&["--agent-view", "--no-assistant"]).is_err());
        assert!(parse(&["--long-description=text", "--long-description-file=doc"]).is_err());
        assert!(parse(&["--name", "--write"]).is_err());
        assert_eq!(
            parse(&["--name", "-.5"]).unwrap().unwrap().name.as_deref(),
            Some("-.5")
        );
    }
}
