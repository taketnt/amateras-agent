//! Ordered executable discovery without process launch.
use std::{collections::BTreeMap, path::Path};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    ExplicitPath,
    PathExecutable,
    KnownPath,
    PackageRunner,
    Missing,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    NotChecked,
    Present,
    Absent,
    Unavailable,
    Error,
}
#[derive(Debug, Clone)]
pub struct Observation<T> {
    pub state: CheckState,
    pub value: Option<T>,
    pub detail: String,
}
impl<T> Observation<T> {
    pub fn not_checked() -> Self {
        Self::missing(CheckState::NotChecked, "")
    }
    pub fn missing(state: CheckState, detail: &str) -> Self {
        Self {
            state,
            value: None,
            detail: detail.into(),
        }
    }
    pub fn present(v: T) -> Self {
        Self {
            state: CheckState::Present,
            value: Some(v),
            detail: String::new(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Candidate {
    pub value: String,
    pub source: String,
    pub present: bool,
}
#[derive(Clone, Default)]
pub struct LookupContext {
    pub path: Option<String>,
    pub pathext: Option<String>,
    pub public_dirs: BTreeMap<String, String>,
}
impl LookupContext {
    pub fn local() -> Self {
        let mut public_dirs = BTreeMap::new();
        for k in [
            "HOME",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "XDG_STATE_HOME",
            "XDG_CONFIG_HOME",
        ] {
            if let Ok(v) = std::env::var(k) {
                public_dirs.insert(k.into(), v);
            }
        }
        Self {
            path: std::env::var("PATH").ok(),
            pathext: std::env::var("PATHEXT").ok(),
            public_dirs,
        }
    }
    pub fn expand(&self, s: &str) -> String {
        let mut out = s.to_string();
        let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        if let Some(dir) = self.public_dirs.get(home) {
            if out == "~" || out.starts_with("~/") || out.starts_with("~\\") {
                out.replace_range(..1, dir);
            }
        }
        for (k, v) in self.public_dirs.iter().rev() {
            out = out
                .replace(&format!("%{k}%"), v)
                .replace(&format!("{}{{{k}}}", "$"), v)
                .replace(&format!("{}{k}", "$"), v);
        }
        out
    }
}
#[derive(Clone, Debug)]
pub struct Resolution {
    pub kind: Kind,
    pub candidates: Vec<Candidate>,
}
impl Resolution {
    pub fn command(&self) -> Option<&str> {
        self.present().next().map(|v| v.value.as_str())
    }
    pub fn source(&self) -> &str {
        self.present()
            .next()
            .map(|v| v.source.as_str())
            .unwrap_or("none")
    }
    pub fn present(&self) -> impl Iterator<Item = &Candidate> {
        self.candidates.iter().filter(|c| c.present)
    }
    pub fn found(&self) -> bool {
        self.kind != Kind::Missing
    }
}
pub fn executable(p: &Path) -> bool {
    let Ok(info) = p.metadata() else { return false };
    if !info.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        info.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}
fn hit(base: &Path, ctx: &LookupContext) -> Option<String> {
    let name = base.to_str()?;
    if executable(base) {
        return Some(name.into());
    }
    if cfg!(windows) {
        for ext in ctx
            .pathext
            .as_deref()
            .unwrap_or(".EXE;.CMD;.BAT")
            .split(';')
            .filter(|s| s.starts_with('.') && !s.contains(['/', '\\', ':']))
        {
            let candidate = format!("{name}{ext}");
            if executable(Path::new(&candidate)) {
                return Some(candidate);
            }
        }
    }
    None
}
pub fn locate_command(name: &str, ctx: &LookupContext, known_dirs: &[&str]) -> Resolution {
    let name = name.trim();
    if name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        let value = ctx.expand(name);
        let p = Path::new(&value);
        let present = p.is_absolute() && executable(p);
        return Resolution {
            kind: if present {
                Kind::ExplicitPath
            } else {
                Kind::Missing
            },
            candidates: vec![Candidate {
                value,
                source: "explicit".into(),
                present,
            }],
        };
    }
    let found = ctx
        .path
        .as_deref()
        .filter(|s| !s.is_empty())
        .and_then(|s| std::env::split_paths(s).find_map(|p| hit(&p.join(name), ctx)));
    let mut kind = if found.is_some() {
        Kind::PathExecutable
    } else {
        Kind::Missing
    };
    let mut candidates = vec![Candidate {
        source: "PATH".into(),
        present: found.is_some(),
        value: found.unwrap_or_else(|| name.into()),
    }];
    for d in known_dirs {
        let base = Path::new(&ctx.expand(d)).join(name);
        let found = hit(&base, ctx);
        if kind == Kind::Missing && found.is_some() {
            kind = Kind::KnownPath;
        }
        candidates.push(Candidate {
            source: format!("known_dir:{d}"),
            present: found.is_some(),
            value: found.unwrap_or_else(|| base.to_string_lossy().into_owned()),
        });
    }
    Resolution { kind, candidates }
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("PATHEXT", InputType::Text, None)]
};

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Candidate {
        value,
        source,
        present,
    }
}

crate::native::records::labels! {
    CheckState {
        NotChecked => "not_checked",
        Present => "present",
        Absent => "absent",
        Unavailable => "unavailable",
        Error => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_paths_do_not_fall_back() {
        let mut ctx = LookupContext::default();
        ctx.public_dirs.insert("HOME".into(), "/test".into());
        assert_eq!(ctx.expand("$HOME/dir"), "/test/dir");
        assert_eq!(ctx.expand("\u{24}{HOME}/dir"), "/test/dir");
        assert!(!locate_command("./missing", &ctx, &["/"]).found());
        assert!(!locate_command("missing", &ctx, &[]).found());
    }
}
