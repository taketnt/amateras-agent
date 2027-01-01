use super::temp::Temp;
use amateras_agent::hermes_cli::{
    desktop_plugin_install::{desktop_artifact, DesktopPublisher},
    plugins_cmd_inspect::review_source,
    plugins_cmd_install::PluginHost,
};
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
pub const REPO: &str = "https://example.org/org/search.git";
pub struct Fixture {
    _temp: Temp,
    pub root: PathBuf,
    pub package: PathBuf,
    pub pin: Vec<Value>,
}
impl Fixture {
    pub fn new(paired: bool) -> Self {
        let temp = Temp::new();
        let root = temp.0.join("desktop");
        let package = temp.0.join("source");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&package).unwrap();
        let source = if paired {
            fs::write(package.join("plugin.yaml"), "name: exa").unwrap();
            fs::write(package.join("__init__.rs"), "").unwrap();
            package.join("desktop")
        } else {
            package.clone()
        };
        fs::create_dir_all(source.join("assets/empty")).unwrap();
        fs::write(source.join("plugin.js"), b"new").unwrap();
        fs::write(source.join("assets/logo"), [0, 1, 255]).unwrap();
        let pin = vec![json!({"name":"exa","repo":REPO,"sha":"a".repeat(40)})];
        Self {
            _temp: temp,
            root,
            package,
            pin,
        }
    }
    pub fn record(&self) -> Value {
        let mut row = desktop_artifact(&self.package).unwrap();
        row.as_object_mut().unwrap().extend(
            json!({"manifest":{"name":"exa"},"class":"catalog",
            "scan":"clean","catalog_pin":"a".repeat(40),"revision":"a".repeat(40),
            "local":true,"verified":true,"compatible":true,"revoked":false,"repo":REPO})
            .as_object()
            .unwrap()
            .clone(),
        );
        row
    }
    pub fn publisher<'a>(
        &'a self,
        approve: &'a mut dyn FnMut(&Value) -> bool,
    ) -> DesktopPublisher<'a> {
        let mut host = DesktopPublisher::new(
            &self.root,
            ["exa".into(), "search".into()].into(),
            &self.pin,
            &[],
            "darwin",
            approve,
        )
        .unwrap();
        host.register("exa", &self.package, &self.record()).unwrap();
        host
    }
    pub fn plan(&self, host: &DesktopPublisher<'_>, force: bool) -> Value {
        let p = json!({"catalog_name":"exa","ref":"a".repeat(40),"force":force});
        let snap = host.snapshot().unwrap();
        let source = review_source(&snap, &p, &self.pin, &[], "darwin").unwrap();
        amateras_agent::hermes_cli::desktop_plugin_install::desktop_install_plan(&source, &p)
            .unwrap()
    }
    pub fn existing(&self, data: &str) -> PathBuf {
        let folder = self.root.join("search");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("plugin.js"), data).unwrap();
        fs::write(folder.join("user-data"), "retain").unwrap();
        folder
    }
}
