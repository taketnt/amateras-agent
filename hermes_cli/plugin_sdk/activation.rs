//! Activation and reverse-order cleanup for one SDK registration generation.
use super::{
    adapters::DISPOSED_ERROR,
    runtime::{self, Declaration, Kind, Provider},
    services::{bind_services, HostPolicy, Services},
    tasks::SetupTasks,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, &'static str>;
pub type Release = Box<dyn FnOnce() + Send>;

/// The registrar owns the loaded module. Every permit and registration is
/// scoped to its original owner and generation, including setup and factories.
pub trait Registrar: HostPolicy {
    fn permit(&self, plugin: &str, generation: u64, action: &str, details: &Value) -> bool;

    fn register(&self, plugin: &str, generation: u64, kind: &str, name: &str) -> Result<Release>;

    fn setup(
        &self,
        plugin: &str,
        generation: u64,
        services: Services<'_>,
        tasks: &SetupTasks,
        on_unload: &mut dyn FnMut(Release),
    ) -> Result<Option<Release>>;

    fn dispose(&self, plugin: &str, generation: u64);
}

pub struct Activation<'a, R: Registrar> {
    registrar: &'a R,
    plugin: &'a str,
    generation: u64,
    services: Services<'a>,
    tasks: SetupTasks,
    releases: Vec<Release>,
    identities: BTreeSet<(String, String)>,
    bound: bool,
    disposed: bool,
}

impl<'a, R: Registrar> Activation<'a, R> {
    pub fn new(registrar: &'a R, plugin: &'a str, generation: u64) -> Result<Self> {
        let services = bind_services(registrar, plugin, generation)?;
        Ok(Self {
            registrar,
            plugin,
            generation,
            services,
            tasks: SetupTasks::new(plugin),
            releases: Vec::new(),
            identities: BTreeSet::new(),
            bound: false,
            disposed: false,
        })
    }

    fn check(&self) -> Result<()> {
        if self.disposed {
            return Err(DISPOSED_ERROR);
        }
        self.services.ensure_active()
    }

    fn permit(&self, action: &str, details: &Value) -> Result<()> {
        self.check()?;
        if !self
            .registrar
            .permit(self.plugin, self.generation, action, details)
        {
            return Err("plugin operation refused");
        }
        self.check()
    }

    pub fn dispose(&mut self) {
        if self.disposed {
            return;
        }
        self.disposed = true;
        while let Some(release) = self.releases.pop() {
            // Continue unwinding the remaining handles if a plugin cleanup panics.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(release));
        }
        self.tasks.close();
        self.registrar.dispose(self.plugin, self.generation);
    }

    fn register(&mut self, kind: &str, name: &str) -> Result<()> {
        if name.trim().is_empty() || name.chars().any(char::is_control) {
            return Err("invalid registration name");
        }
        if !self.identities.insert((kind.into(), name.into())) {
            return Err("duplicate registration");
        }
        self.permit("register", &json!({"kind":kind,"name":name}))?;
        let release = self
            .registrar
            .register(self.plugin, self.generation, kind, name)?;
        self.releases.push(release);
        self.check()
    }

    fn bind_provider(&mut self, provider: &Provider) -> Result<()> {
        match provider.kind {
            Kind::ComputerUse => Ok(()), // resolved by the package driver
            Kind::Memory => Err("use a memory factory"),
            Kind::ContextEngine => self.register("context_engine", &provider.name),
            Kind::Other => self.register("provider", &provider.name),
        }
    }

    fn bind_items(&mut self, d: &Declaration) -> Result<()> {
        for provider in &d.providers {
            self.bind_provider(provider)?;
        }
        for (index, factory) in d.provider_factories.iter().enumerate() {
            self.permit("provider_factory", &json!({"index":index}))?;
            let provider = factory(self.services)?;
            self.check()?;
            self.bind_provider(&provider)?;
        }
        for (field, kind) in [
            ("provides_tools", "tool"),
            ("provides_hooks", "hook"),
            ("provides_middleware", "middleware"),
        ] {
            if let Some(names) = d.capabilities.get(field) {
                for name in names {
                    self.register(kind, name)?;
                }
            }
        }
        self.check()
    }

    fn activate(&mut self, d: &Declaration, start: bool) -> Result<()> {
        if self.bound {
            return Err("plugin already bound");
        }
        self.bound = true;
        let result = (|| {
            self.permit(
                if start { "start" } else { "inspect" },
                &json!(d.capabilities),
            )?;
            if start {
                self.permit("setup", &Value::Null)?;
                let releases = &mut self.releases;
                let cleanup = self.registrar.setup(
                    self.plugin,
                    self.generation,
                    self.services,
                    &self.tasks,
                    &mut |release| releases.push(release),
                )?;
                if let Some(release) = cleanup {
                    self.releases.push(release);
                }
                self.check()?;
            } else if d.memory_factory.is_some() {
                // Registration::Inspect invokes the memory factory immediately after bind.
                self.permit("memory_factory", &Value::Null)?;
            }
            self.bind_items(d)
        })();
        if result.is_err() {
            self.dispose();
        }
        result
    }

    /// Validate before invoking a registered implementation. An invalid call
    /// returns a tool error without exposing the input to the implementation.
    pub fn tool_handler(
        &self,
        name: &str,
        args: &Value,
        validate: impl FnOnce(&Value) -> Result<Value>,
        run: impl FnOnce(Services<'_>, Value) -> Result<Value>,
    ) -> Result<String> {
        if !self.identities.contains(&("tool".into(), name.into())) {
            return Err("unknown tool");
        }
        self.permit("tool", &json!({"name":name,"args":args}))?;
        let Ok(values) = validate(args) else {
            return Ok(json!({
                "error":"Invalid arguments. The tool was NOT invoked.",
                "error_type":"invalid_arguments"
            })
            .to_string());
        };
        self.check()?;
        let result = run(self.services, values)?;
        self.check()?;
        Ok(match result {
            Value::String(s) => s,
            other => other.to_string(),
        })
    }
}

impl<R: Registrar> runtime::Activation for Activation<'_, R> {
    fn legacy(&mut self) -> Result<()> {
        Err("legacy registration requires a separate host")
    }

    fn start(&mut self, declaration: &Declaration) -> Result<()> {
        self.activate(declaration, true)
    }

    fn bind(&mut self, declaration: &Declaration) -> Result<()> {
        self.activate(declaration, false)
    }

    fn register_memory_provider(&mut self, provider: Provider) -> Result<()> {
        if !self.bound || provider.kind != Kind::Memory {
            return Err("invalid memory provider");
        }
        let result = self.register("memory", &provider.name);
        if result.is_err() {
            self.dispose();
        }
        result
    }
}

impl<R: Registrar> Drop for Activation<'_, R> {
    fn drop(&mut self) {
        self.dispose();
    }
}

crate::native::failure::named! {
    ProviderRefused: ["ValueError", "Exception"],
}

#[cfg(test)]
mod tests {
    use super::super::{runtime::Activation as _, services::Service};
    use super::*;
    use std::sync::{Arc, Mutex};

    struct Host(Arc<Mutex<Vec<String>>>);

    impl HostPolicy for Host {
        fn active(&self, _: &str, generation: u64) -> bool {
            generation == 1
        }

        fn authorize(&self, _: &str, _: u64, _: Service, _: &Value) -> bool {
            false
        }

        fn invoke(&self, _: &str, _: u64, _: Service, _: &Value) -> Result<Value> {
            panic!("unexpected service invocation")
        }
    }

    impl Registrar for Host {
        fn permit(&self, _: &str, _: u64, action: &str, _: &Value) -> bool {
            action != "provider_factory"
        }

        fn register(&self, _: &str, _: u64, _: &str, name: &str) -> Result<Release> {
            let log = self.0.clone();
            let name = name.to_owned();
            Ok(Box::new(move || log.lock().unwrap().push(name)))
        }

        fn setup(
            &self,
            _: &str,
            _: u64,
            _: Services<'_>,
            _: &SetupTasks,
            _: &mut dyn FnMut(Release),
        ) -> Result<Option<Release>> {
            Ok(None)
        }

        fn dispose(&self, _: &str, _: u64) {
            self.0.lock().unwrap().push("dispose".into());
        }
    }

    #[test]
    fn denied_factory_rolls_back_once() {
        let host = Host(Default::default());
        let mut ctx = Activation::new(&host, "sample", 1).unwrap();
        let mut declaration = Declaration::default();
        for name in ["a", "b"] {
            declaration.providers.push(Provider {
                name: name.into(),
                kind: Kind::Other,
            });
        }
        declaration
            .provider_factories
            .push(|_| panic!("denied factory ran"));
        assert!(ctx.start(&declaration).is_err());
        ctx.dispose();
        assert_eq!(*host.0.lock().unwrap(), vec!["b", "a", "dispose"]);
        assert!(Activation::new(&host, "sample", 2).is_err());
    }
}
