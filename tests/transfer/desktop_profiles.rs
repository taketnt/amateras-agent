use super::temp::Temp;
use amateras_agent::hermes_cli::desktop_plugin_halves::DesktopProfiles;
use std::{fs, path::PathBuf};

pub struct Setup {
    _temp: Temp,
    pub home: PathBuf,
    pub app: PathBuf,
    pub host: DesktopProfiles,
}
pub fn setup() -> Setup {
    let temp = Temp::new();
    let home = temp.0.canonicalize().unwrap();
    let app = home.join("app");
    fs::create_dir(&app).unwrap();
    let host = DesktopProfiles::new(&home, &app).unwrap();
    Setup {
        _temp: temp,
        home,
        app,
        host,
    }
}
impl Setup {
    pub fn package(&self, profile: &str, name: &str, entry: &str) -> PathBuf {
        let home = if profile == "default" {
            self.home.clone()
        } else {
            self.home.join("profiles").join(profile)
        };
        let package = home.join("plugins").join(name);
        fs::create_dir_all(&package).unwrap();
        fs::write(package.join("plugin.js"), entry).unwrap();
        package
    }
    pub fn read(&self, name: &str) -> String {
        fs::read_to_string(self.app.join(name).join("plugin.js")).unwrap()
    }
}
