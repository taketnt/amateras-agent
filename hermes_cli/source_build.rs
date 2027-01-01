//! Build native products under host-owned checkout custody. Web clients are
//! separate projects and are never installed as part of an agent update.
use super::main_install_repair::configured_features_missing_deps;
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct BuildReport {
    pub failures: Vec<(&'static str, String)>,
    pub warnings: Vec<(&'static str, String)>,
    pub built: bool,
}

pub trait BuildHost {
    fn owns_checkout(&self, root: &Path) -> bool;
    fn stage(&mut self, label: &str);
    fn available(&self, feature: &str) -> bool;
    fn prepare_features(&mut self, missing: &[&str]) -> Result<(), String>;
    fn after_dependencies(&mut self) -> Result<(), String>;
    fn current(&self, root: &Path) -> bool;
    fn run_in_custody(&mut self, root: &Path, argv: &[&str]) -> Result<(), String>;
    fn migrate_profiles(&mut self, component: &str) -> Result<(), String>;
}

pub fn build_update_products(
    host: &mut impl BuildHost,
    root: &Path,
    config: &Value,
) -> Result<BuildReport, String> {
    if !host.owns_checkout(root) {
        return Err("checkout custody required".into());
    }
    let mut report = BuildReport::default();
    host.stage("Checking enabled features");
    let missing = configured_features_missing_deps(config, |feature| host.available(feature));
    if !missing.is_empty() {
        if let Err(e) = host.prepare_features(&missing) {
            report.failures.push(("feature dependencies", e));
        }
    }
    if !host.owns_checkout(root) {
        return Err("checkout custody lost".into());
    }
    host.after_dependencies()?;
    if !host.current(root) {
        host.stage("Building Amateras Agent");
        if !host.owns_checkout(root) {
            return Err("checkout custody lost".into());
        }
        let args = [
            "cargo",
            "build",
            "--locked",
            "--offline",
            "--release",
            "--bin",
            "amateras",
        ];
        match host.run_in_custody(root, &args) {
            Ok(()) if host.current(root) => report.built = true,
            Ok(()) => report
                .failures
                .push(("agent", "build output not verified".into())),
            Err(e) => report.failures.push(("agent", e)),
        }
    }
    for component in ["memory", "plugins"] {
        if !host.owns_checkout(root) {
            return Err("checkout custody lost".into());
        }
        if let Err(e) = host.migrate_profiles(component) {
            report.warnings.push((component, e));
        }
    }
    Ok(report)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("DISPLAY", InputType::Text, None),
        Input::new("WAYLAND_DISPLAY", InputType::Text, None),
    ]
};

pub fn matches_npmrc_secrets(value: &str) -> bool {
    matches!(value, "otp" | "key" | "cert")
}

crate::native::patterns::compiled!(
    NPMRC_SETTING_PATTERN,
    r#"\A(?:[A-Za-z0-9][A-Za-z0-9_-]*)\z"#
);

crate::native::inputs::selectors! {
    @module membership;
    Frontends {
        ui_tui ["ui-tui"],
        web ["web"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host {
        owned: bool,
        built: bool,
    }
    impl BuildHost for Host {
        fn owns_checkout(&self, _: &Path) -> bool {
            self.owned
        }
        fn stage(&mut self, _: &str) {}
        fn available(&self, _: &str) -> bool {
            true
        }
        fn prepare_features(&mut self, _: &[&str]) -> Result<(), String> {
            panic!()
        }
        fn after_dependencies(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn current(&self, _: &Path) -> bool {
            self.built
        }
        fn run_in_custody(&mut self, _: &Path, argv: &[&str]) -> Result<(), String> {
            assert!(argv.contains(&"--offline"));
            self.built = true;
            Ok(())
        }
        fn migrate_profiles(&mut self, component: &str) -> Result<(), String> {
            if component == "memory" {
                Err("deferred".into())
            } else {
                Ok(())
            }
        }
    }
    #[test]
    fn independent_migration_warning_and_custody_gate() {
        let mut host = Host {
            owned: false,
            built: false,
        };
        assert!(build_update_products(&mut host, Path::new("."), &Value::Null).is_err());
        host.owned = true;
        let report = build_update_products(&mut host, Path::new("."), &Value::Null).unwrap();
        assert!(report.built && report.failures.is_empty());
        assert_eq!(report.warnings.len(), 1);
    }
}
