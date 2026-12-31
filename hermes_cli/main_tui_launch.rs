//! Select a terminal frontend before dispatching ordinary CLI commands.
use super::main::{configured_tui, wants_tui_early};
use std::{
    env,
    io::IsTerminal,
    path::{Path, PathBuf},
    process::Command,
};

const BINARY: &str = if cfg!(windows) {
    "amateras-tui.exe"
} else {
    "amateras-tui"
};

enum Frontend<'a> {
    Cli(&'a [String]),
    Tui(&'a [String]),
    Chat(&'a [String]),
}

fn select(
    args: &[String],
    env_tui: bool,
    terminal: bool,
    configured: impl FnOnce() -> bool,
) -> Frontend<'_> {
    // Never interpret prompt text or option values as selectors.
    let mut tail = args;
    let mut cli = false;
    let mut tui = false;
    let mut chat = false;
    while let Some((word, rest)) = tail.split_first() {
        match word.as_str() {
            "--cli" => cli = true,
            "--tui" => tui = true,
            "chat" if !chat => chat = true,
            _ => break,
        }
        tail = rest;
    }
    // The early preference may be set in an inherited environment.
    // Final dispatch still requires a terminal unless --tui was explicit.
    if (tui || tail.is_empty())
        && wants_tui_early(cli, tui || env_tui, terminal, configured)
        && (terminal || tui)
    {
        return Frontend::Tui(tail);
    }
    // Preserve the chat verb when stripping selectors on either side of it.
    if chat && (cli || tui) {
        return Frontend::Chat(tail);
    }
    Frontend::Cli(if cli { tail } else { args })
}

fn executable(current: &Path, paths: impl Iterator<Item = PathBuf>) -> Result<PathBuf, String> {
    let directories = current
        .parent()
        .into_iter()
        .map(Path::to_owned)
        .chain(paths.filter(|dir| dir.is_absolute()));
    for dir in directories {
        let path = dir.join(BINARY);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return Err("amateras-tui の実行ファイルを確認できません。".into()),
            Ok(_) => {}
        }
        let resolved = path
            .canonicalize()
            .map_err(|_| "amateras-tui のリンク先を確認できません。")?;
        #[cfg(unix)]
        let same_file = {
            use std::os::unix::fs::MetadataExt;
            let identity = |p: &Path| p.metadata().map(|m| (m.dev(), m.ino())).ok();
            identity(&resolved) == identity(current)
        };
        #[cfg(not(unix))]
        let same_file = resolved == current;
        if !resolved.is_file() || same_file {
            return Err("amateras-tui の配置またはリンク先を確認してください。".into());
        }
        return Ok(resolved);
    }
    Err("amateras-tui が見つかりません。amateras と同じディレクトリか PATH にインストールしてください。".into())
}

fn launch(args: &[String], terminal: bool) -> Result<(), String> {
    if !terminal && !matches!(args,[s] if matches!(s.as_str(),"--help"|"-h")) {
        return Err("TUI には対話端末が必要です。標準入力と標準出力を確認してください。".into());
    }
    let current = env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|_| "amateras の場所を確認できません。")?;
    let paths = env::var_os("PATH").unwrap_or_default();
    let mut command = Command::new(executable(&current, env::split_paths(&paths))?);
    command.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = command.exec();
    }
    #[cfg(not(unix))]
    if let Ok(status) = command.status() {
        std::process::exit(status.code().unwrap_or(1))
    }
    Err("amateras-tui を起動できません。実行権限とファイル形式を確認してください。".into())
}

pub fn dispatch(
    args: &[String],
    run: impl FnOnce(&[String]) -> Result<(), String>,
) -> Result<(), String> {
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    match select(
        args,
        env::var_os("HERMES_TUI").is_some_and(|v| v == "1"),
        terminal,
        configured_tui,
    ) {
        Frontend::Cli(words) => {
            if words.is_empty() {
                run(&["--help".into()])
            } else {
                run(words)
            }
        }
        Frontend::Chat(words) => {
            let mut cli = vec!["chat".into()];
            cli.extend_from_slice(words);
            run(&cli)
        }
        Frontend::Tui(words) => launch(words, terminal),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn selectors_and_environment_precede_only_interactive_defaults() {
        for cli in [false, true] {
            for explicit in [false, true] {
                for env in [false, true] {
                    for tty in [false, true] {
                        for configured in [false, true] {
                            let mut words = Vec::new();
                            if explicit {
                                words.push("--tui".into())
                            }
                            if cli {
                                words.push("--cli".into())
                            }
                            let selected = select(&words, env, tty, || {
                                assert!(!cli && !explicit && !env && tty);
                                configured
                            });
                            assert_eq!(
                                matches!(selected, Frontend::Tui(_)),
                                !cli && (explicit || (tty && (env || configured)))
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn gateway_attach_queries_and_cli_commands_never_reenter_tui() {
        for words in [
            &["gateway", "attach", "--json"][..],
            &["-q", "--tui"],
            &["chat", "--session", "id", "--tui"],
            &["chat", "hello"],
            &["--version"],
            &["--help"],
        ] {
            let args = args(words);
            assert!(matches!(select(&args,true,true,||panic!()),Frontend::Cli(tail) if tail==args));
        }
        let words = args(&["--cli", "chat", "--tui", "hello"]);
        assert!(
            matches!(select(&words,true,true,||panic!()),Frontend::Chat(tail) if tail==["hello"])
        );
    }

    #[test]
    fn explicit_launch_forwards_only_the_tui_arguments() {
        for words in [
            &["--tui", "--gateway", "hermes"][..],
            &["chat", "--tui", "--gateway", "hermes"],
        ] {
            assert!(
                matches!(select(&args(words),false,true,||panic!()),Frontend::Tui(tail) if tail==["--gateway","hermes"])
            );
        }
    }
}
