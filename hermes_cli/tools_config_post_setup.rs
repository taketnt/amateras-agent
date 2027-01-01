//! Explicit follow-up selection. No package download or login on configuration load.
use super::tools_config_cua::cua_driver_install_ready;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Installed {
    pub codex_logged_in: bool,
    pub chromium: bool,
    pub driver: Value,
    pub app_found: bool,
    pub registered: bool,
}

impl Installed {
    pub fn ready(&self, key: &str, platform: &str, cfg: &Value) -> bool {
        match key {
            "openai_codex" => self.codex_logged_in,
            "chromium" => self.chromium,
            "cua_driver" => cua_driver_install_ready(
                &self.driver,
                platform,
                cfg,
                self.app_found,
                self.registered,
            ),
            _ => false,
        }
    }
}

pub fn valid_post_setup_keys(rows: &[Value]) -> BTreeSet<&str> {
    rows.iter()
        .filter_map(|v| v["post_setup"].as_str())
        .filter(|k| matches!(*k, "openai_codex" | "chromium" | "cua_driver"))
        .collect()
}

pub trait SetupHost {
    fn authorized(&self, key: &str) -> bool;
    fn run_local(&mut self, key: &str) -> Result<bool, String>;
}

pub fn run_post_setup_command(key: &str, rows: &[Value], host: &mut impl SetupHost) -> i32 {
    if !valid_post_setup_keys(rows).contains(key) {
        return 2;
    }
    if !host.authorized(key) {
        return 1;
    }
    match host.run_local(key) {
        Ok(true) => 0,
        Ok(false) | Err(_) => 1,
    }
}

crate::native::inputs::required! {
    Creds {
        tokens,
    }
    Spec {
        always,
        extra,
        installing,
        label,
        module,
        on_install,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cat {
        providers => [],
    }
    Creds {
        last_refresh,
    }
    Prov {
        post_setup,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Host(bool, usize);
    impl SetupHost for Host {
        fn authorized(&self, _: &str) -> bool {
            self.0
        }
        fn run_local(&mut self, _: &str) -> Result<bool, String> {
            self.1 += 1;
            Ok(true)
        }
    }

    #[test]
    fn both_declared_and_authorized_are_required() {
        let rows = [
            json!({"post_setup":"chromium"}),
            json!({"post_setup":"arbitrary"}),
        ];
        let mut host = Host(false, 0);
        assert_eq!(run_post_setup_command("arbitrary", &rows, &mut host), 2);
        assert_eq!(run_post_setup_command("chromium", &rows, &mut host), 1);
        assert_eq!(host.1, 0);
        host.0 = true;
        assert_eq!(run_post_setup_command("chromium", &rows, &mut host), 0);
        assert_eq!(host.1, 1);
    }
}
