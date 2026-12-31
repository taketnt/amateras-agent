//! Read-only executable selection. Nothing is provisioned, started or downloaded.
use serde_json::Value;
use std::path::{Path, PathBuf};

pub const BAKED_EXECUTABLE_FILE: &str = "/etc/amateras/chromium-executable-path";

pub trait Runtime {
    fn installed_chromium(&self) -> Option<PathBuf>;
    fn target_unsupported(&self) -> bool;
    fn locate_command(&self, command: &str) -> Option<PathBuf>;
    fn termux(&self) -> bool {
        crate::amateras_platform::host::runtime::is_termux()
    }
    fn marker(&self) -> Option<&Path> {
        (!cfg!(windows)).then(|| Path::new(BAKED_EXECUTABLE_FILE))
    }
}

pub fn configured_executable(config: &Value, home: &Path) -> Option<PathBuf> {
    let value = config["browser"]["executable_path"].as_str()?.trim();
    match value {
        "" => None,
        "~" => Some(home.to_owned()),
        _ => match value
            .strip_prefix("~/")
            .or_else(|| value.strip_prefix("~\\"))
        {
            Some(rest) => Some(home.join(rest.trim_start_matches(['/', '\\']))),
            None => Some(value.into()),
        },
    }
}

pub fn baked_marker_present(host: &impl Runtime) -> bool {
    host.marker().is_some_and(Path::exists)
}

fn baked_executable(host: &impl Runtime) -> Option<PathBuf> {
    let text = std::fs::read_to_string(host.marker()?).ok()?;
    let path = Path::new(text.trim_start_matches('\u{feff}').trim());
    (path.is_absolute() && path.is_file()).then(|| path.to_owned())
}

pub fn chromium_executable(
    config: &Value,
    home: &Path,
    host: &impl Runtime,
    allow_override: bool,
) -> Option<PathBuf> {
    if allow_override {
        if let Some(path) = configured_executable(config, home) {
            return Some(path);
        }
    }
    host.installed_chromium()
        .or_else(|| baked_executable(host))
        .or_else(|| {
            if !host.target_unsupported() {
                return None;
            }
            ["chromium", "chromium-browser"]
                .into_iter()
                .find_map(|name| host.locate_command(name))
        })
}

pub fn chromium_missing_hint(config: &Value, home: &Path, host: &impl Runtime) -> String {
    if let Some(path) = configured_executable(config, home) {
        return format!(
            "Check browser.executable_path ({}) or clear this override.",
            path.display()
        );
    }
    if host.termux() {
        return "Install Chromium from Termux x11-repo or set browser.executable_path.".into();
    }
    if baked_marker_present(host) {
        return "Image Chromium is missing. Check mounts covering its tool store and recreate the container.".into();
    }
    if host.target_unsupported() {
        return "Install the distribution's Chromium package or set browser.executable_path."
            .into();
    }
    "Chromium is not installed. Configure browser.executable_path.".into()
}

crate::hermes_cli::config::readers! {
    LoadConfigReadonly {
        browser_executable_path ["browser", "executable_path"] => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Host(bool);
    impl Runtime for Host {
        fn installed_chromium(&self) -> Option<PathBuf> {
            None
        }
        fn marker(&self) -> Option<&Path> {
            None
        }
        fn target_unsupported(&self) -> bool {
            self.0
        }
        fn locate_command(&self, name: &str) -> Option<PathBuf> {
            assert!(self.0);
            (name == "chromium-browser").then(|| name.into())
        }
    }

    #[test]
    fn override_wins_and_system_search_is_target_specific() {
        let home = Path::new("local");
        let cfg = json!({"browser":{"executable_path":" ~/browser "}});
        assert_eq!(
            chromium_executable(&cfg, home, &Host(true), true),
            Some(home.join("browser"))
        );
        assert_eq!(chromium_executable(&cfg, home, &Host(false), false), None);
        assert_eq!(
            chromium_executable(&cfg, home, &Host(true), false),
            Some("chromium-browser".into())
        );
    }
}
