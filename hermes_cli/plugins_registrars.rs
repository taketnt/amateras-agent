use super::plugins_load_guard::LoadGuard;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Key {
    scope: String,
    family: String,
    name: String,
}

fn key(scope: &str, family: &str, name: &str) -> Result<Key, &'static str> {
    let name = name.trim();
    if scope.trim().is_empty() || name.is_empty() || name.chars().any(char::is_control) {
        return Err("missing scope or invalid provider identity");
    }
    let normalized = match family {
        "web_search" if name == "exa" => name.into(),
        "delegation" if name.eq_ignore_ascii_case("default") => "default".into(),
        "secret_source" | "skill_catalog" => name.into(),
        _ => return Err("unsupported provider"),
    };
    Ok(Key {
        scope: scope.into(),
        family: family.into(),
        name: normalized,
    })
}

#[derive(Default)]
pub struct ScopedProviders {
    providers: BTreeMap<Key, (String, u64)>,
}

impl ScopedProviders {
    pub fn has_scoped_provider(&self, family: &str, name: &str, scope: &str) -> bool {
        key(scope, family, name).is_ok_and(|k| self.providers.contains_key(&k))
    }

    pub fn register_scoped_provider(
        &mut self,
        scope: &str,
        family: &str,
        name: &str,
        owner: (&str, u64),
        guard: &LoadGuard,
        authorize: impl FnOnce(&str, &str, &str) -> bool,
    ) -> Result<(), &'static str> {
        let k = key(scope, family, name)?;
        if owner.0.is_empty() || !authorize(owner.0, family, &k.name) {
            return Err("provider registration refused");
        }
        if self.providers.contains_key(&k) {
            return Err("provider already registered");
        }
        guard
            .register("register_scoped_provider", || {
                self.providers.insert(k, (owner.0.to_owned(), owner.1));
            })
            .ok_or("abandoned plugin load")
    }

    pub fn unregister(&mut self, scope: &str, owner: (&str, u64)) {
        self.providers
            .retain(|k, v| k.scope != scope || (v.0.as_str(), v.1) != owner);
    }
}

#[test]
fn unloading_a_previous_generation_keeps_new_owner() {
    let mut r = ScopedProviders::default();
    r.register_scoped_provider(
        "a",
        "web_search",
        "exa",
        ("search", 2),
        &LoadGuard::default(),
        |_, _, _| true,
    )
    .unwrap();
    r.unregister("a", ("search", 1));
    assert!(r.has_scoped_provider("web_search", "exa", "a"));
    assert!(!r.has_scoped_provider("web_search", "exa", "b"));
}

crate::native::inputs::fields! {
    Options {
        admit,
        article => "a",
        context_register,
        identity,
        normalize => "strip",
        param,
        register,
        reject_message,
    }
}

crate::native::inputs::required! {
    Options {
        context_register,
        descriptor_key,
        reject_message,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Options {
        descriptor_key,
    }
}

crate::native::inputs::checks! {
    Options {
        has_context_register ["context_register"] truthy,
        has_descriptor_key ["descriptor_key"] truthy,
    }
}
