//! Local, dimensionless resource comparison. No price lookup, balance, billing or request dispatch.
pub const MIN_CACHEABLE_PREFIX_TOKENS: u64 = 1024;
#[derive(Default, Clone, Copy)]
pub struct Weights {
    pub read: f64,
    pub rewrite: f64,
    pub input: f64,
    pub output: f64,
    pub fixed: f64,
}
#[derive(Default, Clone, Copy)]
pub struct CacheWarmingDecision {
    pub refresh_units: f64,
    pub miss_units: f64,
    pub expected_savings: f64,
    pub economics_available: bool,
    pub within_miss: bool,
}
impl CacheWarmingDecision {
    pub fn beneficial(self) -> bool {
        self.economics_available && self.within_miss && self.expected_savings > 0.0
    }
    pub fn stop_reason(self) -> Option<&'static str> {
        if !self.economics_available {
            Some("cache economics unavailable")
        } else if !self.within_miss {
            Some("refreshes exceed avoided work")
        } else if !self.beneficial() {
            Some("no expected savings")
        } else {
            None
        }
    }
}
pub fn evaluate_economics(
    w: Weights,
    cached: u64,
    uncached: u64,
    spent: f64,
    observed: f64,
    output_tokens: u64,
) -> CacheWarmingDecision {
    if [
        w.read, w.rewrite, w.input, w.output, w.fixed, spent, observed,
    ]
    .iter()
    .any(|x| !x.is_finite() || *x < 0.0)
    {
        return CacheWarmingDecision::default();
    }
    let hit = cached as f64 * w.read;
    let rewrite = cached as f64 * if w.rewrite > 0.0 { w.rewrite } else { w.input };
    let refresh_units =
        (hit + uncached as f64 * w.input + output_tokens as f64 * w.output + w.fixed).max(observed);
    let miss_units = (rewrite - hit).max(0.0);
    if !refresh_units.is_finite() || !miss_units.is_finite() {
        return CacheWarmingDecision::default();
    }
    CacheWarmingDecision {
        refresh_units,
        miss_units,
        expected_savings: miss_units - refresh_units,
        economics_available: cached >= MIN_CACHEABLE_PREFIX_TOKENS && (hit > 0.0 || rewrite > 0.0),
        within_miss: spent + refresh_units <= miss_units,
    }
}
