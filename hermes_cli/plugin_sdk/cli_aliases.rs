use std::collections::BTreeMap;
pub const RESERVED: &[&str] = &[
    "model",
    "moa",
    "fallback",
    "worktree",
    "browser",
    "secrets",
    "egress",
    "migrate",
    "codex-runtime",
    "gateway",
    "proxy",
    "lsp",
    "setup",
    "whatsapp",
    "whatsapp-cloud",
    "slack",
    "send",
    "login",
    "logout",
    "auth",
    "status",
    "pause",
    "resume",
    "cron",
    "webhook",
    "peer",
    "portal",
    "kanban",
    "project",
    "hooks",
    "doctor",
    "verify",
    "security",
    "approvals",
    "dump",
    "debug",
    "backup",
    "checkpoints",
    "import",
    "cloud",
    "config",
    "skin",
    "console",
    "pairing",
    "skills",
    "bundles",
    "machines",
    "plugins",
    "curator",
    "pets",
    "clipboard",
    "journey",
    "learning",
    "memory-graph",
    "memory",
    "tools",
    "computer-use",
    "mcp",
    "connectors",
    "connector-transfer",
    "sessions",
    "insights",
    "usage",
    "monitoring",
    "vault",
    "update",
    "uninstall",
    "acp",
    "profile",
    "completion",
    "dashboard",
    "serve",
    "webapp",
    "desktop",
    "gui",
    "logs",
    "prompt-size",
    "chat",
    "help",
    "pm",
];
#[derive(Clone)]
pub struct Command {
    pub owner: String,
    pub alias_of: Option<String>,
    generation: u64,
}
#[derive(Default)]
pub struct Commands {
    held: BTreeMap<String, Command>,
    next: u64,
}
pub struct Registration {
    generation: u64,
    names: Vec<String>,
    pub skipped: Vec<(String, String)>,
}
impl Commands {
    pub fn lookup(&self, name: &str) -> Option<&Command> {
        self.held.get(name)
    }
    pub fn other_owner(&self, plugin: &str, alias: &str, command: &str) -> Option<String> {
        if RESERVED.contains(&alias) {
            return Some("Amateras".into());
        }
        let held = self.lookup(alias)?;
        if held.owner != plugin {
            return Some(format!("plugin {}", held.owner));
        }
        if held.alias_of.as_deref() == Some(command) {
            return None;
        }
        Some(format!(
            "this plugin's command {}",
            held.alias_of.as_deref().unwrap_or(alias)
        ))
    }
    pub fn register_with_aliases(
        &mut self,
        plugin: &str,
        name: &str,
        aliases: &[String],
    ) -> Result<Registration, &'static str> {
        let valid = |s: &str| {
            !s.is_empty()
                && !s.starts_with('-')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        };
        if plugin.is_empty() || !valid(name) || RESERVED.contains(&name) {
            return Err("invalid or reserved command");
        }
        if self
            .lookup(name)
            .is_some_and(|c| c.owner != plugin && c.alias_of.is_none())
        {
            return Err("command already owned");
        }
        self.next = self.next.checked_add(1).ok_or("registration overflow")?;
        let generation = self.next;
        let mut registration = Registration {
            generation,
            names: vec![name.into()],
            skipped: vec![],
        };
        self.held.insert(
            name.into(),
            Command {
                owner: plugin.into(),
                alias_of: None,
                generation,
            },
        );
        for alias in aliases {
            let conflict = if !valid(alias) {
                Some("invalid alias".into())
            } else {
                self.other_owner(plugin, alias, name)
            };
            if let Some(owner) = conflict {
                registration.skipped.push((alias.clone(), owner));
                continue;
            }
            self.held.insert(
                alias.clone(),
                Command {
                    owner: plugin.into(),
                    alias_of: Some(name.into()),
                    generation,
                },
            );
            registration.names.push(alias.clone());
        }
        Ok(registration)
    }
    pub fn release(&mut self, registration: &Registration) {
        for name in registration.names.iter().rev() {
            if self
                .lookup(name)
                .is_some_and(|c| c.generation == registration.generation)
            {
                self.held.remove(name);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_do_not_displace_commands() {
        let mut c = Commands::default();
        let a = c
            .register_with_aliases("first", "alpha", &["pm".into(), "beta".into()])
            .unwrap();
        assert_eq!(a.skipped.len(), 1);
        let b = c.register_with_aliases("other", "beta", &[]).unwrap();
        c.release(&a);
        assert_eq!(c.lookup("beta").unwrap().owner, "other");
        c.release(&b);
        assert!(c.lookup("beta").is_none());
    }
}
