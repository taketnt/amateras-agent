//! Optional receipt reporting for commands started before the updater is loaded.
pub trait Receipt {
    fn record_stop_reason(&mut self, reason: &str);
    fn record_stop_without_receipt(&mut self, reason: &str, detail: &str);
}

pub fn record_stop(receipt: Option<&mut dyn Receipt>, reason: &str, detail: Option<&str>) {
    if let Some(receipt) = receipt {
        match detail {
            Some(message) => receipt.record_stop_without_receipt(reason, message),
            None => receipt.record_stop_reason(reason),
        }
    }
}

pub fn best_effort<E>(run: impl FnOnce() -> Result<(), E>, debug: impl FnOnce(E)) {
    if let Err(error) = run() {
        debug(error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_failure_is_not_a_second_stop() {
        let mut log = Vec::new();
        record_stop(None, "paused", None);
        best_effort(|| Err("no receipt"), |e| log.push(e));
        assert_eq!(log, ["no receipt"]);
    }
}
