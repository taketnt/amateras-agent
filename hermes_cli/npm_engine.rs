//! Retired npm updater entry point. The host must stop or replace the old process.

pub fn maybe_repair_npm_engine(stop_historical_updater: fn(&str) -> !) -> ! {
    stop_historical_updater("hermes_cli.npm_engine.maybe_repair_npm_engine")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[should_panic(expected = "hermes_cli.npm_engine.maybe_repair_npm_engine")]
    fn hands_off_without_retrying_npm() {
        maybe_repair_npm_engine(|entry| panic!("{entry}"));
    }
}
