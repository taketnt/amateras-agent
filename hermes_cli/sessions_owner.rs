//! Pruning must stay with the current owner. Loss of a connection never grants local write access.
use serde_json::Value;
use std::{path::Path, time::Duration};
pub const PRUNE_RPC_TIMEOUT: Duration = Duration::from_secs(600);
pub trait Gateway {
    type Endpoint;
    fn discover(&self, home: &Path) -> Option<(String, Self::Endpoint)>;
    fn authorized_rpc(
        &mut self,
        endpoint: &Self::Endpoint,
        method: &str,
        params: &Value,
        timeout: Duration,
    ) -> Result<Value, String>;
}
pub fn live_owner<G: Gateway>(gateway: &G, home: &Path) -> std::io::Result<Option<G::Endpoint>> {
    Ok(gateway
        .discover(&home.canonicalize()?)
        .and_then(|(state, endpoint)| (state == "ready").then_some(endpoint)))
}
pub fn owner_prune<G: Gateway>(
    gateway: &mut G,
    endpoint: &G::Endpoint,
    params: &Value,
) -> Result<Value, String> {
    if !params.is_object() {
        return Err("expected prune filters".into());
    }
    gateway.authorized_rpc(endpoint, "session.prune", params, PRUNE_RPC_TIMEOUT)
}
pub fn report_owner_failure(exc: &str) -> (i32, String) {
    (1,format!("Error: the gateway did not complete the prune ({exc}). Run `amateras sessions prune --dry-run` with the same filters to see what is left."))
}
#[test]
fn no_retry_on_unknown_result() {
    struct Host(u8);
    impl Gateway for Host {
        type Endpoint = ();
        fn discover(&self, _: &Path) -> Option<(String, ())> {
            None
        }
        fn authorized_rpc(
            &mut self,
            _: &(),
            method: &str,
            _: &Value,
            d: Duration,
        ) -> Result<Value, String> {
            assert_eq!(method, "session.prune");
            assert_eq!(d.as_secs(), 600);
            self.0 += 1;
            Err("lost".into())
        }
    }
    let mut g = Host(0);
    assert!(owner_prune(&mut g, &(), &serde_json::json!({})).is_err());
    assert_eq!(g.0, 1);
}
