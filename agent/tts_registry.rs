use super::{
    provider_registry::{lower_key, ProviderRegistry},
    tts_provider::TtsProvider,
};
use crate::speech::command_provider::BUILTIN_TTS_PROVIDERS;
use std::sync::{OnceLock, RwLock};
pub type TtsRegistry = ProviderRegistry<dyn TtsProvider>;
pub fn registry() -> &'static RwLock<TtsRegistry> {
    static INSTANCE: OnceLock<RwLock<TtsRegistry>> = OnceLock::new();
    INSTANCE.get_or_init(|| RwLock::new(ProviderRegistry::new(lower_key, BUILTIN_TTS_PROVIDERS)))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{
        provider_base::{CatalogProviderBase, ProviderBase},
        tts_provider::{resolve_output_format, Options},
    };
    use std::{path::Path, sync::Arc};
    struct Local;
    impl CatalogProviderBase for Local {
        fn catalog_name(&self) -> &str {
            "LocalVoice"
        }
    }
    impl TtsProvider for Local {
        fn synthesize(&self, _: &str, output: &Path, _: &Options<'_>) -> Result<String, String> {
            Ok(output.to_string_lossy().into_owned())
        }
    }
    #[test]
    fn scoped_override_and_stale_restore() {
        assert_eq!(Local.display_name(), "Localvoice");
        let mut r = TtsRegistry::new(lower_key, &[]);
        let home = Path::new("profile-a");
        let first: Arc<dyn TtsProvider> = Arc::new(Local);
        let second: Arc<dyn TtsProvider> = Arc::new(Local);
        assert!(r.register(first.clone(), None).unwrap());
        assert!(r.register(second.clone(), Some(home)).unwrap());
        assert!(Arc::ptr_eq(
            &r.get_provider(" LOCALVOICE ", home).unwrap(),
            &second
        ));
        assert!(Arc::ptr_eq(
            &r.get_provider("localvoice", Path::new("profile-b"))
                .unwrap(),
            &first
        ));
        assert!(!r.restore_registration("localvoice", &first, None, Some(home)));
        assert!(r.restore_registration("localvoice", &second, None, Some(home)));
        assert_eq!(r.registry_generation(home), (1, 2));
        assert!(Arc::ptr_eq(
            &r.get_provider("localvoice", home).unwrap(),
            &first
        ));
        assert!(!TtsRegistry::new(lower_key, &["localvoice"])
            .register(first, None)
            .unwrap());
        assert_eq!(Options::default().output_format(true), "opus");
        assert_eq!(resolve_output_format(Some(" WAV ")), "wav");
        assert_eq!(resolve_output_format(Some("invalid")), "mp3");
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;
    use crate::agent::{provider_base::CatalogProviderBase, tts_provider::Options};
    use crate::speech::synthesis::plugins::dispatch_registered;
    use std::{path::Path, sync::Arc};
    struct Probe;
    impl CatalogProviderBase for Probe {
        fn catalog_name(&self) -> &str {
            "probe-synth"
        }
    }
    impl TtsProvider for Probe {
        fn synthesize(
            &self,
            text: &str,
            _: &Path,
            options: &Options<'_>,
        ) -> Result<String, String> {
            assert_eq!(options.voice, Some("alpha"));
            assert_eq!(options.output_format(false), "ogg");
            Ok(format!("rendered-{text}"))
        }
    }
    #[test]
    fn dispatch_checks_scope_and_permission_before_synthesis() {
        let home = Path::new("scope-for-voice-test");
        let p: Arc<dyn TtsProvider> = Arc::new(Probe);
        assert!(registry()
            .write()
            .unwrap()
            .register(p.clone(), Some(home))
            .unwrap());
        let cfg = serde_json::json!({"voice":"alpha","output_format":"OGG"});
        let call = |path: &Path, allow: bool| {
            dispatch_registered(path, "probe-synth", &cfg, "demo", "voice.ogg", |_, _, _| {
                allow
            })
        };
        assert_eq!(call(Path::new("unrelated"), true), Ok(None));
        assert!(call(home, false).is_err());
        assert_eq!(call(home, true), Ok(Some("rendered-demo".into())));
        assert!(registry().write().unwrap().restore_registration(
            "probe-synth",
            &p,
            None,
            Some(home)
        ));
    }
}
