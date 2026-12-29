//! Local coalescing only. The trusted owner supplies operation IDs and drives preparation explicitly.
use super::{
    contract::TargetState,
    effects::Accounts,
    live::{Handle, LiveOperations},
    operation::{ConnectionOperation, Target},
};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub const PREPARE_WAIT_SECONDS: u64 = 31;
static START: Mutex<()> = Mutex::new(());
pub struct AccountOperationStart {
    pub operation: Handle,
    pub started: bool,
    deadline: Instant,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Preparation {
    Waiting,
    Ready,
    TimedOut,
    Failed,
}
impl AccountOperationStart {
    pub fn preparation(&self, now: Instant) -> Preparation {
        let Ok(op) = self.operation.lock() else {
            return Preparation::Failed;
        };
        if op
            .targets()
            .iter()
            .any(|t| t.state() == TargetState::Failed)
        {
            return Preparation::Failed;
        }
        if op.settled()
            || op
                .targets()
                .iter()
                .all(|t| t.state() != TargetState::Pending)
        {
            return Preparation::Ready;
        }
        if now >= self.deadline {
            Preparation::TimedOut
        } else {
            Preparation::Waiting
        }
    }
    pub fn finished(&self, accounts: &mut Accounts) -> Result<(), &'static str> {
        let op = self.operation.lock().map_err(|_| "operation unavailable")?;
        if accounts.profile() != op.profile() {
            return Err("profile mismatch");
        }
        let names: Vec<_> = op.targets().iter().map(|t| t.name.clone()).collect();
        accounts.forget_accounts(Some(&names));
        Ok(())
    }
}
pub struct AccountRequest<'a> {
    pub id: &'a str,
    pub names: &'a [String],
    pub action: &'a str,
    pub alias: Option<&'a str>,
    pub repair_id: Option<&'a str>,
}
pub fn find_or_start_operation(
    live: &LiveOperations,
    accounts: &mut Accounts,
    request: AccountRequest<'_>,
    now: f64,
) -> Result<AccountOperationStart, &'static str> {
    let AccountRequest {
        id,
        names,
        action,
        alias,
        repair_id,
    } = request;
    if names.is_empty()
        || accounts.profile().trim().is_empty()
        || !matches!(action, "connect" | "reconnect" | "rename")
    {
        return Err("invalid account operation");
    }
    let _lock = START.lock().map_err(|_| "operation registry unavailable")?;
    let found: Vec<_> = names
        .iter()
        .map(|name| live.find_target(accounts.profile(), name, alias, repair_id))
        .collect();
    let deadline = Instant::now() + Duration::from_secs(PREPARE_WAIT_SECONDS);
    if let Some(handle) = found.iter().flatten().next() {
        if !found
            .iter()
            .all(|v| v.as_ref().is_some_and(|p| Arc::ptr_eq(handle, p)))
        {
            return Err("targets do not share one operation");
        }
        accounts.forget_accounts(Some(names));
        return Ok(AccountOperationStart {
            operation: handle.clone(),
            started: false,
            deadline,
        });
    }
    let targets = names
        .iter()
        .map(|name| {
            let mut target = Target::new(name, "connector", action);
            target.alias = alias.map(String::from);
            target.repair_id = repair_id.map(String::from);
            target
        })
        .collect();
    let operation = live.open(ConnectionOperation::new(
        id,
        targets,
        &format!("account:{id}"),
        accounts.profile(),
        now,
    )?)?;
    accounts.forget_accounts(Some(names));
    Ok(AccountOperationStart {
        operation,
        started: true,
        deadline,
    })
}
