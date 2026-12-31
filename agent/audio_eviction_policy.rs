//! Outbound audio and video projections. Retire whole clips in batches.
//! No files are resolved from labels. Apply only to request copies.
use super::media_input::{
    audio_part_paths, audio_payload_digest, video_group_path, ClipDurations, AUDIO_PART_TYPES,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

pub const OUTBOUND_AUDIO_BUDGET_SECONDS: f64 = 1200.;
pub const AUDIO_DECODED_BYTES_PER_SECOND: usize = 48_000;
pub const OUTBOUND_AUDIO_LIMIT_BYTES: usize = 64 * 1024 * 1024;
pub const RETIRED: &str = "an earlier clip was removed to stay under the request's audio limit";
pub const UNSUPPORTED: &str = "this model does not take audio input";
pub const COMPACTED: &str = "removed at context compaction";
pub fn decoded_audio_bytes(seconds: f64) -> usize {
    (seconds * AUDIO_DECODED_BYTES_PER_SECOND as f64) as usize
}
fn is_audio(part: &Value) -> bool {
    part["type"]
        .as_str()
        .is_some_and(|v| AUDIO_PART_TYPES.contains(&v))
}
fn is_image(part: &Value) -> bool {
    matches!(
        part["type"].as_str(),
        Some("image" | "input_image" | "image_url")
    )
}
fn parts(row: &Value) -> &[Value] {
    let content = &row["content"];
    let v = if content["_multimodal"] == true {
        &content["content"]
    } else {
        content
    };
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn replace(row: &mut Value, values: Vec<Value>) {
    if row["content"]["_multimodal"] == true {
        row["content"]["content"] = Value::Array(values)
    } else {
        row["content"] = Value::Array(values)
    }
    if let Some(fields) = row.as_object_mut() {
        for k in [
            "api_content",
            "codex_message_items",
            "anthropic_content_blocks",
            "bedrock_content_blocks",
        ] {
            fields.remove(k);
        }
    }
}
pub fn has_audio_or_video(rows: &[Value]) -> bool {
    rows.iter()
        .flat_map(parts)
        .any(|p| is_audio(p) || video_group_path(p).is_some())
}
pub fn audio_marker(reason: &str, path: Option<&str>) -> Value {
    let suffix = path.map_or(String::new(), |p| format!("; file at {p}"));
    json!({"type":"text","text":format!("[audio omitted: {reason}{suffix}]")})
}
pub fn video_marker(reason: &str, path: &str) -> Value {
    json!({"type":"text","text":format!("[video omitted: {reason}; file at {path}]")})
}
fn rewrite(
    rows: &mut [Value],
    reason: &str,
    mut selected: impl FnMut(usize, usize) -> bool,
) -> usize {
    let mut changed = 0;
    for (i, row) in rows.iter_mut().enumerate() {
        let p = parts(row);
        if !p.iter().any(is_audio) {
            continue;
        }
        let paths = audio_part_paths(p);
        let mut it = paths.into_iter();
        let mut replacements = Vec::new();
        for (j, v) in p.iter().enumerate() {
            if is_audio(v) {
                let path = it.next().flatten();
                if selected(i, j) {
                    replacements.push((j, audio_marker(reason, path)))
                }
            }
        }
        if replacements.is_empty() {
            continue;
        }
        changed += replacements.len();
        let mut result = Vec::with_capacity(p.len());
        let mut next = replacements.into_iter().peekable();
        for (j, v) in p.iter().enumerate() {
            if let Some((_, marker)) = next.next_if(|(k, _)| *k == j) {
                result.push(marker)
            } else {
                result.push(v.clone())
            }
        }
        replace(row, result)
    }
    changed
}
pub fn strip_audio_parts(rows: &mut [Value], reason: &str) -> usize {
    rewrite(rows, reason, |_, _| true)
}
pub fn collapse_video_groups(
    rows: &mut [Value],
    reason: &str,
    only: impl Fn(usize) -> bool,
) -> usize {
    let mut count = 0;
    for (i, row) in rows.iter_mut().enumerate() {
        if !only(i) || !parts(row).iter().any(|p| video_group_path(p).is_some()) {
            continue;
        }
        let mut result = Vec::new();
        let mut group = false;
        for part in parts(row) {
            if let Some(path) = video_group_path(part) {
                result.push(video_marker(reason, path));
                group = true;
                count += 1;
            } else if group && (is_audio(part) || is_image(part)) {
                continue;
            } else {
                if part.is_string() || matches!(part["type"].as_str(), Some("text" | "input_text"))
                {
                    group = false
                }
                result.push(part.clone())
            }
        }
        replace(row, result);
    }
    count
}
pub fn strip_stale_audio_and_video(rows: &mut [Value], spared: Range<usize>) -> usize {
    let Some(anchor) = rows.iter().rposition(|m| {
        m["role"] == "user"
            && parts(m)
                .iter()
                .any(|p| is_image(p) || is_audio(p) || video_group_path(p).is_some())
    }) else {
        return 0;
    };
    let old = &mut rows[..anchor];
    let groups = collapse_video_groups(old, COMPACTED, |i| !spared.contains(&i));
    groups + rewrite(old, COMPACTED, |i, _| !spared.contains(&i))
}
struct Clip {
    pos: (usize, usize),
    key: (String, usize),
    seconds: f64,
    known: bool,
}
fn clips(rows: &[Value], durations: &ClipDurations) -> Vec<Clip> {
    let mut found = Vec::new();
    let mut seen = HashMap::new();
    for (i, row) in rows.iter().enumerate().rev() {
        let p = parts(row);
        for (j, seconds, known) in durations.audio_parts_seconds(p).into_iter().rev() {
            let digest = audio_payload_digest(&p[j]);
            let order = seen.entry(digest.clone()).or_insert(0usize);
            *order += 1;
            found.push(Clip {
                pos: (i, j),
                key: (digest, *order),
                seconds,
                known,
            });
        }
    }
    found
}

#[derive(Clone)]
pub struct AudioBudget {
    seconds: f64,
    retired: HashSet<(String, usize)>,
}
impl Default for AudioBudget {
    fn default() -> Self {
        Self::new(OUTBOUND_AUDIO_BUDGET_SECONDS)
    }
}
impl AudioBudget {
    pub fn new(seconds: f64) -> Self {
        Self {
            seconds: if seconds.is_finite() {
                seconds.max(0.)
            } else {
                OUTBOUND_AUDIO_BUDGET_SECONDS
            },
            retired: HashSet::new(),
        }
    }
    pub fn seconds(&self) -> f64 {
        self.seconds
    }
    fn select(&mut self, clips: &[Clip]) {
        let live = clips
            .iter()
            .filter(|c| !self.retired.contains(&c.key))
            .collect::<Vec<_>>();
        if live.iter().map(|c| c.seconds).sum::<f64>() <= self.seconds {
            return;
        }
        let mut kept = 0.;
        for (i, c) in live.iter().enumerate() {
            if kept + c.seconds > self.seconds / 2.
                && (i != 0 || (c.known && c.seconds > self.seconds))
            {
                self.retired
                    .extend(live[i..].iter().map(|clip| clip.key.clone()));
                break;
            }
            kept += c.seconds;
        }
    }
    pub fn retire_outbound_audio(
        &mut self,
        rows: &mut [Value],
        durations: &ClipDurations,
    ) -> usize {
        let items = clips(rows, durations);
        self.select(&items);
        let gone = items
            .iter()
            .filter(|c| self.retired.contains(&c.key))
            .map(|c| c.pos)
            .collect::<HashSet<_>>();
        if gone.is_empty() {
            return 0;
        }
        rewrite(rows, RETIRED, |i, j| gone.contains(&(i, j)))
    }
    pub fn recovery_budget(&self, rows: &[Value], durations: &ClipDurations) -> Option<f64> {
        let items = clips(rows, durations);
        let total = items.iter().map(|c| c.seconds).sum::<f64>();
        let next = (self.seconds.min(total) / 2.).max(1.);
        let mut candidate = self.clone();
        candidate.seconds = next;
        let before = candidate.retired.len();
        candidate.select(&items);
        (candidate.retired.len() > before).then_some(next)
    }
}
pub fn is_audio_too_large_error(code: &str, text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    code == "audio_too_large"
        || lower.contains("audio_too_large")
        || lower.contains("audio input is too large")
}

#[derive(Default)]
pub struct OutboundMedia {
    pub audio: AudioBudget,
    pub durations: ClipDurations,
    retired_images: HashSet<String>,
}
impl OutboundMedia {
    pub fn prepare(&mut self, rows: &mut [Value], options: &Value) -> usize {
        let mut changed = 0;
        if has_audio_or_video(rows) {
            if !super::media_input::native_input("video", options) {
                changed +=
                    collapse_video_groups(rows, "this model does not take video input", |_| true);
            }
            if super::media_input::native_input("audio", options) {
                changed += self.audio.retire_outbound_audio(rows, &self.durations);
            } else {
                changed += strip_audio_parts(rows, UNSUPPORTED);
            }
        }
        changed + super::compaction::media::prepare_outbound_images(rows, &mut self.retired_images)
    }
}

crate::native::inputs::fields! {
    Body {
        error,
    }
    Msg {
        content,
    }
}

#[cfg(test)]
mod outbound_audio_tests {
    use super::*;
    use crate::agent::{
        media_input::{lookup_supports, native_input},
        turn_request_assembly::assemble_with_media,
    };
    fn clip(id: &str) -> Value {
        json!({"type":"audio","file_id":id})
    }
    fn row(id: &str, seconds: u32) -> Value {
        json!({"role":"user","content":[format!("[Audio attached at: {id} | {seconds}s]"),clip(id)]})
    }
    fn live(rows: &[Value]) -> usize {
        rows.iter().flat_map(parts).filter(|v| is_audio(v)).count()
    }
    fn group(path: &str) -> Value {
        json!({"role":"user","content":[format!("[Video frames from {path} | 1 frame]"),{"type":"image_url","image_url":"x"},clip("audio"),"tail",{"type":"image_url","image_url":"untouched"}]})
    }
    #[test]
    fn duration_cap_and_low_watermark() {
        for (input, expected) in [
            (vec![600, 600], 2),
            (vec![600, 601], 1),
            (vec![400, 400, 400, 1], 2),
            (vec![1201], 0),
            (vec![1, 600, 600], 1),
            (vec![800, 501, 20], 2),
        ] {
            let mut rows = input
                .iter()
                .enumerate()
                .map(|(i, n)| row(&i.to_string(), *n))
                .collect::<Vec<_>>();
            let count =
                AudioBudget::default().retire_outbound_audio(&mut rows, &Default::default());
            assert_eq!(count, input.len() - expected, "{input:?}");
            assert_eq!(live(&rows), expected);
            for old in &rows[..count] {
                assert!(old["content"][1]["text"]
                    .as_str()
                    .unwrap()
                    .contains(RETIRED));
            }
        }
        assert_eq!(decoded_audio_bytes(1200.), 57_600_000);
        assert_eq!(decoded_audio_bytes(0.), 0);
    }
    #[test]
    fn estimate_alone_never_removes_newest() {
        let part =
            json!({"type":"input_audio","input_audio":{"data":"A".repeat(64000),"format":"mp3"}});
        let mut rows = vec![json!({"role":"user","content":[part]})];
        let mut state = AudioBudget::new(1.);
        assert_eq!(
            state.retire_outbound_audio(&mut rows, &Default::default()),
            0
        );
        let mut d = ClipDurations::default();
        d.remember(&part, 2.);
        assert_eq!(state.retire_outbound_audio(&mut rows, &d), 1);
    }
    #[test]
    fn identical_payloads_are_distinct_occurrences() {
        let original = vec![row("a", 5); 4];
        let mut state = AudioBudget::new(10.);
        let mut rows = original.clone();
        assert_eq!(
            state.retire_outbound_audio(&mut rows, &Default::default()),
            3
        );
        assert_eq!(rows[3], original[3]);
        let mut shorter = original[2..].to_vec();
        assert_eq!(
            state.retire_outbound_audio(&mut shorter, &Default::default()),
            1
        );
        assert_eq!(shorter[1], original[3]);
        let mut last = original[3..].to_vec();
        assert_eq!(
            state.retire_outbound_audio(&mut last, &Default::default()),
            0
        );
    }
    #[test]
    fn distinct_clips_keep_latched_state_until_reset() {
        let mut rows = vec![row("a", 500), row("b", 500), row("c", 500)];
        let mut retained = rows[..2].to_vec();
        let mut state = AudioBudget::default();
        assert_eq!(
            state.retire_outbound_audio(&mut rows, &Default::default()),
            2
        );
        assert_eq!(
            state.retire_outbound_audio(&mut retained, &Default::default()),
            2
        );
        assert_eq!(live(&retained), 0);
        assert_eq!(
            AudioBudget::default().retire_outbound_audio(&mut [row("a", 500)], &Default::default()),
            0
        );
    }
    #[test]
    fn unsupported_tool_audio_preserves_pairing_and_summary() {
        let mut rows = vec![
            json!({"role":"tool","tool_call_id":"id","api_content":"stale","content":{"_multimodal":true,"text_summary":"summary","content":[clip("x"),"keep"]}}),
        ];
        assert_eq!(strip_audio_parts(&mut rows, UNSUPPORTED), 1);
        assert!(rows[0].get("api_content").is_none());
        assert_eq!(rows[0]["tool_call_id"], "id");
        assert_eq!(rows[0]["content"]["text_summary"], "summary");
        assert_eq!(parts(&rows[0])[0], audio_marker(UNSUPPORTED, None));
        assert_eq!(parts(&rows[0])[1], "keep");
        assert_eq!(strip_audio_parts(&mut rows, UNSUPPORTED), 0);
    }
    #[test]
    fn video_group_ends_at_text() {
        let mut rows = vec![group("a"), group("b")];
        assert_eq!(collapse_video_groups(&mut rows, "reason", |i| i == 1), 1);
        assert_eq!(rows[0], group("a"));
        assert_eq!(
            parts(&rows[1]),
            [
                video_marker("reason", "b"),
                json!("tail"),
                json!({"type":"image_url","image_url":"untouched"})
            ]
        );
        assert_eq!(collapse_video_groups(&mut rows, "reason", |_| true), 1);
        assert!(!has_audio_or_video(&rows));
    }
    #[test]
    fn compaction_anchor_is_the_latest_user_media() {
        let mut rows = vec![
            row("a", 3),
            group("b"),
            row("c", 7),
            group("d"),
            json!({"role":"user","content":"go"}),
        ];
        assert_eq!(strip_stale_audio_and_video(&mut rows, 2..3), 2);
        assert_eq!(rows[2], row("c", 7));
        assert_eq!(rows[3], group("d"));
        assert_eq!(parts(&rows[1])[0], video_marker(COMPACTED, "b"));
        assert_eq!(parts(&rows[0])[1], audio_marker(COMPACTED, Some("a")));
    }
    #[test]
    fn modes_respect_transport_and_explicit_configuration() {
        for mode in [
            "",
            "chat_completions",
            "codex_responses",
            "anthropic_messages",
            "bedrock_converse",
            "codex_app_server",
        ] {
            for choice in ["native", "text", "auto"] {
                for flag in [false, true] {
                    let options = json!({"api_mode":mode,"config":{"agent":{"audio_input_mode":choice,"video_input_mode":choice}},"supports_vision":flag,"supports_audio":flag});
                    let permits = choice == "native" || (choice == "auto" && flag);
                    assert_eq!(
                        native_input("audio", &options),
                        permits && matches!(mode, "" | "chat_completions" | "codex_responses")
                    );
                    assert_eq!(
                        native_input("video", &options),
                        permits && mode != "codex_app_server"
                    );
                }
            }
        }
        assert!(!native_input("audio", &Value::Null));
        assert!(!native_input("other", &json!({"supports_audio":true})));
    }
    #[test]
    fn route_override_does_not_leak() {
        let mut opt = json!({"provider":"main","model":"m","config":{"model":{"default":"m","provider":"main","supports_audio":true},
            "providers":{"main":{"models":{"m":{"audio":false}}},"other":{"models":{"m":{"supports_audio":false}}}},
            "custom_providers":[{"name":"local","models":{"m":{"audio":true}}}]}
        });
        assert_eq!(lookup_supports("audio", &opt), Some(true));
        opt["provider"] = json!("other");
        assert_eq!(lookup_supports("audio", &opt), Some(false));
        opt["provider"] = json!("custom:local");
        assert_eq!(lookup_supports("audio", &opt), Some(true));
        opt["model"] = json!("unrelated");
        assert_eq!(lookup_supports("audio", &opt), None);
        opt["profile"] = json!({"supports_audio":true});
        assert_eq!(lookup_supports("audio", &opt), Some(true));
    }
    #[test]
    fn video_and_audio_routing_are_separate() {
        for video in [true, false] {
            for audio in [true, false] {
                let mut rows = vec![group("movie"), row("x", 2)];
                let options = json!({"supports_vision":video,"supports_audio":audio});
                OutboundMedia::default().prepare(&mut rows, &options);
                assert_eq!(live(&rows), usize::from(audio) * (1 + usize::from(video)));
                assert_eq!(video_group_path(&parts(&rows[0])[0]).is_some(), video);
            }
        }
    }
    #[test]
    fn repeated_request_assembly_uses_local_media_state() {
        let history = vec![
            row("a", 600),
            json!({"role":"assistant","content":"ok"}),
            row("b", 700),
        ];
        let mut media = OutboundMedia::default();
        let opts = json!({"supports_audio":true});
        let first = assemble_with_media(&history, &[], &opts, &mut media);
        assert_eq!(live(&first.api_messages), 1);
        assert_eq!(live(&history), 2);
        let shorter = assemble_with_media(&history[..1], &[], &opts, &mut media);
        assert_eq!(live(&shorter.api_messages), 0);
        assert_eq!(live(&history), 2);
    }
    #[test]
    fn overloaded_request_retries_once_and_preserves_original() {
        use crate::agent::{
            turn_api_error::ProviderFailure,
            turn_recovery::{Repairs, RetryState},
        };
        let request = json!({"messages":[row("a",400),row("b",200),row("c",100)]});
        for error in [
            json!({"status_code":400,"error":{"code":"audio_too_large"}}),
            json!({"status_code":413,"message":"The combined audio input is too large."}),
        ] {
            let f = ProviderFailure::classify(&error, &request, &Value::Null, 0.);
            let mut state = RetryState::default();
            let mut repairs = Repairs::default();
            assert_eq!(
                repairs.correct(&f.repair, &mut state),
                Some("audio_budget"),
                "{error}"
            );
            let mut sent = request.clone();
            repairs.patch.apply(&mut sent);
            assert_eq!(live(sent["messages"].as_array().unwrap()), 1);
            assert_eq!(live(request["messages"].as_array().unwrap()), 3);
            assert_eq!(repairs.correct(&f.repair, &mut state), None);
        }
    }
    #[test]
    fn no_retry_when_no_clip_can_be_retired() {
        let policy = AudioBudget::default();
        for rows in [
            vec![],
            vec![json!({"role":"user","content":"hi"})],
            vec![json!({"role":"user","content":[clip("unknown")]})],
        ] {
            assert_eq!(policy.recovery_budget(&rows, &Default::default()), None);
        }
    }
}
