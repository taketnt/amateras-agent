pub fn homebrew_dirs(os: &str) -> &'static [&'static str] {
    if os == "darwin" {
        &["/opt/homebrew/bin", "/usr/local/bin"]
    } else {
        &[]
    }
}
pub fn user_local_bin(os: &str) -> &'static [&'static str] {
    if os == "win32" {
        &["%USERPROFILE%/.local/bin"]
    } else {
        &["~/.local/bin"]
    }
}
pub fn rust_tool_dirs(os: &str) -> &'static [&'static str] {
    if os == "win32" {
        &["%USERPROFILE%/.cargo/bin"]
    } else {
        &["~/.cargo/bin"]
    }
}
pub fn node_tool_dirs(os: &str) -> &'static [&'static str] {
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
pub fn amateras_vendored_dirs(os: &str) -> &'static [&'static str] {
    if os == "win32" {
        &["%USERPROFILE%/.amateras/bin"]
    } else {
        &["~/.amateras/bin"]
    }
}
pub fn machine_marker_files(os: &str) -> &'static [&'static str] {
    match os {
        "win32" => &["%LOCALAPPDATA%/Amateras/.machine"],
        "darwin" => &["~/Library/Application Support/Amateras/.machine"],
        _ => &[
            "$XDG_STATE_HOME/amateras/.machine",
            "~/.local/state/amateras/.machine",
        ],
    }
}
pub fn amateras_home_globs(os: &str) -> &'static [&'static str] {
    if os == "win32" {
        &["%LOCALAPPDATA%/amateras*", "%USERPROFILE%/.amateras"]
    } else {
        &["~/.amateras*"]
    }
}
pub fn gateway_service_definition_globs(os: &str) -> &'static [&'static str] {
    match os {
        "win32" => &["%APPDATA%/Microsoft/Windows/Start Menu/Programs/Startup/Amateras_Gateway*"],
        "darwin" => &["~/Library/LaunchAgents/ai.amateras.gateway*.plist"],
        _ => &[
            "$XDG_CONFIG_HOME/systemd/user/amateras-gateway*.service",
            "~/.config/systemd/user/amateras-gateway*.service",
        ],
    }
}
pub fn system_gateway_service_definition_globs(os: &str) -> &'static [&'static str] {
    if matches!(os, "win32" | "darwin") {
        &[]
    } else {
        &["/etc/systemd/system/amateras-gateway*.service"]
    }
}
pub fn mac_privacy_protected_dirs(os: &str) -> &'static [&'static str] {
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
pub fn windows_user_program_dirs(os: &str) -> &'static [&'static str] {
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
pub fn visual_studio_installer_dirs(os: &str) -> &'static [&'static str] {
    if os == "win32" {
        &["%ProgramFiles(x86)%/Microsoft Visual Studio/Installer"]
    } else {
        &[]
    }
}
pub fn mac_application_dirs(os: &str) -> &'static [&'static str] {
    if os == "darwin" {
        &["/Applications", "~/Applications"]
    } else {
        &[]
    }
}
pub fn flatpak_export_dirs(os: &str) -> &'static [&'static str] {
    if os.starts_with("linux") {
        &[
            "/var/lib/flatpak/exports/bin",
            "~/.local/share/flatpak/exports/bin",
        ]
    } else {
        &[]
    }
}
pub fn snap_bin_dirs(os: &str) -> &'static [&'static str] {
    if os.starts_with("linux") {
        &["/snap/bin"]
    } else {
        &[]
    }
}
