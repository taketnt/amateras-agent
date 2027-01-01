use super::{
    client::{link, rpc, AuthorityConnection, Host},
    editor,
    fixture::{json, Value},
};
pub use amateras_agent::{
    hermes_cli::{
        gateway_runtime_attach::{Endpoint, GatewayDiscovery},
        profile_cmd::create_request,
        profile_provision::{CreateOptions, ProfileCreateRequest},
        profile_provision_gateway::{create_through_gateway, LocalGateway, RpcFailure},
    },
    tui_gateway::methods_profiles::*,
};
pub use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};
pub struct Panel {
    pub app: editor::App,
    pub backend: Backend,
}
pub struct Backend {
    pub scope: CreationScope,
    pub reads: Cell<usize>,
    pub allowed: bool,
    pub missing: bool,
    pub mismatch: bool,
    pub revoked: Cell<bool>,
    pub revoke_read: bool,
    pub revoke_model: bool,
    pub revoke_publish: bool,
    pub model: bool,
    pub alias_error: bool,
    pub aliases: usize,
    pub lost: bool,
    pub served: Vec<String>,
    pub channels: Vec<String>,
    pub created: Vec<Value>,
}
pub fn panel() -> Panel {
    let app = editor::setup();
    fs::create_dir(app.dir.join("profiles")).unwrap();
    let scope = CreationScope {
        subject: "owner".into(),
        profile: "work".into(),
        root: app.dir.clone(),
        generation: 1,
        local: true,
    };
    Panel {
        app,
        backend: Backend {
            scope,
            reads: Cell::new(0),
            allowed: true,
            missing: false,
            mismatch: false,
            revoked: Cell::new(false),
            revoke_read: false,
            revoke_model: false,
            revoke_publish: false,
            model: true,
            alias_error: false,
            aliases: 0,
            lost: false,
            served: vec![],
            channels: vec![],
            created: vec![],
        },
    }
}
impl Panel {
    pub fn mount(&mut self) -> WithCreation<'_, Host, Backend> {
        WithCreation {
            host: &mut self.app.host,
            owner: &mut self.backend,
        }
    }
    pub fn send(&mut self, p: Value) -> Value {
        rpc(&mut link(), &mut self.mount(), "profiles.create", p)
    }
    pub fn path(&self) -> PathBuf {
        self.app.dir.join("profiles/bot")
    }
}
impl CreationHost for Backend {
    fn scope(&self, _: &AuthorityConnection) -> Result<CreationScope, CreateFailure> {
        let mut b = self.scope.clone();
        if self.revoked.get() {
            b.generation += 1;
        }
        Ok(b)
    }
    fn source(&self, _: &CreationScope, name: &str) -> Result<CreationSource, CreateFailure> {
        self.reads.set(self.reads.get() + 1);
        if self.missing {
            return Err(CreateFailure::SourceMissing);
        }
        self.revoked.set(self.revoke_read);
        Ok(CreationSource {
            name: if self.mismatch { "wrong" } else { name }.into(),
            config: json!({"model":{"provider":"anthropic","default":"local"},"api_key":"SECRET"}),
            installed_skills: vec![],
            served: self.served.clone(),
            channel_ids: self.channels.clone(),
        })
    }
    fn authorized(&self, _: &CreationScope, o: &CreateOptions) -> bool {
        self.allowed && o.request.clone_from.as_deref() != Some("private")
    }
    fn model_available(&self, _: &CreationScope, _: &str, _: &str) -> bool {
        self.revoked.set(self.revoke_model);
        self.model
    }
    fn publish(
        &mut self,
        b: &CreationScope,
        path: &Path,
        plan: &Value,
    ) -> Result<(), PublishFailure> {
        assert_eq!(path.parent().unwrap(), b.root.join("profiles"));
        if let Err(e) = fs::create_dir(path) {
            assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
            return Err(PublishFailure::Exists);
        }
        if let Some(s) = plan["soul"].as_str() {
            fs::write(path.join("SOUL.md"), s).unwrap();
        }
        self.created.push(plan.clone());
        self.revoked.set(self.revoke_publish);
        if self.lost {
            Err(PublishFailure::Uncertain)
        } else {
            Ok(())
        }
    }
    fn alias(
        &mut self,
        _: &CreationScope,
        _: &str,
    ) -> Result<(Option<PathBuf>, Option<String>), &'static str> {
        self.aliases += 1;
        if self.alias_error {
            Err("SECRET")
        } else {
            Ok((None, None))
        }
    }
}
