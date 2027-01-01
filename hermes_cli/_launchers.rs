//! Native launcher selection scoped to a caller-selected installation.
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

pub const WINDOWS_BIN_LAUNCHERS: &[&str] = &["amateras", "amateras-acp"];

pub fn merge_user_path(existing: &str, entry: &str) -> Option<String> {
    let wanted = entry.trim_end_matches(['/', '\\']);
    if wanted.is_empty() || entry.contains(';') || entry.chars().any(char::is_control) {
        return None;
    }
    let parts: Vec<_> = existing.split(';').filter(|s| !s.is_empty()).collect();
    if parts
        .iter()
        .any(|s| s.trim_end_matches(['/', '\\']).eq_ignore_ascii_case(wanted))
    {
        return None;
    }
    Some(
        std::iter::once(entry)
            .chain(parts)
            .collect::<Vec<_>>()
            .join(";"),
    )
}

pub fn native_binary(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let path = candidate.canonicalize().ok()?;
    if !path.starts_with(&root)
        || path == root
        || path.file_name()? != format!("amateras{}", std::env::consts::EXE_SUFFIX).as_str()
    {
        return None;
    }
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return None;
        }
    }
    Some(path)
}

pub fn resolve_installation_binary(root: &Path) -> Option<PathBuf> {
    let name = format!("amateras{}", std::env::consts::EXE_SUFFIX);
    [".amateras/bin", "bin", "", "target/release"]
        .iter()
        .find_map(|dir| native_binary(root, &root.join(dir).join(&name)))
}

#[derive(Clone, PartialEq, Eq)]
pub struct Launch {
    pub binary: PathBuf,
    pub cwd: PathBuf,
    pub home: Option<PathBuf>,
    pub args: Vec<OsString>,
}

impl Launch {
    pub fn argv(&self) -> Vec<OsString> {
        std::iter::once(self.binary.as_os_str().to_owned())
            .chain(self.args.iter().cloned())
            .collect()
    }

    pub fn revalidate(&self) -> Result<(), &'static str> {
        if native_binary(&self.cwd, &self.binary).as_ref() != Some(&self.binary) {
            return Err("installation launcher changed");
        }
        if self.home.as_ref().is_some_and(|p| !p.is_absolute()) {
            return Err("profile home must be absolute");
        }
        Ok(())
    }
}

pub fn runtime_command(
    root: &Path,
    binary: &Path,
    args: &[OsString],
    home: Option<&Path>,
) -> Result<Launch, &'static str> {
    let command = Launch {
        binary: native_binary(root, binary).ok_or("unverified native launcher")?,
        cwd: root.canonicalize().map_err(|_| "invalid installation")?,
        home: home.map(Path::to_owned),
        args: args.to_vec(),
    };
    command.revalidate()?;
    Ok(command)
}

pub fn installation_command(
    root: &Path,
    args: &[OsString],
    home: Option<&Path>,
) -> Result<Launch, &'static str> {
    let binary = resolve_installation_binary(root).ok_or("no local launcher")?;
    runtime_command(root, &binary, args, home)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_HOME", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    CliCfg {
        expose_on_path => true,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        git => "",
        pre => "",
    }
    Stamp {
        distribution,
        payload,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    CliCfg {
        expose_on_path => true,
    }
    Packages {
        python || {},
    }
}

crate::native::inputs::assign! {
    Result {
        set_owed ["owed"] => true,
    }
}

crate::native::inputs::normalized! {
    Fields {
        git_strip ["git"] trim false false => "",
        pre_strip ["pre"] trim false false => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn path_merge_is_idempotent() {
        assert_eq!(merge_user_path(r"C:\Bin\;D:\Tools", r"c:\bin"), None);
        assert_eq!(merge_user_path("a;;b;", "c").as_deref(), Some("c;a;b"));
        assert_eq!(merge_user_path("a", "c;d"), None);
    }
}
