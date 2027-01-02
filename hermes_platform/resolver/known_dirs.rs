//! Directories where tools install outside PATH, grouped by the ecosystem that owns them.
/// `sys.platform` of this build: each table is empty on an OS where its ecosystem does not install.
const fn platform() -> &'static str {
    if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        std::env::consts::OS
    }
}
pub fn homebrew_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "darwin" {
        &["/opt/homebrew/bin", "/usr/local/bin"]
    } else {
        &[]
    }
}
pub fn user_local_bin() -> &'static [&'static str] {
    let os = platform();
    if os == "win32" {
        &["%USERPROFILE%/.local/bin"]
    } else {
        &["~/.local/bin"]
    }
}
pub fn rust_tool_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "win32" {
        &["%USERPROFILE%/.cargo/bin"]
    } else {
        &["~/.cargo/bin"]
    }
}
pub fn node_tool_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "win32" {
        &[
            "%APPDATA%/npm",
            "%USERPROFILE%/.bun/bin",
            "%LOCALAPPDATA%/Volta/bin",
        ]
    } else {
        &["~/.npm-global/bin", "~/.bun/bin", "~/.volta/bin"]
    }
}
pub fn amateras_vendored_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "win32" {
        &["%USERPROFILE%/.amateras/bin"]
    } else {
        &["~/.amateras/bin"]
    }
}
pub fn machine_marker_files() -> &'static [&'static str] {
    let os = platform();
    match os {
        "win32" => &[
            "%LOCALAPPDATA%/Amateras/.machine",
            "%LOCALAPPDATA%/Packages/Amateras*_*/LocalCache/Local/Amateras/.machine",
        ],
        "darwin" => &["~/Library/Application Support/Amateras/.machine"],
        _ => &[
            "$XDG_STATE_HOME/amateras/.machine",
            "~/.local/state/amateras/.machine",
        ],
    }
}
pub fn amateras_home_globs() -> &'static [&'static str] {
    let os = platform();
    if os == "win32" {
        &[
            "%LOCALAPPDATA%/amateras*",
            "%USERPROFILE%/.amateras",
            "%LOCALAPPDATA%/Packages/Amateras*_*/LocalCache/Local/amateras*",
        ]
    } else {
        &["~/.amateras*"]
    }
}
pub fn gateway_service_definition_globs() -> &'static [&'static str] {
    let os = platform();
    match os {
        "win32" => &["%APPDATA%/Microsoft/Windows/Start Menu/Programs/Startup/Amateras_Gateway*"],
        "darwin" => &["~/Library/LaunchAgents/ai.amateras.gateway*.plist"],
        _ => &[
            "$XDG_CONFIG_HOME/systemd/user/amateras-gateway*.service",
            "~/.config/systemd/user/amateras-gateway*.service",
        ],
    }
}
pub fn system_gateway_service_definition_globs() -> &'static [&'static str] {
    let os = platform();
    if matches!(os, "win32" | "darwin") {
        &[]
    } else {
        &["/etc/systemd/system/amateras-gateway*.service"]
    }
}
pub fn mac_privacy_protected_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "darwin" {
        &[
            "~/Documents",
            "~/Desktop",
            "~/Downloads",
            "~/Library/Mobile Documents",
        ]
    } else {
        &[]
    }
}
pub fn windows_user_program_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "win32" {
        &[
            "%LOCALAPPDATA%/Programs",
            "%USERPROFILE%/scoop/shims",
            "%LOCALAPPDATA%/Microsoft/WinGet/Links",
        ]
    } else {
        &[]
    }
}
pub fn visual_studio_installer_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "win32" {
        &["%ProgramFiles(x86)%/Microsoft Visual Studio/Installer"]
    } else {
        &[]
    }
}
pub fn mac_application_dirs() -> &'static [&'static str] {
    let os = platform();
    if os == "darwin" {
        &["/Applications", "~/Applications"]
    } else {
        &[]
    }
}
pub fn flatpak_export_dirs() -> &'static [&'static str] {
    let os = platform();
    if os.starts_with("linux") {
        &[
            "/var/lib/flatpak/exports/bin",
            "~/.local/share/flatpak/exports/bin",
        ]
    } else {
        &[]
    }
}
pub fn snap_bin_dirs() -> &'static [&'static str] {
    let os = platform();
    if os.starts_with("linux") {
        &["/snap/bin"]
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_follow_this_build_platform() {
        let mac = cfg!(target_os = "macos");
        let linux = cfg!(target_os = "linux");
        assert_eq!(homebrew_dirs().is_empty(), !mac);
        assert_eq!(mac_application_dirs().is_empty(), !mac);
        assert_eq!(mac_privacy_protected_dirs().is_empty(), !mac);
        assert_eq!(flatpak_export_dirs().is_empty(), !linux);
        assert_eq!(snap_bin_dirs().is_empty(), !linux);
        assert_eq!(windows_user_program_dirs().is_empty(), !cfg!(windows));
        assert_eq!(
            system_gateway_service_definition_globs().is_empty(),
            cfg!(windows) || mac
        );
        if cfg!(windows) {
            assert_eq!(machine_marker_files().len(), 2);
            assert_eq!(amateras_home_globs().len(), 3);
        } else {
            assert_eq!(user_local_bin(), ["~/.local/bin"]);
            assert_eq!(amateras_home_globs(), ["~/.amateras*"]);
        }
    }
}
