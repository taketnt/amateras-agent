//! Host-provided battery observations are cached per reader.
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatteryStatus {
    pub available: bool,
    pub percent: Option<u8>,
    pub plugged: Option<bool>,
}
impl BatteryStatus {
    pub fn new(raw: Option<f64>, plugged: Option<bool>) -> Self {
        let percent = raw
            .filter(|n| n.is_finite())
            .map(|v| v.round_ties_even().clamp(0., 100.) as u8);
        Self {
            available: true,
            percent,
            plugged,
        }
    }
    pub fn charging(self) -> bool {
        self.plugged == Some(true)
    }
}
pub const UNAVAILABLE: BatteryStatus = BatteryStatus {
    available: false,
    percent: None,
    plugged: None,
};
pub const CATEGORY_GOOD: &str = "good";
pub const CATEGORY_WARN: &str = "warn";
pub const CATEGORY_BAD: &str = "bad";
pub const CATEGORY_CRITICAL: &str = "critical";
pub const CATEGORY_DIM: &str = "dim";
pub const CACHE_TTL: Duration = Duration::from_secs(8);
#[derive(Default)]
pub struct BatteryReader {
    cache: Option<(Instant, BatteryStatus)>,
}
impl BatteryReader {
    pub fn read_battery(
        &mut self,
        now: Instant,
        use_cache: bool,
        read: impl FnOnce() -> Option<BatteryStatus>,
    ) -> BatteryStatus {
        if let Some((at, reading)) = self.cache {
            if use_cache
                && now
                    .checked_duration_since(at)
                    .is_some_and(|d| d < CACHE_TTL)
            {
                return reading;
            }
        }
        let status = read().unwrap_or(UNAVAILABLE);
        self.cache = Some((now, status));
        status
    }
    pub fn clear_cache(&mut self) {
        self.cache = None
    }
}
pub fn battery_category(status: BatteryStatus) -> &'static str {
    match status.percent {
        _ if !status.available => CATEGORY_DIM,
        None => CATEGORY_DIM,
        _ if status.charging() => CATEGORY_GOOD,
        Some(0..=10) => CATEGORY_CRITICAL,
        Some(11..=20) => CATEGORY_BAD,
        Some(21..=50) => CATEGORY_WARN,
        _ => CATEGORY_GOOD,
    }
}
pub fn battery_glyph(status: BatteryStatus) -> &'static str {
    if status.charging() {
        "⚡"
    } else {
        "🔋"
    }
}
pub fn format_battery(status: BatteryStatus) -> String {
    status
        .percent
        .filter(|_| status.available)
        .map(|n| format!("{} {n}%", battery_glyph(status)))
        .unwrap_or_default()
}
#[test]
fn boundaries() {
    let now = Instant::now();
    let mut reader = BatteryReader::default();
    let status = reader.read_battery(now, true, || Some(BatteryStatus::new(Some(10.5), None)));
    assert_eq!(battery_category(status), "critical");
    assert_eq!(reader.read_battery(now, true, || panic!()), status);
    assert_eq!(
        reader.read_battery(now + CACHE_TTL, true, || None),
        UNAVAILABLE
    );
    assert_eq!(
        format_battery(BatteryStatus::new(Some(101.), Some(true))),
        "⚡ 100%"
    );
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BatteryStatus {
        available,
        percent => null,
        plugged => null,
    }
}

pub const CACHE_TTL_SECONDS: f64 = 8.0;
