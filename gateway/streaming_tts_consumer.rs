//! Streaming PCM consumer. Production, synthesis, authorization and scheduling are host-owned.
//! No provider is discovered and no work starts until the owner explicitly drains a clause.
use super::{
    platform_adapter::VoiceTransport,
    platforms::base_streaming_tts::{streaming_tts_turn_key, AudioFormat, StreamingTtsHandle},
};
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, Receiver, SyncSender, TryRecvError},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};

pub const MAX_CLAUSES: usize = 256;
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Outcome {
    pub completed: bool,
    pub partial: bool,
    pub audible: bool,
    pub dropped: bool,
    pub aborted: bool,
    pub done: bool,
}
impl Outcome {
    pub fn suppress_whole_file(self) -> bool {
        self.audible
    }
}
#[derive(Default)]
struct Shared {
    cancel: AtomicBool,
    state: Mutex<Outcome>,
    done: Condvar,
}
#[derive(Clone, Default)]
pub struct Playback(Arc<Shared>);
impl Playback {
    pub fn outcome(&self) -> Outcome {
        *self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn abort(&self) {
        self.0.cancel.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.0.cancel.load(Ordering::Acquire)
    }
    pub fn wait_complete(&self, timeout: Duration) -> bool {
        let Ok(guard) = self.0.state.lock() else {
            return false;
        };
        let Ok((out, _)) = self.0.done.wait_timeout_while(guard, timeout, |v| !v.done) else {
            return false;
        };
        out.completed
    }
    /// Remember even partial audible output to avoid repeating the same answer.
    pub fn remember(
        &self,
        completed: &mut HashSet<String>,
        key: Option<&str>,
        turn: Option<&Value>,
        event: Option<&Value>,
    ) -> bool {
        self.outcome().audible
            && streaming_tts_turn_key(key, turn, event).is_some_and(|id| completed.insert(id))
    }
}
/// Host supplies its sentence chunker and text normalization, with None requesting a tail flush.
pub trait ClauseSource {
    fn feed(&mut self, delta: Option<&str>) -> Vec<String>;
}
pub struct Deltas<C> {
    source: C,
    queue: Option<SyncSender<String>>,
    playback: Playback,
}
impl<C: ClauseSource> Deltas<C> {
    pub fn on_delta(&mut self, text: Option<&str>) {
        let Some(queue) = &self.queue else { return };
        if self.playback.cancelled() || self.playback.outcome().done {
            return;
        }
        for part in self.source.feed(text) {
            if part.trim().is_empty() {
                continue;
            }
            if queue.try_send(part).is_err() {
                let mut state = self
                    .playback
                    .0
                    .state
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !state.done {
                    state.dropped = true;
                }
                break;
            }
        }
    }
    /// Disconnecting the sender lets a full queue drain without evicting the head.
    pub fn finish(&mut self) {
        self.on_delta(None);
        self.queue.take();
    }
    pub fn abort(&mut self) {
        self.playback.abort();
        self.queue.take();
    }
}
impl<C> Drop for Deltas<C> {
    fn drop(&mut self) {
        if self.queue.is_some() {
            self.playback.abort();
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Progress {
    Waiting,
    Written,
    Done,
}
pub struct StreamingTtsConsumer {
    queue: Receiver<String>,
    playback: Playback,
    handle: StreamingTtsHandle,
    stream: Option<String>,
}
impl StreamingTtsConsumer {
    pub fn start<C: ClauseSource>(
        chat: &str,
        format: AudioFormat,
        source: C,
        authorized: bool,
        supported: bool,
    ) -> Option<(Deltas<C>, Self, Playback)> {
        if !authorized
            || !supported
            || chat.trim().is_empty()
            || format.channels == 0
            || format.sample_rate == 0
            || format.sample_width != 2
        {
            return None;
        }
        let (tx, queue) = sync_channel(MAX_CLAUSES);
        let playback = Playback::default();
        let input = Deltas {
            source,
            queue: Some(tx),
            playback: playback.clone(),
        };
        let handle = StreamingTtsHandle {
            chat_id: chat.into(),
            audio_format: format,
            ..Default::default()
        };
        Some((
            input,
            Self {
                queue,
                playback: playback.clone(),
                handle,
                stream: None,
            },
            playback,
        ))
    }
    fn settle(
        &mut self,
        adapter: &mut dyn VoiceTransport,
        mut failed: bool,
        aborted: bool,
    ) -> Progress {
        if let Some(id) = self.stream.take() {
            if aborted || failed {
                self.handle.abort();
                let _ = adapter.end_voice(
                    &id,
                    true,
                    Some(if aborted {
                        "cancelled"
                    } else {
                        "stream failed"
                    }),
                );
            } else if adapter.end_voice(&id, false, None).is_err() {
                failed = true;
                self.handle.abort();
                let _ = adapter.end_voice(&id, true, Some("finish failed"));
            }
        }
        let mut state = self
            .playback
            .0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.aborted = aborted;
        state.partial = state.audible && (aborted || failed || state.dropped);
        state.completed = state.audible && !state.partial;
        state.done = true;
        self.playback.0.done.notify_all();
        drop(state);
        while self.queue.try_recv().is_ok() {}
        Progress::Done
    }
    /// Call on the host consumer worker. The provided iterator yields PCM for this clause only.
    /// Keep the same adapter for the whole lifetime of a consumer.
    pub fn drain_one<I>(
        &mut self,
        adapter: &mut dyn VoiceTransport,
        pcm: impl FnOnce(&str) -> I,
    ) -> Progress
    where
        I: IntoIterator<Item = Result<Vec<u8>, String>>,
    {
        if self.playback.outcome().done {
            return Progress::Done;
        }
        if self.playback.cancelled() {
            return self.settle(adapter, false, true);
        }
        let clause = match self.queue.try_recv() {
            Ok(c) => c,
            Err(TryRecvError::Empty) => return Progress::Waiting,
            Err(TryRecvError::Disconnected) => {
                return self.settle(adapter, false, self.playback.cancelled())
            }
        };
        for chunk in pcm(clause.trim()) {
            if self.playback.cancelled() {
                return self.settle(adapter, false, true);
            }
            let Ok(bytes) = chunk else {
                return self.settle(adapter, true, false);
            };
            if bytes.is_empty() {
                continue;
            }
            if !self.handle.accepts(&bytes) {
                return self.settle(adapter, true, false);
            }
            if self.stream.is_none() {
                let fmt = self.handle.audio_format;
                match adapter.begin_voice(&self.handle.chat_id, fmt.sample_rate, fmt.channels) {
                    Ok(Some(id)) if !id.is_empty() => self.stream = Some(id),
                    _ => return self.settle(adapter, true, false),
                }
            }
            if self.playback.cancelled() {
                return self.settle(adapter, false, true);
            }
            let Some(id) = &self.stream else {
                return self.settle(adapter, true, false);
            };
            if adapter.write_voice(id, &bytes).is_err() {
                return self.settle(adapter, true, false);
            }
            self.handle.audible = true;
            self.playback
                .0
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .audible = true;
        }
        if self.playback.cancelled() {
            return self.settle(adapter, false, true);
        }
        Progress::Written
    }
    pub fn abort(&mut self, adapter: &mut dyn VoiceTransport) {
        if self.playback.outcome().done {
            return;
        }
        self.playback.abort();
        self.settle(adapter, false, true);
    }
}
impl Drop for StreamingTtsConsumer {
    fn drop(&mut self) {
        let mut state = self
            .playback
            .0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !state.done {
            state.aborted = true;
            state.partial = state.audible;
            state.done = true;
            self.playback.0.done.notify_all();
        }
    }
}
