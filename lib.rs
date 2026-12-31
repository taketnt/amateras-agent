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
            pub mod _context;
            pub mod _executions;
            pub mod _gateway;
            pub mod _lifecycle;
            pub mod _receipt;
            pub mod _runtime_workers;
            pub mod executions;
        }
        pub mod __init__;
        pub mod _backend;
        pub use __init__::*;
        pub mod _state {
            pub mod common;
            pub mod darwinfds;
            pub mod dbfile;
            pub mod errors;
            pub mod guard;
            pub mod health;
            pub mod holders;
            pub mod keys;
            pub mod lockguard;
            pub mod lockowners;
            pub mod packed_rows;
            pub mod readpool;
            pub mod repair;
            pub mod write;
        }
        pub mod housekeeping {
            pub mod _portability;
            pub mod _retirement;
            pub mod _settled_results;
            pub(crate) mod maintenance;
            pub mod profile_identity;
            pub mod state_meta;
        }
        pub mod conversation {
            pub mod _store {
                pub mod api_content;
                pub mod compaction_display;
                pub mod compression;
                pub mod core;
                pub mod coverage;
                pub mod detached_results;
                pub mod display_reconcile;
                pub mod display_writes;
                pub mod gateway;
                pub mod identity;
                pub mod legacy_display;
                pub mod legacy_refusal;
                pub mod lineage_tail;
                pub mod local;
                pub mod local_lineage;
                pub mod local_migration;
                pub mod media;
                pub mod messages;
                pub mod messages_sql;
                pub mod model_config;
                pub mod mutation_transcript;
                pub mod portability;
                pub mod prompt_refresh;
                pub mod prompt_refs;
                pub mod prune_rewrite;
                pub mod rare_rows;
                pub mod removed_copies;
                pub mod replayed_user;
                pub mod reply_delivery;
                pub mod reply_hold_rows;
                pub mod retirement;
                pub mod rewind;
                pub mod rules;
                pub mod search;
                pub mod session_list;
                pub mod sessions;
                pub mod sql_common;
                pub mod stored_reads;
                pub mod terminal;
                pub mod timeline;
                pub mod titles;
                pub mod todo;
                pub mod tool_preview;
                pub mod transcript_paging;
                pub mod transcript_repair;
                pub mod turn_clock;
                pub mod uid_carry;
                pub mod uid_projection;
                pub mod usage;
                pub mod worker_lifecycle;
                pub mod write_guards;
            }
            pub mod _errors;
            pub mod lineage;
            pub mod messages;
            pub mod search;
            pub mod sessions;
            pub mod usage;
            pub mod usage_analytics;
        }
        pub mod authority {
            pub mod _admission_media;
            pub mod _admission_owner;
            pub mod _admission_store;
            pub mod _binding_api;
            pub mod _binding_history;
            pub mod _local;
            pub mod _local_migration;
            pub mod _mutation;
            pub mod _mutation_publish;
            pub mod _queue_hold;
            pub mod _runtime;
            pub mod _runtime_ends;
            pub mod _runtime_guards;
            pub mod _runtime_picks;
            pub mod _runtime_retirement;
            pub mod admissions;
            pub mod bindings;
            pub mod coordination;
            pub mod runtime;
            pub mod state_compat;
            pub mod subagents;
        }
        pub mod _holder;
        pub mod _registry;
        pub mod _schema;
        pub mod _schema_ddl;
        pub mod gateway {
            pub mod _delivery_ledger;
            pub mod _hosted_rooms_common;
            pub mod _hosted_rooms_legacy_import;
            pub mod _hosted_rooms_schema;
            pub mod _hosted_store;
            pub mod _hosted_work;
            pub mod _local_lineage;
            pub mod _routes;
            pub mod hosted_room_attachments;
            pub mod hosted_room_driver;
            pub mod hosted_room_peers;
            pub mod hosted_room_policy;
            pub mod hosted_room_replicas;
            pub mod hosted_rooms;
            pub mod routing;
        }
        pub mod admin {
            pub mod _backup;
            pub mod _base;
            pub mod _doctor;
            pub mod _lost_and_found;
            pub mod _maintenance;
            pub mod _reconcile;
            pub mod _recovery;
            pub mod _schema_history;
            pub mod profile_repair;
            pub mod store;
        }
        pub mod _dashboard_procs;
        pub mod long_read;
        pub mod services;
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
    pub mod coding_context;
    pub mod skill_bundles;
    pub mod skill_commands;
    pub mod skill_preprocessing;
    pub mod skill_utils;
    pub mod skills_index_delta;
    pub mod verification_evidence;
    pub mod verify {
        pub mod environment;
        pub mod recipes;
        pub mod runner;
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
    pub mod session_persistence;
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
    }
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
    pub mod context_file_sources;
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
    pub mod deadline;
    pub mod empty_response_guard;
    pub mod image_token_cost;
    pub mod manual_compression_feedback;
    pub mod native_compaction;
    pub mod output_budget_timeout;
    pub mod prepared_compaction;
    pub mod prompt_builder;
    pub mod relay_compaction;
    pub mod replay_cleanup;
    pub mod runtime_cwd;
    pub mod search_policy;
    pub mod session_activity;
    pub mod subdirectory_hints;
    pub mod system_prompt;
    pub mod terminal_env_provider;
    pub mod terminal_env_registry;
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
    pub mod media_input;
    pub mod message_metadata;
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
    pub mod audio_eviction_policy;
    pub mod aux_accounting;
    pub mod auxiliary_async_rebuild;
    pub mod auxiliary_call_outcome;
    pub mod auxiliary_client;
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
    pub mod context_references;
    pub mod error_classifier;
    pub mod error_classifier_missing_model;
    pub mod error_surface;
    pub mod errors;
    pub mod fallback_cooldown;
    pub mod fallback_notice;
    pub mod frozen_value;
    pub mod gemini_model_family;
    pub mod gemini_urls;
    pub mod header_merge;
    pub mod history_commentary;
    pub mod image_eviction_policy;
    pub mod image_routing;
    pub mod inline_tool_executors;
    pub mod intent_ack_wording;
    pub mod interrupt_compat;
    pub mod interrupt_control;
    pub mod interrupt_scope;
    pub mod iteration_budget;
    pub mod message_sanitization;
    pub mod model_metadata;
    pub mod model_metadata_auth;
    pub mod model_metadata_cache;
    pub mod model_metadata_http;
    pub mod model_metadata_llamacpp;
    pub mod model_metadata_memo_bounds;
    pub mod model_metadata_memo_keys;
    pub mod model_metadata_token_memo;
    pub mod persisted_turn_receipt;
    pub mod primary_runtime_snapshot;
    pub mod prompt_cache_boundary;
    pub mod prompt_refresh;
    pub mod reasoning_carriers;
    pub mod reasoning_effort;
    pub mod reasoning_promotion;
    pub mod reasoning_summaries;
    pub mod repetition_guard;
    pub mod replayed_reasoning;
    pub mod reply_quote;
    pub mod request_compat;
    pub mod request_tool_rows;
    pub mod retry_utils;
    pub mod session_worktrees;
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
    pub mod tool_executor;
    pub mod tool_executor_deadline;
    pub mod tool_guardrails;
    pub mod tool_history_as_text;
    pub mod tool_snapshot;
    pub mod trajectory;
    pub mod turn_api_call;
    pub mod turn_api_error;
    pub mod turn_api_request;
    pub mod turn_author;
    pub mod turn_context;
    pub mod turn_empty_response;
    pub mod turn_explainers;
    pub mod turn_facade;
    pub mod turn_facade_lease;
    pub mod turn_failure_copy;
    pub mod turn_final_response;
    pub mod turn_finalizer;
    pub mod turn_finite_completions;
    pub mod turn_identity_projection;
    pub mod turn_interrupt_exit;
    pub mod turn_iteration_prep;
    pub mod turn_lineage;
    pub mod turn_liveness;
    pub mod turn_loop_errors;
    pub mod turn_observer_lifecycle;
    pub mod turn_overflow;
    pub mod turn_preload;
    pub mod turn_recovery;
    pub mod turn_recovery_autorecover;
    pub mod turn_recovery_codex;
    pub mod turn_request_assembly;
    pub mod turn_response_check;
    pub mod turn_response_intake;
    pub mod turn_retry_receipt;
    pub mod turn_retry_state;
    pub mod turn_scripted_prelude;
    pub mod turn_stop_gates;
    pub mod turn_summary;
    pub mod turn_surface_tools;
    pub mod turn_tool_round;
    pub mod turn_tool_tally;
    pub mod turn_tool_validation;
    pub mod turn_truncation;
    pub mod turn_usage;
    pub mod turn_wait_evidence;
    pub mod usage_pricing;
    pub mod vision_message_prep;
    pub mod monitoring {
        pub mod cron_health;
        pub mod emitter;
        pub mod events;
        pub mod gateway_health;
        pub mod gateway_health_export;
        pub mod memory_health;
        pub mod otlp_exporter;
        pub mod policy;
        pub mod redaction;
    }
    pub mod redaction {
        pub mod as_read;
        pub mod cdp_path;
        pub mod cut;
        pub mod derived;
        pub mod exact_stream;
        pub mod field_dumps;
        pub mod gates;
        pub mod prefix_matcher;
        pub mod url;
    }
    pub mod async_utils;
    pub mod battery;
    pub mod browser_page_backend;
    pub mod browser_page_registry;
    pub mod browser_provider;
    pub mod browser_registry;
    pub mod daemon_pool;
    pub mod interpreter_shutdown;
    pub mod managed_worker;
    pub mod notice_clear;
    pub mod notification_presentation;
    pub mod onboarding;
    pub mod onboarding_facts;
    pub mod onboarding_record;
    pub mod onboarding_session;
    pub mod onboarding_text;
    pub mod periodic_scheduler;
    pub mod process_transport;
    pub mod provider_base;
    pub mod provider_outage_budget;
    pub mod provider_projection;
    pub mod provider_registry;
    pub mod reactions;
    pub mod reasoning_timeouts;
    pub mod relay_cwd;
    pub mod reply_delivery;
    pub mod safe_worker_policy;
    pub mod sleep_clock;
    pub mod thinking_timeout_guidance;
    pub mod timeout_error_summary;
    pub mod transcription_provider;
    pub mod transcription_registry;
    pub mod tts_provider;
    pub mod tts_registry;
    pub mod shell_hooks {
        pub mod consent;
        pub mod registry;
        pub mod rewake;
        pub mod runner;
        pub mod spawn;
        pub mod spec;
        pub mod wire;
    }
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
    pub mod ansi_strip;
    pub mod approval;
    pub mod approval_context;
    pub mod approval_notify_lease;
    pub mod approval_wrappers;
    pub mod approval_yolo;
    pub mod arg_coercion;
    pub mod arg_validation;
    pub mod bot_delivery_status;
    pub mod bot_failure_reasons;
    pub mod bot_live_delivery;
    pub mod bot_mode_dm;
    pub mod bot_mode_dm_chain;
    pub mod bot_mode_dm_coordination;
    pub mod bot_mode_dm_outcome;
    pub mod bot_mode_probe;
    pub mod bot_relay;
    pub mod calls;
    pub mod mcp_elicitation_form;
    pub mod mcp_oauth;
    pub mod mcp_tool_agent;
    pub mod mcp_tool_discovery;
    pub mod process_registry;
    pub mod process_registry_access;
    pub mod process_registry_awaiting;
    pub mod process_registry_handoff;
    pub mod process_registry_stdin;
    pub mod process_registry_wait_policy;
    pub mod registry;
    pub mod schema_sanitizer;
    pub mod schemas;
    pub mod skills_tool;
    pub mod todo_tool;
    pub mod toolsets;
    pub mod web_result_cache;
    pub mod web_tools;
    pub mod web_tools_extract;
    pub mod web_tools_truncate;
    pub mod website_policy;
    pub mod mcp {
        pub mod auth {
            pub mod coordinator;
            pub mod flows;
            pub mod storage;
        }
        pub mod call_failures;
        pub mod connection;
        pub mod elicitation;
        pub mod errors;
        pub mod events;
        pub mod handlers;
        pub mod lost_reply;
        pub mod manager;
        pub mod models;
        pub mod policy;
        pub mod runtime;
        pub mod schema;
        pub mod structured_output;
        pub mod transport;
    }
    pub mod code_output_advice;
    pub mod deferral;
    pub mod kanban_toolset_context;
    pub mod results;
    pub mod tool_backend_helpers;
    pub mod tool_labels;
    pub mod tool_output_limits;
    pub mod tool_result_storage;
    pub mod tool_search;
    pub mod tool_search_catalog;
    pub mod tool_search_validation;
    pub mod toolset_availability;
    pub mod tour_presets;
    pub mod builtin {
        pub mod files {
            pub mod binary;
            pub mod escapes;
            pub mod extract;
            pub mod fuzzy;
            pub mod guards;
            pub mod lint;
            pub mod models;
            pub mod native;
            pub mod operations;
            pub mod result_paths;
            pub mod search;
            pub mod state;
            pub mod tool;
            pub mod tracking;
            pub mod v4a;
        }
    }
    pub mod browser_session;
    pub mod browser_session_cloud;
    pub mod browser_supervisor;
    pub mod browser_supervisor_capture;
    pub mod checkpoint_manager;
    pub mod clarify_gateway;
    pub mod credential_files;
    pub mod env_passthrough;
    pub mod file_tools_paths;
    pub mod human_input_hooks;
    pub mod path_security;
    pub mod pty_query_responder;
    pub mod self_repo_guard;
    pub mod slash_confirm;
    pub mod terminal_hints;
    pub mod terminal_scope;
    pub mod terminal_tool;
    pub mod terminal_tool_backends;
    pub mod terminal_tool_background;
    pub mod terminal_tool_guards;
    pub mod terminal_tool_lifecycle;
    pub mod terminal_tool_macos_open;
    pub mod terminal_tool_result;
    pub mod terminal_tool_sudo;
    pub mod url_safety;
    pub mod write_approval;
    pub mod environments {
        pub mod base;
        pub mod local;
        pub mod sudo_password_note;
    }
    pub mod bot_desktop {
        pub mod browser;
        pub mod idle_watch;
        pub mod install;
        pub mod lease;
        pub mod placement;
        pub mod resources;
        pub mod rfb_filter;
        pub mod runtime;
        pub mod sandbox_host;
        pub mod thumbnail;
    }
    pub mod connectors {
        pub mod account;
        pub mod catalog;
        pub mod catalog_tool;
        pub mod contract;
        pub mod data_use;
        pub mod dispatch;
        pub mod dispatch_facts;
        pub mod display;
        pub mod effects;
        pub mod live;
        pub mod managed;
        pub mod mcp;
        pub mod mcp_launch;
        pub mod mcp_oauth;
        pub mod mcp_ops;
        pub mod operation;
        pub mod read;
        pub mod run;
        pub mod search;
        pub mod targets;
        pub mod tool;
        pub mod turn;
        pub mod gateway {
            pub mod bridge;
            pub mod client;
            pub mod config;
            pub mod device_transfer;
            pub mod downloads;
            pub mod errors;
            pub mod file_paths;
            pub mod file_schema;
            pub mod file_storage;
            pub mod files;
            pub mod generated_wire;
            pub mod merge;
            pub mod names;
            pub mod wire;
        }
    }
    pub mod user_device {
        pub mod binding;
        pub mod descriptor;
        pub mod dispatch;
        pub mod machines;
        pub mod paths;
        pub mod routes;
        pub mod schema;
        pub mod transfer;
    }
}
pub mod native {
    pub(crate) fn json_truthy(v: &serde_json::Value) -> bool {
        use serde_json::Value;
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64() != Some(0.0),
            Value::String(s) => !s.is_empty(),
            Value::Array(a) => !a.is_empty(),
            Value::Object(o) => !o.is_empty(),
        }
    }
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
        pub mod _http_client_limits;
        pub mod _shared;
        pub mod access_policy_mixin;
        pub mod api_server;
        pub mod api_server_authority_runs;
        pub mod api_server_bot_chat;
        pub mod api_server_config_guard;
        pub mod api_server_cron_jobs;
        pub mod api_server_drain;
        pub mod api_server_fire_startup;
        pub mod api_server_media_parts;
        pub mod api_server_memory_sessions;
        pub mod api_server_openai_routes;
        pub mod api_server_profile_prefix;
        pub mod api_server_request_options;
        pub mod api_server_response_admissions;
        pub mod api_server_response_identity;
        pub mod api_server_response_store;
        pub mod api_server_room_dispatch;
        pub mod api_server_room_grants;
        pub mod api_server_room_link;
        pub mod api_server_run_busy;
        mod api_server_run_idempotency;
        pub mod api_server_runs;
        pub mod api_server_store;
        pub mod api_server_turn_boundary;
        pub mod base;
        pub mod base_auto_tts;
        pub mod base_chunking;
        pub mod base_delivery_ledger;
        pub mod base_exec_approval;
        pub mod base_image_sniff;
        pub mod base_kanban_media;
        pub mod base_log_safety;
        pub mod base_media_flags;
        pub mod base_post_delivery;
        pub mod base_session_command;
        pub mod base_streaming_tts;
        pub mod docker_media_paths;
        pub mod event;
        pub mod helpers;
        pub mod media_cache;
        pub mod msgraph_webhook;
        pub mod plugin;
        pub mod plugin_send;
        pub mod send_targets;
        pub mod session_model;
        pub mod shared_ingress;
        pub mod tcp_site;
        pub mod webhook;
        pub mod webhook_batch;
        pub mod webhook_coalesce;
        pub mod webhook_delivery;
        pub mod webhook_filters;
        pub mod webhook_ingress;
        pub mod webhook_mcp_events;
        pub mod webhook_replay;
    }
    pub mod action_handoff;
    pub mod streaming_tts_consumer;
    pub mod relay {
        pub mod __init__;
        pub mod adapter;
        pub mod adapter_auth;
        pub mod adapter_inbound_media;
        pub mod adapter_routing;
        pub mod auth;
        pub mod descriptor;
        pub mod egress;
        pub mod http_diagnostics;
        pub mod inbound_admission;
        pub mod link;
        pub mod media;
        pub mod obligation_replay;
        pub mod prompt_resolvers;
        pub mod redial_backoff;
        pub mod transport;
        pub mod ws_transport;
    }
    pub mod pool_claim {
        pub mod apply;
        pub mod http;
    }
    pub mod host_attach;
    pub mod host_rendezvous;
    pub mod hud_tab_turn;
    pub mod local_desktop_ui;
    pub mod local_viewer_events;
    pub mod plugin_keyless_inject;
    pub mod session_policy_credentials;
    pub mod session_secret_prompt;
    pub mod session_sudo_prompt;
    pub mod session_tui_config;
    pub mod session_tui_ops;
    pub mod session_tui_reads;
    pub mod session_tui_side;
    pub mod session_vault_code_card;
    pub mod session_vault_prompt;
    pub mod user_device_bridge;
    pub mod status_report {
        pub mod payload;
        pub mod public;
        pub mod reporter;
        pub mod target;
        pub mod transport;
    }
    pub mod control_socket;
    pub mod restart_launch;
    pub mod restart_watcher_env;
    pub mod room_link_listener;
    pub mod runtime_bootstrap;
    pub mod runtime_bootstrap_windows;
    pub mod runtime_ownership;
    pub mod scale_to_zero;
    pub mod session;
    pub mod session_llm_oneshot;
    pub mod session_managed_worker;
    pub mod session_onboarding;
    pub mod session_shell;
    pub mod shutdown_forensics;
    pub mod status_inline_source;
    pub mod status_launcher;
    pub mod status_scoped_locks;
    pub mod status_taskkill;
    pub mod stop_processes;
    pub mod stuck_loop_counts;
    pub mod systemd_notify;
    pub mod systemd_scope;
    pub mod systemd_stop_mark;
    pub mod wake;
    pub mod webhook_targets;
    pub mod windows_proactor_accept;
    pub mod listener {
        pub mod accept;
        pub mod control;
        pub mod owner;
    }
    pub mod outbound {
        pub mod send;
        pub mod senders;
        pub mod targets;
    }
    pub mod active_lease_io;
    pub mod authz_mixin;
    pub mod bridged_env;
    pub mod cgroup_cleanup;
    pub mod channel_directory;
    pub mod code_skew;
    pub mod config;
    pub mod config_env;
    pub mod config_loader;
    pub mod control_dispatch;
    pub mod control_resolve;
    pub mod dead_targets;
    pub mod delivery;
    pub mod delivery_ledger;
    pub mod dependency_generation_exit;
    pub mod display_config;
    pub mod drain_control;
    pub mod hooks;
    pub mod host_topology;
    pub mod kanban_watchers;
    pub mod kanban_watchers_common;
    pub mod kanban_watchers_dispatcher;
    pub mod kanban_watchers_notifier;
    pub mod lifecycle_ledger;
    pub mod media_fetch;
    pub mod media_policy;
    pub mod media_repair;
    pub mod memory_status;
    pub mod mirror;
    pub mod owner_identity;
    pub mod pairing;
    pub mod parked_route_refusal;
    pub mod plugin_cards;
    pub mod plugin_command_choice;
    pub mod plugin_messages;
    pub mod profile_routing;
    pub mod profile_scope_prefetch;
    pub mod readiness;
    pub mod reply_delivery;
    pub mod response_filters;
    pub mod restart;
    pub mod restart_ack;
    pub mod restart_when_idle;
    pub mod rich_sent_store;
    pub mod run;
    pub mod run_active_work_verb;
    pub mod run_adapters;
    pub mod run_adapters_recovery;
    pub mod run_agent_cache;
    pub mod run_api;
    pub mod run_auto_resume;
    pub mod run_background;
    pub mod run_bootstrap;
    pub mod run_busy;
    pub mod run_catalog_recovery;
    pub mod run_common;
    pub mod run_compression_hold;
    pub mod run_config_loaders;
    pub mod run_delivery_queue_watch;
    pub mod run_exit_backstop;
    pub mod run_goals;
    pub mod run_heartbeat_acceptance;
    pub mod run_heartbeat_restore;
    pub mod run_housekeeping_disk;
    pub mod run_idle_exit;
    pub mod run_idle_gates;
    pub mod run_inbound;
    pub mod run_inbound_consumer;
    pub mod run_inbound_hooks;
    pub mod run_inbound_media;
    pub mod run_inbound_moa;
    pub mod run_inbound_native_media;
    pub mod run_inbound_reaped;
    pub mod run_inbound_transcription;
    pub mod run_inbound_unauthorized;
    pub mod run_loop_acceptance;
    pub mod run_mcp_startup;
    pub mod run_media_append;
    pub mod run_notifications;
    pub mod run_notifications_ledger;
    pub mod run_notifications_ownership;
    pub mod run_notifications_restart;
    pub mod run_notifications_update;
    pub mod run_platform_reconcile;
    pub mod run_plugin_injection;
    pub mod run_plugin_platforms;
    pub mod run_plugin_rewire;
    pub mod run_profile_home;
    pub mod run_profile_reconcile;
    pub mod run_profile_scope;
    pub mod run_restored_delivery;
    pub mod run_resume_evidence;
    pub mod run_runtime;
    pub mod run_runtime_init;
    pub mod run_runtime_listener;
    pub mod run_sessions_only;
    pub mod run_shutdown;
    pub mod run_shutdown_session_end;
    pub mod run_startup;
    pub mod run_startup_liveness;
    pub mod run_status_filter;
    pub mod run_turn;
    pub mod run_turn_bubble_cleanup;
    pub mod run_turn_context_overflow;
    pub mod run_turn_deferred_followup;
    pub mod run_turn_final_reconcile;
    pub mod run_turn_followup_ack;
    pub mod run_turn_hygiene;
    pub mod run_turn_persistence;
    pub mod run_turn_prepare;
    pub mod run_turn_progress;
    pub mod run_turn_runner;
    pub mod run_turn_runner_approval_settle;
    pub mod run_turn_runner_approval_text;
    pub mod run_turn_runner_approval_transport;
    pub mod run_turn_runner_clarify_delivery;
    pub mod run_turn_setup_guard;
    pub mod run_voice;
    pub mod run_watchers;
    pub mod run_watchers_idle;
    pub mod runtime_contract;
    pub mod runtime_downgrade_exit;
    pub mod runtime_footer;
    pub mod session_authority;
    pub mod shutdown_flush;
    pub mod shutdown_watchdog;
    pub mod slash_commands;
    pub mod slash_commands_branch_thread;
    pub mod slash_commands_goals;
    pub mod slash_commands_model;
    pub mod slash_commands_session;
    pub mod slash_commands_status;
    pub mod status;
    pub mod status_lock_dir;
    pub mod status_phrases;
    pub mod status_pid_records;
    pub mod status_served;
    pub mod stream_consumer;
    pub mod stream_consumer_ceiling;
    pub mod stream_consumer_directives;
    pub mod stream_consumer_fallback;
    pub mod stream_consumer_fences;
    pub mod stream_consumer_redact;
    pub mod stream_consumer_think;
    pub mod stream_consumer_transport;
    pub mod turn_context;
    pub mod turn_executor;
    pub mod turn_lease;
    pub mod turn_setup_io;
    pub mod turn_thread_reset;
    pub mod warning_notifications;
    pub mod webapp_listener;
    pub mod session_backfills {
        pub mod legacy_rows;
    }
    pub mod agent_cache_pressure;
    pub mod bot_loop_guard;
    pub mod bot_peer_notices;
    pub mod chat_mute;
    pub mod cron_fire;
    pub mod cron_store_notices;
    pub mod cwd_placeholder;
    pub mod disk_status;
    pub mod handoff_target;
    pub mod hosted_room_attachments;
    pub mod hosted_room_context;
    pub mod hosted_room_discussion;
    pub mod hosted_room_driver;
    pub mod hosted_room_execution_policy;
    pub mod hosted_room_lead;
    pub mod hosted_room_links;
    pub mod hosted_room_peer;
    pub mod hosted_room_policy_checkpoint;
    pub mod hosted_room_replicas;
    pub mod hosted_room_router;
    pub mod hosted_room_task_input;
    pub mod hosted_rooms;
    pub mod hosted_rooms_common;
    pub mod hosted_rooms_gateway_import;
    pub mod inbound_reply_context;
    pub mod message_timestamps;
    pub mod platform_activation;
    pub mod platform_adapter;
    pub mod platform_env;
    pub mod platform_registry;
    pub mod restart_loop_guard;
    pub mod restart_notice;
    pub mod run_shutdown_home_notice;
    pub mod session_acp_lifecycle;
    pub mod session_active_list;
    pub mod session_ancillary;
    pub mod session_api;
    pub mod session_api_media;
    pub mod session_api_turn;
    pub mod session_approval_mode;
    pub mod session_authorities;
    pub mod session_automation;
    pub mod session_bot;
    pub mod session_bot_cancel;
    pub mod session_bot_mailbox;
    pub mod session_bot_outcome;
    pub mod session_bot_state;
    pub mod session_busy_controls;
    pub mod session_claim_return;
    pub mod session_clarify_batch;
    pub mod session_clarify_lock;
    pub mod session_cli_turn;
    pub mod session_client;
    pub mod session_cold_review;
    pub mod session_command_sink;
    pub mod session_commands;
    pub mod session_complete_path;
    pub mod session_completion_notes;
    pub mod session_config;
    pub mod session_connections;
    pub mod session_context;
    pub mod session_context_refs;
    pub mod session_contract;
    pub mod session_control_actions;
    pub mod session_controls;
    pub mod session_cron;
    pub mod session_cron_commands;
    pub mod session_db_recovery;
    pub mod session_deferred_pick;
    pub mod session_detached;
    pub mod session_detached_workers;
    pub mod session_discovery;
    pub mod session_display;
    pub mod session_dm_threads;
    pub mod session_envelope;
    pub mod session_events;
    pub mod session_execution;
    pub mod session_file_versions;
    pub mod session_finite;
    pub mod session_group_controls;
    pub mod session_group_peers;
    pub mod session_handoff;
    pub mod session_hello;
    pub mod session_history_mount;
    pub mod session_hosted_attachments;
    pub mod session_hosted_controls;
    pub mod session_hosted_member_homes;
    pub mod session_hosted_members;
    pub mod session_hosted_rpc;
    pub mod session_hosted_service;
    pub mod session_hosted_transport;
    pub mod session_images;
    pub mod session_inbox;
    pub mod session_info_reads;
    pub mod session_info_route;
    pub mod session_ingress;
    pub mod session_ingress_burst;
    pub mod session_ingress_context;
    pub mod session_ingress_live_turn;
    pub mod session_ingress_media;
    pub mod session_input_cancel;
    pub mod session_kanban;
    pub mod session_lifecycle;
    pub mod session_listing;
    pub mod session_live_listing;
    pub mod session_local;
    pub mod session_local_adoption;
    pub mod session_local_close;
    pub mod session_local_editor;
    pub mod session_local_inventory;
    pub mod session_local_mcp;
    pub mod session_local_migration;
    pub mod session_local_recovery;
    pub mod session_local_route;
    pub mod session_local_startup;
    pub mod session_local_title;
    pub mod session_managed_worker_log;
    pub mod session_messaging_compress;
    pub mod session_messaging_picks;
    pub mod session_moa_turn;
    pub mod session_mutation_compress;
    pub mod session_mutation_model;
    pub mod session_mutation_policy;
    pub mod session_mutations;
    pub mod session_native_recovery_routes;
    pub mod session_open;
    pub mod session_operator;
    pub mod session_pending_controls;
    pub mod session_persistence;
    pub mod session_picker_fields;
    pub mod session_plugin_rpc;
    pub mod session_policy;
    pub mod session_policy_refresh;
    pub mod session_presence;
    pub mod session_private_reply;
    pub mod session_producer_lifecycle;
    pub mod session_prompt_history;
    pub mod session_prompt_hooks;
    pub mod session_prompt_ledger;
    pub mod session_prompt_pin;
    pub mod session_prompt_restore;
    pub mod session_prompt_suggestion;
    pub mod session_provider_auth;
    pub mod session_prune;
    pub mod session_queue_batch;
    pub mod session_queue_hold;
    pub mod session_queued_controls;
    pub mod session_reactions;
    pub mod session_readiness;
    pub mod session_recovery;
    pub mod session_refine;
    pub mod session_results;
    pub mod session_retirement;
    pub mod session_retry_admission;
    pub mod session_route_recovery;
    pub mod session_routing_state;
    pub mod session_runtime_workers;
    pub mod session_server_requests;
    pub mod session_setting_commands;
    pub mod session_settlement_recovery;
    pub mod session_setup;
    pub mod session_skin;
    pub mod session_stall;
    pub mod session_state;
    pub mod session_stored_reads;
    pub mod session_surface;
    pub mod session_teammate_waits;
    pub mod session_terminal_cwd;
    pub mod session_tool_events;
    pub mod session_transcript;
    pub mod session_transcript_rows;
    pub mod session_transcript_subagent;
    pub mod session_unattended_unknown;
    pub mod session_usage;
    pub mod session_viewer_automation;
    pub mod session_viewer_close;
    pub mod session_worker;
    pub mod session_worker_child;
    pub mod session_worker_construct;
    pub mod session_worker_delegation;
    pub mod session_worker_reservation;
    pub mod session_worker_spawn;
    pub mod session_worktrees;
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
    pub mod detection {
        pub mod ansi_c;
        pub mod applescript;
        pub mod config_set;
        pub mod deny_projection;
        pub mod env_split;
        pub mod fetch_exec;
        pub mod git_options;
        pub mod grep_spans;
        pub mod hermes_store;
        pub mod home_fold;
        pub mod output_options;
        pub mod parser_budget;
        pub mod patterns;
        pub mod pipe_launchers;
        pub mod quoted_args;
        pub mod quoted_newlines;
        pub mod remote_power;
        pub mod remote_vcs;
        pub mod self_repo_guard;
        pub mod shell_heredoc;
        pub mod shell_tokens;
        pub mod sudo_stdin;
        pub mod variation_selectors;
        pub mod windows_hardline;
        pub mod wmic;
        pub mod wrappers;
    }
    pub mod allowlist_file;
    pub mod boundary;
    pub mod clarify_batch;
    pub mod clarify_gateway;
    pub mod context;
    pub mod expired_rules;
    pub mod floors;
    pub mod human_input_hooks;
    pub mod human_wait;
    pub mod notify_lease;
    pub mod preapproved;
    pub mod prompt;
    pub mod provenance;
    pub mod schedule_card;
    pub mod slash_confirm;
    pub mod smart;
    pub mod threat_patterns;
    pub mod write_approval;
    pub mod yolo;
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
    pub mod context_engine {
        pub mod __init__;
    }
    pub mod cron_providers {
        pub mod __init__;
    }
    pub mod delegation {
        pub mod default {
            pub mod __init__;
        }
    }
    #[path = "disk-cleanup"]
    pub mod disk_cleanup {
        pub mod __init__;
        #[allow(clippy::module_inception)]
        // Preserve disk-cleanup/disk_cleanup.py as one source unit.
        pub mod disk_cleanup;
    }
    pub mod kanban {
        pub mod dashboard {
            pub mod plugin_api;
        }
    }
    pub mod memory {
        pub mod __init__;
        pub mod config_schema;
        pub mod query_rewrite;
    }
    pub mod secret_store {
        pub mod __init__;
    }
    pub mod __init__;
    pub mod plugin_loader;
    pub mod plugin_storage;
    pub mod plugin_utils;
    pub mod web {
        pub mod _common;
        pub mod exa {
            pub mod __init__;
            pub mod provider;
        }
    }
    #[path = "model-providers"]
    pub mod model_providers {
        pub mod anthropic {
            pub mod __init__;
        }
        #[path = "azure-foundry"]
        pub mod azure_foundry {
            pub mod __init__;
        }
        pub mod bedrock {
            pub mod __init__;
        }
        pub mod custom {
            pub mod __init__;
        }
        #[path = "openai-codex"]
        pub mod openai_codex {
            pub mod __init__;
        }
        pub mod openrouter {
            pub mod __init__;
        }
        pub mod vertex {
            pub mod __init__;
        }
    }
}
pub mod hermes_cli {
    pub mod subcommands {
        pub mod _registry;
        pub mod _shared;
        pub mod acp;
        pub mod approvals;
        pub mod auth;
        pub mod backup;
        pub mod browser;
        pub mod bundles;
        pub mod checkpoints;
        pub mod clipboard;
        pub mod codex_runtime;
        pub mod completion;
        pub mod computer_use;
        pub mod computer_use_screen;
        pub mod config;
        pub mod connectors;
        pub mod console;
        pub mod cron;
        pub mod debug;
        pub mod doctor;
        pub mod dump;
        pub mod fallback;
        pub mod gateway;
        pub mod hooks;
        pub mod import_cmd;
        pub mod insights;
        pub mod login;
        pub mod logout;
        pub mod logs;
        pub mod mcp;
        pub mod memory;
        pub mod migrate;
        pub mod moa;
        pub mod model;
        pub mod monitoring;
        pub mod pairing;
        pub mod pause;
        pub mod peer;
        pub mod plugins;
        pub mod profile;
        pub mod prompt_size;
        pub mod security;
        pub mod sessions;
        pub mod setup;
        pub mod skills;
        pub mod skin;
        pub mod slack;
        pub mod status;
        pub mod tools;
        pub mod uninstall;
        pub mod update;
        pub mod usage;
        pub mod verify;
        pub mod webhook;
        pub mod worktree;
    }
    pub mod commands;
    pub mod commands_platforms;
    pub mod partial_compress;
    pub mod reasoning_persistent;
    pub mod route_identity;
    pub mod slack_cli;
    pub mod goals {
        pub mod kanban_loop;
        pub mod manager;
        pub mod progress;
        pub mod rotation;
    }
    pub mod approval_mode;
    pub mod approval_transport;
    pub mod approvals_suggest;
    pub mod approvals_test;
    pub mod bundles;
    pub mod commands_completion;
    pub mod completion;
    pub mod goal_command;
    pub mod kanban;
    pub mod kanban_boards;
    pub mod kanban_constants;
    pub mod kanban_db;
    pub mod kanban_db_boards;
    pub mod kanban_db_connect;
    pub mod kanban_db_context;
    pub mod kanban_db_default_assignee;
    pub mod kanban_db_dispatch;
    pub mod kanban_db_graph;
    pub mod kanban_db_notify;
    pub mod kanban_db_project_link;
    pub mod kanban_db_respawn_guard;
    pub mod kanban_db_schedule;
    pub mod kanban_db_workspace;
    pub mod kanban_decompose;
    pub mod kanban_diagnostics;
    pub mod kanban_notify_thread;
    pub mod kanban_ops;
    pub mod kanban_output;
    pub mod kanban_owner_recovery;
    pub mod kanban_parser;
    pub mod kanban_pr_acceptance;
    pub mod kanban_pr_acceptance_store;
    pub mod kanban_resume_guard;
    pub mod kanban_specify;
    pub mod kanban_swarm;
    pub mod kanban_transfer;
    pub mod kanban_worker_client;
    pub mod kanban_worker_env;
    pub mod kanban_worker_log;
    pub mod kanban_worker_preflight;
    pub mod kanban_workflow;
    pub mod mcp_config;
    pub mod mcp_picker;
    pub mod mcp_security;
    pub mod mcp_startup;
    pub mod projects_cmd;
    pub mod projects_db;
    pub mod session_filters;
    pub mod session_listing;
    pub mod session_recovery;
    pub mod session_reset_retirement;
    pub mod session_worktree;
    pub mod sessions_cmd_journal_mode;
    pub mod sessions_discard;
    pub mod sessions_owner;
    pub mod skills_config;
    pub mod skills_hub;
    pub mod skin_cmd;
    pub mod skin_engine;
    pub mod source_completion;
    pub mod verify_cmd;
    pub mod local_runtime {
        pub mod binaries;
        pub mod bootstrap;
        pub mod capabilities;
        pub mod catalog;
        pub mod context_policy;
        pub mod detect;
        pub mod devices;
        pub mod endpoint;
        pub mod estimator;
        pub mod gguf;
        pub mod growth;
        pub mod hardware;
        pub mod hf_browse;
        pub mod load_progress;
        pub mod presets;
        pub mod processes;
        pub mod recovery;
        pub mod sideload;
        pub mod supervisor;
    }
    pub mod _early_recovery;
    pub mod _early_recovery_zip;
    pub mod _install_repair;
    pub mod _launchers;
    pub mod _old_updater;
    pub mod _secrets_common;
    pub mod _update_takeover;
    pub mod active_sessions;
    pub mod agent_plugins;
    pub mod archive_safe;
    pub mod auth_declared_providers;
    pub mod auth_error_copy;
    pub mod auth_external_process;
    pub mod auth_store_paths;
    pub mod auth_store_read;
    pub mod backend_migration_marker;
    pub mod backend_retirement;
    pub mod backup;
    pub mod backup_atomic;
    pub mod backup_cron_prompts;
    pub mod backup_integrity;
    pub mod backup_restore;
    pub mod backup_sqlite;
    pub mod backup_staging;
    pub mod bang_shell;
    pub mod browser_credential;
    pub mod browser_runtime;
    pub mod build_info;
    pub mod callbacks;
    pub mod catalog_platform_listing;
    pub mod catalog_platforms;
    pub mod chat_catalog;
    pub mod chat_launch;
    pub mod checkpoints;
    pub mod cli_abandoned_turn;
    pub mod cli_approval_kinds;
    pub mod cli_approval_panel;
    pub mod cli_auto_maintenance;
    pub mod cli_backtrack;
    pub mod cli_backtrack_browse;
    pub mod cli_backup_command;
    pub mod cli_browser_gateway;
    pub mod cli_chat_error_copy;
    pub mod cli_chat_turn_mixin;
    pub mod cli_commands_handoff;
    pub mod cli_commands_session_tools;
    pub mod cli_commands_worktree;
    pub mod cli_config_load;
    pub mod cli_cron_lines;
    pub mod cli_enter_burst;
    pub mod cli_footer_split;
    pub mod cli_info_lines;
    pub mod cli_inline_images;
    pub mod cli_output;
    pub mod cli_panel;
    pub mod cli_process_dock;
    pub mod cli_process_notifications;
    pub mod cli_reload_command;
    pub mod cli_session_dock;
    pub mod cli_session_mixin;
    pub mod cli_session_switch;
    pub mod cli_shutdown;
    pub mod cli_single_query;
    pub mod cli_snapshot;
    pub mod cli_stream_mixin;
    pub mod cli_stream_output;
    pub mod cli_subagent_monitor;
    pub mod cli_tui_wrap;
    pub mod cli_typeahead;
    pub mod cli_undo_hint;
    pub mod cli_unknown_command;
    pub mod clipboard_cmd;
    pub mod codex_models;
    pub mod colors;
    pub mod config;
    pub mod config_backend;
    pub mod config_backend_selection;
    pub mod config_backups;
    pub mod config_check_diagnostics;
    pub mod config_credential_values;
    pub mod config_defaults;
    pub mod config_defaults_auxiliary;
    pub mod config_defaults_env;
    pub mod config_defaults_voice;
    pub mod config_effective;
    pub mod config_env_refs;
    pub mod config_env_routing;
    pub mod config_home;
    pub mod config_issues;
    pub mod config_key_notices;
    pub mod config_language;
    pub mod config_layers;
    pub mod config_migrations;
    pub mod config_migrations_browser;
    pub mod config_model_section;
    pub mod config_provider_env;
    pub mod config_providers;
    pub mod config_read_errors;
    pub mod config_route_guard;
    pub mod config_runtime_keys;
    pub mod config_schema;
    pub mod config_secret_display;
    pub mod config_secret_refs;
    pub mod config_section_guard;
    pub mod config_set_scalars;
    pub mod config_show;
    pub mod config_store;
    pub mod config_strict_read;
    pub mod config_turn_limit;
    pub mod config_value_checks;
    pub mod config_version_stamp;
    pub mod config_worker_save;
    pub mod context_switch_guard;
    pub mod credential_presence;
    pub mod cron;
    pub mod data_cleanup;
    pub mod data_cleanup_holders;
    pub mod disk_full;
    pub mod doctor;
    pub mod doctor_config;
    pub mod doctor_connectivity;
    pub mod doctor_live;
    pub mod doctor_platform;
    pub mod doctor_report;
    pub mod doctor_state;
    pub mod doctor_tools;
    pub mod doctor_web_surface;
    pub mod dotenv_parser;
    pub mod dump;
    pub mod env_loader;
    pub mod fallback_check;
    pub mod fallback_cmd;
    pub mod fallback_config;
    pub mod focus_view;
    pub mod foreign_sessions;
    pub mod foreign_sessions_browser;
    pub mod fs_utils;
    pub mod gateway_agent;
    pub mod gateway_automation;
    pub mod gateway_bundled_env;
    pub mod gateway_chat;
    pub mod gateway_chat_commands;
    pub mod gateway_chat_listing;
    pub mod gateway_chat_startup;
    pub mod gateway_chat_view;
    pub mod gateway_cli_commands;
    pub use amateras_terminal::{gateway_client, gateway_connection, gateway_side};
    mod client_adapters {
        use super::gateway_client::{sensitive, BoundTransport, GatewayClient, Transport};
        use super::{gateway_cli_commands, gateway_mutations};
        use serde_json::{json, Value};
        impl<T: BoundTransport> super::gateway_agent::Authorized for GatewayClient<T> {
            fn permits(&self, method: &str, args: &Value) -> bool {
                self.transport.owner_epoch() != 0
                    && !sensitive(args)
                    && self.transport.authorize(method, args)
            }
            fn epoch(&self) -> u64 {
                self.transport.owner_epoch()
            }
        }

        impl<T: Transport> gateway_mutations::Client for GatewayClient<T> {
            fn authorize(&self, session: &str, operation: &str) -> bool {
                self.transport.authorize(
                    "session.mutate",
                    &json!({"session_id":session,"operation":operation}),
                )
            }
            fn request_id(&mut self) -> String {
                self.transport.request_id()
            }
            fn rpc(
                &mut self,
                method: &str,
                params: &Value,
                timeout: Option<u64>,
            ) -> Result<Value, String> {
                self.call(method, params.clone(), timeout)
                    .map_err(|e| e.reason().into())
            }
        }

        impl<T: Transport> gateway_cli_commands::Connection for GatewayClient<T> {
            fn call(
                &mut self,
                method: &str,
                args: Value,
            ) -> Result<Value, gateway_cli_commands::GatewayClientError> {
                self.call(method, args, None).map_err(|e| {
                    gateway_cli_commands::GatewayClientError {
                        message: e.reason().into(),
                        detail: None,
                    }
                })
            }
        }
    }
    pub mod gateway_command_errors;

    pub mod gateway_connections;
    pub mod gateway_connections_normalize;
    pub mod gateway_connections_probe;
    pub mod gateway_connections_reach;
    pub mod gateway_connections_ssh_nomux;
    pub mod gateway_connections_watch;
    pub mod gateway_host_record;
    pub mod gateway_launchd;
    pub mod gateway_launchd_runtime;
    pub mod gateway_launcher_viability;
    pub mod gateway_ld_library_path;
    pub mod gateway_lifecycle_guards;
    pub mod gateway_lock_repair;
    pub mod gateway_migrate;
    pub mod gateway_migrate_backends;
    pub mod gateway_migrate_backends_apply;
    pub mod gateway_migrate_backends_browser;
    pub mod gateway_migrate_backends_detach;
    pub mod gateway_migrate_backends_host;
    pub mod gateway_migrate_backends_lock;
    pub mod gateway_migrate_backends_plan;
    pub mod gateway_migrate_backends_timeouts;
    pub mod gateway_migrate_backends_windows;
    pub mod gateway_migrate_guards;
    pub mod gateway_multiplex_mode;
    pub mod gateway_multiplex_s6;
    pub mod gateway_multiplex_served;
    pub mod gateway_mutations;
    pub mod gateway_owner_restart;
    pub mod gateway_platform_live;
    pub mod gateway_plugin_commands;
    pub mod gateway_profile_lifecycle;
    pub mod gateway_queue;
    pub mod gateway_replay_gap;
    pub mod gateway_restart_env;
    pub mod gateway_restart_watcher;
    pub mod gateway_rollback;
    pub mod gateway_runtime;
    pub mod gateway_runtime_attach;
    pub mod gateway_runtime_cli;
    pub mod gateway_runtime_discovery;
    pub mod gateway_runtime_multiplex;
    pub mod gateway_runtime_progress;
    pub mod gateway_runtime_replace;
    pub mod gateway_runtime_service;
    pub mod gateway_runtime_service_identity;
    pub mod gateway_runtime_start;
    pub mod gateway_runtime_tickets;
    pub mod gateway_service_owner;
    pub mod gateway_service_writes;
    pub mod gateway_session_store;
    pub mod gateway_setting_commands;
    pub mod gateway_setup_service;
    pub mod gateway_setup_wizard;

    pub mod gateway_start_refusal;
    pub mod gateway_status_notes;
    pub mod gateway_supervised_restart;
    pub mod gateway_systemd_unit_text;
    pub mod gateway_tools;
    pub mod gateway_tools_notify;
    pub mod gc_pace;
    pub mod github_api;
    pub mod gitlock;
    pub mod heartbeat;
    pub mod home_data_layout;
    pub mod home_layout;
    pub mod init_command;
    pub mod inline_http_middleware;
    pub mod input_sanitize;
    pub mod install_identity;
    pub mod install_state;
    pub mod isolated_scope;
    pub mod lifecycle;
    pub mod logs;
    pub mod machine_facts;
    pub mod machine_notes;
    pub mod macos_signing;
    pub mod main;
    pub mod main_agent_cmds;
    pub mod main_dep_hints;
    pub mod main_ignored_config;
    pub mod main_install_repair;
    pub mod main_profile_recovery;
    pub mod main_query_file;
    pub mod main_resume_args;
    pub mod managed_uv;
    pub mod mem_trim;
    pub mod model_assignment;
    pub mod model_catalog;
    pub mod model_cost_guard;
    pub mod model_data_policy_guard;
    pub mod model_normalize;
    pub mod model_picker_usage;
    pub mod model_retirement;
    pub mod model_search;
    pub mod model_selection_guards;
    pub mod model_setup;
    pub mod model_setup_flows;
    pub mod model_setup_flows_azure;
    pub mod model_setup_flows_bedrock;
    pub mod model_setup_flows_common;
    pub mod model_setup_flows_custom;
    pub mod model_setup_flows_local;
    pub mod model_switch;
    pub mod model_switch_providers;
    pub mod models;
    pub mod models_cache_lock;
    pub mod models_catalog_static;
    pub mod models_detect;
    pub mod models_fast_regions;
    pub mod models_local;
    pub mod models_pricing;
    pub mod models_process_fingerprint;
    pub mod models_profile_cache;
    pub mod models_reasoning_caps;
    pub mod models_validate;
    pub mod npm_engine;
    pub mod old_updater_deps;
    pub mod old_updater_main;
    pub mod oneshot;
    pub mod pairing;
    pub mod platform_actions;
    pub mod platforms;
    pub mod plugin_capabilities;
    pub mod plugin_cards;
    pub mod plugin_catalog;
    pub mod plugin_catalog_presence;
    pub mod plugin_catalog_store;
    pub mod plugin_choices;
    pub mod plugin_command_dispatch;
    pub mod plugin_compat;
    pub mod plugin_deps_rebuild;
    pub mod plugin_dev;
    pub mod plugin_events;
    pub mod plugin_host;
    pub mod plugin_host_child;
    pub mod plugin_host_http_auth;
    pub mod plugin_host_profiles;
    pub mod plugin_host_wire;
    pub mod plugin_identity;
    pub mod plugin_install_phase;
    pub mod plugin_isolation;
    pub mod plugin_isolation_audit;
    pub mod plugin_media;
    pub mod plugin_messages;
    pub mod plugin_packs;
    pub mod plugin_provider_requests;
    pub mod plugin_rpc;
    pub mod plugin_session;
    pub mod plugin_validate;
    pub mod plugin_validate_core_override;
    pub mod plugin_validate_desktop;
    pub mod plugin_validate_locales;
    pub mod plugin_validate_private_imports;
    pub mod plugins;
    pub mod plugins_activation;
    pub mod plugins_activation_live;
    pub mod plugins_admission;
    pub mod plugins_aux_tasks;
    pub mod plugins_cadence;
    pub mod plugins_capability_ctx;
    pub mod plugins_cmd;
    pub mod plugins_cmd_capabilities;
    pub mod plugins_cmd_catalog;
    pub mod plugins_cmd_git;
    pub mod plugins_cmd_inspect;
    pub mod plugins_cmd_install;
    pub mod plugins_cmd_listing;
    pub mod plugins_cmd_remove;
    pub mod plugins_cmd_toggle;
    pub mod plugins_cmd_update;
    pub mod plugins_cmd_update_all;
    pub mod plugins_content;
    pub mod plugins_context;
    pub mod plugins_discovery;
    pub mod plugins_dispatch;
    pub mod plugins_idle_tasks;
    pub mod plugins_injection;
    pub mod plugins_install_scan;
    pub mod plugins_install_scan_context;
    pub mod plugins_ledger;
    pub mod plugins_load_guard;
    pub mod plugins_loader;
    pub mod plugins_manifest;
    pub mod plugins_overrides;
    pub mod plugins_provenance;
    pub mod plugins_registrars;
    pub mod plugins_revision;
    pub mod plugins_session_env;
    pub mod plugins_state;
    pub mod plugins_transaction;
    pub mod plugins_updates;
    pub mod post_update;
    pub mod process_identity;
    pub mod profile_channels;
    pub mod profile_cmd;
    pub mod profile_describer;
    pub mod profile_distribution;
    pub mod profile_env;
    pub mod profile_identity;
    pub mod profile_memory_config;
    pub mod profile_model_seed;
    pub mod profile_provision;
    pub mod profile_provision_gateway;
    pub mod profile_transfer;
    pub mod profile_transfer_receive;
    pub mod profiles;
    pub mod profiles_cache;
    pub mod profiles_config;
    pub mod profiles_export_scrub;
    pub mod profiles_initialization;
    pub mod profiles_remove;
    pub mod profiles_run_elsewhere;
    pub mod profiles_service_cleanup;
    pub mod program_resume;
    pub mod prompt_size;
    pub mod prompt_stash;
    pub mod prompt_suggestion;
    pub mod provider_auth_health;
    pub mod provider_auth_monitor;
    pub mod provider_auth_notice;
    pub mod provider_catalog;
    pub mod providers;
    pub mod quiet_single_query;
    pub mod relaunch;
    pub mod release_channels;
    pub mod resource_limits;
    pub mod runtime_paths;
    pub mod runtime_provider;
    pub mod runtime_provider_backends;
    pub mod runtime_provider_custom;
    pub mod runtime_provider_missing_key;
    pub mod runtime_readiness;
    pub mod runtime_state;
    pub mod secret_prompt;
    pub mod session_export;
    pub mod session_export_html;
    pub mod session_export_md;
    pub mod sessions_adopt;
    pub mod sessions_cmd;
    pub mod sessions_cmd_browse;
    pub mod sessions_cmd_repair_profiles;
    pub mod sessions_repair_profiles;
    pub mod setup_hidden_env;
    pub mod setup_platforms;
    pub mod setup_terminal;
    pub mod shared_session_attach;
    pub mod single_query_steer;
    pub mod sizefmt;
    pub mod source_build;
    pub mod source_check;
    pub mod source_releases;
    pub mod source_stamp;
    pub mod sqlite_runtime;
    pub mod sqlite_safe_read;
    pub mod sqlite_util;
    pub mod stale_modules;
    pub mod status;
    pub mod status_auth;
    pub mod status_bar_git;
    pub mod status_report;
    pub mod stderr_timestamp;
    pub mod stdio;
    pub mod stream_json;
    pub mod suggestions_cmd;
    pub mod terminal_breadcrumbs;
    pub mod terminal_env;
    pub mod terminal_notify;
    pub mod termination_guard;
    pub mod timefmt;
    pub mod timeouts;
    pub mod tips;
    pub mod tool_availability_notices;
    pub mod tools_config;
    pub mod tools_config_cua;
    pub mod tools_config_mcp;
    pub mod tools_config_post_setup;
    pub mod tools_config_providers;
    pub mod toolset_scope;
    pub mod toolset_validation;
    pub mod turn_exit;
    pub mod ui_preferences;
    pub mod update_abort_recovery;
    pub mod update_backend_notice;
    pub mod update_cancel_gate;
    pub mod update_channel;
    pub mod update_cmd;
    pub mod update_cmd_check;
    pub mod update_cmd_commit;
    pub mod update_cmd_common;
    pub mod update_cmd_config;
    pub mod update_cmd_drain_report;
    pub mod update_cmd_fleet;
    pub mod update_cmd_fleet_checkout;
    pub mod update_cmd_fleet_gatewayless;
    pub mod update_cmd_fleet_unit_budget;
    pub mod update_cmd_fleet_verify;
    pub mod update_cmd_force_stop;
    pub mod update_cmd_git;
    pub mod update_cmd_maint;
    pub mod update_cmd_pause_gate;
    pub mod update_cmd_posix_pause;
    pub mod update_cmd_stale_survivors;
    pub mod update_cmd_stash;
    pub mod update_cmd_validation;
    pub mod update_cmd_windows;
    pub mod update_completion;
    pub mod update_contract;
    pub mod update_custody;
    pub mod update_downgrade_guard;
    pub mod update_finish;
    pub mod update_fleet_scope;
    pub mod update_handoff;
    pub mod update_host_obligation;
    pub mod update_inventory;
    pub mod update_launch_files;
    pub mod update_listener_switch;
    pub mod update_lock;
    pub mod update_owning_install;
    pub mod update_pause_record;
    pub mod update_proxy_env;
    pub mod update_receipt;
    pub mod update_restart_recovery;
    pub mod update_serve_obligations;
    pub mod update_serve_resume;
    pub mod update_stage;
    pub mod update_state_compat;
    pub mod update_windows_acl;
    pub mod url_utils;
    pub mod version_info;
    pub mod web_read_coalescing;
    pub mod web_server_file_response;
    pub mod web_server_file_tickets;
    pub mod web_server_generation_exit;
    pub mod web_server_idle_exit;
    pub mod web_server_idle_loop;
    pub mod web_server_idle_proof;
    pub mod web_server_mcp;
    pub mod web_server_owner_exit;
    pub mod web_server_remote_media;
    pub mod web_server_session_token;
    pub mod web_server_skew_exit;
    pub mod web_server_surface;
    pub mod web_upload_limit;
    pub mod webapp_page_policy;
    pub mod windows_appinstaller_update;
    pub mod windows_package_update_gateways;
    pub mod windows_store_update;
    pub mod working_diff;
    pub mod worktree_archive;
    pub mod worktree_cmd;
    pub mod worktree_exit;
    pub mod worktree_gc;
    pub mod worktree_ops;
    pub mod worktree_registry;
    pub mod worktree_retention;
    pub mod worktree_space;
    pub mod worktree_sweep;
    pub mod write_approval_commands;
    pub mod plugins_settings {
        pub mod cli;
        pub mod fields;
    }
    pub mod plugin_sdk {
        pub mod activation;
        pub mod adapters;
        pub mod admission;
        pub mod backends;
        pub mod cli;
        pub mod cli_aliases;
        pub mod cli_input;
        pub mod cron;
        pub mod dashboard;
        pub mod delivery;
        pub mod facts;
        pub mod http;
        pub mod llm;
        pub mod manifest;
        pub mod model;
        pub mod model_host;
        pub mod model_publish;
        pub mod platform;
        pub mod platform_entry;
        pub mod policy;
        pub mod runtime;
        pub mod services;
        pub mod sessions;
        pub mod surface;
        pub mod tasks;
    }
    pub mod skill_catalog {
        pub mod __init__;
        pub mod http;
        pub mod identity;
        pub mod installed;
        pub mod provenance;
        pub mod provider;
        pub mod registry;
        pub mod service;
        pub mod validation;
        pub use __init__::*;
    }
}
pub mod acp_adapter {
    pub mod __main__;
    pub mod auth;
    pub mod catalog;
    pub mod content;
    pub mod edit_approval;
    pub mod elicitation;
    pub mod entry;
    pub mod events;
    pub mod gateway_commands;
    pub mod gateway_media;
    pub mod gateway_reply;
    pub mod gateway_server;
    pub mod gateway_session_meta;
    pub mod history;
    pub mod model_catalog;
    pub mod modes;
    pub mod permissions;
    pub mod provenance;
    pub mod session;
    pub mod tools;
}
pub mod hermes_sdk {
    pub mod actions;
    pub mod commands;
    pub mod context;
    pub mod gemini;
    pub mod hooks;
    pub mod ids;
    pub mod invocation;
    pub mod jobs;
    pub mod memory;
    pub mod messaging;
    pub mod middleware;
    pub mod models;
    pub mod platform;
    pub mod plugin;
    pub mod projection;
    pub mod providers;
    pub mod services;
    pub mod snapshots;
    pub mod surface;
    pub mod terminal;
    pub mod testing;
    pub mod tools;
}
pub use hermes_sdk as amateras_sdk;
pub mod bots {
    pub mod delivery_status;
    pub mod dm_chain;
    pub mod dm_coordination;
    pub mod dm_delivery;
    pub mod dm_outcome;
    pub mod failure_reasons;
    pub mod live_delivery;
    pub mod relay;
    pub mod roster_probe;
    pub mod desktop {
        pub mod idle_watch;
        pub mod install;
        pub mod lease;
        pub mod placement;
        pub mod resources;
        pub mod rfb_filter;
        pub mod runtime;
        pub mod sandbox_host;
        pub mod thumbnail;
    }
}
pub mod providers {
    pub mod __init__;
    pub mod base;
    pub mod model;
    pub mod plugin_reload;
    pub use __init__::*;
}
#[path = "hermes_state_loop_guard.rs"]
pub mod amateras_state_loop_guard;
pub mod storage_errors;
pub mod storage_limits;
pub mod storage_space;
pub mod terminal_backends {
    pub mod backends;
    pub mod config;
    pub mod conformance;
    pub mod credential_files;
    pub mod device;
    pub mod docker;
    pub mod docker_egress;
    pub mod docker_mount_guard;
    pub mod docker_ownership;
    pub mod env_passthrough;
    pub mod environment;
    pub mod environment_foreground;
    pub mod environment_output;
    pub mod environment_processes;
    pub mod environment_session_env;
    pub mod environment_wait;
    pub mod fd_wait;
    pub mod file_sync;
    pub mod hosted_scope;
    pub mod lifecycle;
    pub mod local;
    pub mod local_env_policy;
    pub mod local_pythonpath;
    pub mod local_secret_handoff;
    pub mod macos_open;
    pub mod path_utils;
    pub mod plugin;
    pub mod plugin_secret_env;
    pub mod process_registry;
    pub mod process_registry_checkpoint;
    pub mod process_registry_env_log;
    pub mod process_registry_env_scope;
    pub mod process_registry_output_log;
    pub mod process_registry_ownership;
    pub mod process_registry_results;
    pub mod process_registry_termination;
    pub mod process_registry_wait;
    pub mod process_registry_wsl;
    pub mod pty_query_responder;
    pub mod remote_common;
    pub mod ssh;
    pub mod streams;
    pub mod sudo;
    pub mod sudo_askpass;
    pub mod sudo_password_note;
    pub mod teardown_scope;
    pub mod terminal_scope;
    pub mod workspace_paths;
}
pub mod speech {
    pub mod audio_container;
    pub mod command_provider;
    pub mod elevenlabs_error;
    pub mod voice_mode_transcript;
    pub mod synthesis {
        pub mod delivery;
        pub mod lifecycle;
        pub mod local;
        pub mod neutts_synth;
        pub mod openai_compatible;
        pub mod openai_realtime;
        pub mod plugins;
        pub mod providers;
        pub mod speaker;
        pub mod streaming;
        pub mod text_normalize;
    }
    pub mod transcription {
        pub mod audio;
        pub mod chunking;
        pub mod cloud;
        pub mod command;
        pub mod lease;
        pub mod local;
        pub mod preview;
        pub mod settings;
        pub mod streaming;
        pub mod transcriber;
        pub mod whisper_cpp;
    }
    pub mod voice {
        pub mod client_config;
        pub mod elevenlabs_live;
        pub mod gemini_live;
        pub mod grok_live;
        pub mod grok_live_client;
        pub mod live;
        pub mod live_auth;
        pub mod live_delegation;
        pub mod live_engines;
        pub mod live_policy;
        pub mod mode;
        pub mod wake_gate;
    }
    pub mod wake_word {
        pub mod engines;
        pub mod listener;
        pub mod phrases;
    }
}
pub mod browser {
    pub mod desktop_profile;
    pub mod exec_workspace;
    pub mod harness_launcher;
    pub mod launcher;
    pub mod launcher_holders;
    pub mod lightpanda;
    pub mod session;
    pub mod session_cdp;
    pub mod session_cloud;
    pub mod session_lifecycle;
    pub mod session_real_profile;
    pub mod session_sandbox;
    pub mod supervisor;
    pub mod supervisor_capture;
    pub mod supervisor_dialogs;
    pub mod supervisor_frames;
}
pub mod hermes_platform {
    pub mod declaration;
    pub mod host {
        pub mod cuda_driver;
        pub mod darwin_pci;
        pub mod facts;
        pub mod filesystems;
        pub mod gpu_adapters;
        pub mod products;
        pub mod runtime;
        pub mod summary;
    }
    pub mod resolver {
        pub mod app;
        pub mod availability;
        pub mod base;
        pub mod core;
        pub mod git;
        pub mod known_dirs;
        pub mod windows_package;
        pub mod windows_system;
    }
}
pub use hermes_platform as amateras_platform;
pub mod tui_gateway {
    pub use amateras_terminal::contracts;
    pub mod _env;
    pub mod checkpoints;
    pub mod display_bounds;
    pub mod event_replay_deltas;
    pub mod git_probe;
    pub mod hosted_room_lease_keeper;
    pub mod resume;
    pub mod side_attachments;
    pub mod stream_segments;
    pub mod user_messages;
}
pub mod sqlite_support;
pub mod storage_user_copy;
