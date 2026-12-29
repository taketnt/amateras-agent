use amateras_agent::tui_gateway::{
    checkpoints::{load_checkpoints_enabled, resolve_checkpoints_enabled},
    display_bounds::{
        bounded_display_metadata, bounded_display_text, MAX_INLINE_IMAGE, WITHHELD_IMAGE,
    },
    event_replay_deltas::{catch_up, delta_key, DeltaRun, TOOL_TAIL_BYTES},
    resume::read_with_retry,
    side_attachments::{check_session_files, parse_side_attachments},
    stream_segments::{stamp_reply_frame, TurnSegments},
    user_messages::{busy_message, turn_error_text},
};
use serde_json::{json, Map, Value};

fn object(value: Value) -> Option<Map<String, Value>> {
    value.as_object().cloned()
}

#[test]
fn reply_frames_carry_utf16_offsets_and_segments() {
    let mut turn = TurnSegments::default();
    assert_eq!(turn.turn_id.len(), 32);
    assert_ne!(turn.turn_id, TurnSegments::default().turn_id);
    let first = stamp_reply_frame(
        Some(&mut turn),
        "message.delta",
        object(json!({"text":"a😀"})),
    );
    assert_eq!(first.unwrap()["offset"], 0);
    let second = stamp_reply_frame(
        Some(&mut turn),
        "message.delta",
        object(json!({"text":"b"})),
    );
    assert_eq!(second.unwrap()["offset"], 3);
    let seal = stamp_reply_frame(Some(&mut turn), "message.interim", object(json!({}))).unwrap();
    assert_eq!((seal["segment"].as_u64(), turn.offset), (Some(0), 0));
    assert_eq!(turn.segment, 1);
    // A boundary delta has no text to number.
    let boundary = object(json!({"text":null}));
    assert_eq!(
        stamp_reply_frame(Some(&mut turn), "message.delta", boundary.clone()),
        boundary
    );
    assert_eq!(stamp_reply_frame(None, "message.start", None), None);
}

#[test]
fn oversized_images_are_withheld_and_wrapping_is_bounded() {
    let small = "see data:image/png;base64,AAAA now";
    assert_eq!(bounded_display_text(small), small);
    let big = format!("DATA:IMAGE/PNG;BASE64,{} end", "A".repeat(MAX_INLINE_IMAGE));
    assert_eq!(bounded_display_text(&big), format!("{WITHHELD_IMAGE} end"));
    // A short word after a long single line stays outside the image.
    let long = format!(
        "data:image/png;base64,{}\nDone",
        "A".repeat(MAX_INLINE_IMAGE)
    );
    assert_eq!(
        bounded_display_text(&long),
        format!("{WITHHELD_IMAGE}\nDone")
    );
    // The per-message budget spans several images.
    let one = format!("data:image/png;base64,{}", "A".repeat(250_000));
    let five = [one.as_str(); 5].join(" | ");
    assert_eq!(
        bounded_display_text(&five).matches(WITHHELD_IMAGE).count(),
        1
    );
    let metadata = json!({"typed_ask":big, "voice_live_transcript":"x", "other":1});
    assert_eq!(
        bounded_display_metadata(&metadata),
        json!({"typed_ask":format!("{WITHHELD_IMAGE} end"), "other":1})
    );
}

#[test]
fn checkpoint_environment_overrides_configuration() {
    assert!(!load_checkpoints_enabled(&json!({})));
    assert!(load_checkpoints_enabled(&json!({"checkpoints":true})));
    assert!(load_checkpoints_enabled(
        &json!({"checkpoints":{"enabled":1}})
    ));
    assert!(!load_checkpoints_enabled(&json!({"checkpoints":"yes"})));
    let on = json!({"checkpoints":true});
    assert!(!resolve_checkpoints_enabled(Some("0"), &on));
    assert!(resolve_checkpoints_enabled(None, &on));
}

#[test]
fn only_contention_is_retried_once() {
    for (error, calls) in [("busy", 2), ("broken", 1)] {
        let mut count = 0;
        let result: Result<(), &str> = read_with_retry(
            || {
                count += 1;
                Err(error)
            },
            |e| *e == "busy",
        );
        assert_eq!((result, count), (Err(error), calls));
    }
}

#[test]
fn delta_runs_coalesce_and_catch_up() {
    let frame = |text: &str, offset: u64| {
        json!({"type":"message.delta", "session_id":"s", "seq":offset,
               "payload":{"turn_id":"t", "text":text, "offset":offset}})
    };
    let (a, b) = (frame("ab", 0), frame("cd", 2));
    let key = delta_key(&a).unwrap();
    assert_eq!(delta_key(&b).unwrap(), key);
    let mut run = DeltaRun::start(key, "message.delta");
    run.add(1, &a);
    assert!(run.continues(&b));
    assert!(!run.continues(&a));
    run.add(2, &b);
    let (key, fresh) = run.unseen(0);
    let (seq, params) = catch_up(key, fresh).unwrap();
    assert_eq!(seq, 2);
    assert_eq!(
        params["payload"],
        json!({"turn_id":"t","text":"abcd","offset":0})
    );
    assert!(run.unseen_wire_bytes(1) < run.wire_bytes());
    assert_eq!(run.unseen_wire_bytes(2), 0);
    assert!(delta_key(&json!({"type":"thinking.delta","payload":{"text":"x"}})).is_none());

    let output = |len| json!({"type":"agent.terminal.output","payload":{"chunk":"x".repeat(len)}});
    let mut tail = DeltaRun::start(delta_key(&output(1)).unwrap(), "agent.terminal.output");
    tail.add(1, &output(TOOL_TAIL_BYTES - 1));
    assert!(tail.continues(&output(1)));
    assert!(!tail.continues(&output(2)));
}

#[test]
fn failures_are_described_with_the_next_step() {
    let surface = json!({"code":"unknown","layer":"streaming","provider":"custom"});
    assert_eq!(
        turn_error_text("a \n b", &surface, false),
        "The connection to the model provider dropped mid-reply (custom). Your message was not answered.\nDetails: a b\nPick another model with /model."
    );
    assert!(busy_message("/undo", true).ends_with("run /undo when it finishes."));
}

#[cfg(unix)]
#[test]
fn side_attachments_must_be_staged_regular_files() {
    assert_eq!(parse_side_attachments(&Value::Null), Ok(None));
    for bad in [
        json!([]),
        json!([{"path":"a","mime":"text/plain"}]),
        json!([{"path":"a","mime":"image/png","extra":1}]),
    ] {
        assert!(parse_side_attachments(&bad).is_err(), "{bad}");
    }
    let dir = std::env::temp_dir().join(format!("amateras-side-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("a.png");
    std::fs::write(&file, b"x").unwrap();
    let link = dir.join("link.png");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    let item = |p: &std::path::Path| (p.display().to_string(), "image/png".to_owned());
    let queued = vec![item(&file).0, item(&link).0];
    assert_eq!(
        check_session_files(&[item(&file)], &queued),
        Ok(vec![item(&file).0])
    );
    assert!(check_session_files(&[item(&link)], &queued).is_err());
    assert!(check_session_files(&[item(&file)], &[]).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
