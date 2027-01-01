use amateras_agent::{
    hermes_cli::browser_connect::{BrowserCandidate, BrowserSnapshot},
    tools::computer_use::permissions::ComputerSnapshot,
};
use serde_json::json;
fn browsers() -> BrowserSnapshot {
    let candidate = |id: &str| BrowserCandidate {
        label: id.into(),
        installed: true,
        exists: true,
        readable: true,
        data_dir: format!("data/{id}"),
        profiles: [
            ("Profile 2".into(), " Work ".into()),
            ("Default".into(), " ".into()),
            ("Guest".into(), "Hidden".into()),
            ("Profile /tmp".into(), "Hidden".into()),
            ("Profile \\escape".into(), "Hidden".into()),
        ]
        .into(),
        last_used: Some("Profile 2".into()),
    };
    BrowserSnapshot {
        browsers: [
            ("chrome".into(), candidate("Chrome")),
            ("edge".into(), candidate("Edge")),
        ]
        .into(),
        detected: Some("chrome".into()),
        ..Default::default()
    }
}
fn driver() -> ComputerSnapshot {
    ComputerSnapshot {
        installed: true,
        version: Some("1".into()),
        doctor: Some(true),
        checks: vec![json!({"ok":true})],
        accessibility: Some(true),
        screen_recording: Some(true),
        screen_recording_capturable: Some(false),
        source: Some("driver".into()),
        ..Default::default()
    }
}
mod inventory {
    use super::*;
    #[test]
    fn default() {
        let v = browsers().candidates("darwin", &json!({}));
        assert_eq!(v["detected_default"], "chrome");
        assert_eq!(v["resolved_browser"], "chrome")
    }
    #[test]
    fn selected() {
        let v = browsers().candidates("darwin", &json!({}));
        assert_eq!(v["resolved_profile"], "Profile 2");
        assert!(v["error"].is_null())
    }
    #[test]
    fn directory() {
        let v = browsers().candidates("darwin", &json!({}));
        assert_eq!(v["browsers"][0]["data_dir"], "data/Chrome");
        assert_eq!(v["browsers"][1]["label"], "Edge")
    }
    #[test]
    fn flags() {
        let v = browsers().candidates("darwin", &json!({}));
        assert_eq!(v["browsers"][0]["is_system_default"], true);
        assert_eq!(v["browsers"][1]["is_system_default"], false)
    }
    #[test]
    fn filters() {
        let v = browsers().candidates("darwin", &json!({}));
        assert_eq!(v["browsers"][0]["profiles"].as_array().unwrap().len(), 2);
        assert!(!v.to_string().contains("Hidden"))
    }
    #[test]
    fn fallback() {
        let v = browsers().candidates("darwin", &json!({}));
        assert_eq!(
            v["browsers"][0]["profiles"][0],
            json!({"directory":"Default","name":"Default","last_used":false})
        )
    }
    #[test]
    fn trim() {
        let v = browsers().candidates("darwin", &json!({}));
        assert_eq!(
            v["browsers"][0]["profiles"][1],
            json!({"directory":"Profile 2","name":"Work","last_used":true})
        )
    }
    #[test]
    fn unpinned() {
        let v = browsers().candidates("darwin", &json!({}));
        assert!(v["pinned_browser"].is_null() && v["pinned_profile"].is_null())
    }
}

mod pins {
    use super::*;
    #[test]
    fn explicit() {
        let b = browsers();
        let profile = |id: &str, pin: &str| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        let v = profile("edge", "Default");
        assert_eq!(v["resolved_browser"], "edge");
        assert_eq!(v["resolved_profile"], "Default")
    }
    #[test]
    fn trim() {
        let b = browsers();
        let profile = |id, pin| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        let v = profile(" edge ", " Default ");
        assert_eq!(v["pinned_browser"], "edge");
        assert_eq!(v["pinned_profile"], "Default")
    }
    #[test]
    fn empty() {
        let b = browsers();
        let profile = |id, pin| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        let v = profile(" ", "");
        assert_eq!(v["resolved_browser"], "chrome");
        assert_eq!(v["resolved_profile"], "Profile 2")
    }
    #[test]
    fn missing() {
        let b = browsers();
        let profile = |id, pin| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        let v = profile("edge", "Profile 3");
        assert!(v["resolved_profile"].is_null());
        assert!(v["error"].is_string())
    }
    #[test]
    fn unknown() {
        let b = browsers();
        let profile = |id, pin| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        let v = profile("unknown", "Default");
        assert!(v["resolved_browser"].is_null());
        assert!(v["error"].is_string())
    }
    #[test]
    fn traversal() {
        let b = browsers();
        let profile = |id, pin| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        assert!(profile("edge", "Profile /tmp")["resolved_profile"].is_null())
    }
    #[test]
    fn profile_only() {
        let b = browsers();
        let profile = |id, pin| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        assert_eq!(profile("", "Default")["resolved_profile"], "Default")
    }
    #[test]
    fn browser_only() {
        let b = browsers();
        let profile = |id, pin| {
            b.candidates(
                "linux",
                &json!({"browser":{"real_profile_browser":id,"real_profile_pin":pin}}),
            )
        };
        assert_eq!(profile("edge", "")["resolved_profile"], "Profile 2")
    }
}

mod discovery {
    use super::*;
    #[test]
    fn denied() {
        let mut b = browsers();
        b.browsers.get_mut("chrome").unwrap().readable = false;
        let v = b.candidates("linux", &json!({}));
        assert_eq!(v["browsers"][0]["access_denied"], true);
        assert_eq!(v["browsers"][0]["profiles"], json!([]))
    }
    #[test]
    fn missing() {
        let mut b = browsers();
        b.browsers.get_mut("chrome").unwrap().exists = false;
        let v = b.candidates("linux", &json!({}));
        assert_eq!(v["browsers"][0]["access_denied"], false);
        assert_eq!(v["browsers"][0]["has_profile"], false)
    }
    #[test]
    fn uninstalled() {
        let mut b = browsers();
        b.browsers.get_mut("chrome").unwrap().installed = false;
        let v = b.candidates("linux", &json!({}));
        assert!(v["resolved_browser"].is_null());
        assert!(v["error"].is_string())
    }
    #[test]
    fn no_default() {
        let mut b = browsers();
        b.detected = None;
        let v = b.candidates("linux", &json!({}));
        assert!(v["error"].is_string());
        assert!(v["resolved_browser"].is_null())
    }
    #[test]
    fn beta() {
        let mut b = browsers();
        b.unsupported_channel = true;
        let v = b.candidates("linux", &json!({}));
        assert_eq!(v["detected_unsupported_channel"], true);
        assert!(v["detected_default"].is_null())
    }
    #[test]
    fn override_beta() {
        let mut b = browsers();
        b.unsupported_channel = true;
        let v = b.candidates("linux", &json!({"browser":{"real_profile_browser":"edge"}}));
        assert_eq!(v["resolved_browser"], "edge")
    }
    #[test]
    fn running() {
        let mut b = browsers();
        b.running = Some(("edge".into(), "Default".into()));
        let v = b.candidates("linux", &json!({}));
        assert_eq!(v["resolved_browser"], "edge");
        assert_eq!(v["resolved_profile"], "Default")
    }
    #[test]
    fn pending() {
        let mut b = browsers();
        b.detected = None;
        b.running = Some(("chrome".into(), "Default".into()));
        let v = b.candidates("linux", &json!({}));
        assert_eq!(v["resolved_browser"], "chrome");
        assert!(v["error"].is_string())
    }
    #[test]
    fn conflict() {
        let mut b = browsers();
        b.running = Some(("edge".into(), "Default".into()));
        let v = b.candidates("darwin", &json!({"browser":{"engine":"LightPanda"}}));
        assert!(v["resolved_browser"].is_null());
        assert!(v["error"].is_string())
    }
    #[test]
    fn last_used() {
        let mut b = browsers();
        b.browsers.get_mut("chrome").unwrap().last_used = None;
        let v = b.candidates("linux", &json!({}));
        assert_eq!(v["resolved_profile"], "Default")
    }
}

mod linux {
    use super::*;
    #[test]
    fn browser() {
        let os = "linux";
        let v = browsers().candidates(os, &json!({}));
        assert_eq!(v["platform"], "Linux");
        assert_eq!(v["supported"], true)
    }
    #[test]
    fn platform() {
        let os = "linux";
        let v = driver().status(os);
        assert_eq!(v["platform_supported"], true);
        assert_eq!(v["can_grant"], false)
    }
    #[test]
    fn missing() {
        let os = "linux";
        let v = ComputerSnapshot::default().status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["installed"], false)
    }
    #[test]
    fn healthy() {
        let os = "linux";
        let v = driver().status(os);
        assert_eq!(v["ready"], true);
        assert_eq!(v["version"], "1");
        assert_eq!(v["checks"], json!([{"ok":true}]))
    }
    #[test]
    fn failed() {
        let os = "linux";
        let v = ComputerSnapshot {
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false)
    }
    #[test]
    fn partial() {
        let os = "linux";
        let v = ComputerSnapshot {
            accessibility: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], true)
    }
    #[test]
    fn recording() {
        let os = "linux";
        let v = ComputerSnapshot {
            screen_recording: None,
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], true)
    }
    #[test]
    fn fields() {
        let os = "linux";
        let v = driver().status(os);
        for key in [
            "source",
            "accessibility",
            "screen_recording",
            "screen_recording_capturable",
        ] {
            assert!(v[key].is_null())
        }
    }
    #[test]
    fn error() {
        let os = "linux";
        let v = ComputerSnapshot {
            error: Some("offline".into()),
            ..driver()
        }
        .status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["error"], "offline")
    }
    #[test]
    fn alternate() {
        let os = "linux";
        let v = ComputerSnapshot {
            alternate: true,
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false);
        assert_eq!(v["can_grant"], false);
        assert_eq!(v["checks"], json!([]));
        assert!(v["source"].is_null())
    }
}

mod win32 {
    use super::*;
    #[test]
    fn browser() {
        let os = "win32";
        let v = browsers().candidates(os, &json!({}));
        assert_eq!(v["platform"], "Windows");
        assert_eq!(v["supported"], true)
    }
    #[test]
    fn platform() {
        let os = "win32";
        let v = driver().status(os);
        assert_eq!(v["platform_supported"], true);
        assert_eq!(v["can_grant"], false)
    }
    #[test]
    fn missing() {
        let os = "win32";
        let v = ComputerSnapshot::default().status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["installed"], false)
    }
    #[test]
    fn healthy() {
        let os = "win32";
        let v = driver().status(os);
        assert_eq!(v["ready"], true);
        assert_eq!(v["version"], "1");
        assert_eq!(v["checks"], json!([{"ok":true}]))
    }
    #[test]
    fn failed() {
        let os = "win32";
        let v = ComputerSnapshot {
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false)
    }
    #[test]
    fn partial() {
        let os = "win32";
        let v = ComputerSnapshot {
            accessibility: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], true)
    }
    #[test]
    fn recording() {
        let os = "win32";
        let v = ComputerSnapshot {
            screen_recording: None,
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], true)
    }
    #[test]
    fn fields() {
        let os = "win32";
        let v = driver().status(os);
        for key in [
            "source",
            "accessibility",
            "screen_recording",
            "screen_recording_capturable",
        ] {
            assert!(v[key].is_null())
        }
    }
    #[test]
    fn error() {
        let os = "win32";
        let v = ComputerSnapshot {
            error: Some("offline".into()),
            ..driver()
        }
        .status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["error"], "offline")
    }
    #[test]
    fn alternate() {
        let os = "win32";
        let v = ComputerSnapshot {
            alternate: true,
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false);
        assert_eq!(v["can_grant"], false);
        assert_eq!(v["checks"], json!([]));
        assert!(v["source"].is_null())
    }
}

mod darwin {
    use super::*;
    #[test]
    fn browser() {
        let os = "darwin";
        let v = browsers().candidates(os, &json!({}));
        assert_eq!(v["platform"], "Darwin");
        assert_eq!(v["supported"], true)
    }
    #[test]
    fn platform() {
        let os = "darwin";
        let v = driver().status(os);
        assert_eq!(v["platform_supported"], true);
        assert_eq!(v["can_grant"], true)
    }
    #[test]
    fn missing() {
        let os = "darwin";
        let v = ComputerSnapshot::default().status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["installed"], false)
    }
    #[test]
    fn healthy() {
        let os = "darwin";
        let v = driver().status(os);
        assert_eq!(v["ready"], true);
        assert_eq!(v["version"], "1");
        assert_eq!(v["checks"], json!([{"ok":true}]))
    }
    #[test]
    fn failed() {
        let os = "darwin";
        let v = ComputerSnapshot {
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], true)
    }
    #[test]
    fn partial() {
        let os = "darwin";
        let v = ComputerSnapshot {
            accessibility: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false)
    }
    #[test]
    fn recording() {
        let os = "darwin";
        let v = ComputerSnapshot {
            screen_recording: None,
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false)
    }
    #[test]
    fn fields() {
        let os = "darwin";
        let v = driver().status(os);
        for key in [
            "source",
            "accessibility",
            "screen_recording",
            "screen_recording_capturable",
        ] {
            assert!(!v[key].is_null())
        }
    }
    #[test]
    fn error() {
        let os = "darwin";
        let v = ComputerSnapshot {
            error: Some("offline".into()),
            ..driver()
        }
        .status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["error"], "offline")
    }
    #[test]
    fn alternate() {
        let os = "darwin";
        let v = ComputerSnapshot {
            alternate: true,
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false);
        assert_eq!(v["can_grant"], false);
        assert_eq!(v["checks"], json!([]));
        assert!(v["source"].is_null())
    }
}

mod freebsd {
    use super::*;
    #[test]
    fn browser() {
        let os = "freebsd";
        let v = browsers().candidates(os, &json!({}));
        assert_eq!(v["platform"], "freebsd");
        assert_eq!(v["supported"], false)
    }
    #[test]
    fn platform() {
        let os = "freebsd";
        let v = driver().status(os);
        assert_eq!(v["platform_supported"], false);
        assert_eq!(v["can_grant"], false)
    }
    #[test]
    fn missing() {
        let os = "freebsd";
        let v = ComputerSnapshot::default().status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["installed"], false)
    }
    #[test]
    fn healthy() {
        let os = "freebsd";
        let v = driver().status(os);
        assert_eq!(v["ready"], true);
        assert_eq!(v["version"], "1");
        assert_eq!(v["checks"], json!([{"ok":true}]))
    }
    #[test]
    fn failed() {
        let os = "freebsd";
        let v = ComputerSnapshot {
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false)
    }
    #[test]
    fn partial() {
        let os = "freebsd";
        let v = ComputerSnapshot {
            accessibility: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], true)
    }
    #[test]
    fn recording() {
        let os = "freebsd";
        let v = ComputerSnapshot {
            screen_recording: None,
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], true)
    }
    #[test]
    fn fields() {
        let os = "freebsd";
        let v = driver().status(os);
        for key in [
            "source",
            "accessibility",
            "screen_recording",
            "screen_recording_capturable",
        ] {
            assert!(v[key].is_null())
        }
    }
    #[test]
    fn error() {
        let os = "freebsd";
        let v = ComputerSnapshot {
            error: Some("offline".into()),
            ..driver()
        }
        .status(os);
        assert!(v["ready"].is_null());
        assert_eq!(v["error"], "offline")
    }
    #[test]
    fn alternate() {
        let os = "freebsd";
        let v = ComputerSnapshot {
            alternate: true,
            doctor: Some(false),
            ..driver()
        }
        .status(os);
        assert_eq!(v["ready"], false);
        assert_eq!(v["can_grant"], false);
        assert_eq!(v["checks"], json!([]));
        assert!(v["source"].is_null())
    }
}
