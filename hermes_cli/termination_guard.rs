//! Scoped termination handling without unsafe signal handlers or process exit.
//! A host adapter installs only over the default disposition and records a
//! pending signal for cooperative delivery at a safe point.
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Terminate,
    Hangup,
}

#[cfg(windows)]
pub const TERMINATION_SIGNALS: &[Signal] = &[Signal::Terminate];
#[cfg(not(windows))]
pub const TERMINATION_SIGNALS: &[Signal] = &[Signal::Terminate, Signal::Hangup];

impl Signal {
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Terminate => 128 + 15,
            Self::Hangup => 128 + 1,
        }
    }
}

pub trait SignalHost {
    type Previous;
    fn main_thread(&self) -> bool;
    /// Return None for a custom, ignored, or already installed handler.
    fn install_if_default(&self, signal: Signal) -> io::Result<Option<Self::Previous>>;
    fn restore(&self, signal: Signal, previous: Self::Previous);
    fn pending(&self) -> Option<Signal>;
}

pub struct TerminationGuard<'a, H: SignalHost> {
    host: &'a H,
    installed: Vec<(Signal, H::Previous)>,
    // The thread that installed handlers also owns their restoration.
    _local: std::marker::PhantomData<std::rc::Rc<()>>,
}

pub fn unwind_on_termination<H: SignalHost>(host: &H) -> io::Result<TerminationGuard<'_, H>> {
    let mut guard = TerminationGuard {
        host,
        installed: Vec::new(),
        _local: std::marker::PhantomData,
    };
    if host.main_thread() {
        for &signal in TERMINATION_SIGNALS {
            if let Some(old) = host.install_if_default(signal)? {
                guard.installed.push((signal, old));
            }
        }
    }
    Ok(guard)
}

impl<H: SignalHost> TerminationGuard<'_, H> {
    /// Propagate this result before publishing a staged artifact. Returning
    /// an exit status lets normal Drop cleanup run before the CLI exits.
    pub fn checkpoint(&self) -> Result<(), i32> {
        if !self.installed.is_empty() {
            if let Some(signal) = self.host.pending() {
                if self.installed.iter().any(|(kind, _)| *kind == signal) {
                    return Err(signal.exit_code());
                }
            }
        }
        Ok(())
    }
}

impl<H: SignalHost> Drop for TerminationGuard<'_, H> {
    fn drop(&mut self) {
        for (signal, previous) in self.installed.drain(..).rev() {
            self.host.restore(signal, previous);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Host(bool, RefCell<Vec<Signal>>);
    impl SignalHost for Host {
        type Previous = ();
        fn main_thread(&self) -> bool {
            self.0
        }
        fn install_if_default(&self, kind: Signal) -> io::Result<Option<()>> {
            if self.1.borrow().contains(&kind) {
                return Ok(None);
            }
            self.1.borrow_mut().push(kind);
            Ok(Some(()))
        }
        fn restore(&self, kind: Signal, _: ()) {
            assert_eq!(self.1.borrow_mut().pop(), Some(kind));
        }
        fn pending(&self) -> Option<Signal> {
            Some(Signal::Terminate)
        }
    }

    #[test]
    fn nested_guard_does_not_replace_handlers_and_workers_do_nothing() {
        let mut host = Host(true, RefCell::new(vec![]));
        {
            let outer = unwind_on_termination(&host).unwrap();
            drop(unwind_on_termination(&host).unwrap());
            assert_eq!(host.1.borrow().as_slice(), TERMINATION_SIGNALS);
            assert_eq!(outer.checkpoint(), Err(143));
        }
        assert!(host.1.borrow().is_empty());
        host.0 = false;
        let guard = unwind_on_termination(&host).unwrap();
        assert_eq!(guard.checkpoint(), Ok(()));
        assert!(host.1.borrow().is_empty());
    }
}
