//! Explicit per-task binding. Identity is checked on the original store and source.
use crate::persistence::authority::admissions::TranscriptRewrite;
pub struct RetryRewrite<'a, S, E> {
    store: &'a S,
    source: &'a E,
    rewrite: Option<TranscriptRewrite>,
    on_commit: Option<Box<dyn FnOnce() + 'a>>,
    pub applied: bool,
}
pub fn bind<'a, S, E>(
    store: &'a S,
    source: &'a E,
    rewrite: TranscriptRewrite,
    on_commit: impl FnOnce() + 'a,
) -> RetryRewrite<'a, S, E> {
    RetryRewrite {
        store,
        source,
        rewrite: Some(rewrite),
        on_commit: Some(Box::new(on_commit)),
        applied: false,
    }
}
impl<S, E> RetryRewrite<'_, S, E> {
    pub fn take(&mut self, source: &E, store: &S) -> Option<TranscriptRewrite> {
        if !std::ptr::eq(self.store, store)
            || !std::ptr::eq(self.source, source)
            || std::mem::size_of::<E>() == 0
            || std::mem::size_of::<S>() == 0
        {
            return None;
        }
        self.rewrite.take()
    }
    /// Invoke only after the admission transaction commits the taken rewrite.
    pub fn committed(&mut self) -> bool {
        if self.rewrite.is_some() {
            return false;
        }
        let Some(callback) = self.on_commit.take() else {
            return false;
        };
        self.applied = true;
        callback();
        true
    }
    pub fn unbind(self) {}
}

#[test]
fn only_bound_objects_take_and_commit_once() {
    let stores = [1, 1];
    let sources = [2, 2];
    let mut calls = 0;
    let rewrite = TranscriptRewrite::ActiveReplace {
        session_id: "s".into(),
        messages: vec![],
        expected_active_ids: vec![7],
    };
    let mut bound = bind(&stores[0], &sources[0], rewrite, || calls += 1);
    assert!(!bound.committed());
    assert!(bound.take(&sources[1], &stores[0]).is_none());
    assert!(bound.take(&sources[0], &stores[1]).is_none());
    assert!(bound.take(&sources[0], &stores[0]).is_some());
    assert!(bound.take(&sources[0], &stores[0]).is_none());
    assert!(bound.committed());
    assert!(bound.applied);
    assert!(!bound.committed());
    bound.unbind();
    assert_eq!(calls, 1);
}
