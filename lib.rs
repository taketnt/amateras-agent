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
    pub mod deadline;
    pub mod empty_response_guard;
    pub mod message_metadata;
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
