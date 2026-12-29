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
    pub mod bedrock_adapter;
    pub mod bedrock_service_tiers;
    pub mod codex_headers;
    pub mod codex_persistent_turn;
    pub mod codex_responses_adapter;
    pub mod codex_runtime;
    pub mod codex_runtime_history_seed;
    pub mod codex_service_tiers;
    pub mod transports {
        pub use __init__::*;
        pub mod __init__;
        #[path = "hermes_tools_mcp_server.rs"]
        pub mod amateras_tools_mcp_server;
        pub mod anthropic;
        pub mod base;
        pub mod bedrock;
        pub mod chat_completions;
        pub mod codex;
        pub mod codex_app_server;
        pub mod codex_app_server_session;
        pub mod codex_event_projector;
        pub mod types;
        pub mod video_read;
    }
    pub mod delegation_backends;
    pub mod delegation_context;
    pub mod delegation_provider;
    pub mod delegation_registry;
    pub mod subagents {
        pub mod auto_resume;
        pub mod background;
        pub mod batch;
        pub mod child_run;
        pub mod config;
        pub mod continuation;
        pub mod dispatch_receipts;
        pub mod effect_fence;
        pub mod effect_occurrences;
        pub mod live_log;
        pub mod output_schema;
        pub mod owner_identity;
        pub mod prefix_gate;
        pub mod progress;
        pub mod receipts;
        pub mod recovery_hints;
        pub mod redaction;
        pub mod registry;
        pub mod results;
        pub mod resumable;
        pub mod routes;
        pub mod sessions;
        pub mod spawn;
        pub mod toolsets;
        pub mod tuning;
        pub mod worker_ledger;
        pub mod worktree;
    }
    pub mod memory_caller_scope;
    pub mod memory_context;
    pub mod memory_cron_retention;
    pub mod memory_delta;
    pub mod memory_manager;
    pub mod memory_manager_tools;
    pub mod memory_provider;
    pub mod plugin_session_fork;
    pub mod prompt_cache_clock;
    pub mod prompt_cache_routes;
    pub mod prompt_cache_scope;
    pub mod prompt_caching;
    pub mod runtime_session_child;
    pub mod runtime_session_lifecycle;
    pub mod runtime_session_store;
    pub mod session_client_env;
    pub mod session_source;
    pub mod prompt_cache_lifecycle {
        pub mod divergence;
        pub mod economics;
        pub mod edge;
        pub mod in_flight;
        pub mod miss;
        pub mod replay;
        pub mod tier;
        pub mod warmer;
    }
    pub mod activity_tracking;
    pub mod agent_init;
    pub mod agent_init_fallback;
    pub mod agent_init_memory_provider;
    pub mod agent_init_ollama;
    pub mod agent_init_params;
    pub mod agent_init_plugin_deps;
    pub mod agent_init_session;
    pub mod agent_runtime_helpers;
    pub mod agent_runtime_helpers_dead_connections;
    pub mod agent_runtime_helpers_placeholders;
    pub mod anthropic_adapter;
    pub mod anthropic_credentials;
    pub mod anthropic_endpoints;
    pub mod anthropic_message_convert;
    pub mod anthropic_thinking_policy;
    pub mod anthropic_thinking_replay;
    pub mod api_error_summary;
    pub mod api_request_hooks;
    pub mod aux_accounting;
    pub mod auxiliary_async_rebuild;
    pub mod auxiliary_call_outcome;
    pub mod auxiliary_client_registry;
    pub mod auxiliary_codex_response;
    pub mod auxiliary_custom_credentials;
    pub mod auxiliary_error_policy;
    pub mod auxiliary_fallback_recovery;
    pub mod auxiliary_health;
    pub mod auxiliary_hooks;
    pub mod auxiliary_key_rotation;
    pub mod auxiliary_local_runtime;
    pub mod auxiliary_managed_local;
    pub mod auxiliary_openai_url;
    pub mod auxiliary_plugin_oauth;
    pub mod auxiliary_profile_gates;
    pub mod auxiliary_rate_limit_backoff;
    pub mod auxiliary_reasoning_floor;
    pub mod auxiliary_stream_recovery;
    pub mod auxiliary_stream_watchdog;
    pub mod auxiliary_structured_output;
    pub mod auxiliary_task_config;
    pub mod auxiliary_unavailable;
    pub mod auxiliary_wire;
    pub mod bounded_response;
    pub mod cache_bounds;
    pub mod chat_completion_headers;
    pub mod chat_completion_helpers;
    pub mod chat_completion_helpers_tool_calls;
    pub mod chat_completion_local;
    pub mod chat_completion_nonstream;
    pub mod chat_completion_stream_monitor;
    pub mod chat_completion_wait_notice;
    pub mod frozen_value;
    pub mod inline_tool_executors;
    pub mod model_metadata_auth;
    pub mod model_metadata_cache;
    pub mod model_metadata_http;
    pub mod model_metadata_llamacpp;
    pub mod model_metadata_memo_bounds;
    pub mod model_metadata_memo_keys;
    pub mod model_metadata_token_memo;
    pub mod primary_runtime_snapshot;
    pub mod prompt_cache_boundary;
    pub mod prompt_refresh;
    pub mod request_compat;
    pub mod request_tool_rows;
    pub mod tool_executor;
    pub mod tool_snapshot;
    pub mod turn_api_call;
    pub mod turn_api_error;
    pub mod turn_api_request;
    pub mod turn_context;
    pub mod turn_explainers;
    pub mod turn_facade;
    pub mod turn_facade_lease;
    pub mod turn_failure_copy;
    pub mod turn_iteration_prep;
    pub mod turn_preload;
    pub mod turn_request_assembly;
    pub mod turn_scripted_prelude;
    pub mod turn_usage;
    pub mod usage_pricing;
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
    pub mod error_classifier;
    pub mod error_classifier_missing_model;
    pub mod error_surface;
    pub mod errors;
    pub mod fallback_cooldown;
    pub mod fallback_notice;
    pub mod header_merge;
    pub mod history_commentary;
    pub mod interrupt_compat;
    pub mod interrupt_control;
    pub mod interrupt_scope;
    pub mod iteration_budget;
    pub mod message_sanitization;
    pub mod reasoning_carriers;
    pub mod reasoning_promotion;
    pub mod repetition_guard;
    pub mod retry_utils;
    pub mod session_persistence;
    pub mod stream_delivery;
    pub mod stream_diag;
    pub mod stream_max_lifetime;
    pub mod stream_single_writer;
    pub mod think_scrubber;
    pub mod tool_attempts;
    pub mod tool_batch_publication;
    pub mod tool_call_batches;
    pub mod tool_dispatch_evidence;
    pub mod tool_dispatch_helpers;
    pub mod tool_executor_deadline;
    pub mod tool_guardrails;
    pub mod tool_history_as_text;
    pub mod turn_author;
    pub mod turn_empty_response;
    pub mod turn_final_response;
    pub mod turn_finalizer;
    pub mod turn_finite_completions;
    pub mod turn_identity_projection;
    pub mod turn_interrupt_exit;
    pub mod turn_lineage;
    pub mod turn_liveness;
    pub mod turn_loop_errors;
    pub mod turn_observer_lifecycle;
    pub mod turn_overflow;
    pub mod turn_recovery;
    pub mod turn_recovery_autorecover;
    pub mod turn_recovery_codex;
    pub mod turn_response_check;
    pub mod turn_response_intake;
    pub mod turn_retry_receipt;
    pub mod turn_retry_state;
    pub mod turn_stop_gates;
    pub mod turn_summary;
    pub mod turn_surface_tools;
    pub mod turn_tool_round;
    pub mod turn_tool_tally;
    pub mod turn_tool_validation;
    pub mod turn_truncation;
    pub mod turn_wait_evidence;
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
    pub mod mcp_tool_agent;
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
    pub mod slash_access;
    pub mod platforms {
        pub mod api_server;
        mod api_server_run_idempotency;
        pub mod api_server_runs;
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
