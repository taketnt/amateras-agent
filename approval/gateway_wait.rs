//! One outstanding human decision per serial Gateway worker.
use super::gate::Choice;
use crate::gateway::approval_actor::{Actor, Authority};
use std::{
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

pub(crate) struct Pending {
    authority: Authority,
    deadline: Instant,
    tx: Option<SyncSender<Choice>>,
}

impl Pending {
    pub fn start(timeout: Duration, authority: Authority) -> (Self, Receiver<Choice>) {
        let (tx, rx) = mpsc::sync_channel(1);
        (
            Self {
                authority,
                deadline: Instant::now() + timeout,
                tx: Some(tx),
            },
            rx,
        )
    }
    pub fn resolve(&mut self, actor: &Actor, choice: Choice) -> Result<bool, &'static str> {
        if !self.authority.may_answer(actor, choice, true) {
            return Err("approval_forbidden");
        }
        if Instant::now() >= self.deadline {
            return Ok(false);
        }
        Ok(self.tx.take().is_some_and(|tx| tx.try_send(choice).is_ok()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_or_disconnected_never_accepts() {
        let owner = Actor::local_operator();
        let (mut p, rx) = Pending::start(Duration::ZERO, Authority::requester_only(&owner));
        assert!(!p.resolve(&owner, Choice::Once).unwrap());
        assert!(rx.try_recv().is_err());
        let (mut p, rx) = Pending::start(Duration::from_secs(1), Authority::requester_only(&owner));
        drop(rx);
        assert!(!p.resolve(&owner, Choice::Always).unwrap());
    }

    #[test]
    fn refused_response_leaves_approval_pending() {
        use crate::gateway::{approval_actor::Scope, slash_access::ChatKind};
        let scope = Scope::new("slack", "T1", "C1", ChatKind::Group).unwrap();
        let owner = scope.sender("U1").unwrap();
        let other = scope.sender("U2").unwrap();
        let (mut p, rx) =
            Pending::start(Duration::from_secs(10), Authority::requester_only(&owner));
        assert!(p.resolve(&other, Choice::Deny).is_err());
        assert!(p.resolve(&other, Choice::Always).is_err());
        assert!(rx.try_recv().is_err());
        assert!(p.resolve(&owner, Choice::Once).unwrap());
        assert_eq!(rx.recv().unwrap(), Choice::Once);
        assert!(!p.resolve(&owner, Choice::Always).unwrap());
    }
}
