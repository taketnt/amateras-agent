//! Grants are bound to one profile and one live plugin load.
use super::{plugin_capabilities::plugin_capability_granted, plugins_load_guard::LoadGuard};
use crate::agent::plugin_session_fork::{start_session_fork, Parent, PluginForkHandle};
use crate::gateway::{
    plugin_cards::{CardPosts, CardSink},
    plugin_messages::{resolve, BoundRoute},
};
use crate::persistence::authority::admissions::AdmissionRepository;
use crate::tools::registry::{Owner, ToolRegistry};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

/// Construct only from a verified local load. The configuration belongs to that home.
pub struct PluginContext<'a> {
    pub plugin: &'a str,
    pub home: &'a Path,
    pub profile: &'a str,
    pub guard: &'a LoadGuard,
    pub config: &'a Value,
    pub verified_bundled: bool,
}

impl PluginContext<'_> {
    pub fn has_capability(&self, capability: &str) -> bool {
        !self.guard.abandoned()
            && self.home.is_absolute()
            && !self.plugin.trim().is_empty()
            && !self.profile.trim().is_empty()
            && ((self.verified_bundled && capability == "tools.override")
                || plugin_capability_granted(self.plugin, capability, self.config))
    }

    pub fn fork_tool_names(&self, registry: &ToolRegistry, session: &str) -> BTreeSet<String> {
        if !self.has_capability("llm.session_fork") {
            return BTreeSet::new();
        }
        let grants = self.config["plugins"]["entries"][self.plugin]["fork_tools"].as_array();
        registry
            .get_all_entries(session)
            .into_iter()
            .filter_map(|(name, entry)| {
                let allowed = match &entry.owner {
                    Owner::Plugin(owner) => owner == self.plugin,
                    Owner::Builtin => grants.is_some_and(|items| {
                        items
                            .iter()
                            .any(|item| item.as_str() == Some(name.as_str()))
                    }),
                    Owner::Mcp { .. } => false,
                };
                allowed.then_some(name)
            })
            .collect()
    }

    /// Only an explicit host request may redeem a one-use, turn-bound lease.
    /// This method does not submit a prompt or start an inference.
    pub fn side_question(
        &self,
        token: &str,
        prompt: &str,
        timeout: f64,
        approve: impl FnOnce(&Path, &str, &str, &str, f64) -> bool,
    ) -> bool {
        self.has_capability("llm.side_question")
            && !token.is_empty()
            && !prompt.trim().is_empty()
            && timeout.is_finite()
            && timeout > 0.0
            && approve(self.home, self.plugin, token, prompt, timeout)
    }

    pub fn fork_session(
        &self,
        mut parent: Parent,
        registry: &ToolRegistry,
        session: &str,
        request: &Value,
        take_lease: impl FnOnce(&Parent, &str) -> bool,
    ) -> Result<PluginForkHandle, &'static str> {
        if !self.has_capability("llm.session_fork")
            || parent.plugin_id != self.plugin
            || parent.profile != self.profile
            || !parent.owns_fork_capability
        {
            return Err("fork_refused");
        }
        parent.owned_tools = self.fork_tool_names(registry, session);
        start_session_fork(&parent, request, take_lease)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn post_card(
        &self,
        posts: &CardPosts,
        route: &BoundRoute<'_>,
        card: &Value,
        owner: &str,
        nonce: &str,
        repo: &impl AdmissionRepository,
        sink: &mut impl CardSink,
        generated_id: impl FnOnce() -> String,
    ) -> Value {
        if !self.has_capability("conversation.cards") {
            return json!({"ok":false,"error":"permission_denied"});
        }
        let target = match resolve(
            route.session_key,
            Some(route),
            None,
            self.home,
            self.plugin,
            nonce,
            sink,
        ) {
            Ok(target) => target,
            Err(code) => return json!({"ok":false,"error":code}),
        };
        posts.post(&target, card, owner, repo, sink, generated_id)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        plugin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abandoned_load_cannot_redeem() {
        let guard = LoadGuard::default();
        let cfg =
            json!({"plugins":{"entries":{"p":{"granted_capabilities":["llm.side_question"]}}}});
        let home = std::env::temp_dir();
        let ctx = PluginContext {
            home: &home,
            profile: "default",
            plugin: "p",
            config: &cfg,
            guard: &guard,
            verified_bundled: false,
        };
        assert!(!ctx.has_capability("tools.override"));
        assert!(ctx.has_capability("llm.side_question"));
        guard.abandon_load(|| {});
        assert!(!ctx.side_question("lease", "prompt", 15., |_, _, _, _, _| panic!()));
    }

    #[test]
    fn bundled_trust_does_not_enable_inference() {
        let guard = LoadGuard::default();
        let home = std::env::temp_dir();
        let ctx = PluginContext {
            home: &home,
            profile: "default",
            plugin: "p",
            config: &Value::Null,
            guard: &guard,
            verified_bundled: true,
        };
        assert!(ctx.has_capability("tools.override"));
        assert!(!ctx.has_capability("llm.session_fork"));
    }
}
