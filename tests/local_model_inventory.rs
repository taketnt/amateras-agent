use amateras_agent::hermes_cli::{
    local_runtime::{estimator::HardwareBudget, hardware::NvidiaSample},
    web_routers::local_models::*,
};
use serde_json::json;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&path).unwrap();
        loop {
            let child = path.join(format!(
                "staged-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&child) {
                Ok(()) => return Self(child),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn file(&self, name: &str, len: usize) -> PathBuf {
        let file = self.0.join(name);
        fs::write(&file, vec![0; len]).unwrap();
        file
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

mod labels {
    use super::*;
    #[test]
    fn zero() {
        assert_eq!(human_gb(0), "0.0 GB")
    }
    #[test]
    fn small() {
        assert_eq!(human_gb(100), "0.0 GB")
    }
    #[test]
    fn gib() {
        assert_eq!(human_gb(1073741824), "1.0 GB")
    }
    #[test]
    fn half() {
        assert_eq!(human_gb(536870912), "0.5 GB")
    }
    #[test]
    fn large() {
        assert_eq!(human_gb(12884901888), "12.0 GB")
    }
    #[test]
    fn under() {
        assert_eq!(context_label(1000), "0K")
    }
    #[test]
    fn exact() {
        assert_eq!(context_label(1024), "1K")
    }
    #[test]
    fn partial() {
        assert_eq!(context_label(2047), "1K")
    }
    #[test]
    fn long() {
        assert_eq!(context_label(131072), "128K")
    }
    #[test]
    fn same() {
        assert!(!needs_engine("b102", "b102"))
    }
    #[test]
    fn newer() {
        assert!(!needs_engine("b102", "b99"))
    }
    #[test]
    fn old() {
        assert!(needs_engine("b99", "b102"))
    }
    #[test]
    fn bare() {
        assert!(needs_engine("101", "b102"))
    }
    #[test]
    fn absent() {
        assert!(!needs_engine("", ""))
    }
    #[test]
    fn unknown() {
        assert!(needs_engine("unknown", "b100"))
    }
    #[test]
    fn bad_min() {
        assert!(needs_engine("b100", "invalid"))
    }
}

mod staging {
    use super::*;
    #[test]
    fn one() {
        let dir = Temp::new();
        let p = dir.file("mini.gguf", 23);
        assert_eq!(
            staged_row(&p),
            Some(json!({"id":"mini","size_bytes":23,"size_label":"0.0 GB"}))
        )
    }
    #[test]
    fn missing() {
        let dir = Temp::new();
        assert!(staged_row(&dir.0.join("lost.gguf")).is_none())
    }
    #[test]
    fn invalid() {
        let dir = Temp::new();
        assert!(staged_row(&dir.file("mini.zip", 3)).is_none())
    }
    #[test]
    fn no_name() {
        let dir = Temp::new();
        assert!(staged_row(&dir.file(".gguf", 3)).is_none())
    }
    #[test]
    fn directory() {
        let dir = Temp::new();
        let p = dir.0.join("folder.gguf");
        fs::create_dir(&p).unwrap();
        assert!(staged_row(&p).is_none())
    }
    #[test]
    fn split() {
        let dir = Temp::new();
        let a = dir.file("tiny-00001-of-00002.gguf", 3);
        dir.file("tiny-00002-of-00002.gguf", 13);
        assert_eq!(staged_row(&a).unwrap()["size_bytes"], 16);
        assert_eq!(staged_rows(&dir.0).len(), 1)
    }
    #[test]
    fn tail() {
        let dir = Temp::new();
        dir.file("tiny-00001-of-00002.gguf", 3);
        let b = dir.file("tiny-00002-of-00002.gguf", 13);
        assert!(staged_row(&b).is_none())
    }
    #[test]
    fn incomplete() {
        let dir = Temp::new();
        let a = dir.file("tiny-00001-of-00003.gguf", 3);
        dir.file("tiny-00003-of-00003.gguf", 5);
        assert!(staged_row(&a).is_none())
    }
    #[test]
    fn gone() {
        let dir = Temp::new();
        let a = dir.file("tiny-00001-of-00002.gguf", 3);
        let b = dir.file("tiny-00002-of-00002.gguf", 13);
        fs::remove_file(b).unwrap();
        assert!(staged_rows(&dir.0).is_empty());
        assert!(staged_row(&a).is_none())
    }
    #[test]
    fn sorted() {
        let dir = Temp::new();
        dir.file("b.gguf", 12);
        dir.file("a.gguf", 13);
        assert_eq!(staged_rows(&dir.0)[0]["id"], "a")
    }
    #[test]
    fn empty() {
        let dir = Temp::new();
        assert!(staged_rows(&dir.0).is_empty())
    }
    #[test]
    fn missing_dir() {
        let dir = Temp::new();
        assert!(staged_rows(&dir.0.join("absent")).is_empty())
    }
}

mod active {
    use super::*;
    #[test]
    fn canonical() {
        assert_eq!(
            active_model(&json!({"model":{"provider":"llamacpp","default":" id "}})),
            Some("id")
        )
    }
    #[test]
    fn dotted() {
        assert_eq!(
            active_model(&json!({"model":{"provider":"llama.cpp","default":" id "}})),
            Some("id")
        )
    }
    #[test]
    fn dash() {
        assert_eq!(
            active_model(&json!({"model":{"provider":"llama-cpp","default":" id "}})),
            Some("id")
        )
    }
    #[test]
    fn case() {
        assert_eq!(
            active_model(&json!({"model":{"provider":" LLAMA.CPP ","default":" id "}})),
            Some("id")
        )
    }
    #[test]
    fn other() {
        assert_eq!(
            active_model(&json!({"model":{"provider":"custom","default":"id"}})),
            None
        )
    }
    #[test]
    fn legacy() {
        assert_eq!(
            active_model(&json!({"model":{"provider":"llamacpp","name":"old"}})),
            Some("old")
        )
    }
    #[test]
    fn blank() {
        assert_eq!(
            active_model(&json!({"model":{"provider":"llamacpp","default":" "}})),
            None
        )
    }
    #[test]
    fn fallback() {
        assert_eq!(
            active_model(&json!({"model":{"provider":"llamacpp","default":"","name":"old"}})),
            Some("old")
        )
    }
    #[test]
    fn string() {
        assert_eq!(active_model(&json!({"model":"a"})), None)
    }
}

mod resident {
    use super::*;
    #[test]
    fn window() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert_eq!(placement["a"]["window"], 65536)
    }
    #[test]
    fn label() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert_eq!(placement["a"]["window_label"], "64K")
    }
    #[test]
    fn spill() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert_eq!(placement["a"]["spilled"], true)
    }
    #[test]
    fn granted() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert_eq!(placement["a"]["granted_window"], 32768)
    }
    #[test]
    fn actual() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert_eq!(placement["a"]["granted_window_label"], "32K")
    }
    #[test]
    fn pending() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert_eq!(loaded["b"], "loading");
        assert!(placement["b"].get("granted_window").is_none())
    }
    #[test]
    fn no_facts() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert!(placement.get("c").is_none());
        assert_eq!(loaded["c"], "loaded")
    }
    #[test]
    fn unloaded() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert!(placement.get("d").is_none());
        assert!(loaded.get("d").is_none())
    }
    #[test]
    fn fields() {
        let (loaded, placement) = resident_models(
            &json!({"data":[{"id":"a","status":{"value":"ready"}},{"id":"b","status":{"value":"loading"}},{"id":"c","status":{"value":"loaded"}},{"id":"d","status":{"value":"failed"}},{"id":"e"},{"status":{"value":"ready"}}]}),
            &json!({"a":{"window":65536,"spilled":true},"b":{"window":4096},"d":{"window":2048}}),
            &json!({"a":{"default_generation_settings":{"n_ctx":"32768"}},"b":{"default_generation_settings":{"n_ctx":1024}}}),
        );
        assert_eq!(loaded.as_object().unwrap().len(), 3);
        assert_eq!(placement["b"]["spilled"], false)
    }
}

mod budget {
    use super::*;
    #[test]
    fn name() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["gpu_name"], json!("demo"))
    }
    #[test]
    fn usage() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["gpu_util_percent"], json!(42))
    }
    #[test]
    fn used() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["vram_used_bytes"], json!(11))
    }
    #[test]
    fn total() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["vram_total_bytes"], json!(8589934592u64))
    }
    #[test]
    fn usable() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["vram_usable_bytes"], json!(6442450944u64))
    }
    #[test]
    fn unified() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["uma"], json!(true))
    }
    #[test]
    fn ram() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["ram_total_bytes"], json!(30))
    }
    #[test]
    fn available() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["ram_available_bytes"], json!(20))
    }
    #[test]
    fn label() {
        let b = HardwareBudget {
            total_device_bytes: 8 << 30,
            usable_vram_bytes: 6 << 30,
            uma: true,
            ..Default::default()
        };
        let sample = NvidiaSample {
            gpu_name: "demo".into(),
            gpu_util_percent: 42,
            total_bytes: 15,
            used_bytes: 11,
            free_bytes: 4,
            gpu_pci_id: None,
        };
        let r = hardware_view(&b, 30, 20, Some(&sample));
        assert_eq!(r["vram_label"], json!("8.0 GB"))
    }
}

mod status {
    use super::*;
    #[test]
    fn installed() {
        let mut s = RuntimeStatus::default();
        assert!(s.endpoint.is_none());
        s.installed = Some(("metal".into(), "b90".into()));
        assert_eq!(s.view()["runtime_backend"], "metal");
        assert_eq!(s.tag(), "b90")
    }
    #[test]
    fn not_installed() {
        let s = RuntimeStatus {
            configured_tag: "b99".into(),
            ..Default::default()
        };
        assert_eq!(s.view()["tag"], "b99");
        assert_eq!(s.view()["runtime_installed"], false)
    }
    #[test]
    fn disabled() {
        let s = RuntimeStatus {
            installed: Some(("metal".into(), "b90".into())),
            ..Default::default()
        };
        assert_eq!(s.view()["update_available"], false)
    }
    #[test]
    fn enabled() {
        let s = RuntimeStatus {
            config: json!({"local_runtime":{"enabled":true}}),
            installed: Some(("cpu".into(), "b1".into())),
            ..Default::default()
        };
        assert_eq!(s.view()["update_available"], true)
    }
    #[test]
    fn current() {
        let s = RuntimeStatus {
            config: json!({"local_runtime":{"enabled":true}}),
            installed: Some(("cpu".into(), "b1".into())),
            package_current: true,
            ..Default::default()
        };
        assert_eq!(s.view()["update_available"], false)
    }
    #[test]
    fn stopped() {
        let s = RuntimeStatus {
            router: json!({"data":[{"id":"x","status":{"value":"loaded"}}]}),
            ..Default::default()
        };
        assert_eq!(s.view()["loaded_models"], json!({}))
    }
    #[test]
    fn running() {
        let s = RuntimeStatus {
            endpoint: Some("http://localhost:8080".into()),
            ..Default::default()
        };
        assert_eq!(s.view()["server_running"], true)
    }
    #[test]
    fn hide() {
        let s = RuntimeStatus {
            endpoint: Some("https://example.org/?token=hide".into()),
            ..Default::default()
        };
        assert!(s.view()["server_base_url"].is_null())
    }
    #[test]
    fn loading() {
        let s = RuntimeStatus {
            loading: json!({"id":{"stage":"load","percent":127,"value":1.0,"private":"secret"}}),
            ..Default::default()
        };
        assert_eq!(
            s.view()["loading"]["id"],
            json!({"stage":"load","percent":100,"value":1.0})
        )
    }
    #[test]
    fn broken() {
        let s = RuntimeStatus {
            loading: json!({"id":{"value":null}}),
            ..Default::default()
        };
        assert_eq!(s.view()["loading"], json!({}))
    }
    #[test]
    fn secrets() {
        let s = RuntimeStatus {
            config: json!({"api_key":"secret"}),
            ..Default::default()
        };
        assert!(!s.view().to_string().contains("secret"))
    }
}
