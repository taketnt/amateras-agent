//! Installation plans use an approved host package service, never passwords or shell commands.
use std::time::Duration;
use std::{io, path::Path};
pub const NO_SUDO: i32 = -2;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Apt,
    Dnf,
    Pacman,
}
pub fn package_manager(found: impl Fn(&str) -> bool) -> Option<Manager> {
    [
        ("apt-get", Manager::Apt),
        ("dnf", Manager::Dnf),
        ("pacman", Manager::Pacman),
    ]
    .into_iter()
    .find(|(name, _)| found(name))
    .map(|(_, manager)| manager)
}
pub fn packages(manager: Manager) -> &'static [&'static str] {
    match manager {
        Manager::Apt => &[
            "tigervnc-standalone-server",
            "xfce4-panel",
            "xfwm4",
            "xfdesktop4",
            "xfce4-settings",
            "xfce4-terminal",
            "dbus-x11",
            "x11-xserver-utils",
            "x11-utils",
            "x11-xkb-utils",
            "xauth",
            "fonts-dejavu-core",
        ],
        Manager::Dnf => &[
            "tigervnc-x11-server",
            "xfce4-panel",
            "xfwm4",
            "xfdesktop",
            "xfce4-settings",
            "xfce4-terminal",
            "dbus-daemon",
            "xsetroot",
            "xset",
            "xdpyinfo",
            "xprop",
            "xorg-x11-xauth",
            "setxkbmap",
            "dejavu-sans-fonts",
        ],
        Manager::Pacman => &[
            "tigervnc",
            "xfce4-panel",
            "xfwm4",
            "xfdesktop",
            "xfce4-settings",
            "xfce4-terminal",
            "dbus",
            "xorg-xsetroot",
            "xorg-xset",
            "xorg-xdpyinfo",
            "xorg-xprop",
            "xorg-xauth",
            "xorg-setxkbmap",
            "ttf-dejavu",
        ],
    }
}
/// The host supplies a nonblocking exclusive file lock held until the guard drops.
pub fn install_packages<G>(
    home: &Path,
    claim: impl FnOnce(&Path) -> io::Result<G>,
    manager: Manager,
    timeout: Duration,
    privileged_host: bool,
    approve: impl FnOnce(&Path, Manager, &[&str]) -> bool,
    install: impl FnOnce(Manager, &[&str], Duration) -> Result<i32, &'static str>,
) -> Result<i32, &'static str> {
    if !super::runtime::is_supported_host() {
        return Err("desktop requires a Linux host");
    }
    if !home.is_absolute() || timeout.is_zero() {
        return Err("invalid install request");
    }
    let selected = packages(manager);
    if !approve(home, manager, selected) {
        return Err("permission denied");
    }
    if !privileged_host {
        return Ok(NO_SUDO);
    }
    let dir = super::lease::private_dir(home).map_err(|_| "install lock unavailable")?;
    let _claim = claim(&dir.join("install.lock")).map_err(|_| "install busy")?;
    install(manager, selected, timeout)
}

crate::native::failure::named! {
    InstallBusy: ["RuntimeError", "Exception"],
}

pub const TERM_GRACE_SECONDS: f64 = 5.0;
