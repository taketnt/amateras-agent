use super::super::{declaration::Declaration, host::facts::Facts};
use super::{
    app::{AppHost, AppResolver},
    base::Resolver,
    core::{CheckState, LookupContext},
};
pub struct Availability {
    pub state: &'static str,
    pub version: Option<String>,
    pub path: Option<String>,
    pub min_version: Option<String>,
}
impl Availability {
    pub fn offerable(&self) -> bool {
        matches!(self.state, "available" | "no_requirements")
    }
    pub fn as_dict(&self) -> serde_json::Value {
        serde_json::json!({"state":self.state,"version":self.version,"path":self.path,"min_version":self.min_version})
    }
}
fn parts(v: &str) -> Option<Vec<u32>> {
    v.split('.')
        .map(|s| {
            if s.len() <= 9 && s.bytes().all(|b| b.is_ascii_digit()) {
                s.parse().ok()
            } else {
                None
            }
        })
        .collect()
}
pub fn version_at_least(found: &str, min: &str) -> bool {
    let (Some(mut a), Some(mut b)) = (parts(found), parts(min)) else {
        return false;
    };
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a >= b
}
pub fn availability(
    entry: &Declaration,
    facts: &Facts,
    context: &LookupContext,
    host: &dyn AppHost,
) -> Availability {
    let mut a = Availability {
        state: "no_requirements",
        version: None,
        path: None,
        min_version: entry.requires.min_version.clone(),
    };
    let def = entry.app_for(&facts.os_family);
    if entry.requires_app() && def.is_none() {
        a.state = "unsupported_os";
        return a;
    }
    if entry
        .required_gpu()
        .is_some_and(|g| facts.gpu_class != "unknown" && g != facts.gpu_class.as_str())
    {
        a.state = "unsupported_gpu";
        return a;
    }
    let Some(definition) = def.filter(|_| entry.requires_app()) else {
        return a;
    };
    let resolver = AppResolver {
        definition,
        host,
        context,
    };
    let res = resolver.locate(context);
    a.path = res
        .command()
        .map(String::from)
        .or_else(|| res.candidates.first().map(|c| c.value.clone()));
    if !res.found() {
        a.state = "missing_app";
        return a;
    }
    a.state = "available";
    if definition.version_kind == "none" {
        return a;
    }
    let mut best = None;
    for candidate in res.present() {
        let obs = resolver.version(&candidate.value);
        let version = obs.value.filter(|_| obs.state == CheckState::Present);
        let Some(min) = entry.min_version() else {
            a.version = version;
            return a;
        };
        let Some(v) = version else { continue };
        if version_at_least(&v, min) {
            a.version = Some(v);
            a.path = Some(candidate.value.clone());
            return a;
        }
        if let Some(parts) = parts(&v) {
            if best.as_ref().is_none_or(|old| old < &parts) {
                best = Some(parts);
                a.version = Some(v);
                a.path = Some(candidate.value.clone());
            }
        }
    }
    a.state = "version_too_old";
    a
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeric_versions() {
        assert!(version_at_least("2.10", "2.9"));
        assert!(version_at_least("2", "2.0"));
        assert!(!version_at_least("2.1a", "2"));
        assert!(!version_at_least("1000000000", "1"));
    }
}
