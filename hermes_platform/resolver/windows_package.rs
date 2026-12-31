use super::core::LookupContext;
use std::collections::BTreeSet;
pub const APPEXECLINK_TAG: u32 = 0x8000001b;
fn plain(s: &str) -> String {
    let mut s = s.replace('/', "\\");
    for (prefix, plain) in [("\\\\?\\unc\\", "\\\\"), ("\\\\?\\", ""), ("\\\\.\\", "")] {
        if s.to_ascii_lowercase().starts_with(prefix) {
            s.replace_range(..prefix.len(), plain);
            break;
        }
    }
    let unc = s.starts_with("\\\\");
    let mut parts = Vec::new();
    for p in s.split('\\') {
        match p {
            "" | "." => (),
            ".." => {
                if parts.len() > if unc { 2 } else { 1 } {
                    parts.pop();
                }
            }
            _ => parts.push(p),
        }
    }
    format!("{}{}", if unc { "\\\\" } else { "" }, parts.join("\\"))
}
fn real(s: &str) -> String {
    if cfg!(windows) {
        if let Ok(p) = std::fs::canonicalize(s) {
            return plain(&p.to_string_lossy());
        }
    }
    s.into()
}
fn fields(s: &str) -> Option<Vec<&str>> {
    let v: Vec<_> = s.split('_').collect();
    (v.len() == 5 && [0, 1, 2, 4].iter().all(|i| !v[*i].is_empty())).then_some(v)
}
fn member(path: &str, ctx: &LookupContext) -> Option<(String, String, String)> {
    let mut roots = Vec::new();
    for key in ["ProgramW6432", "ProgramFiles"] {
        if let Some(dir) = ctx.public_dirs.get(key).filter(|d| !d.is_empty()) {
            let root = plain(&format!("{dir}\\WindowsApps"));
            roots.push(real(&root));
            roots.push(root);
        }
    }
    let parts: Vec<_> = path.split('\\').collect();
    let n = if path.starts_with("\\\\") { 4 } else { 1 };
    if parts
        .get(n)
        .is_some_and(|s| s.eq_ignore_ascii_case("windowsapps"))
        && (n == 4 || parts[0].ends_with(':'))
    {
        roots.push(parts[..=n].join("\\"));
    }
    for root in roots {
        let count = root.split('\\').count();
        if parts.len() > count + 1
            && parts[..count].join("\\").eq_ignore_ascii_case(&root)
            && fields(parts[count]).is_some()
        {
            return Some((
                parts[..count].join("\\"),
                parts[count].into(),
                parts[count + 1..].join("\\"),
            ));
        }
    }
    None
}
pub fn package_member(path: &str, ctx: &LookupContext) -> Option<(String, String, String)> {
    let p = plain(path);
    member(&p, ctx).or_else(|| member(&real(&p), ctx))
}
pub fn package_full_name(path: &str, ctx: &LookupContext) -> Option<String> {
    package_member(path, ctx).map(|v| v.1)
}
pub fn same_family_packages(full: &str, entries: &[String]) -> Vec<String> {
    let Some(f) = fields(full) else { return vec![] };
    let mut out: Vec<_> = entries
        .iter()
        .filter_map(|s| {
            let c = fields(s)?;
            if ![0, 2, 4].iter().all(|i| c[*i].eq_ignore_ascii_case(f[*i])) {
                return None;
            }
            Some((
                c[1].split('.')
                    .map(str::parse::<i64>)
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap_or_default(),
                s.clone(),
            ))
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|p| p.1).collect()
}
pub fn package_family_name(full: &str) -> String {
    format!(
        "{}_{}",
        full.split('_').next().unwrap_or(""),
        full.rsplit('_').next().unwrap_or("")
    )
}
pub fn app_execution_alias(alias: &str, full: &str, ctx: &LookupContext) -> Option<String> {
    let local = ctx.public_dirs.get("LOCALAPPDATA")?.trim();
    if local.is_empty()
        || alias.is_empty()
        || alias.contains(['\\', '/', ':'])
        || full.contains(['\\', '/', ':'])
        || fields(full).is_none()
    {
        return None;
    }
    Some(format!(
        "{}\\Microsoft\\WindowsApps\\{}\\{alias}.exe",
        local.trim_end_matches('\\'),
        package_family_name(full)
    ))
}
pub trait AliasFiles {
    fn exists(&self, path: &str) -> bool;
    fn tag(&self, path: &str) -> Option<u32>;
    fn payload(&self, path: &str) -> Option<Vec<u8>>;
}
pub fn alias_present(path: &str, files: &impl AliasFiles) -> bool {
    files.tag(path) == Some(APPEXECLINK_TAG)
}
pub fn alias_replaces_command(
    shim: &str,
    alias: &str,
    ctx: &LookupContext,
    removing: &[String],
    files: &impl AliasFiles,
) -> bool {
    let shim = plain(shim);
    let name = shim.rsplit('\\').next().unwrap_or("");
    let stem = name.rsplit_once('.').map_or(name, |x| x.0);
    let alias = plain(alias);
    let Some((private, file)) = alias.rsplit_once('\\') else {
        return false;
    };
    let Some((shared, _)) = private.rsplit_once('\\') else {
        return false;
    };
    let public = format!("{shared}\\{file}");
    let mut extensions: BTreeSet<_> = ctx
        .pathext
        .as_deref()
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if !extensions.contains(".exe") || !file.eq_ignore_ascii_case(&format!("{stem}.exe")) {
        return false;
    }
    extensions.insert(".ps1".into());
    for entry in ctx
        .path
        .as_deref()
        .unwrap_or("")
        .split(';')
        .filter(|s| !s.is_empty())
    {
        let dir = plain(entry.trim_matches('"'));
        if !dir.starts_with("\\\\") && dir.as_bytes().get(1..3) != Some(b":\\") {
            return false;
        }
        for ext in &extensions {
            let path = format!("{dir}\\{stem}{ext}");
            if ![&alias, &public, &shim]
                .into_iter()
                .chain(removing)
                .any(|p| plain(p).eq_ignore_ascii_case(&path))
                && files.exists(&path)
            {
                return false;
            }
        }
        if dir.eq_ignore_ascii_case(private) {
            return alias_present(&alias, files);
        }
        if dir.eq_ignore_ascii_case(shared) {
            return alias_present(&public, files)
                && files.payload(&alias).is_some_and(|p| {
                    p.len() > 8
                        && p.len() <= 16384
                        && p[..4] == APPEXECLINK_TAG.to_le_bytes()
                        && files.payload(&public) == Some(p)
                });
        }
    }
    false
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("LOCALAPPDATA", InputType::Text, None),
        Input::new("PATH", InputType::Text, None),
        Input::new("PATHEXT", InputType::Text, None),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moved_volume() {
        let name = package_full_name(
            r"\\?\D:\WindowsApps\a_1_x64__p\bin\a.exe",
            &LookupContext::default(),
        )
        .unwrap();
        assert_eq!(
            same_family_packages(
                &name,
                &[
                    "a_2_x64__p".into(),
                    "a_10_x64__p".into(),
                    "a_20_arm__p".into()
                ]
            ),
            ["a_10_x64__p", "a_2_x64__p"]
        );
    }
}
