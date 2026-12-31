use super::profiles::{get_profile_dir, valid_id};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileState {
    Absent,
    Live,
    Shell,
    Retired,
    DeleteIncomplete,
    RetiredShell,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeLayout {
    home: PathBuf,
    root: PathBuf,
}

impl HomeLayout {
    pub fn active() -> Result<Self, String> {
        crate::amateras_constants::get_amateras_home().map(Self::for_home)
    }

    pub fn for_home(home: PathBuf) -> Self {
        let root = home
            .parent()
            .filter(|p| p.ends_with("profiles"))
            .filter(|_| {
                home.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(valid_id)
            })
            .and_then(Path::parent)
            .unwrap_or(&home)
            .to_owned();
        Self { home, root }
    }

    pub fn for_profile(root: &Path, name: &str) -> Result<Self, String> {
        Ok(Self {
            home: get_profile_dir(root, name)?,
            root: root.to_owned(),
        })
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn root_home(&self) -> &Path {
        &self.root
    }

    pub fn profiles_dir(&self) -> PathBuf {
        self.root.join("profiles")
    }

    pub fn profile_name(&self) -> Option<&str> {
        if self.home == self.root {
            None
        } else {
            self.home.file_name()?.to_str()
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.home.join("config.yaml")
    }

    pub fn env_file(&self) -> PathBuf {
        self.home.join(".env")
    }

    pub fn op_env_file(&self) -> PathBuf {
        self.home.join(".op.env")
    }

    pub fn auth_file(&self) -> PathBuf {
        self.home.join("auth.json")
    }

    pub fn soul_file(&self) -> PathBuf {
        self.home.join("SOUL.md")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.home.join("backups")
    }

    pub fn vault_dir(&self) -> PathBuf {
        self.home.join("vault")
    }

    pub fn mcp_tokens_dir(&self) -> PathBuf {
        self.home.join("mcp-tokens")
    }

    pub fn state_db(&self) -> PathBuf {
        self.home.join("state.db")
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.home.join("sessions")
    }

    pub fn memories_dir(&self) -> PathBuf {
        self.home.join("memories")
    }

    pub fn skills_dir(&self) -> PathBuf {
        self.home.join("skills")
    }

    pub fn plugins_dir(&self) -> PathBuf {
        self.home.join("plugins")
    }

    pub fn skins_dir(&self) -> PathBuf {
        self.home.join("skins")
    }

    pub fn hooks_dir(&self) -> PathBuf {
        self.home.join("hooks")
    }

    pub fn cron_dir(&self) -> PathBuf {
        self.home.join("cron")
    }

    pub fn webapp_dir(&self) -> PathBuf {
        self.home.join("webapp")
    }

    pub fn browser_profile_dir(&self) -> PathBuf {
        self.home.join("browser-profile")
    }

    pub fn sticker_cache_file(&self) -> PathBuf {
        self.home.join("sticker_cache.json")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.home.join("cache")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.home.join("logs")
    }

    pub fn curator_logs_dir(&self) -> PathBuf {
        self.home.join("logs/curator")
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.home.join("runtime")
    }

    pub fn profile_state(&self) -> ProfileState {
        use ProfileState::*;
        let exists = self.home.is_dir();
        let Some(name) = self.profile_name() else {
            return if exists { Live } else { Absent };
        };
        let marker = self.profiles_dir().join(".deleted").join(name);
        let retired = marker.try_exists().unwrap_or(true);
        if !exists {
            return if retired { Retired } else { Absent };
        }
        let identity = [
            "config.yaml",
            ".env",
            "SOUL.md",
            "profile.yaml",
            "auth.json",
            "state.db",
        ]
        .iter()
        .any(|s| {
            let path = self.home.join(s);
            path.is_file() || path.is_symlink()
        });
        match (retired, identity) {
            (false, true) => Live,
            (false, false) => Shell,
            (true, false) if fs::read_to_string(marker).is_ok_and(|s| s.trim() == "deleted") => {
                RetiredShell
            }
            _ => DeleteIncomplete,
        }
    }
}

#[test]
fn explicit_default_has_no_parent_profile() {
    let root = Path::new("a/profiles/nested");
    assert_eq!(
        HomeLayout::for_profile(root, "default")
            .unwrap()
            .profile_name(),
        None
    );
    assert_eq!(
        HomeLayout::for_profile(root, "Ada").unwrap().profile_name(),
        Some("ada")
    );
}

crate::native::records::labels! {
    ProfileState {
        Live => "live",
        Absent => "absent",
        Shell => "shell",
        Retired => "retired",
        DeleteIncomplete => "delete_incomplete",
        RetiredShell => "retired_shell",
    }
}
