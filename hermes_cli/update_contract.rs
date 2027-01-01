//! Local update admission. A refusal never starts a package manager or downloads an image.
use serde_json::{json, Value};
use std::{fs, path::Path};

#[derive(Debug, PartialEq, Eq)]
pub struct UpdateRefusal {
    pub code: String,
    pub message: String,
    pub update_command: String,
}

pub fn is_commit_build(root: &Path) -> bool {
    fs::read_to_string(root.join("install-stamp.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .is_some_and(|stamp| stamp["source"] == "commit-build")
}

#[derive(Default)]
pub struct Install<'a> {
    pub image_manager: Option<Result<&'a str, &'a str>>,
    pub steward: Option<&'a str>,
    pub termux: bool,
    pub method: Option<&'a str>,
    pub launcher_environment: bool,
}

pub fn evaluate_update_admission(
    root: &Path,
    install: &Install<'_>,
    command: impl Fn(&str) -> String,
) -> Option<UpdateRefusal> {
    let refuse = |code: &str, message: &str, update_command: String| {
        Some(UpdateRefusal {
            code: code.into(),
            message: message.into(),
            update_command,
        })
    };
    if is_commit_build(root) {
        return refuse(
            "commit-build",
            "Request a new build from the distributor.",
            String::new(),
        );
    }
    if let Some(image) = install.image_manager {
        return match image {
            Ok(manager) => refuse(
                "image-marker",
                "Replace the managed image.",
                command(manager),
            ),
            Err(_) => refuse(
                "image-marker-invalid",
                "Image provenance is invalid. Replace the image.",
                command("docker"),
            ),
        };
    }
    match install.steward {
        None if install.termux => {
            return refuse(
                "apt-termux",
                "Use the Termux package manager.",
                command("apt"),
            )
        }
        Some("desktop-app") => {
            return refuse(
                "desktop-app",
                "Use the desktop application to update.",
                String::new(),
            )
        }
        Some(owner) if owner != "unknown" => {
            let method = if owner == "apt-termux" { "apt" } else { owner };
            return refuse(owner, "Use the installation manager.", command(method));
        }
        _ => (),
    }
    if let Some(method) = install.method {
        if matches!(method, "docker" | "apt" | "nix") || method.starts_with("nix-") {
            let code = if method.starts_with("nix-") {
                "nix"
            } else {
                method
            };
            return refuse(
                code,
                "Update through the package or image manager.",
                command(method),
            );
        }
    }
    install.launcher_environment.then(|| UpdateRefusal {
        code: "launcher-environment".into(),
        message: "Update Amateras outside the launcher-managed environment.".into(),
        update_command: String::new(),
    })
}

pub fn record_refusal_receipt(
    refusal: &UpdateRefusal,
    record: impl FnOnce(Value) -> std::io::Result<()>,
) {
    let detail = if refusal.update_command.is_empty() {
        &refusal.message
    } else {
        &refusal.update_command
    };
    let _ = record(json!({
        "status":"refused","stop_reason":refusal.code,
        "steps":[{"step":"admission","ok":false,"detail":detail}]
    }));
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    UpdateRefusal {
        code,
        message,
        update_command,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_image_precedes_steward_and_launcher() {
        let mut state = Install {
            image_manager: Some(Err("unreadable")),
            steward: Some("desktop-app"),
            launcher_environment: true,
            ..Default::default()
        };
        let root = Path::new("absent-test-install");
        let refusal = evaluate_update_admission(root, &state, str::to_owned).unwrap();
        assert_eq!(refusal.code, "image-marker-invalid");
        assert_eq!(refusal.update_command, "docker");
        state.image_manager = None;
        assert_eq!(
            evaluate_update_admission(root, &state, str::to_owned)
                .unwrap()
                .code,
            "desktop-app"
        );
        state.steward = None;
        assert_eq!(
            evaluate_update_admission(root, &state, str::to_owned)
                .unwrap()
                .code,
            "launcher-environment"
        );
        state.launcher_environment = false;
        assert!(evaluate_update_admission(root, &state, str::to_owned).is_none());
    }
}
