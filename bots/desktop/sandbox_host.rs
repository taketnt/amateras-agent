//! Sandbox ownership and public session metadata. The host retains all X11 credentials.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
pub const DESKTOP_USER: &str = "pn";
pub const REQUIRED: [&str; 9] = [
    "Xvnc",
    "xfwm4",
    "xfce4-panel",
    "xfdesktop",
    "xfsettingsd",
    "dbus-run-session",
    "xauth",
    "xdpyinfo",
    "xprop",
];
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxOwner {
    pub backend: String,
    pub instance: String,
    pub profile: String,
    pub generation: u64,
}
impl SandboxOwner {
    pub fn current(&self, active: &Self, alive: impl FnOnce(&Self) -> bool) -> bool {
        !self.backend.is_empty()
            && !self.instance.is_empty()
            && !self.profile.is_empty()
            && active == self
            && alive(self)
    }
    pub fn remote_dir(&self, root: &Path) -> Option<PathBuf> {
        if !root.is_absolute()
            || self.profile.is_empty()
            || !self
                .profile
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return None;
        }
        Some(root.join("amateras-bot-desktop").join(&self.profile))
    }
}
fn valid_display(s: &str) -> bool {
    let Some(n) = s.strip_prefix(':') else {
        return false;
    };
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    n.split_once('.')
        .map_or_else(|| digits(n), |(a, b)| digits(a) && digits(b))
}
pub fn parse_published(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if value.is_empty() || value.contains(char::is_control) {
            continue;
        }
        match key {
            "DISPLAY" if valid_display(value) => {}
            "XDG_CONFIG_HOME" | "XDG_CACHE_HOME" | "XDG_DATA_HOME"
                if Path::new(value).is_absolute() => {}
            _ => continue,
        }
        out.insert(key.to_owned(), value.to_owned());
    }
    if !out.contains_key("DISPLAY") {
        out.clear();
    }
    out
}
pub fn missing_binaries(found: impl Fn(&str) -> bool) -> Vec<&'static str> {
    REQUIRED.into_iter().filter(|b| !found(b)).collect()
}
pub fn matches_published_keys(value: &str) -> bool {
    matches!(
        value,
        "DISPLAY"
            | "XAUTHORITY"
            | "DBUS_SESSION_BUS_ADDRESS"
            | "XDG_CONFIG_HOME"
            | "XDG_CACHE_HOME"
            | "XDG_DATA_HOME"
    )
}

crate::native::patterns::compiled!(X_DISPLAY_PATTERN, r#"\A(?::[0-9]+(\.[0-9]+)?)\z"#);

pub const REPORTED_DROPS_MAX: usize = 64;

crate::native::inputs::required! {
    Live {
        display ["DISPLAY"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Out {
        display ["DISPLAY"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Live {
        display ["DISPLAY"],
    }
    Marker {
        container,
        docker || "docker",
    }
    Published {
        display ["DISPLAY"],
    }
}

crate::native::inputs::assign! {
    Ident {
        set_container ["container"],
        set_docker ["docker"],
    }
}

crate::native::inputs::checks! {
    Live {
        has_display ["DISPLAY"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn published_is_local_and_public() {
        assert!(parse_published("DISPLAY=host:1\nXDG_CACHE_HOME=/x").is_empty());
        assert_eq!(
            parse_published("DISPLAY=:10.0\nTOKEN=x\nXAUTHORITY=/private").len(),
            1
        );
    }
}
