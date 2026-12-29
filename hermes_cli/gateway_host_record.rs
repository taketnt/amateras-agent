//! Cleanup following a confirmed gateway stop.
use crate::gateway::{
    host_attach::ProbeCache,
    host_rendezvous::{discard_dead_record, HostLease, Observation, ROLE_GATEWAY},
};
use serde_json::Value;

pub fn discard_dead_host_record(
    lease: &mut impl HostLease,
    record: &Value,
    observed: &Observation,
) -> bool {
    lease.role() == ROLE_GATEWAY && discard_dead_record(lease, record, observed).unwrap_or(false)
}

pub fn forget_host_gateway_probe(cache: &mut ProbeCache) {
    cache.invalidate();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Lease(bool);

    impl HostLease for Lease {
        fn role(&self) -> &str {
            ROLE_GATEWAY
        }

        fn owns_lock(&self) -> bool {
            true
        }

        fn publish_private(&mut self, _: Value) -> Result<(), String> {
            unreachable!()
        }

        fn remove_if_unchanged(&mut self, _: &Value) -> Result<bool, String> {
            self.0 = true;
            Ok(true)
        }
    }

    #[test]
    fn unknown_owner_survives_cleanup() {
        let mut lease = Lease(false);
        let record = json!({"role": "gateway", "pid": 10, "startTime": 1});
        let mut obs = Observation {
            pid: 10,
            private_owner: true,
            ..Observation::default()
        };
        assert!(!discard_dead_host_record(&mut lease, &record, &obs));
        assert!(!lease.0);
        obs.alive = Some(false);
        assert!(discard_dead_host_record(&mut lease, &record, &obs));
        assert!(lease.0);
    }

    #[test]
    fn restart_rechecks_the_host_even_within_the_ttl() {
        let mut cache = ProbeCache::default();
        let _ = cache.probe(false, || None);
        forget_host_gateway_probe(&mut cache);
        let mut fresh = false;
        let _ = cache.probe(false, || {
            fresh = true;
            None
        });
        assert!(fresh);
    }
}
