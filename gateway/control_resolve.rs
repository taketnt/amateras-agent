//! Resolve only the owning home and its registered direct child profiles.
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
pub const RESOLVE_VERB: &str = "resolve-profile";
pub const RESOLVE_PROTOCOL: u64 = 1;
pub fn requested_home(request: &Value) -> Result<&str, &'static str> {
    let env = "invalid resolve envelope";
    let invalid = "invalid resolve parameters";
    if request
        .as_object()
        .ok_or(env)?
        .keys()
        .any(|k| !matches!(k.as_str(), "protocol" | "verb" | "id" | "params"))
        || request["protocol"].as_u64() != Some(1)
        || request["verb"] != RESOLVE_VERB
        || request.get("id").is_some_and(|v| {
            !(v.is_i64() || v.is_u64() || v.as_str().is_some_and(|s| s.chars().count() <= 128))
        })
    {
        return Err(env);
    }
    let params = request["params"].as_object().ok_or(env)?;
    let home = params.get("home").and_then(Value::as_str).ok_or(invalid)?;
    if params.len() != 1
        || home.chars().count() > 4096
        || home.contains('\0')
        || !Path::new(home).is_absolute()
    {
        return Err(invalid);
    }
    #[cfg(windows)]
    let rest = home.get(2..).ok_or(invalid)?.replace('\\', "/");
    #[cfg(not(windows))]
    let rest = home;
    let mut parts = rest.split('/');
    if parts.next() != Some("") || parts.any(|s| matches!(s, "" | "." | "..")) {
        return Err(invalid);
    }
    Ok(home)
}
pub trait Resolver {
    fn registered(&self, profile: &Path, root: &Path) -> bool;
    fn overlay_owner(&self, home: &Path, allowed: &dyn Fn(&Path) -> bool) -> Option<PathBuf>;
    fn discover(&self, requested: &Path, control: &Path) -> Value;
    fn default_home(&self) -> PathBuf;
    fn update_fenced(&self, homes: &BTreeSet<PathBuf>) -> bool;
    fn installed_sha(&self) -> Option<String>;
}
fn in_scope(host: &impl Resolver, p: &Path, own: &Path) -> bool {
    p == own
        || (p.parent() == Some(own.join("profiles").as_path())
            && p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| !s.starts_with('.'))
            && host.registered(p, own))
}
pub fn resolve_profile_handler(
    host: &impl Resolver,
    request: &Value,
    own_home: &Path,
) -> Result<Value, &'static str> {
    let home = requested_home(request)?;
    let own = own_home.canonicalize().map_err(|_| "invalid host home")?;
    let allowed = |path: &Path| path.canonicalize().is_ok_and(|p| in_scope(host, &p, &own));
    let target = Path::new(home)
        .canonicalize()
        .ok()
        .filter(|p| in_scope(host, p, &own))
        .and_then(|p| host.overlay_owner(&p, &allowed))
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| in_scope(host, p, &own));
    let mut homes = BTreeSet::from([own.clone(), host.default_home()]);
    let (control, verdict) = match target {
        Some(p) => {
            homes.insert(p.clone());
            let role = if p == own { "self" } else { "host" };
            (Some(role), host.discover(&p, &own))
        }
        None => (
            None,
            json!({"state":"inaccessible","reason_code":"profile_mismatch","message":"profile mismatch"}),
        ),
    };
    let ok = verdict["attachable"] == true;
    Ok(
        json!({"resolve_protocol":RESOLVE_PROTOCOL,"state":verdict["state"],"reason_code":verdict["reason_code"],"detail":verdict["detail"],
"attachable":ok,"update_fenced":host.update_fenced(&homes),"control":control,"message":if ok{&Value::Null}else{&verdict["message"]},
"endpoint":verdict["endpoint"],"install_code_sha":host.installed_sha()}),
    )
}

crate::native::inputs::fields! {
    Params {
        home,
    }
    Request {
        id,
        params,
        protocol,
    }
}

pub const MAX_HOME_CHARS: usize = 4096;
pub const MAX_ID_CHARS: usize = 128;

crate::native::inputs::required! {
    Request {
        params,
        protocol,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Request {
        id ["id"],
    }
}
