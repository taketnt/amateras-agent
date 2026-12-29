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
