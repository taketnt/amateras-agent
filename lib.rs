#![forbid(unsafe_code)]
#[path = "hermes_constants.rs"]
pub mod amateras_constants;
pub mod run_agent;
pub mod session_keys;
pub mod session_retention;
pub mod persistence {
    pub mod sqlite {
        pub mod housekeeping {
            pub(crate) mod maintenance;
            pub(crate) mod state_meta;
        }
        pub mod conversation {
            pub mod messages;
            pub mod sessions;
        }
    }
    pub mod core {
        pub mod keys;
    }
}
pub mod agent {
    pub mod conversation_loop;
    pub mod session_persistence;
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
    pub mod display_kinds;
    pub mod plain_batches;
    pub mod recovery;
    pub mod safe_continuation;
    pub mod tool_call_entries;
    pub mod tool_call_uids;
    pub mod tool_outcomes;
    pub mod tool_result_order;
    pub mod turns;
}

pub mod gateway {
    pub mod approval_actor;
    pub mod session_a2a;
    pub mod session_identity;
    pub mod session_route_identity;
    pub mod slash_access;
    pub mod platforms {
        pub mod api_server;
        mod api_server_run_idempotency;
        pub mod api_server_runs;
        pub mod send_targets;
    }
}
#[path = "claude-subscription-directsdk/directsdk.rs"]
pub mod directsdk;
#[path = "plugins/security-guidance/__init__.rs"]
pub mod security_guidance;

pub mod approval {
    pub mod gate;
    pub(crate) mod gateway_wait;
    pub mod tool_policy;
}

pub mod plugins {
    pub mod platforms {
        pub mod a2a {
            pub mod __init__;
            pub mod adapter;
            pub mod card_signature;
            pub mod protocol;
            pub mod security;
            pub mod tools;
        }
        pub mod google_chat {
            pub mod __init__;
            pub mod adapter;
            pub mod cards;
            pub mod oauth;
            pub mod setup_files;
        }
        #[path = "line/__init__.rs"]
        pub mod line;
        pub mod teams {
            pub mod __init__;
            pub mod adapter;
            pub mod summary_writer;
        }
        pub mod slack {
            pub mod __init__;
            pub mod adapter;
            pub mod adapter_authorship;
            pub mod adapter_config_readers;
            pub mod adapter_forwarded;
            pub mod adapter_hint;
            pub mod adapter_image_batch;
            pub mod adapter_reactions_context;
            pub mod adapter_slash_lane;
            pub mod adapter_slash_payload;
            pub mod adapter_slash_reply;
            pub mod adapter_socket_lifecycle;
            pub mod adapter_vault_code;
            pub mod block_kit;
            pub mod dashboard_card;
            pub mod file_urls;
            pub mod gateway_env;
            pub mod send_targets;
        }
    }
}
pub mod hermes_cli {
    pub mod subcommands {
        pub mod slack;
    }
    pub mod commands;
    pub mod commands_platforms;
    pub mod route_identity;
    pub mod slack_cli;
}
