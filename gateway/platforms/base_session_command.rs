//! Nested commands temporarily own the session guard. Only accepted commands interrupt.
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Guard(u64);
struct Command {
    prior: Option<Guard>,
    held: Option<Value>,
    accepted: bool,
    flight: bool,
}
#[derive(Default)]
pub struct SessionCommands {
    next: u64,
    active: Option<Guard>,
    commands: HashMap<Guard, Command>,
    signals: HashSet<Guard>,
}
pub enum Finish {
    CancelAndDrain,
    RestoreAndFlush { guard: Guard, held: Option<Value> },
    FlushToNewOwner { held: Option<Value> },
    Drain { held: Option<Value> },
}
impl SessionCommands {
    fn allocate(&mut self) -> Option<Guard> {
        self.next = self.next.checked_add(1)?;
        Some(Guard(self.next))
    }
    pub fn active(&self) -> Option<Guard> {
        self.active
    }
    pub fn bind_turn(&mut self) -> Option<Guard> {
        let token = self.allocate()?;
        self.active = Some(token);
        self.prune();
        Some(token)
    }
    pub fn begin_command(&mut self, held: Option<Value>) -> Option<Guard> {
        let token = self.allocate()?;
        let prior = self.active.replace(token);
        self.commands.insert(
            token,
            Command {
                prior,
                held,
                accepted: false,
                flight: true,
            },
        );
        Some(token)
    }
    pub fn command_in_flight(&self, g: Guard) -> bool {
        self.commands.get(&g).is_some_and(|c| c.flight)
    }
    pub fn guard_under_commands(&self, mut guard: Option<Guard>) -> Option<Guard> {
        while let Some(c) = guard.and_then(|g| self.commands.get(&g)) {
            guard = c.prior;
        }
        guard
    }
    pub fn signal(&mut self, g: Guard) {
        self.signals.insert(g);
    }
    pub fn accepted(&mut self, g: Guard) {
        if let Some(c) = self.commands.get_mut(&g).filter(|c| c.flight) {
            c.accepted = true;
        }
    }
    pub fn interrupts_turn(&self, g: Option<Guard>, current: bool) -> bool {
        g.is_some_and(|id| {
            self.signals.contains(&id)
                && !(current
                    && self
                        .commands
                        .get(&id)
                        .is_some_and(|c| c.flight && c.accepted))
        })
    }
    pub fn finish(&mut self, g: Guard, task_live: bool) -> Option<Finish> {
        let c = self.commands.get_mut(&g).filter(|c| c.flight)?;
        c.flight = false;
        let held = c.held.take();
        let mut prior = c.prior;
        let accepted = c.accepted;
        while let Some(ancestor) = prior
            .and_then(|id| self.commands.get(&id))
            .filter(|c| !c.flight)
        {
            prior = ancestor.prior;
        }
        let next = if self.active != Some(g) {
            Finish::FlushToNewOwner {
                held: if accepted { None } else { held },
            }
        } else if accepted {
            self.active = None;
            Finish::CancelAndDrain
        } else if let Some(guard) = prior.filter(|_| task_live) {
            self.active = Some(guard);
            Finish::RestoreAndFlush { guard, held }
        } else {
            self.active = None;
            Finish::Drain { held }
        };
        self.prune();
        Some(next)
    }
    fn prune(&mut self) {
        let mut keep = HashSet::new();
        for start in self.active.into_iter().chain(
            self.commands
                .iter()
                .filter(|(_, c)| c.flight)
                .map(|(k, _)| *k),
        ) {
            let mut current = Some(start);
            while let Some(id) = current {
                if !keep.insert(id) {
                    break;
                }
                current = self.commands.get(&id).and_then(|c| c.prior);
            }
        }
        self.commands.retain(|k, _| keep.contains(k));
        self.signals.retain(|k| keep.contains(k));
    }
}
