#![forbid(unsafe_code)]
#[path = "hermes_constants.rs"]
pub mod amateras_constants;
pub mod run_agent;
pub mod session_keys;
pub mod session_retention;
pub mod persistence {
    pub mod workers {
        pub mod compaction;
        pub mod compression;
        pub mod compression_reads;
        pub mod delegations;
        pub mod executions;
        pub mod receipts;
        pub mod sessions;
        pub mod vocabulary;
    }
    pub mod gateway {
        pub mod hosted_rooms;
        pub mod routing;
    }
    pub mod sqlite {
        pub mod authority {
            pub mod coordination;
        }
        pub mod _schema_ddl;
        pub mod workers {
            pub mod _compression;
            pub mod _receipt;
        }
        pub mod __init__;
        pub mod _backend;
        pub use __init__::*;
        pub mod _state {
            pub mod keys;
        }
        pub mod housekeeping {
            pub mod _settled_results;
            pub(crate) mod maintenance;
            pub mod profile_identity;
            pub mod state_meta;
        }
        pub mod conversation {
            pub mod _store {
                pub mod compression;
                pub mod messages;
                pub mod retirement;
                pub mod terminal;
            }
            pub mod messages;
            pub mod sessions;
        }
    }
    pub mod core {
        pub mod admin;
        pub mod aio;
        pub mod answering;
        pub mod artifacts;
        pub mod backend;
        pub mod canonical;
        pub mod capabilities;
        pub mod context;
        pub mod conventions;
        pub mod errors;
        pub mod fences;
        pub mod health;
        pub mod identity;
        pub mod io_guard;
        pub mod keys;
    }
    pub mod conversation {
        pub mod lineage;
        pub mod messages;
        pub mod search;
        pub mod sessions;
        pub mod usage;
    }
    pub mod housekeeping {
        pub mod maintenance;
        pub mod profile_identity;
        pub mod state_meta;
    }
    pub mod authority {
        pub mod admissions;
        pub mod bindings;
        pub mod coordination;
        pub mod runtime;
        pub mod subagents;
        pub mod vocabulary;
    }
}
pub mod agent {
    pub mod lsp {
        pub mod __init__;
        pub mod check;
        pub mod cli;
        pub mod client;
        pub mod compat;
        pub mod deferred;
        pub mod edit_check;
        pub mod eventlog;
        pub mod install;
        pub mod manager;
        pub mod noise;
        pub mod protocol;
        pub mod range_shift;
        pub mod reporter;
        pub mod servers;
        pub mod sync_diagnostics;
        pub mod workspace;
        pub use __init__::Services;
    pub mod agent_init_compression_notice;
    pub mod compaction_display;
    pub mod compaction_events;
    pub mod compression_automation;
    pub mod compression_lock_attestation;
    pub mod compression_marker;
    pub mod context_breakdown;
    pub mod context_compressor;
    pub mod context_compressor_handoff_drive;
    pub mod context_compressor_prune;
    pub mod context_compressor_summary;
    pub mod context_compressor_tail;
    pub mod context_compressor_window;
    pub mod context_default_record;
    pub mod context_pin;
    pub mod conversation_compression;
    pub mod conversation_compression_archive;
    pub mod conversation_compression_checkpoint;
    pub mod conversation_compression_feasibility;
    pub mod conversation_compression_image_shrink;
    pub mod conversation_compression_manual;
    pub mod conversation_compression_reply_anchor;
    pub mod conversation_compression_scaffolding;
    pub mod conversation_compression_store;
    pub mod conversation_compression_watermark;
    pub mod image_token_cost;
    pub mod manual_compression_feedback;
    pub mod native_compaction;
    pub mod output_budget_timeout;
    pub mod prepared_compaction;
    pub mod relay_compaction;
    pub mod replay_cleanup;
    pub mod session_activity;
    pub mod turn_context_compaction;
    pub mod turn_preflight;
    pub mod turn_preflight_gate;
    pub mod turn_proactive_prune;
    pub mod usage_anchor;
    pub mod compaction {
        pub mod agent_init_compression_notice;
        pub mod compaction_display;
        pub mod compaction_events;
        pub mod compression_automation;
        pub mod context_breakdown;
        pub mod context_compressor_handoff_drive;
        pub mod conversation_compression_image_shrink;
        pub mod conversation_compression_timeout;
        pub mod manual_compression_feedback;
        pub mod media;
        pub mod native_compaction;
        pub mod relay_compaction;
        pub mod replay_cleanup;
        pub mod stubs;
        pub mod turn_context_compaction;
        pub mod turn_preflight;
        pub mod ui {
            pub mod display;
        }
        pub mod attempt;
        pub mod conversation_compression_reply_anchor;
        pub mod prepared_compaction;
        pub mod summary_input;
        pub mod transcript_anchors;
        pub mod turn {
            pub mod preflight_flow;
            pub mod runtime_bridge;
        }
        pub mod _engine_bindings;
        pub mod _feasibility;
        pub mod _in_place;
        pub mod _scaffolding;
        pub mod anchors;
        pub mod assembly;
        pub mod compression_lock_attestation;
        pub mod context_accounting;
        pub mod context_pin;
        pub mod conversation_compression_archive;
        pub mod conversation_compression_checkpoint;
        pub mod conversation_compression_codex;
        pub mod conversation_compression_deadline;
        pub mod conversation_compression_feasibility;
        pub mod conversation_compression_fence;
        pub mod conversation_compression_lease;
        pub mod conversation_compression_manual;
        pub mod conversation_compression_recovery;
        pub mod conversation_compression_scaffolding;
        pub mod conversation_compression_store;
        pub mod conversation_compression_watermark;
        pub mod cut_plan;
        pub mod guard;
        pub mod image_token_cost;
        pub mod policy;
        pub mod row_kinds;
        pub mod session;
        pub mod session_host;
        pub mod skills;
        pub mod summary;
        pub mod usage_anchor;
    }
    pub mod context_engine {
        pub mod contract;
        pub mod host;
    }
    pub mod checkpoints {
        pub mod candidates;
        pub mod file_versions;
        pub mod maintenance;
        pub mod manager;
        pub mod manager_profile_rename;
        pub mod pruning;
        pub mod refs;
        pub mod undo_hint;
    }
    pub mod completion_notices {
        pub mod awaiting;
        pub mod offload;
        pub mod rendering;
    }
    pub mod conversation_loop;
    pub mod deadline;
    pub mod empty_response_guard;
    pub mod message_metadata;
    pub mod session_persistence;
}
pub mod utils {
    pub mod atomic_rename;
    pub mod booleans;
    pub mod env;
    pub mod files;
    pub mod git;
    pub mod path_containment;
    pub mod path_safety;
    pub mod spill_safety;
    pub mod text;
    pub mod unchanged_empty;
    pub mod url_safety;
    pub mod urls;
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
    pub mod activity;
    pub mod api_payloads;
    pub mod automation;
    pub mod checkpoints;
    pub mod display_kinds;
    pub mod hosted_attachments;
    pub mod hosted_rooms;
    pub mod hosted_tasks;
    pub mod imports;
    pub mod legacy_local;
    pub mod local_create;
    pub mod media;
    pub mod onboarding_first_tasks;
    pub mod onboarding_flow;
    pub mod plain_batches;
    pub mod prompt_commands;
    pub mod recovery;
    pub mod replay_blocks;
    pub mod results;
    pub mod route_entries;
    pub mod safe_continuation;
    pub mod session_ids;
    pub mod state_compat;
    pub mod surfaces;
    pub mod timestamps;
    pub mod tool_call_entries;
    pub mod tool_call_uids;
    pub mod tool_outcomes;
    pub mod tool_result_order;
    pub mod turn_spans;
    pub mod turns;
    pub mod user_provenance;
    pub mod voice_transcripts;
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

pub mod cron {
    mod __init__;
    pub use self::__init__::*;
    pub mod blueprint_catalog;
    pub mod blueprint_plugins;
    pub mod bot_chat_legacy;
    pub mod cancellation;
    pub mod constants;
    pub mod delivery_outcome;
    pub mod delivery_queue;
    pub mod dispatch_hold;
    pub mod env_settings;
    pub mod execution_identity;
    pub mod executions;
    pub mod extra_fire;
    pub mod fire_claim_loss;
    pub mod inbox;
    pub mod incidents;
    pub mod job_args;
    pub mod job_definition;
    pub mod jobs;
    pub mod jobs_error_text;
    pub mod jobs_invariants;
    pub mod jobs_model_pin;
    pub mod jobs_normalize;
    pub mod jobs_oneshot_diagnostics;
    pub mod jobs_time;
    pub mod jobs_tristate;
    pub mod lifecycle_guard;
    pub mod missed_runs;
    pub mod monitor;
    pub mod notepad;
    pub mod occurrences;
    pub mod plugin_api;
    pub mod prompt_scan;
    pub mod quota_hold;
    pub mod routine_offer;
    pub mod scheduler;
    pub mod scheduler_adoption;
    pub mod scheduler_authority;
    pub mod scheduler_bookkeeping;
    pub mod scheduler_delivery;
    pub mod scheduler_delivery_media;
    pub mod scheduler_delivery_origin;
    pub mod scheduler_delivery_room;
    pub mod scheduler_delivery_standalone;
    pub mod scheduler_delivery_unloaded;
    pub mod scheduler_detached_worker;
    pub mod scheduler_diagnostics;
    pub mod scheduler_failure_copy;
    pub mod scheduler_gateway_gate;
    pub mod scheduler_liveness;
    pub mod scheduler_ownership;
    pub mod scheduler_preflight;
    pub mod scheduler_pregate;
    pub mod scheduler_prompt;
    pub mod scheduler_provider;
    pub mod scheduler_script;
    pub mod scheduler_session_cleanup;
    pub mod scheduler_thread;
    pub mod scheduler_tick;
    pub mod scheduler_turn_verdict;
    pub mod scheduler_worker_env;
    pub mod scheduler_worker_failure;
    pub mod scheduler_worktree_maintenance;
    pub mod script_reader;
    pub mod session_notes;
    pub mod skill_blueprints;
    pub mod store_health;
    pub mod suggestion_catalog;
    pub mod suggestions;
    pub mod unreachable_retry;
    pub mod worker_bootstrap;
    pub mod scripts {
        pub mod classify_items;
    }
}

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
    pub mod partial_compress;
    pub mod subcommands {
        pub mod slack;
    }
    pub mod commands;
    pub mod commands_platforms;
    pub mod route_identity;
    pub mod slack_cli;
}
