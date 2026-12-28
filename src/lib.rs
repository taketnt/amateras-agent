#![forbid(unsafe_code)]
pub mod run_agent;
pub mod session_keys;
pub mod persistence {
    pub mod core {
        pub mod keys;
    }
}
pub mod agent {
    pub mod conversation_loop;
}
pub mod tools {
    pub mod calls;
    pub mod todo_tool;
}
pub mod native {
    pub mod stdio;
}

pub use native::stdio::Provider;
pub use run_agent::Agent;
pub use tools::todo_tool as todo;
pub mod session {
    pub use crate::persistence::core::keys::session_key_profile;
    pub use crate::session_keys::profile_from_session_key;
}

pub mod session_rules {
    pub mod plain_batches;
    pub mod recovery;
    pub mod tool_call_entries;
    pub mod tool_result_order;
    pub mod turns;
}
