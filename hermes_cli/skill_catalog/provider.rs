//! Synchronous, explicitly supplied provider. Review, consent receipts and atomic
//! file/marker publishing under the skill lock remain the provider's responsibility.
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug)]
pub enum Failure {
    Timeout,
    Provider,
}
pub type Reply = Result<Value, Failure>;

fn unsupported() -> Reply {
    Ok(json!({"ok":false,"error":{"code":"unsupported","message":"Method is unsupported."}}))
}

pub trait SkillCatalogProvider: Send + Sync {
    fn availability(&self, _: &Value) -> Reply {
        Ok(json!({"ok":true,"data":{"state":"ready","message":""}}))
    }
    fn search(&self, _: &Value) -> Reply {
        unsupported()
    }
    fn inspect(&self, _: &Value) -> Reply {
        unsupported()
    }
    fn installed(&self, _: &Value) -> Reply {
        unsupported()
    }
    fn check(&self, _: &Value) -> Reply {
        unsupported()
    }
    fn review(&self, _: &Value) -> Reply {
        unsupported()
    }
    fn confirm(&self, _: &Value) -> Reply {
        unsupported()
    }
}
