use amateras_agent::{
    agent::{
        agent_runtime_helpers::heal_escalation_threshold, compaction::policy::CompactionPolicy,
    },
    gateway::{
        config::{coerce_systemd_watchdog_seconds, StreamingConfig},
        platform_env::PublicEnv,
        run::reconnect_attention_after_secs,
        run_adapters::*,
        run_adapters_recovery::{reconnect_backoff, AdapterKey, RecoveryQueue},
    },
};
use serde_json::json;

#[test]
fn adapter_limit_cold_and_retry() {
    let env = PublicEnv::new();
    assert_eq!(connect_timeout_for(&env, "telegram", true), 45.);
    assert_eq!(connect_timeout_for(&env, "telegram", false), 180.);
    assert_eq!(boot_step_timeout(&env, "telegram"), 75.);
    assert_eq!(connect_timeout_for(&env, "discord", true), 30.);
    assert_eq!(platform_connect_timeout_secs(&env), 30.);
    assert_eq!(adapter_disconnect_timeout_secs(&env), 5.);
}

#[test]
fn adapter_limit_overrides() {
    let mut env = PublicEnv::new();
    for (s, n) in [
        (" 12.5 ", 12.5),
        ("0", 0.),
        ("-5", 0.),
        ("NaN", 45.),
        ("inf", 45.),
        ("bad", 45.),
    ] {
        env.insert("AMATERAS_GATEWAY_PLATFORM_CONNECT_TIMEOUT".into(), s.into());
        assert_eq!(connect_timeout_for(&env, "telegram", true), n);
    }
}

#[test]
fn adapter_limit_attention_profile_switch() {
    let mut q = RecoveryQueue::default();
    let k = AdapterKey::new("p", "slack").unwrap();
    q.schedule(&k, 10., "transient", true).unwrap();
    assert!(q.needing_attention(7209., &json!({})).is_empty());
    assert_eq!(q.needing_attention(7210., &json!({})), vec![k.clone()]);
    let cfg = json!({"agent":{"reconnect_attention_after":" 4 "}});
    assert_eq!(q.needing_attention(14., &cfg), vec![k.clone()]);
    assert!(q
        .needing_attention(9000., &json!({"agent":{"reconnect_attention_after":0}}))
        .is_empty());
    assert_eq!(q.due(9000.), vec![k.clone()]);
    q.connected(&k);
    q.schedule(&k, 9000., "transient", true).unwrap();
    assert!(q.needing_attention(9001., &cfg).is_empty());
    assert_eq!(
        reconnect_attention_after_secs(&json!({"agent":{"reconnect_attention_after":"NaN"}})),
        7200.
    );
}

#[test]
fn policy_limit_backoff_and_suspend() {
    assert_eq!(
        [1, 2, 3, 4, 5, u32::MAX].map(reconnect_backoff),
        [30., 60., 120., 240., 300., 300.]
    );
    let mut q = RecoveryQueue::default();
    let k = AdapterKey::new("p", "slack").unwrap();
    q.schedule(&k, 0., "transient", true).unwrap();
    q.discount_suspended_wait(0., 10., 70.);
    assert_eq!(q.get(&k).unwrap().queued_at, 0.);
    q.discount_suspended_wait(0., 10., 71.);
    assert_eq!(q.get(&k).unwrap().queued_at, 61.);
}

#[test]
fn policy_limit_output_and_summary() {
    let config = StreamingConfig::from_dict(&json!({}));
    assert_eq!(config.buffer_threshold, 24);
    assert_eq!(config.edit_interval, 0.8);
    assert_eq!(
        coerce_systemd_watchdog_seconds(&json!(2147483647)),
        2147483647
    );
    assert_eq!(coerce_systemd_watchdog_seconds(&json!(2147483648u64)), 0);
    let policy = CompactionPolicy::default();
    assert_eq!(policy.summary_budget(1), 2000);
    assert!(policy.summary_budget(usize::MAX) <= 10000);
    assert_eq!(heal_escalation_threshold(&json!({})), 3);
}
