//! Managed-model window and launch decisions. The estimator prices a posture without loading the model.
use std::collections::BTreeMap;
pub const FLOOR: u64 = 64 * 1024;
pub const TARGET_WINDOW: u64 = 144 * 1024;
pub const RUNTIME_OVERHEAD_BYTES: u64 = 3 << 29;
pub const DEFAULT_UBATCH: u64 = 512;
pub const PREFILL_UBATCH: u64 = 2048;
pub const SPEED_FLOOR_TOK_S: f64 = 6.;

#[derive(Clone, Debug)]
pub struct ModelProfile {
    pub n_ctx_train: u64,
    pub n_vocab: u64,
    pub kv_scale: f64,
    pub weights_bytes: u64,
    pub window_compute_bytes: u64,
    pub window_compute_per_token: u64,
    pub kv_q8_ok: bool,
    pub moe: bool,
    pub recurrent_layers: Vec<usize>,
    pub ffn_block_bytes: BTreeMap<usize, u64>,
}
#[derive(Clone, Copy, Debug)]
pub struct HardwareBudget {
    pub usable_vram_bytes: u64,
    pub ram_available_bytes: u64,
}
impl HardwareBudget {
    fn total(self) -> u64 {
        self.usable_vram_bytes
            .saturating_add(self.ram_available_bytes)
    }
}
pub trait Estimator {
    fn ctx_bytes(&self, p: &ModelProfile, window: u64, flash: bool) -> u64;
    fn footprint_bytes(&self, p: &ModelProfile, window: u64, flash: bool, overhead: u64) -> u64;
    fn physics_check(
        &self,
        p: &ModelProfile,
        b: HardwareBudget,
        window: u64,
        flash: bool,
        overhead: u64,
    ) -> Result<(), String>;
}
pub fn ladder(native: u64) -> Vec<u64> {
    let mut result = vec![];
    let mut step = FLOOR as f64;
    while step < (native as f64) {
        result.push(step as u64);
        step *= 1.5;
    }
    result.push(native);
    result
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowDecision {
    pub window: u64,
    pub spill_bytes: u64,
    pub kv_on_gpu: bool,
    pub reasons: Vec<String>,
}
impl WindowDecision {
    pub fn spilled(&self) -> bool {
        self.spill_bytes > 0
    }
}
fn decision(
    est: &impl Estimator,
    p: &ModelProfile,
    b: HardwareBudget,
    window: u64,
    flash: bool,
    overhead: u64,
    reason: String,
) -> WindowDecision {
    WindowDecision {
        window,
        reasons: vec![reason],
        spill_bytes: est
            .footprint_bytes(p, window, flash, overhead)
            .saturating_sub(b.usable_vram_bytes),
        kv_on_gpu: est.ctx_bytes(p, window, flash).saturating_add(overhead) <= b.usable_vram_bytes,
    }
}
pub fn initial_window(
    est: &impl Estimator,
    p: &ModelProfile,
    b: HardwareBudget,
    flash: bool,
    overhead: u64,
) -> Result<WindowDecision, String> {
    est.physics_check(p, b, FLOOR, flash, overhead)?;
    let native = if p.n_ctx_train == 0 {
        FLOOR
    } else {
        p.n_ctx_train
    };
    let rungs = ladder(native);
    let need = |w| est.footprint_bytes(p, w, flash, overhead);
    let best = rungs
        .iter()
        .copied()
        .take_while(|&w| need(w) <= b.usable_vram_bytes)
        .last();
    let (w, reason) = if let Some(w) = best.filter(|&w| w >= FLOOR.min(native)) {
        (w, format!("largest zero-spill rung ({}K)", w / 1024))
    } else {
        let cap = (b.usable_vram_bytes as f64 * 0.15) as u64;
        let mut w = native.min(FLOOR);
        for rung in rungs {
            if rung < w {
                continue;
            }
            if est.ctx_bytes(p, rung, flash) > cap || need(rung) > b.total() {
                break;
            }
            w = rung;
        }
        (
            w,
            format!(
                "floor held at {}K; weights spill (deliberate price of the guarantee)",
                w / 1024
            ),
        )
    };
    Ok(decision(est, p, b, w, flash, overhead, reason))
}
#[derive(Clone, Debug)]
pub struct LaunchPlan {
    pub decision: Result<WindowDecision, String>,
    pub prefill: bool,
    pub overhead_bytes: u64,
    pub profile: ModelProfile,
}
pub fn posture_profile(p: &ModelProfile, mtp: bool, prefill: bool) -> ModelProfile {
    let mut out = p.clone();
    let batch = if prefill {
        PREFILL_UBATCH
    } else {
        DEFAULT_UBATCH
    };
    out.window_compute_per_token = p
        .window_compute_bytes
        .saturating_mul(batch * if mtp { 2 } else { 1 });
    out
}
pub fn ub_logits_bytes(n_vocab: u64, mtp: bool, prefill: bool) -> u64 {
    let per = match (mtp, prefill) {
        (false, false) => 512 * 4,
        (false, true) => 2048 * 4,
        (true, false) => 512 * 8,
        (true, true) => 2048 * 6,
    };
    n_vocab.saturating_mul(per)
}
pub fn plan_launch(
    est: &impl Estimator,
    p: &ModelProfile,
    b: HardwareBudget,
    mtp: bool,
    fixed: u64,
    requested: Option<u64>,
    prefill_only: bool,
) -> LaunchPlan {
    let mut base = p.clone();
    if mtp && base.kv_scale == 1. {
        base.kv_scale = 1.2;
    }
    let candidate = |prefill: bool| {
        let profile = posture_profile(&base, mtp, prefill);
        let overhead_bytes = fixed.saturating_add(ub_logits_bytes(p.n_vocab, mtp, prefill));
        let initial = initial_window(est, &profile, b, true, overhead_bytes);
        let mut chosen = initial.clone();
        if let (Ok(d), Some(request)) = (&initial, requested) {
            let target = if p.n_ctx_train == 0 {
                request
            } else {
                request.min(p.n_ctx_train)
            };
            if target > d.window
                && est
                    .physics_check(&profile, b, target, true, overhead_bytes)
                    .is_ok()
            {
                chosen = Ok(decision(
                    est,
                    &profile,
                    b,
                    target,
                    true,
                    overhead_bytes,
                    format!("grown window restored ({}K)", target / 1024),
                ));
            }
        }
        (
            LaunchPlan {
                decision: chosen,
                prefill,
                overhead_bytes,
                profile,
            },
            initial,
        )
    };
    let (stacked, si) = candidate(true);
    if !mtp && prefill_only {
        return stacked;
    }
    let (lean, li) = candidate(false);
    let Ok(s) = &stacked.decision else {
        return lean;
    };
    let Ok(l) = &lean.decision else {
        return stacked;
    };
    if !mtp {
        return if !l.spilled() && (s.spilled() || s.window < l.window) {
            lean
        } else {
            stacked
        };
    }
    if s.window < l.window {
        return lean;
    }
    if !s.spilled() {
        return stacked;
    }
    if let (Some(1..), Ok(si), Ok(li)) = (requested, si, li) {
        if !si.spilled() && si.window >= li.window && s.window > si.window && l.spilled() {
            return stacked;
        }
    }
    lean
}
pub fn fit_to_free_memory(
    est: &impl Estimator,
    mut plan: LaunchPlan,
    p: &ModelProfile,
    live: HardwareBudget,
    mtp: bool,
    fixed: u64,
    prefill_only: bool,
) -> LaunchPlan {
    let Ok(d) = &plan.decision else {
        return plan;
    };
    if d.spilled() {
        return plan;
    }
    let w = d.window;
    let mut now = plan_launch(est, p, live, mtp, fixed, None, prefill_only);
    if let Ok(nd) = &mut now.decision {
        if !nd.spilled() {
            if nd.window >= w {
                if now.prefill == plan.prefill {
                    return plan;
                }
                nd.window = w;
                nd.reasons = vec![format!(
                    "{}K held at the default microbatch beside other programs' GPU memory",
                    w / 1024
                )];
            } else {
                nd.reasons = vec![format!(
                    "{}K fits beside other programs' GPU memory ({}K would not)",
                    nd.window / 1024,
                    w / 1024
                )];
            }
            return now;
        }
    }
    let floor = if p.n_ctx_train == 0 {
        FLOOR
    } else {
        FLOOR.min(p.n_ctx_train)
    };
    if w > floor {
        plan.decision = Ok(WindowDecision {
            window: floor,
            spill_bytes: 0,
            kv_on_gpu: true,
            reasons: vec![format!(
                "floor held at {}K; other programs hold most of the GPU memory",
                floor / 1024
            )],
        });
    }
    plan
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrowthDecision {
    pub action: &'static str,
    pub next_window: Option<u64>,
    pub reason: String,
}
#[allow(clippy::too_many_arguments)]
pub fn growth_decision(
    est: &impl Estimator,
    p: &ModelProfile,
    b: HardwareBudget,
    current: u64,
    tokens: u64,
    speed: Option<f64>,
    idle: bool,
    flash: bool,
    confirmed: bool,
) -> GrowthDecision {
    let stop = |action: &'static str, s: &str| GrowthDecision {
        action,
        next_window: None,
        reason: s.into(),
    };
    if !confirmed && (tokens as f64) < current as f64 * 0.85 {
        return stop("hold", "session below growth occupancy");
    }
    if current >= p.n_ctx_train {
        return stop(
            "compress-default",
            "at native window; compression is the only move",
        );
    }
    if !idle {
        return stop("hold", "server busy; re-grant deferred to idle");
    }
    if let Some(s) = speed.filter(|v| *v < SPEED_FLOOR_TOK_S) {
        return stop("compress-default",&format!("decode {s:.1} tok/s below the ~6 tok/s floor; growth is now an explicit per-session choice"));
    }
    let next = ladder(p.n_ctx_train)
        .into_iter()
        .find(|w| *w > current)
        .unwrap_or(p.n_ctx_train);
    if p.weights_bytes
        .saturating_add(est.ctx_bytes(p, next, flash))
        > b.total()
    {
        return stop(
            "compress-default",
            "next rung exceeds physics; compression instead",
        );
    }
    GrowthDecision {
        action: "grow",
        next_window: Some(next),
        reason: format!("rung {}K -> {}K", current / 1024, next / 1024),
    }
}
pub fn recurrent_spill_blocks(p: &ModelProfile, spill: Option<u64>) -> Vec<usize> {
    let mut ids = p.recurrent_layers.clone();
    ids.sort_unstable();
    ids.dedup();
    let Some(target) = spill else {
        return ids;
    };
    if ids.iter().any(|i| !p.ffn_block_bytes.contains_key(i)) {
        return ids;
    }
    let mut covered = 0u64;
    ids.into_iter()
        .take_while(|i| {
            if covered >= target {
                return false;
            }
            covered = covered.saturating_add(p.ffn_block_bytes[i]);
            true
        })
        .collect()
}
pub fn spill_overrides(p: &ModelProfile, spill: Option<u64>) -> Vec<String> {
    if p.moe {
        return vec!["-ot".into(), r"blk\.\d+\.ffn_.*_exps\.weight=CPU".into()];
    }
    let ids = recurrent_spill_blocks(p, spill);
    if ids.is_empty() {
        return vec![];
    }
    let blocks = ids
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join("|");
    vec![
        "-ot".into(),
        format!(r"blk\.({blocks})\.ffn_.*\.weight=CPU"),
    ]
}
pub fn launch_args(
    p: &ModelProfile,
    d: &WindowDecision,
    flash: bool,
    mtp: bool,
    depth: u32,
    uma: bool,
    prefill: bool,
) -> Vec<String> {
    let mut args = vec!["-c".into(), d.window.to_string()];
    if mtp {
        args.extend([
            "--spec-type".into(),
            "draft-mtp".into(),
            "--spec-draft-n-max".into(),
            depth.to_string(),
            "--backend-sampling".into(),
            "--spec-draft-backend-sampling".into(),
        ]);
    }
    if prefill {
        args.extend(["-b", if mtp { "4096" } else { "2048" }, "-ub", "2048"].map(str::to_owned));
    }
    if flash {
        let kv = if p.kv_q8_ok { "q8_0" } else { "f16" };
        args.extend(["-ctk", kv, "-ctv", kv, "-fa", "on"].map(str::to_owned));
    }
    if d.spilled() && !uma {
        args.extend(spill_overrides(p, Some(d.spill_bytes)));
    }
    args
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    WindowDecision {
        window,
        spill_bytes,
        kv_on_gpu,
        reasons => [],
    }
}

pub const EARLY_COST_CTX_FRACTION: f64 = 0.15;

#[cfg(test)]
mod tests {
    use super::*;
    struct Est;
    impl Estimator for Est {
        fn ctx_bytes(&self, _: &ModelProfile, w: u64, _: bool) -> u64 {
            w
        }
        fn footprint_bytes(&self, p: &ModelProfile, w: u64, _: bool, o: u64) -> u64 {
            p.weights_bytes + w + o
        }
        fn physics_check(
            &self,
            _: &ModelProfile,
            _: HardwareBudget,
            _: u64,
            _: bool,
            _: u64,
        ) -> Result<(), String> {
            Ok(())
        }
    }
    #[test]
    fn memory_rungs_and_occupancy() {
        assert_eq!(ladder(32000), [32000]);
        assert_eq!(ladder(TARGET_WINDOW), [65536, 98304, 147456]);
        let p = ModelProfile {
            n_ctx_train: TARGET_WINDOW,
            n_vocab: 1,
            kv_scale: 1.,
            weights_bytes: 1000,
            window_compute_bytes: 1,
            window_compute_per_token: 0,
            kv_q8_ok: true,
            moe: false,
            recurrent_layers: vec![0, 2],
            ffn_block_bytes: BTreeMap::from([(0, 10), (2, 20)]),
        };
        let b = HardwareBudget {
            usable_vram_bytes: 110000,
            ram_available_bytes: 90000,
        };
        assert_eq!(initial_window(&Est, &p, b, true, 0).unwrap().window, 98304);
        assert_eq!(
            growth_decision(&Est, &p, b, FLOOR, 0, None, true, true, false).action,
            "hold"
        );
        assert_eq!(
            growth_decision(&Est, &p, b, FLOOR, 0, Some(6.), true, true, true).next_window,
            Some(98304)
        );
        assert_eq!(
            growth_decision(&Est, &p, b, FLOOR, 0, Some(5.9), true, true, true).action,
            "compress-default"
        );
        assert_eq!(recurrent_spill_blocks(&p, Some(10)), [0]);
        assert_eq!(
            plan_launch(&Est, &p, b, true, 0, None, false)
                .profile
                .kv_scale,
            1.2
        );
    }
}
