//! Host-injected memory access, restricted to the selected profile.
pub use crate::plugins::memory::__init__::{
    active_memory_provider, ProviderRegistry, ProviderSpec, Source,
};
pub struct MemoryMessage {
    pub role: String,
    pub text: String,
}
pub struct RecallStatus {
    pub provider_label: String,
    pub count: usize,
    pub glyph: String,
}
pub trait MemoryStore {
    fn recent(&self, limit: usize) -> Vec<MemoryMessage>;
}
pub trait MemoryProvider {
    fn name(&self) -> &str;
    fn is_available(&self) -> bool;
    fn recall_status(&self) -> Option<RecallStatus>;
    fn prefetch(&mut self, store: &dyn MemoryStore, prompt: &str) -> Result<String, String>;
}
pub fn is_trivial_prompt(text: &str) -> bool {
    let s = text.trim();
    if s.is_empty() || s.starts_with('/') {
        return true;
    }
    let word = s.trim_end_matches(|c: char| {
        c.is_whitespace() || "!?.,:;\"'~‘’“”—–…()[]{}<>*&^%$#@+=`".contains(c)
    });
    matches!(
        word.to_ascii_lowercase().as_str(),
        "yes"
            | "no"
            | "ok"
            | "okay"
            | "sure"
            | "thanks"
            | "thank you"
            | "y"
            | "n"
            | "yep"
            | "nope"
            | "yeah"
            | "nah"
            | "hi"
            | "hey"
            | "hello"
            | "yo"
            | "sup"
            | "continue"
            | "go ahead"
            | "do it"
            | "proceed"
            | "got it"
            | "cool"
            | "nice"
            | "great"
            | "done"
            | "next"
            | "lgtm"
            | "k"
    )
}
pub fn load<P: MemoryProvider>(
    registry: &ProviderRegistry,
    name: &str,
    factory: impl FnOnce(&str, &ProviderSpec) -> Option<P>,
) -> Option<P> {
    registry
        .load_memory_provider(name, factory)
        .filter(|p| p.name() == name && p.is_available())
}
pub fn spawn_context_thread<C: Send + 'static, T: Send + 'static>(
    context: C,
    task: impl FnOnce(C) -> T + Send + 'static,
) -> std::io::Result<std::thread::JoinHandle<T>> {
    std::thread::Builder::new().spawn(move || task(context))
}
