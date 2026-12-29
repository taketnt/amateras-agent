//! Profile-local defaults. Constructing a config neither reads credentials nor starts providers.
use super::{
    config_defaults_auxiliary::aux,
    config_defaults_env::{OptionalEnvVars, MSG, PROV, TOOL},
    config_defaults_voice::voice_defaults,
    config_schema::section_defaults,
};
use serde_json::{json, Map, Value};

pub const CONFIG_VERSION: u64 = 63;

const DEFAULTS: &str = r#"{
  "model": "",
  "providers": {},
  "fallback_providers": [],
  "credential_pool_strategies": {},
  "toolsets": [
    "amateras-cli"
  ],
  "max_concurrent_sessions": null,
  "max_live_sessions": 16,
  "agent": {
    "max_turns": null,
    "budget_warning_ratio": null,
    "run_budget_seconds": null,
    "gateway_timeout": 1800,
    "gateway_turn_lease_timeout": 5,
    "agent_cache": {
      "max_size": 128,
      "idle_ttl_secs": 3600,
      "memory_high_mb": "auto",
      "max_evictions_per_pass": 16,
      "protect_recent": 8
    },
    "restart_drain_timeout": 0,
    "cron_drain_timeout": 30,
    "restart_after_turn_timeout": 1800,
    "build_wait_timeout": 600,
    "api_max_retries": 3,
    "codex_request_compression": true,
    "auto_recovery_cycles": 0,
    "offline_wait_minutes": 360,
    "stream_drain_timeout": 2,
    "fast_auto_seconds": 60,
    "text_verbosity": "",
    "daybreak": false,
    "tool_use_enforcement": "auto",
    "execution_guidance": "auto",
    "intent_ack_continuation": "auto",
    "stall_guards": true,
    "task_completion_guidance": true,
    "parallel_tool_call_guidance": true,
    "environment_probe": false,
    "bot_mode_protocol": true,
    "environment_hint": "",
    "coding_context": "auto",
    "coding_instructions": "",
    "verify_guidance": true,
    "max_verify_nudges": 3,
    "verify_on_stop": false,
    "gateway_timeout_warning": 900,
    "clarify_timeout": 90,
    "gateway_notify_interval": 180,
    "session_stall_timeout": 300,
    "sanitizer_heal_escalation_threshold": 3,
    "reconnect_attention_after": 7200,
    "gateway_auto_continue_freshness": 3600,
    "gateway_startup_restore_drain_timeout": 30,
    "gateway_startup_warmup_timeout": 0,
    "local_stream_stale_timeout": 900,
    "stream_max_lifetime": 0,
    "image_input_mode": "auto",
    "audio_input_mode": "auto",
    "video_input_mode": "auto",
    "disabled_toolsets": [],
    "reasoning_overrides": {},
    "reasoning_echo": false,
    "turn_liveness": {
      "timeout_s": 600,
      "poll_s": 15
    }
  },
  "terminal": {
    "backend": "local",
    "degraded_mode": "warn",
    "cwd": ".",
    "temp_dir": "",
    "font_family": "",
    "timeout": 180,
    "daemon_term_grace_seconds": 2,
    "oneshot_completion_wait_seconds": 600,
    "process_wait_auto_notify": true,
    "env_passthrough": [],
    "client_env_passthrough": [],
    "sync_back_max_bytes": 2147483648,
    "home_mode": "auto",
    "shell_init_files": [],
    "auto_source_bashrc": false,
    "docker_forward_env": [],
    "docker_env": {},
    "container_cpu": 1,
    "container_memory": 5120,
    "container_disk": 51200,
    "container_persistent": true,
    "docker_volumes": [],
    "docker_mount_cwd_to_workspace": false,
    "docker_network": false,
    "docker_extra_args": [],
    "docker_shm_size": "1g",
    "docker_run_as_host_user": false,
    "docker_snap_compat": false,
    "docker_shared_container_key": "",
    "persistent_shell": true,
    "ssh_sync_files": true,
    "ssh_passthrough_env": false
  },
  "web": {
    "backend": "exa",
    "search_backend": "exa",
    "extract_backend": "exa",
    "extract_char_limit": 15000,
    "keyless_fallback": false,
    "keyless_rescue": false,
    "provider_tier": {},
    "cache_enabled": true,
    "cache_ttl_minutes": 20,
    "cache_exempt_hosts": []
  },
  "browser": {
    "inactivity_timeout": 120,
    "command_timeout": 30,
    "headed": false,
    "allow_private_urls": false,
    "engine": "auto",
    "executable_path": "",
    "user_data_dir": "",
    "chromium_args": [],
    "auto_local_for_private_urls": false,
    "cdp_url": "",
    "use_real_profile": false,
    "real_profile_autoclose": false,
    "real_profile_browser": "",
    "real_profile_pin": "",
    "dialog_policy": "must_respond",
    "dialog_timeout_s": 300
  },
  "worktree_min_free_gb": 2,
  "worktrees": {
    "archive_dirty": true,
    "archive_max_file_mb": 50,
    "archive_retention_days": 30,
    "max_total_gb": 0,
    "install_state_retention_days": 14
  },
  "checkpoints": {
    "enabled": false,
    "max_snapshots": 20,
    "max_total_size_mb": 500,
    "max_file_size_mb": 10,
    "auto_prune": true,
    "retention_days": 7,
    "min_interval_hours": 24
  },
  "context_file_max_chars": null,
  "context_file_read_timeout": 5,
  "file_read_max_chars": 100000,
  "mcp_discovery_timeout": 1.5,
  "mcp_single_query_discovery_timeout": 15,
  "mcp": {
    "auto_reload_on_config_change": false,
    "discovery_concurrency": 4
  },
  "tool_output": {
    "max_bytes": 50000,
    "max_lines": 2000,
    "max_line_length": 2000
  },
  "tool_loop_guardrails": {
    "warnings_enabled": true,
    "hard_stop_enabled": false,
    "non_interactive_hard_stop_enabled": true,
    "warn_after": {
      "exact_failure": 2,
      "same_tool_failure": 3,
      "idempotent_no_progress": 2
    },
    "hard_stop_after": {
      "exact_failure": 5,
      "same_tool_failure": 8,
      "idempotent_no_progress": 5
    },
    "loop_caps": {
      "max_web_searches": 50,
      "max_subagents": 50
    }
  },
  "compression": {
    "enabled": false,
    "checkpoint_required": false,
    "progress_notices": false,
    "threshold": 0.5,
    "threshold_tokens": null,
    "target_ratio": 0.2,
    "tail_mode": "lean",
    "protect_last_n": 20,
    "min_tail_user_messages": 1,
    "max_attempts": 3,
    "proactive_prune_tokens": 0,
    "proactive_prune_min_result_chars": 8000,
    "proactive_prune_min_reclaim_tokens": 4096,
    "hygiene_hard_message_limit": 5000,
    "hygiene_timeout_seconds": 30,
    "hygiene_total_ceiling_seconds": 600,
    "hygiene_failure_cooldown_seconds": 300,
    "hygiene_max_turn_hold_seconds": 10,
    "context_timeout_seconds": 120,
    "context_total_ceiling_seconds": 600,
    "context_hard_ceiling_seconds": 0,
    "protect_first_n": 3,
    "abort_on_summary_failure": false,
    "codex_gpt55_autoraise": true,
    "codex_gpt55_autoraise_notice": true,
    "codex_app_server_auto": "native",
    "codex_responses_native": "auto",
    "codex_responses_compact_threshold": null,
    "model_thresholds": {},
    "idle_compact_after_seconds": 0,
    "prepare_ahead": false
  },
  "prompt_caching": {
    "cache_ttl": "auto",
    "route_ttl_ceilings": {}
  },
  "openrouter": {
    "response_cache": true,
    "response_cache_ttl": 300,
    "min_coding_score": 0.65
  },
  "bedrock": {
    "region": "",
    "discovery": {
      "enabled": false,
      "provider_filter": [],
      "refresh_interval": 3600
    },
    "guardrail": {
      "guardrail_identifier": "",
      "guardrail_version": "",
      "stream_processing_mode": "async",
      "trace": "disabled"
    }
  },
  "display": {
    "compact": false,
    "personality": "",
    "resume_display": "full",
    "resume_exchanges": 10,
    "resume_max_user_chars": 300,
    "resume_max_assistant_chars": 200,
    "resume_max_assistant_lines": 3,
    "resume_skip_tool_only": true,
    "busy_input_mode": "interrupt",
    "busy_steer_ack_enabled": true,
    "cli_multiline_shortcuts": true,
    "interface": "cli",
    "cli_layout": "modern",
    "answer_wrap": "word",
    "tui_native": false,
    "tui_auto_resume_recent": false,
    "resume_last_session": true,
    "tui_agents_nudge": true,
    "bell_on_complete": false,
    "prompt_suggestions": false,
    "bell_on_prompt": false,
    "program_status": true,
    "program_resume": true,
    "show_reasoning": true,
    "reasoning_full": false,
    "memory_notifications": "on",
    "background_process_notifications": "concise",
    "streaming": false,
    "timestamps": false,
    "timestamp_format": "%H:%M",
    "final_response_markdown": "strip",
    "persistent_output": true,
    "persistent_output_max_lines": 200,
    "cli_rebuild_scrollback_on_redraw": false,
    "persist_prompts": true,
    "inline_diffs": true,
    "inline_images": "auto",
    "turn_completion_explainer": true,
    "battery": false,
    "focus_view": false,
    "focus_saved_tool_progress": "all",
    "skin": "default",
    "language": "en",
    "tui_status_indicator": "kaomoji",
    "cli_refresh_interval": 1,
    "vim_mode": false,
    "user_message_preview": {
      "first_lines": 2,
      "last_lines": 2
    },
    "interim_assistant_messages": true,
    "suppress_warning_notifications": false,
    "show_commentary": true,
    "tool_progress_command": false,
    "tool_preview_length": 0,
    "friendly_tool_labels": true,
    "turn_summary": true,
    "spinner_token_flow": true,
    "tool_progress_grouping": "accumulate",
    "status_phrases": {},
    "reasoning_style": "code",
    "ephemeral_system_ttl": 0,
    "platforms": {
      "slack": {
        "streaming": false
      }
    },
    "runtime_footer": {
      "enabled": false,
      "fields": [
        "model",
        "context_pct",
        "cwd"
      ]
    },
    "status_bar": {
      "fields": []
    },
    "pet": {
      "enabled": false,
      "slug": "",
      "render_mode": "auto",
      "scale": 0.33,
      "unicode_cols": 0
    }
  },
  "webapp": {
    "enabled": false,
    "host": "127.0.0.1",
    "port": 9120,
    "public_url": "",
    "isolate_listener": false
  },
  "privacy": {
    "redact_pii": false,
    "private_account_usage": false
  },
  "tts": {
    "provider": ""
  },
  "stt": {
    "enabled": false,
    "provider": "local",
    "local": {
      "model": "base",
      "language": "",
      "initial_prompt": "",
      "vad": true,
      "vad_min_silence_ms": 500,
      "no_speech_prob_threshold": 0.6,
      "logprob_threshold": -1,
      "unload_after_idle_seconds": 0
    }
  },
  "vision": {
    "embed_target_bytes": 262144,
    "max_calls_per_image": null,
    "replay_recent_images": 3
  },
  "wake_word": {
    "enabled": false,
    "surface": "auto",
    "input_device": null,
    "capture": "auto",
    "provider": "auto",
    "phrase": "hey amateras",
    "sensitivity": 0.6,
    "confirmation_frames": 3,
    "start_new_session": true,
    "profile_routing": true,
    "sherpa": {
      "model_dir": ""
    }
  },
  "human_delay": {
    "mode": "off",
    "min_ms": 800,
    "max_ms": 2500
  },
  "context": {
    "engine": "compressor",
    "memory_trim": {
      "enabled": true,
      "cooldown_seconds": 60,
      "log_every_n": 1,
      "info_log_min_delta_mb": 0
    }
  },
  "memory": {
    "memory_enabled": true,
    "user_profile_enabled": true,
    "prefetch_spill_enabled": false,
    "write_approval": true,
    "memory_char_limit": 2200,
    "user_char_limit": 1375,
    "nudge_interval": 10,
    "provider": ""
  },
  "delegation": {
    "backend": "default",
    "backends": {},
    "model": "",
    "provider": "",
    "fallback_providers": null,
    "base_url": "",
    "api_key": "",
    "api_mode": "",
    "request_overrides": {},
    "compression_threshold_tokens": 0,
    "inherit_mcp_toolsets": false,
    "max_iterations": null,
    "max_summary_chars": 24000,
    "child_timeout_seconds": 0,
    "reasoning_effort": "",
    "max_concurrent_children": 10,
    "prefix_stagger_seconds": 0,
    "independent_completions": false,
    "gateway_mode": "auto",
    "max_spawn_depth": 1,
    "orchestrator_enabled": false,
    "oneshot_max_children": 2,
    "subagent_auto_approve": false,
    "surface_child_process_notifications": false,
    "resumable_ttl_hours": 48,
    "max_resumable": 32,
    "auto_resume": false,
    "auto_resume_deadline_minutes": 360
  },
  "prefill_messages_file": "",
  "goals": {
    "max_turns": 250
  },
  "loops": {
    "min_interval_seconds": 30,
    "max_ticks": 100,
    "self_paced_floor_seconds": 60,
    "self_paced_ceiling_seconds": 900
  },
  "skills": {
    "external_dirs": [],
    "index_desc_limit": 60,
    "create_dir": "",
    "project_discovery": false,
    "trusted_project_dirs": [],
    "auto_load": [],
    "template_vars": true,
    "inline_shell": false,
    "inline_shell_timeout": 10,
    "guard_agent_created": false,
    "tier1_advisory": true,
    "write_approval": true,
    "ledger": true,
    "ledger_max_bytes": 5242880
  },
  "curator": {
    "enabled": false,
    "interval_hours": 168,
    "min_idle_hours": 2,
    "stale_after_days": 14,
    "archive_after_days": 30,
    "consolidate": false,
    "prune_builtins": false,
    "archive_ttl_days": 0,
    "backup": {
      "enabled": true,
      "keep": 2
    }
  },
  "timezone": "",
  "slack": {
    "require_mention": true,
    "free_response_channels": "",
    "allowed_channels": "",
    "require_mention_channels": "",
    "ignore_other_user_mentions": false,
    "thread_require_mention": false,
    "channel_prompts": {}
  },
  "approvals": {
    "mode": "manual",
    "timeout": 300,
    "cron_mode": "deny",
    "single_query_mode": "deny",
    "unattended_mode": "deny",
    "smart_policy": "",
    "denial_breaker_threshold": 3,
    "deny": [],
    "tools": {},
    "approvers": [],
    "approvers_only": false,
    "shared_chat_always": true,
    "mcp_reload_confirm": true,
    "destructive_slash_confirm": true
  },
  "command_allowlist": [],
  "quick_commands": {},
  "platform_hints": {},
  "plugins": {
    "clone_timeout_seconds": 300,
    "hook_callback_timeout": 30,
    "load_timeout_seconds": 10,
    "auto_update_check_hours": 0,
    "auto_apply": false,
    "system_prompt_sections_max_chars": 0,
    "isolation": "in_process",
    "host": {
      "launcher": []
    },
    "mcp_tools": {}
  },
  "hooks": {},
  "hooks_auto_accept": false,
  "personalities": {},
  "auth": {
    "adopt_external_logins": false,
    "codex_login_flow": "device_code"
  },
  "security": {
    "allow_private_urls": false,
    "fake_ip_ranges": [],
    "redact_secrets": true,
    "redact_phone_numbers": true,
    "allow_data_training_tiers_noninteractive": false,
    "approval": {
      "transport": "builtin",
      "transport_fallback": "deny"
    },
    "protected_instruction_files": true,
    "protected_instruction_extra_patterns": [],
    "website_blocklist": {
      "enabled": false,
      "domains": [],
      "shared_files": []
    },
    "acked_advisories": [],
    "allow_lazy_installs": false,
    "require_https_downloads": true
  },
  "cron": {
    "catch_up_missed": false,
    "allow_agent_scheduling": false,
    "proactive": false,
    "preflight": true,
    "model": "",
    "model_provider": "",
    "provider": "",
    "wrap_response": true,
    "delivery": {
      "notify": false
    },
    "mirror_delivery": false,
    "max_parallel_jobs": null,
    "output_retention": 50,
    "script_timeout_seconds": 3600,
    "session_db_timeout_seconds": 10,
    "media_send_timeout_seconds": 300,
    "require_restart_safe_scope": false,
    "failure_repeat_alert_hours": 6
  },
  "kanban": {
    "auto_subscribe_on_create": true,
    "notify_in_gateway": false,
    "dispatch_in_gateway": false,
    "review_dispatch": false,
    "dispatch_interval_seconds": 60,
    "failure_limit": 2,
    "worker_log_rotate_bytes": 2097152,
    "worker_log_backup_count": 1,
    "orchestrator_profile": "",
    "default_assignee": "",
    "max_in_progress": null,
    "max_in_progress_per_profile": null,
    "dispatch_profiles": null,
    "auto_decompose": false,
    "auto_decompose_per_tick": 3,
    "dispatch_stale_timeout_seconds": 14400,
    "reconcile_orphans": true,
    "done_sub_retention_days": 30
  },
  "bot_mode": {
    "envelope_ttl_seconds": 900,
    "turn_wait_seconds": 120
  },
  "code_execution": {
    "mode": "project",
    "kernel_idle_timeout": 1800,
    "max_session_kernels": 4
  },
  "tools": {
    "tool_search": {
      "enabled": "auto",
      "threshold_pct": 5,
      "search_default_limit": 5,
      "max_search_limit": 25,
      "listing": "auto",
      "listing_max_tokens": 4000,
      "defer": [
        "session_search",
        "todo_list",
        "process_manage",
        "cronjob_manage",
        "text_to_speech",
        "manage_catalog"
      ]
    },
    "connectors": {
      "enabled": false
    }
  },
  "logging": {
    "level": "INFO",
    "max_size_mb": 5,
    "backup_count": 3
  },
  "model_catalog": {
    "enabled": false,
    "url": "",
    "ttl_minutes": 20,
    "providers": {}
  },
  "model_overrides": {},
  "network": {
    "force_ipv4": false
  },
  "monitoring": {
    "install_id": "",
    "gateway_health_export": {
      "enabled": false,
      "metrics_enabled": true,
      "diagnostic_events_enabled": true,
      "warning_error_events_enabled": true,
      "export_interval_seconds": 60,
      "logs_export_interval_seconds": 5,
      "resource_attributes": {
        "service.name": "amateras-gateway",
        "deployment.environment.name": "production"
      }
    },
    "export": {
      "otlp": {
        "enabled": false,
        "endpoint": "",
        "headers_env": {}
      }
    }
  },
  "hosted_rooms": {
    "discussion": {
      "max_rounds": 3,
      "max_messages": 10
    }
  },
  "gateway": {
    "unmanaged_idle_exit_seconds": 600,
    "api_port": 0,
    "signal_interrupt_grace_timeout": 1,
    "service_install_choice": null,
    "delivery_ledger": true,
    "platform_connect_timeout": 30,
    "loop_watchdog": true,
    "loop_watchdog_probe_interval_s": 30,
    "loop_watchdog_probe_timeout_s": 10,
    "loop_watchdog_max_strikes": 3,
    "sessiondb_loop_guard": "off",
    "allow_all_users": false,
    "bot_loop_guard": {
      "enabled": true,
      "max_events": 20,
      "window_seconds": 300,
      "cooldown_seconds": 600,
      "max_hops": 4,
      "bot_replies_expect_reply": false
    },
    "startup_watchdog": true,
    "startup_watchdog_timeout_seconds": 300,
    "write_sessions_json": true,
    "multiplex_profiles": true,
    "auto_multiplex_migration": true,
    "profile_routes": [],
    "scale_to_zero": {
      "idle_timeout_minutes": 2
    },
    "restart_loop_guard": {
      "max_restarts": 3,
      "window_seconds": 60,
      "max_gap_seconds": 300
    },
    "respawn_storm": {
      "max_starts": 5,
      "window_seconds": 120
    },
    "message_timestamps": {
      "enabled": false
    },
    "max_inbound_media_bytes": 134217728,
    "trust_env": false,
    "strict": false,
    "media_delivery_allow_dirs": [],
    "trust_recent_files": false,
    "trust_recent_files_seconds": 600,
    "api_server": {
      "max_concurrent_runs": 10,
      "history_tool_output_max_chars": 0
    }
  },
  "streaming": {
    "enabled": false,
    "transport": "auto",
    "edit_interval": 0.8,
    "buffer_threshold": 24,
    "cursor": " ▉",
    "fresh_final_after_seconds": 0
  },
  "sessions": {
    "auto_prune": false,
    "retention_days": 90,
    "auto_archive": false,
    "auto_archive_days": 3,
    "show_subagents": false,
    "vacuum_after_prune": true,
    "min_vacuum_interval_days": 30,
    "min_interval_hours": 24,
    "fts_optimize_notice": "advise",
    "search_slow_ms": 1000,
    "max_resume_messages": 20000,
    "max_export_messages": 20000,
    "orphan_end_grace_s": 300
  },
  "onboarding": {
    "seen": {},
    "profile_build": "ask",
    "run": null,
    "step": null
  },
  "telemetry": {
    "shared_metrics": {
      "enabled": false,
      "send": false,
      "endpoint": ""
    }
  },
  "doctor": {
    "live_probe_timeout": 10
  },
  "updates": {
    "check": false,
    "pre_update_backup": "quick",
    "backup_keep": 5,
    "non_interactive_local_changes": "stash",
    "auto_switch_parked_branch": true,
    "parked_branch_strategy": "switch",
    "refresh_cua_driver": false
  },
  "lsp": {
    "enabled": false,
    "wait_mode": "document",
    "wait_timeout": 5,
    "warmup_timeout": 0,
    "broken_retry_seconds": 0,
    "exclude_roots": [],
    "trusted_workspaces": [],
    "install_strategy": "manual",
    "package_manager": "npm",
    "idle_timeout": 600,
    "servers": {}
  },
  "vault": {
    "key_storage": "file"
  },
  "secrets": {},
  "paste_collapse_threshold": 50,
  "paste_collapse_threshold_fallback": 50,
  "paste_collapse_char_threshold": 10000,
  "computer_use": {
    "cua_telemetry": false,
    "autostart": false,
    "native_wayland": false,
    "max_image_dimension": 1456,
    "capture_after_mode": "som",
    "ax_max_elements": 200,
    "no_overlay": null,
    "permission_mode": "standard",
    "capability_manifest": "",
    "allow_unsigned_driver": false
  },
  "vertex": {
    "project_id": "",
    "region": "global"
  },
  "local_runtime": {
    "enabled": false,
    "backend": "auto",
    "models_max": 4,
    "port": 0,
    "detect_ports": []
  },
  "_config_version": 63
}"#;

pub fn default_config() -> Value {
    let mut cfg: Value = serde_json::from_str(DEFAULTS).expect("invalid built-in settings");
    for section in ["fallback", "database", "runtime", "session", "attachments"] {
        cfg[section] = section_defaults(section).expect("unregistered config section");
    }
    cfg["voice"] = voice_defaults();
    let mut slots = Map::new();
    for (name, timeout) in [
        ("vision", 120),
        ("compression", 120),
        ("approval", 30),
        ("mcp", 30),
        ("memory_query_rewrite", 8),
        ("tts_audio_tags", 30),
        ("voice_chat", 120),
        ("triage_specifier", 120),
        ("kanban_decomposer", 180),
        ("profile_describer", 60),
        ("goal_judge", 60),
        ("group_router", 20),
        ("curator", 600),
        ("monitor", 60),
        ("background_review", 120),
    ] {
        let mut slot = aux(json!(timeout), name != "memory_query_rewrite", Map::new());
        slot["enabled"] = json!(false);
        slot["provider"] = json!("");
        match name {
            "vision" => slot["download_timeout"] = json!(30),
            "compression" => slot["no_progress_timeout"] = Value::Null,
            "voice_chat" => slot["reasoning_effort"] = json!("none"),
            _ => {}
        }
        slots.insert(name.to_string(), slot);
    }
    cfg["auxiliary"] = Value::Object(slots);
    cfg
}

/// Metadata only. Never load values into the defaults or diagnostic output.
pub fn optional_env_vars() -> OptionalEnvVars {
    let vars = OptionalEnvVars::default();
    for (key, category, secret, label) in [
        ("OPENROUTER_API_KEY", PROV, true, "OpenRouter API key"),
        (
            "VERTEX_CREDENTIALS_PATH",
            PROV,
            false,
            "Vertex credentials path",
        ),
        ("AWS_REGION", PROV, false, "AWS region"),
        ("AWS_PROFILE", PROV, false, "AWS profile"),
        ("AZURE_FOUNDRY_API_KEY", PROV, true, "Azure Foundry API key"),
        (
            "AZURE_FOUNDRY_BASE_URL",
            PROV,
            false,
            "Azure Foundry base URL",
        ),
        ("EXA_API_KEY", TOOL, true, "Exa API key"),
        ("SLACK_BOT_TOKEN", MSG, true, "Slack bot token"),
        ("SLACK_APP_TOKEN", MSG, true, "Slack app token"),
        ("SLACK_ALLOWED_USERS", MSG, false, "Allowed Slack users"),
        (
            "GATEWAY_ALLOW_ALL_USERS",
            MSG,
            false,
            "Allow all gateway users",
        ),
        ("API_SERVER_ENABLED", MSG, false, "API server enabled"),
        ("API_SERVER_HOST", MSG, false, "API server host"),
        ("API_SERVER_PORT", MSG, false, "API server port"),
        ("API_SERVER_MODEL_NAME", MSG, false, "API model name"),
        ("API_SERVER_KEY", MSG, true, "API server key"),
    ] {
        vars.insert(
            key.into(),
            category.make(label, label, &json!({"password":secret})),
        );
    }
    vars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_independent_and_valid() {
        let mut a = default_config();
        a["voice"]["auto_tts"] = json!(true);
        let b = default_config();
        assert_eq!(b["voice"]["auto_tts"], false);
        assert_eq!(b["_config_version"], CONFIG_VERSION);
        assert!(super::super::config_schema::validate_registered_sections(&b).is_empty());
    }

    #[test]
    fn no_default_remote_or_secondary_requests() {
        let cfg = default_config();
        assert_eq!(cfg["auth"]["adopt_external_logins"], false);
        assert_eq!(cfg["web"]["search_backend"], "exa");
        assert!(!cfg.to_string().contains("https://"));
        assert!(cfg["auxiliary"]
            .as_object()
            .unwrap()
            .values()
            .all(|slot| slot["enabled"] == false));
    }
}
