use amateras_agent::{
    agent::{
        estop, plugin_stream_hooks::Observer, status_output::Output, thread_scoped_output::silence,
    },
    Agent, Provider,
};
use serde_json::{json, Value};

struct Echo;
impl Provider for Echo {
    fn complete(&mut self, h: &[Value]) -> Result<Value, String> {
        Ok(json!({"role":"assistant","content":h.last().unwrap()["content"]}))
    }
}
#[test]
fn boundaries_notes_once() {
    let mut a = Agent::default();
    a.plugin_notices.queue("one", "obsolete");
    a.plugin_notices.queue("two", "API_KEY=private");
    a.plugin_notices.queue("one", "latest");
    let answer = a.turn("start", &mut Echo, 1).unwrap();
    assert!(
        answer.contains("latest") && !answer.contains("private") && !answer.contains("obsolete")
    );
    assert_eq!(a.turn("next", &mut Echo, 1).unwrap(), "next");
}
#[test]
fn boundaries_no_start_during_pause() {
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
    };
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let parent = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
    fs::create_dir_all(&parent).unwrap();
    let dir = parent.join(format!(
        "estop-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let file = estop::sentinel_path(&dir);
    fs::write(&file, b"malformed").unwrap();
    let mut a = Agent::default();
    a.pause_boundary = Some(estop::Boundary::new(dir.join("profile"), Some(dir.clone())));
    assert!(a.turn("new", &mut Echo, 1).unwrap_err().contains("ESTOP"));
    assert!(a.history().is_empty());
    fs::remove_file(file).unwrap();
    assert_eq!(a.turn("new", &mut Echo, 1).unwrap(), "new");
    fs::remove_dir(dir).unwrap();
}
#[test]
fn boundaries_silence_and_observer() {
    let output = Output {
        platform: "cli",
        quiet: true,
        ..Default::default()
    };
    assert!(output.should_emit_quiet_tool_messages());
    assert!(!output.should_start_quiet_spinner());
    let guard = silence();
    {
        let _nested = silence();
        assert!(!output.visible());
    }
    assert!(!output.visible());
    assert!(std::thread::spawn(|| Output::default().visible())
        .join()
        .unwrap());
    drop(guard);
    assert!(output.visible());
    let obs = Observer::default();
    assert!(!obs.enqueue(&json!("reasoning"), true));
    for i in 0..1025 {
        obs.enqueue(&json!(i), false);
    }
    let batch = obs.drain();
    assert_eq!(batch.len(), 1024);
    assert_eq!(batch[0], 1);
}
