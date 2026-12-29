//! Declaration resolution without importing or starting a plugin.
use super::{
    manifest::{manifest, Capabilities},
    services::Services,
};
use std::{collections::BTreeSet, path::Path, sync::Mutex};
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    ContextEngine,
    ComputerUse,
    Memory,
    Other,
}
#[derive(Clone, Debug)]
pub struct Provider {
    pub kind: Kind,
    pub name: String,
}
pub type Factory = for<'a> fn(Services<'a>) -> Result<Provider>;
#[derive(Default)]
pub struct Declaration {
    pub capabilities: Capabilities,
    pub providers: Vec<Provider>,
    pub provider_factories: Vec<Factory>,
    pub memory_factory: Option<fn() -> Result<Provider>>,
}
#[derive(Default)]
pub struct Module {
    pub plugin: Option<Declaration>,
    pub legacy_register: bool,
    pub owns_register: bool,
}
pub fn declaration(module: &Module) -> Option<&Declaration> {
    module
        .plugin
        .as_ref()
        .filter(|_| !module.legacy_register || module.owns_register)
}
pub fn legacy_entry(module: &Module) -> bool {
    module.legacy_register && declaration(module).is_none()
}
#[derive(Default)]
pub struct LegacyNotices(Mutex<BTreeSet<String>>);
impl LegacyNotices {
    pub fn report(&self, name: &str, source: &str) -> bool {
        matches!(source, "user" | "project")
            && self.0.lock().is_ok_and(|mut s| s.insert(name.into()))
    }
}
pub fn declared_capabilities(module: &Module) -> Option<Capabilities> {
    declaration(module).map(|d| d.capabilities.clone())
}
pub fn category_context<'a>(
    directory: &Path,
    parse: impl FnOnce(&Path, &Path, &str, &str) -> Option<Services<'a>>,
) -> Option<Services<'a>> {
    let path = manifest(directory).ok()?;
    parse(&path, directory, "user", "").filter(|s| s.ensure_active().is_ok())
}
fn category_providers(d: &Declaration, ctx: Option<Services<'_>>) -> Result<Vec<Provider>> {
    let mut providers = d.providers.clone();
    for factory in &d.provider_factories {
        let services = ctx.ok_or("provider factories require a plugin manifest")?;
        services.ensure_active()?;
        providers.push(factory(services)?);
        services.ensure_active()?;
    }
    Ok(providers)
}
pub fn declared_engine(module: &Module, ctx: Option<Services<'_>>) -> Result<Option<Provider>> {
    let Some(d) = declaration(module) else {
        return Ok(None);
    };
    let mut engines = category_providers(d, ctx)?
        .into_iter()
        .filter(|p| p.kind == Kind::ContextEngine);
    match (engines.next(), engines.next()) {
        (Some(p), None) => Ok(Some(p)),
        _ => Err("expected one declared context engine"),
    }
}
pub fn declared_computer_use(
    module: &Module,
    ctx: Option<Services<'_>>,
) -> Result<Option<Provider>> {
    let Some(d) = declaration(module) else {
        return Ok(None);
    };
    Ok(category_providers(d, ctx)?
        .into_iter()
        .find(|p| p.kind == Kind::ComputerUse))
}
pub trait Activation {
    fn legacy(&mut self) -> Result<()>;
    fn start(&mut self, d: &Declaration) -> Result<()>;
    fn bind(&mut self, d: &Declaration) -> Result<()>;
    fn register_memory_provider(&mut self, provider: Provider) -> Result<()>;
}
pub struct MemoryRegistration(fn() -> Result<Provider>);
impl MemoryRegistration {
    pub fn collect(&self, ctx: &mut dyn Activation) -> Result<()> {
        let p = (self.0)()?;
        if p.kind != Kind::Memory {
            return Err("memory factory must return a memory provider");
        }
        ctx.register_memory_provider(p)
    }
}
pub fn memory_registration(module: &Module) -> Result<Option<MemoryRegistration>> {
    declaration(module)
        .map(|d| {
            d.memory_factory
                .map(MemoryRegistration)
                .ok_or("missing memory factory")
        })
        .transpose()
}
pub enum Registration<'a> {
    Legacy,
    Start(&'a Declaration),
    Inspect(&'a Declaration),
}
impl Registration<'_> {
    /// Only an explicitly supplied registrar can activate the selected declaration.
    pub fn apply(&self, ctx: &mut dyn Activation) -> Result<()> {
        match self {
            Self::Legacy => ctx.legacy(),
            Self::Start(d) => ctx.start(d),
            Self::Inspect(d) => {
                ctx.bind(d)?;
                if let Some(factory) = d.memory_factory {
                    MemoryRegistration(factory).collect(ctx)?;
                }
                Ok(())
            }
        }
    }
}
pub fn registration(module: &Module) -> Option<Registration<'_>> {
    declaration(module)
        .map(Registration::Start)
        .or_else(|| legacy_entry(module).then_some(Registration::Legacy))
}
pub fn inspection(module: &Module) -> Option<Registration<'_>> {
    declaration(module)
        .map(Registration::Inspect)
        .or_else(|| legacy_entry(module).then_some(Registration::Legacy))
}
