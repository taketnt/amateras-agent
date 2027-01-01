/// Use UTC seconds supplied by the host. Seeding an empty schedule never runs work.
pub fn interval_due(last_run: &mut Option<i64>, now: i64, interval_hours: u32) -> bool {
    let Some(last) = *last_run else {
        *last_run = Some(now);
        return false;
    };
    now.saturating_sub(last) >= i64::from(interval_hours) * 3600
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        last_run_at,
    }
}

pub const CLAIM_STALE_SECONDS: f64 = 3600.0;

crate::native::inputs::fields! {
    @module option_inputs;
    Owner {
        image,
        pid,
    }
}

crate::native::inputs::assign! {
    State {
        set_last_run_at ["last_run_at"],
        set_last_run_summary ["last_run_summary"],
    }
}
