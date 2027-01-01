use super::core::{executable, locate_command, LookupContext};
use std::{
    path::Path,
    time::{Duration, Instant},
};
pub const APPLE_GIT_STUB: &str = "/usr/bin/git";
#[derive(Clone, Debug)]
pub struct GitResolution {
    pub executable: Option<String>,
    pub status: &'static str,
    pub raw_path: Option<String>,
}
impl GitResolution {
    pub fn usable(&self) -> bool {
        self.status == "usable" && self.executable.is_some()
    }
}
fn same(p: &Path, stub: &Path) -> bool {
    p == stub || matches!((p.canonicalize(),stub.canonicalize()),(Ok(a),Ok(b)) if a==b)
}
fn developer_git(dir: &str) -> bool {
    !dir.trim().is_empty()
        && ["usr/bin/git", "Contents/Developer/usr/bin/git"]
            .iter()
            .any(|s| executable(&Path::new(dir.trim()).join(s)))
}
pub fn is_git_command(raw: &str, cwd: Option<&Path>) -> bool {
    let p = Path::new(raw.trim());
    let Some(base) = p.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if cfg!(windows) {
        return base.eq_ignore_ascii_case("git") || base.eq_ignore_ascii_case("git.exe");
    }
    base == "git"
        || (cfg!(target_os = "macos")
            && raw.contains('/')
            && same(
                &cwd.unwrap_or(Path::new("")).join(p),
                Path::new(APPLE_GIT_STUB),
            ))
}
#[derive(Default)]
pub struct GitInspector {
    cache: Option<(Instant, bool)>,
}
impl GitInspector {
    pub fn clear_git_usability_cache(&mut self) {
        self.cache = None;
    }
    pub fn is_usable_git_executable(
        &mut self,
        path: &Path,
        developer_dir: &str,
        cached: bool,
        active_developer_dir: impl FnOnce() -> String,
    ) -> bool {
        if path.as_os_str().is_empty() {
            return false;
        }
        if !cfg!(target_os = "macos") || !same(path, Path::new(APPLE_GIT_STUB)) {
            return true;
        }
        if !developer_dir.trim().is_empty() {
            return developer_git(developer_dir);
        }
        if let Some((when, found)) = self.cache {
            if cached && (found || when.elapsed() < Duration::from_secs(5)) {
                return found;
            }
        }
        let ok = developer_git(&active_developer_dir());
        self.cache = Some((Instant::now(), ok));
        ok
    }
    pub fn inspect_git(
        &mut self,
        ctx: &LookupContext,
        cwd: Option<&Path>,
        cached: bool,
        active: impl FnOnce() -> String,
    ) -> GitResolution {
        let mut ctx = ctx.clone();
        if !cfg!(windows) {
            let paths = ctx.path.as_deref().unwrap_or("/bin:/usr/bin");
            if let Some(cwd) = cwd.filter(|_| !paths.is_empty()) {
                ctx.path = std::env::join_paths(std::env::split_paths(paths).map(|d| cwd.join(d)))
                    .ok()
                    .and_then(|d| d.into_string().ok());
            } else {
                ctx.path = Some(paths.into());
            }
        }
        let raw_path = locate_command("git", &ctx, &[])
            .command()
            .map(str::to_owned);
        let status = match &raw_path {
            None => "missing",
            Some(p)
                if self.is_usable_git_executable(
                    Path::new(p),
                    ctx.public_dirs
                        .get("DEVELOPER_DIR")
                        .map(String::as_str)
                        .unwrap_or(""),
                    cached,
                    active,
                ) =>
            {
                "usable"
            }
            _ => "clt_stub",
        };
        GitResolution {
            executable: raw_path.clone().filter(|_| status == "usable"),
            raw_path,
            status,
        }
    }
    pub fn resolve_usable_git(
        &mut self,
        ctx: &LookupContext,
        cached: bool,
        active: impl FnOnce() -> String,
    ) -> Option<String> {
        self.inspect_git(ctx, None, cached, active).executable
    }
    pub fn is_usable_git_command(
        &mut self,
        raw: &str,
        ctx: &LookupContext,
        cwd: Option<&Path>,
        cached: bool,
        active: impl FnOnce() -> String,
    ) -> bool {
        let raw = raw.trim();
        if raw.is_empty() {
            return false;
        }
        if raw.contains('/') || (cfg!(windows) && raw.contains('\\')) {
            let path = cwd
                .filter(|_| !cfg!(windows))
                .unwrap_or(Path::new(""))
                .join(raw);
            return self.is_usable_git_executable(
                &path,
                ctx.public_dirs
                    .get("DEVELOPER_DIR")
                    .map(String::as_str)
                    .unwrap_or(""),
                cached,
                active,
            );
        }
        self.inspect_git(ctx, cwd, cached, active).status != "clt_stub"
    }
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("PATH", InputType::Text, None)]
};

pub const XCODE_SELECT_TIMEOUT_S: f64 = 2.0;
pub const NEGATIVE_CACHE_TTL_S: f64 = 5.0;

crate::native::inputs::fields! {
    @module option_inputs;
    Source {
        developer_dir ["DEVELOPER_DIR"] || "",
    }
}

crate::native::inputs::normalized! {
    Source {
        developer_dir_strip ["DEVELOPER_DIR"] trim false true => "",
    }
}
