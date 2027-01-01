use amateras_agent::hermes_cli::tools_config_providers::*;
use serde_json::{json, Value};
mod browser_engine {
    use super::*;
    #[test]
    fn writes() {
        let g = "browser";
        let row = json!({"browser_engine":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"browser":{"engine":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "browser";
        let row = json!({"browser_engine":"sample"});
        let cfg = json!({"browser":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "browser";
        let row = json!({"browser_engine":"sample"});
        assert!(active_selection(
            &json!({"browser":{"engine":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"browser":{"engine":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "browser";
        let row = json!({"browser_engine":"sample"});
        let cfg = json!({"browser":{"engine":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["browser.engine"]
        )
    }
    #[test]
    fn invalid() {
        let g = "browser";
        let row = json!({"browser_engine":"sample"});
        assert!(provider_selection(&json!({"browser":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod browser_provider {
    use super::*;
    #[test]
    fn writes() {
        let g = "browser";
        let row = json!({"browser_provider":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"browser":{"cloud_provider":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "browser";
        let row = json!({"browser_provider":"sample"});
        let cfg = json!({"browser":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "browser";
        let row = json!({"browser_provider":"sample"});
        assert!(active_selection(
            &json!({"browser":{"cloud_provider":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"browser":{"cloud_provider":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "browser";
        let row = json!({"browser_provider":"sample"});
        let cfg = json!({"browser":{"cloud_provider":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["browser.cloud_provider"]
        )
    }
    #[test]
    fn invalid() {
        let g = "browser";
        let row = json!({"browser_provider":"sample"});
        assert!(provider_selection(&json!({"browser":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod tts_provider {
    use super::*;
    #[test]
    fn writes() {
        let g = "tts";
        let row = json!({"tts_provider":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"tts":{"provider":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "tts";
        let row = json!({"tts_provider":"sample"});
        let cfg = json!({"tts":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "tts";
        let row = json!({"tts_provider":"sample"});
        assert!(active_selection(
            &json!({"tts":{"provider":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"tts":{"provider":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "tts";
        let row = json!({"tts_provider":"sample"});
        let cfg = json!({"tts":{"provider":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["tts.provider"]
        )
    }
    #[test]
    fn invalid() {
        let g = "tts";
        let row = json!({"tts_provider":"sample"});
        assert!(provider_selection(&json!({"tts":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod stt_provider {
    use super::*;
    #[test]
    fn writes() {
        let g = "stt";
        let row = json!({"stt_provider":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"stt":{"provider":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "stt";
        let row = json!({"stt_provider":"sample"});
        let cfg = json!({"stt":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "stt";
        let row = json!({"stt_provider":"sample"});
        assert!(active_selection(
            &json!({"stt":{"provider":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"stt":{"provider":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "stt";
        let row = json!({"stt_provider":"sample"});
        let cfg = json!({"stt":{"provider":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["stt.provider"]
        )
    }
    #[test]
    fn invalid() {
        let g = "stt";
        let row = json!({"stt_provider":"sample"});
        assert!(provider_selection(&json!({"stt":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod x_search_provider {
    use super::*;
    #[test]
    fn writes() {
        let g = "x_search";
        let row = json!({"x_search_provider":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"x_search":{"provider":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "x_search";
        let row = json!({"x_search_provider":"sample"});
        let cfg = json!({"x_search":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "x_search";
        let row = json!({"x_search_provider":"sample"});
        assert!(active_selection(
            &json!({"x_search":{"provider":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"x_search":{"provider":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "x_search";
        let row = json!({"x_search_provider":"sample"});
        let cfg = json!({"x_search":{"provider":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["x_search.provider"]
        )
    }
    #[test]
    fn invalid() {
        let g = "x_search";
        let row = json!({"x_search_provider":"sample"});
        assert!(provider_selection(&json!({"x_search":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod computer_use_backend {
    use super::*;
    #[test]
    fn writes() {
        let g = "computer_use";
        let row = json!({"computer_use_backend":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"computer_use":{"backend":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "computer_use";
        let row = json!({"computer_use_backend":"sample"});
        let cfg = json!({"computer_use":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "computer_use";
        let row = json!({"computer_use_backend":"sample"});
        assert!(active_selection(
            &json!({"computer_use":{"backend":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"computer_use":{"backend":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "computer_use";
        let row = json!({"computer_use_backend":"sample"});
        let cfg = json!({"computer_use":{"backend":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["computer_use.backend"]
        )
    }
    #[test]
    fn invalid() {
        let g = "computer_use";
        let row = json!({"computer_use_backend":"sample"});
        assert!(provider_selection(&json!({"computer_use":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod image_gen_plugin_name {
    use super::*;
    #[test]
    fn writes() {
        let g = "image_gen";
        let row = json!({"image_gen_plugin_name":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"image_gen":{"provider":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "image_gen";
        let row = json!({"image_gen_plugin_name":"sample"});
        let cfg = json!({"image_gen":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "image_gen";
        let row = json!({"image_gen_plugin_name":"sample"});
        assert!(active_selection(
            &json!({"image_gen":{"provider":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"image_gen":{"provider":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "image_gen";
        let row = json!({"image_gen_plugin_name":"sample"});
        let cfg = json!({"image_gen":{"provider":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["image_gen.provider"]
        )
    }
    #[test]
    fn invalid() {
        let g = "image_gen";
        let row = json!({"image_gen_plugin_name":"sample"});
        assert!(provider_selection(&json!({"image_gen":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod imagegen_backend {
    use super::*;
    #[test]
    fn writes() {
        let g = "image_gen";
        let row = json!({"imagegen_backend":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"image_gen":{"provider":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "image_gen";
        let row = json!({"imagegen_backend":"sample"});
        let cfg = json!({"image_gen":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "image_gen";
        let row = json!({"imagegen_backend":"sample"});
        assert!(active_selection(
            &json!({"image_gen":{"provider":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"image_gen":{"provider":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "image_gen";
        let row = json!({"imagegen_backend":"sample"});
        let cfg = json!({"image_gen":{"provider":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["image_gen.provider"]
        )
    }
    #[test]
    fn invalid() {
        let g = "image_gen";
        let row = json!({"imagegen_backend":"sample"});
        assert!(provider_selection(&json!({"image_gen":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod video_gen_plugin_name {
    use super::*;
    #[test]
    fn writes() {
        let g = "video_gen";
        let row = json!({"video_gen_plugin_name":"sample"});
        let cfg = provider_selection(&json!({}), g, &row, None).unwrap();
        assert_eq!(cfg, json!({"video_gen":{"provider":"sample"}}))
    }
    #[test]
    fn preserves() {
        let g = "video_gen";
        let row = json!({"video_gen_plugin_name":"sample"});
        let cfg = json!({"video_gen":{"use_gateway":true,"model":"custom"},"keep":7});
        let next = provider_selection(&cfg, g, &row, None).unwrap();
        assert_eq!(next[g]["model"], "custom");
        assert!(next[g].get("use_gateway").is_none());
        assert_eq!(next["keep"], 7);
        assert_eq!(cfg[g]["use_gateway"], true)
    }
    #[test]
    fn active() {
        let g = "video_gen";
        let row = json!({"video_gen_plugin_name":"sample"});
        assert!(active_selection(
            &json!({"video_gen":{"provider":" SAMPLE "}}),
            g,
            &row
        ));
        assert!(!active_selection(
            &json!({"video_gen":{"provider":"other"}}),
            g,
            &row
        ))
    }
    #[test]
    fn keys() {
        let g = "video_gen";
        let row = json!({"video_gen_plugin_name":"sample"});
        let cfg = json!({"video_gen":{"provider":"sample"}});
        assert_eq!(
            provider_selection_keys(&cfg, g, &[row])
                .into_iter()
                .collect::<Vec<_>>(),
            ["video_gen.provider"]
        )
    }
    #[test]
    fn invalid() {
        let g = "video_gen";
        let row = json!({"video_gen_plugin_name":"sample"});
        assert!(provider_selection(&json!({"video_gen":[]}), g, &row, None).is_err());
        assert!(provider_selection(&json!({}), g, &row, Some("search")).is_err())
    }
}

mod web {
    use super::*;
    #[test]
    fn search() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        let x = provider_selection(&cfg, "web", &row, Some("search")).unwrap();
        assert_eq!(x["web"]["extract_backend"], "other");
        assert_eq!(x["web"]["search_backend"], "exa");
        assert!(active_selection(&x, "web", &row))
    }
    #[test]
    fn extract() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        let x = provider_selection(&cfg, "web", &row, Some("extract")).unwrap();
        assert_eq!(x["web"]["search_backend"], "other");
        assert_eq!(x["web"]["extract_backend"], "exa");
        assert_eq!(x["web"]["provider_tier"], json!({"other":"free"}))
    }
    #[test]
    fn both() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        assert_eq!(
            provider_selection(&cfg, "web", &row, None).unwrap(),
            json!({"web":{"backend":"exa","provider_tier":{"other":"free"}}})
        )
    }
    #[test]
    fn overrides() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        let keys = provider_selection_keys(&cfg, "web", &[row]);
        assert_eq!(
            keys.into_iter().collect::<Vec<_>>(),
            [
                "web.backend",
                "web.extract_backend",
                "web.provider_tier.exa",
                "web.search_backend",
                "web.use_gateway"
            ]
        )
    }
    #[test]
    fn bad_cap() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        for cap in ["", "audio", "search_backend", "search.key"] {
            assert!(provider_selection(&cfg, "web", &row, Some(cap)).is_err())
        }
    }
    #[test]
    fn bad_group() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        assert!(provider_selection(&cfg, "unknown", &row, None).is_err())
    }
    #[test]
    fn bad_root() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        assert!(provider_selection(&Value::Null, "web", &row, None).is_err());
        assert!(provider_selection(&cfg, "web", &Value::Null, None).is_err())
    }
    #[test]
    fn managed() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        for key in ["requires_nous_auth", "managed_nous_feature"] {
            let mut r = row.clone();
            r[key] = true.into();
            assert!(provider_selection(&cfg, "web", &r, None).is_err());
            assert!(provider_selection_keys(&cfg, "web", &[r]).is_empty())
        }
    }
    #[test]
    fn unsupported() {
        let row = json!({"web_backend":"exa"});
        let cfg = json!({"web":{"backend":"old","provider_tier":{"exa":"paid","other":"free"},"use_gateway":true,"extract_backend":"other","search_backend":"other"}});
        let mut r = row;
        r["web_backend"] = "unknown".into();
        assert!(provider_selection(&cfg, "web", &r, None).is_err());
        assert!(provider_selection(&cfg, "web", &r, Some("search")).is_err())
    }
}
