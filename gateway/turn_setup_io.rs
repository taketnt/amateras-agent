//! Lazy, isolated gateway executors. All callbacks are supplied by the host.
use super::turn_executor::{drain_workers, ExecutorError, Task, TurnExecutor, IDLE_TIMEOUT};
use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub enum GatewayPool {
    Turn,
    Housekeeping,
    Setup,
    Display,
    CompressionProbe,
    CompressionDecision,
    HoldBudget,
}
impl GatewayPool {
    fn settings(self) -> (&'static str, Option<usize>) {
        let default =
            Some((std::thread::available_parallelism().map_or(1, |n| n.get()) + 4).min(32));
        match self {
            Self::Turn => ("amateras-gateway", None),
            Self::Housekeeping => ("amateras-gateway-hk", Some(4)),
            Self::Setup => ("amateras-gateway-setup", Some(8)),
            Self::Display => ("amateras-gateway-display", default),
            Self::CompressionProbe => ("amateras-gateway-compress-fresh", default),
            Self::CompressionDecision => ("amateras-gateway-compress-decision", Some(2)),
            Self::HoldBudget => ("amateras-gateway-hold-budget", default),
        }
    }
}
#[derive(Default)]
struct Registry {
    closed: bool,
    pools: HashMap<GatewayPool, Arc<TurnExecutor>>,
}
#[derive(Default)]
pub struct GatewayPools(Mutex<Registry>);
impl GatewayPools {
    pub fn get_or_create(&self, key: GatewayPool) -> Result<Arc<TurnExecutor>, ExecutorError> {
        let mut registry = self.0.lock().map_err(|_| ExecutorError::Shutdown)?;
        if registry.closed {
            return Err(ExecutorError::Shutdown);
        }
        if let Some(pool) = registry.pools.get(&key) {
            return Ok(pool.clone());
        }
        let (name, limit) = key.settings();
        let pool = Arc::new(
            TurnExecutor::new(name, limit, IDLE_TIMEOUT).map_err(|_| ExecutorError::SpawnFailed)?,
        );
        registry.pools.insert(key, pool.clone());
        Ok(pool)
    }
    pub fn shutdown(&self, cancel_queued: bool, timeout: Duration) -> usize {
        let pools = {
            let mut registry = self.0.lock().unwrap_or_else(|e| e.into_inner());
            registry.closed = true;
            registry.pools.values().cloned().collect::<Vec<_>>()
        };
        for pool in &pools {
            pool.shutdown(cancel_queued)
        }
        drain_workers(pools.iter().map(Arc::as_ref), timeout)
    }
    pub fn run_pool_io<T: Send + 'static>(
        &self,
        pool: GatewayPool,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<Task<T>, ExecutorError> {
        self.get_or_create(pool)?.submit(work)
    }
    pub async fn run_setup_io<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ExecutorError> {
        self.run_pool_io(GatewayPool::Setup, work)?.await
    }
    pub async fn read_display_settings<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ExecutorError> {
        self.run_pool_io(GatewayPool::Display, work)?.await
    }
    pub async fn read_hold_budget<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ExecutorError> {
        self.run_pool_io(GatewayPool::HoldBudget, work)?.await
    }
    pub async fn run_compression_probe_io<T: Send + 'static>(
        &self,
        decision: bool,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ExecutorError> {
        let key = if decision {
            GatewayPool::CompressionDecision
        } else {
            GatewayPool::CompressionProbe
        };
        self.run_pool_io(key, work)?.await
    }
    pub async fn run_store_setup<T: Send + 'static, F: Future<Output = T>>(
        &self,
        sync: Option<Box<dyn FnOnce() -> T + Send>>,
        operation: impl FnOnce() -> F,
    ) -> Result<T, ExecutorError> {
        match sync {
            Some(work) => self.run_setup_io(work).await,
            None => Ok(operation().await),
        }
    }
}

crate::native::failure::named! {
    ExecutorShutdownError: ["RuntimeError", "Exception"],
}
