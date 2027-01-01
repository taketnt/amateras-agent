//! Model memory estimates, including capped sliding attention and recurrent state.
use super::{context_policy as policy, gguf::GGUFHeader};
use std::{
    io,
    ops::{Deref, DerefMut},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayerKind {
    Full,
    Swa,
    Recurrent,
}
#[derive(Clone, Debug)]
pub struct ModelProfile {
    pub policy: policy::ModelProfile,
    pub name: String,
    pub embd_table_bytes: u64,
    pub layers: Vec<(LayerKind, u64)>,
    pub swa_window: u64,
    pub architecture: String,
    pub lazy_bytes: u64,
    pub measured_window_compute: u64,
    pub recurrent_state_bytes: u64,
}
impl Default for ModelProfile {
    fn default() -> Self {
        Self {
            policy: policy::ModelProfile {
                n_ctx_train: 0,
                n_vocab: 0,
                kv_scale: 1.,
                weights_bytes: 0,
                window_compute_bytes: 0,
                window_compute_per_token: 0,
                kv_q8_ok: true,
                moe: false,
                recurrent_layers: vec![],
                ffn_block_bytes: Default::default(),
            },
            name: String::new(),
            embd_table_bytes: 0,
            layers: vec![],
            swa_window: 0,
            architecture: String::new(),
            lazy_bytes: 0,
            measured_window_compute: 0,
            recurrent_state_bytes: 0,
        }
    }
}
impl Deref for ModelProfile {
    type Target = policy::ModelProfile;
    fn deref(&self) -> &Self::Target {
        &self.policy
    }
}
impl DerefMut for ModelProfile {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.policy
    }
}
impl ModelProfile {
    pub fn window_compute_bytes(&self) -> u64 {
        if self.measured_window_compute != 0 {
            self.measured_window_compute
        } else if self.architecture == "qwen4exp" {
            46
        } else {
            0
        }
    }
    pub fn per_token_kv_f16(&self) -> u64 {
        self.layers
            .iter()
            .filter(|(k, _)| *k != LayerKind::Recurrent)
            .fold(0u64, |n, (_, b)| n.saturating_add(*b))
    }
    pub fn recurrent_layer_count(&self) -> usize {
        self.layers
            .iter()
            .filter(|(k, _)| *k == LayerKind::Recurrent)
            .count()
    }
    pub fn refresh_policy(&mut self) {
        self.policy.window_compute_bytes = self.window_compute_bytes();
        self.policy.recurrent_layers = self
            .layers
            .iter()
            .enumerate()
            .filter_map(|(i, (k, _))| (*k == LayerKind::Recurrent).then_some(i))
            .collect();
    }
}
#[derive(Clone, Debug)]
pub struct HardwareBudget {
    pub usable_vram_bytes: u64,
    pub total_device_bytes: u64,
    pub ram_available_bytes: u64,
    pub uma: bool,
    pub gpu_name: String,
    pub platform: String,
    pub gpu_pci_id: Option<u32>,
    pub lazy_reads: bool,
    pub cpu_engine: bool,
    pub commit_room_bytes: Option<u64>,
}
impl Default for HardwareBudget {
    fn default() -> Self {
        Self {
            usable_vram_bytes: 0,
            total_device_bytes: 0,
            ram_available_bytes: 0,
            uma: false,
            gpu_name: String::new(),
            platform: String::new(),
            gpu_pci_id: None,
            lazy_reads: true,
            cpu_engine: false,
            commit_room_bytes: None,
        }
    }
}
impl HardwareBudget {
    pub fn policy(&self) -> policy::HardwareBudget {
        policy::HardwareBudget {
            usable_vram_bytes: self.usable_vram_bytes,
            ram_available_bytes: self.ram_available_bytes,
        }
    }
}
pub fn as_loaded(p: &ModelProfile, b: &HardwareBudget) -> ModelProfile {
    let mut result = p.clone();
    if !b.lazy_reads {
        result.policy.weights_bytes = result.weights_bytes.saturating_add(result.lazy_bytes);
        result.lazy_bytes = 0;
    }
    result.refresh_policy();
    result
}
pub fn profile_from_gguf(h: &GGUFHeader) -> io::Result<ModelProfile> {
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "inconsistent model dimensions");
    let heads = h.head_counts_kv()?;
    let (dk, dv) = (h.head_dim_k(), h.head_dim_v());
    let swk = if h.key_length_swa() == 0 {
        dk
    } else {
        h.key_length_swa()
    };
    let swv = if h.value_length_swa() == 0 {
        dv
    } else {
        h.value_length_swa()
    };
    let mut pattern = h.sliding_window_pattern();
    let period = h.sliding_window_pattern_period();
    if pattern.is_none() && period > 0 {
        let first = matches!(
            h.architecture(),
            "cohere2moe" | "modern-bert" | "smallthinker" | "laguna"
        );
        pattern = Some(
            (0..h.n_layer())
                .map(|i| {
                    if first {
                        i % period != 0
                    } else {
                        i % period < period - 1
                    }
                })
                .collect(),
        );
    }
    let pattern = pattern.filter(|a| h.sliding_window() > 0 && a.len() == heads.len());
    let fraction = if h.sliding_window() == 0 {
        0.
    } else {
        match h.architecture() {
            "gemma3" => 5.0 / 6.0,
            "gemma2" => 0.5,
            _ => 0.,
        }
    };
    let n_swa =
        (heads.iter().filter(|n| **n > 0).count() as f64 * fraction).round_ties_even() as usize;
    let mut layers = Vec::new();
    let mut seen = 0usize;
    for (i, n) in heads.into_iter().enumerate() {
        if n == 0 {
            layers.push((LayerKind::Recurrent, 0));
            continue;
        }
        let swa = pattern.as_ref().map_or(seen < n_swa, |p| p[i]);
        let (k, v, kind) = if swa {
            (swk, swv, LayerKind::Swa)
        } else {
            (dk, dv, LayerKind::Full)
        };
        let bytes = k
            .checked_add(v)
            .and_then(|d| d.checked_mul(n))
            .and_then(|b| b.checked_mul(2))
            .ok_or_else(invalid)?;
        layers.push((kind, bytes));
        seen += 1;
    }
    for i in h.looped_blocks()? {
        let layer = layers.get(i).copied().ok_or_else(invalid)?;
        layers.push(layer);
    }
    let mut p = ModelProfile {
        name: h.path.to_string_lossy().into_owned(),
        embd_table_bytes: h.embd_table_bytes,
        layers,
        swa_window: h.sliding_window(),
        architecture: h.architecture().to_owned(),
        lazy_bytes: h.lazy_bytes(),
        recurrent_state_bytes: h.recurrent_state_bytes(),
        ..Default::default()
    };
    p.n_ctx_train = h.n_ctx_train();
    p.n_vocab = h.n_vocab();
    p.moe = h.expert_count() > 0;
    p.weights_bytes = h
        .tensor_bytes
        .checked_sub(p.lazy_bytes)
        .ok_or_else(invalid)?;
    p.ffn_block_bytes = h.ffn_block_bytes.clone();
    p.kv_q8_ok = [dk, dv, swk, swv].iter().all(|d| *d > 0 && *d % 32 == 0);
    p.refresh_policy();
    Ok(p)
}
pub fn kv_dtype_factor(flash_attention: bool, kv_q8_ok: bool) -> f64 {
    if flash_attention && kv_q8_ok {
        34. / 64.
    } else {
        1.
    }
}
fn priced(model: &ModelProfile, p: &policy::ModelProfile, window: u64, flash: bool) -> u64 {
    if !p.kv_scale.is_finite() || p.kv_scale < 0. {
        return u64::MAX;
    }
    let factor = kv_dtype_factor(flash, p.kv_q8_ok);
    let mut total = 0.;
    for &(kind, bytes) in &model.layers {
        total += match kind {
            LayerKind::Recurrent => (4u64 << 20) as f64,
            LayerKind::Swa => bytes as f64 * factor * window.min(model.swa_window) as f64,
            LayerKind::Full => bytes as f64 * factor * window as f64,
        };
    }
    ((total * p.kv_scale) as u64).saturating_add(p.window_compute_per_token.saturating_mul(window))
}
pub fn ctx_bytes(model: &ModelProfile, window: u64, flash: bool) -> u64 {
    priced(model, model, window, flash)
}
pub fn footprint_bytes(model: &ModelProfile, window: u64, flash: bool, overhead: u64) -> u64 {
    policy::Estimator::footprint_bytes(model, model, window, flash, overhead)
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicsRefusal {
    pub needed_bytes: u64,
    pub available_bytes: u64,
    pub message: String,
}
fn refusal(
    model: &ModelProfile,
    p: &policy::ModelProfile,
    b: policy::HardwareBudget,
    floor: u64,
    flash: bool,
    overhead: u64,
) -> Option<PhysicsRefusal> {
    let window = if p.n_ctx_train == 0 {
        floor
    } else {
        floor.min(p.n_ctx_train)
    };
    let needed = policy::Estimator::footprint_bytes(model, p, window, flash, overhead);
    let available = b.usable_vram_bytes.saturating_add(b.ram_available_bytes);
    let gib = (1u64 << 30) as f64;
    (needed>available).then(||PhysicsRefusal{needed_bytes:needed,available_bytes:available,message:format!(
        "{}: needs ~{:.1} GiB at the {}K floor but only ~{:.1} GiB of VRAM+RAM are available — try a smaller model or a supported smaller quant",
        model.name,needed as f64/gib,floor/1024,available as f64/gib)})
}
pub fn physics_check(
    model: &ModelProfile,
    b: &HardwareBudget,
    floor: u64,
    flash: bool,
    overhead: u64,
) -> Option<PhysicsRefusal> {
    refusal(model, model, b.policy(), floor, flash, overhead)
}
impl policy::Estimator for ModelProfile {
    fn ctx_bytes(&self, p: &policy::ModelProfile, w: u64, flash: bool) -> u64 {
        priced(self, p, w, flash)
    }
    fn footprint_bytes(&self, p: &policy::ModelProfile, w: u64, flash: bool, overhead: u64) -> u64 {
        p.weights_bytes
            .saturating_add(priced(self, p, w, flash))
            .saturating_add(overhead)
    }
    fn physics_check(
        &self,
        p: &policy::ModelProfile,
        b: policy::HardwareBudget,
        w: u64,
        flash: bool,
        overhead: u64,
    ) -> Result<(), String> {
        refusal(self, p, b, w, flash, overhead).map_or(Ok(()), |e| Err(e.message))
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    HardwareBudget {
        usable_vram_bytes,
        total_device_bytes,
        ram_available_bytes,
        uma => false,
        gpu_name => "",
        platform => "",
        gpu_pci_id => null,
        lazy_reads => true,
        cpu_engine => false,
        commit_room_bytes => null,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    PhysicsRefusal {
        needed_bytes,
        available_bytes,
        message,
    }
}

crate::native::records::labels! {
    LayerKind {
        Full => "full",
        Swa => "swa",
        Recurrent => "recurrent",
    }
}

pub const F16_BYTES_PER_ELEM: f64 = 2.0;
pub const RECURRENT_STATE_PER_LAYER: usize = 4 << 20;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sliding_and_recurrent_layers() {
        let h=GGUFHeader{metadata:serde_json::from_value(serde_json::json!({"general.architecture":"demo","demo.block_count":3,
            "demo.attention.head_count_kv":[1,0,2],"demo.attention.key_length":32,"demo.attention.sliding_window":8,
            "demo.attention.sliding_window_pattern":3,"demo.loop.start":2,"demo.loop.end":3,"demo.loop.count":2})).unwrap(),..Default::default()};
        let p = profile_from_gguf(&h).unwrap();
        assert_eq!(p.recurrent_layers, vec![1]);
        assert_eq!(p.per_token_kv_f16(), 640);
        assert_eq!(ctx_bytes(&p, 16, true), (4 << 20) + 68 * 8 + 2 * 136 * 16);
        let b = HardwareBudget {
            usable_vram_bytes: 1 << 30,
            ..Default::default()
        };
        assert!(policy::initial_window(&p, &p, b.policy(), true, 0).is_ok());
    }
    #[test]
    fn lazy_weights_and_floor() {
        let mut p = ModelProfile {
            lazy_bytes: 10,
            ..Default::default()
        };
        p.weights_bytes = 20;
        let b = HardwareBudget {
            lazy_reads: false,
            usable_vram_bytes: 29,
            ..Default::default()
        };
        let loaded = as_loaded(&p, &b);
        assert_eq!(loaded.weights_bytes, 30);
        assert_eq!(
            physics_check(&loaded, &b, 10, false, 0)
                .unwrap()
                .needed_bytes,
            30
        );
    }
}
