//! Curated, versioned model metadata. No remote source is selected by this module.
use super::{
    context_policy as cp,
    estimator::{self, HardwareBudget, LayerKind, ModelProfile},
    gguf::model_id_from_stem,
    hf_browse::safe_relative,
};
use crate::amateras_platform::host::products::is_nvidia_n1x_pci_id;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
pub const PLEASANT_FLOOR_TOK_S: f64 = 20.;
pub const SCHEMA_VERSION: u64 = 4;
#[derive(Clone, Debug)]
pub struct AssetFile {
    pub path: String,
    pub size_bytes: u64,
    pub local: Option<String>,
    pub repo: Option<String>,
    pub revision: String,
}
impl AssetFile {
    pub fn local_name(&self) -> &str {
        self.local
            .as_deref()
            .unwrap_or_else(|| self.path.rsplit('/').next().unwrap_or_default())
    }
}
#[derive(Clone, Debug)]
pub struct QuantVariant {
    pub quant: String,
    pub files: Vec<AssetFile>,
    pub validated: bool,
    pub lazy_bytes: u64,
}
impl QuantVariant {
    pub fn model_id(&self) -> &str {
        let name = self
            .files
            .first()
            .and_then(|f| f.path.rsplit('/').next())
            .unwrap_or_default();
        model_id_from_stem(name.strip_suffix(".gguf").unwrap_or(name))
    }
    pub fn size_bytes(&self) -> u64 {
        self.files
            .iter()
            .fold(0u64, |n, f| n.saturating_add(f.size_bytes))
    }
    pub fn weights_bytes(&self) -> u64 {
        self.size_bytes().saturating_sub(self.lazy_bytes)
    }
}
#[derive(Clone, Debug)]
pub struct CatalogEntry {
    pub n_ctx_train: u64,
    pub full_layers: u64,
    pub recurrent_layers: u64,
    pub per_layer_f16: u64,
    pub swa_layers: u64,
    pub swa_window: u64,
    pub n_vocab: u64,
    pub window_compute_bytes: u64,
    pub runtime_overhead_bytes: u64,
    pub quality: u64,
    pub mtp_draft_depth: u64,
    pub draft_depth: u64,
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub repo: String,
    pub architecture: String,
    pub draft_spec_type: String,
    pub min_engine: String,
    pub draft_min_engine: String,
    pub variants: Vec<QuantVariant>,
    pub moe: bool,
    pub mtp: bool,
    pub recommend: bool,
    pub decode_fraction: f64,
    pub mmproj: Option<AssetFile>,
    pub draft: Option<AssetFile>,
    pub mtp_head: Option<AssetFile>,
    pub sampling: BTreeMap<String, String>,
    pub reasoning_efforts: Vec<String>,
    pub reasoning_effort_overrides: BTreeMap<String, String>,
}
impl CatalogEntry {
    pub fn mtp_capable(&self) -> bool {
        self.mtp || self.mtp_head.is_some()
    }
    pub fn companion_bytes(&self) -> u64 {
        self.mmproj
            .iter()
            .chain(self.mtp_head.iter())
            .fold(0u64, |n, a| n.saturating_add(a.size_bytes))
    }
    pub fn runtime_overhead(&self) -> u64 {
        if self.runtime_overhead_bytes == 0 {
            cp::RUNTIME_OVERHEAD_BYTES
        } else {
            self.runtime_overhead_bytes
        }
    }
    #[allow(clippy::field_reassign_with_default)]
    pub fn profile(&self, v: &QuantVariant) -> ModelProfile {
        let mut p = ModelProfile::default();
        p.name = v.model_id().into();
        p.lazy_bytes = v.lazy_bytes;
        p.architecture = self.architecture.clone();
        p.swa_window = self.swa_window;
        p.measured_window_compute = self.window_compute_bytes;
        for (kind, count, cost) in [
            (LayerKind::Full, self.full_layers, self.per_layer_f16),
            (LayerKind::Swa, self.swa_layers, self.per_layer_f16),
            (LayerKind::Recurrent, self.recurrent_layers, 0),
        ] {
            p.layers
                .extend(vec![(kind, cost); count.min(65536) as usize]);
        }
        p.policy.n_ctx_train = self.n_ctx_train;
        p.policy.n_vocab = self.n_vocab;
        p.policy.weights_bytes = v.weights_bytes();
        p.policy.kv_scale = if self.mtp_capable() { 1.2 } else { 1. };
        p.policy.moe = self.moe;
        p.policy.window_compute_bytes = self.window_compute_bytes;
        p.policy.recurrent_layers =
            (self.full_layers.saturating_add(self.swa_layers) as usize..p.layers.len()).collect();
        p
    }
    pub fn as_measured(&self, mut p: ModelProfile) -> ModelProfile {
        if self.window_compute_bytes != 0 || self.runtime_overhead_bytes != 0 {
            for (kind, cost) in &mut p.layers {
                if matches!(kind, LayerKind::Full) {
                    *cost = self.per_layer_f16;
                }
            }
            p.measured_window_compute = self.window_compute_bytes;
            if self.window_compute_bytes > 0 {
                p.policy.window_compute_bytes = self.window_compute_bytes;
            }
        }
        p
    }
    pub fn launch_plan(&self, v: &QuantVariant, b: &HardwareBudget) -> cp::LaunchPlan {
        let p = estimator::as_loaded(&self.profile(v), b);
        cp::plan_launch(
            &p,
            &p.policy,
            b.policy(),
            self.mtp_capable(),
            self.runtime_overhead()
                .saturating_add(self.companion_bytes()),
            None,
            false,
        )
    }
    pub fn download_files<'a>(&'a self, v: &'a QuantVariant) -> Vec<&'a AssetFile> {
        v.files
            .iter()
            .chain(&self.mmproj)
            .chain(&self.draft)
            .chain(&self.mtp_head)
            .collect()
    }
    pub fn download_bytes(&self, v: &QuantVariant) -> u64 {
        self.download_files(v)
            .iter()
            .fold(0u64, |n, a| n.saturating_add(a.size_bytes))
    }
    pub fn install_files<'a>(&'a self, v: &'a QuantVariant) -> Vec<&'a AssetFile> {
        v.files
            .iter()
            .chain(&self.mmproj)
            .chain(&self.mtp_head)
            .collect()
    }
}
pub struct VariantChoice<'a> {
    pub variant: &'a QuantVariant,
    pub zero_spill: bool,
    pub reason_key: &'static str,
}
pub fn select_variant<'a>(
    entry: &'a CatalogEntry,
    b: &HardwareBudget,
) -> Option<VariantChoice<'a>> {
    let variant = entry.variants.last()?;
    let d = entry.launch_plan(variant, b).decision.ok()?;
    let native = if entry.n_ctx_train == 0 {
        cp::FLOOR
    } else {
        entry.n_ctx_train
    };
    let reason_key = if d.spilled() {
        "smallest-fits-spilled"
    } else if d.window >= cp::TARGET_WINDOW.min(native) {
        "best-large-window"
    } else {
        "best-fits"
    };
    Some(VariantChoice {
        variant,
        zero_spill: !d.spilled(),
        reason_key,
    })
}
fn spark(b: &HardwareBudget, backend: &str) -> bool {
    b.platform == "win32"
        && matches!(backend, "auto" | "cuda")
        && b.gpu_pci_id.map_or_else(
            || b.gpu_name.split(" (").next() == Some("NVIDIA RTX Spark N1X"),
            is_nvidia_n1x_pci_id,
        )
}
pub fn predicted_decode_tok_s(
    e: &CatalogEntry,
    v: &QuantVariant,
    b: &HardwareBudget,
    spilled: bool,
    backend: &str,
) -> f64 {
    if !spilled
        && b.uma
        && e.mtp
        && spark(b, backend)
        && e.id == "qwen3.8-27b"
        && v.quant == "UD-Q4_K_M"
        && e.mtp_draft_depth == 2
    {
        return 21.9;
    }
    let bandwidth = if spilled {
        80.
    } else if b.cpu_engine {
        105.
    } else if b.uma {
        210.
    } else {
        1000.
    };
    bandwidth * 1e9 / (v.size_bytes() as f64 * e.decode_fraction).max(1.)
}
pub fn recommended_entry<'a>(
    entries: &'a [CatalogEntry],
    b: &HardwareBudget,
    backend: &str,
) -> Option<(&'a CatalogEntry, &'static str)> {
    let resident: Vec<_> = entries
        .iter()
        .filter(|e| e.recommend)
        .filter_map(|e| {
            let c = select_variant(e, b)?;
            c.zero_spill.then_some((e, c.variant))
        })
        .collect();
    if spark(b, backend) {
        for id in ["qwen4-35b-a3b", "qwen3.8-27b", "inkling-2-mini"] {
            if let Some(&(e, _)) = resident.iter().find(|(e, _)| e.id == id) {
                return Some((e, "product-default"));
            }
        }
    }
    let &(pick, _) = resident
        .iter()
        .rev()
        .filter(|(e, v)| predicted_decode_tok_s(e, v, b, false, backend) >= PLEASANT_FLOOR_TOK_S)
        .max_by_key(|(e, v)| (e.quality, std::cmp::Reverse(v.size_bytes())))?;
    Some((
        pick,
        if resident.iter().any(|(e, _)| e.quality > pick.quality) {
            "speed-gated-quality"
        } else {
            "best-quality-resident"
        },
    ))
}
fn required(v: &Value, key: &str) -> Result<String, String> {
    v[key]
        .as_str()
        .map(String::from)
        .ok_or_else(|| format!("missing catalog field {key}"))
}
fn number(v: &Value, key: &str) -> Result<u64, String> {
    v[key]
        .as_u64()
        .or_else(|| v[key].as_str()?.parse().ok())
        .ok_or_else(|| format!("invalid catalog number {key}"))
}
fn valid_repo(s: &str) -> bool {
    safe_relative(s) && !s.to_ascii_lowercase().starts_with("nousresearch/")
}
fn asset(x: &Value) -> Result<AssetFile, String> {
    let a = AssetFile {
        path: required(x, "path")?,
        size_bytes: number(x, "size_bytes")?,
        local: x["local"].as_str().map(String::from),
        repo: x["repo"].as_str().map(String::from),
        revision: x["revision"].as_str().unwrap_or("main").into(),
    };
    if !safe_relative(&a.path)
        || !safe_relative(a.local_name())
        || !safe_relative(&a.revision)
        || a.repo.as_deref().is_some_and(|s| !valid_repo(s))
    {
        return Err("invalid asset location".into());
    }
    Ok(a)
}
fn map(v: &Value) -> Result<BTreeMap<String, String>, String> {
    if v.is_null() {
        return Ok(BTreeMap::new());
    }
    v.as_object()
        .ok_or("invalid settings")?
        .iter()
        .map(|(k, v)| {
            if !v.is_string() && !v.is_number() && !v.is_boolean() {
                return Err("invalid setting value".into());
            }
            Ok((
                k.clone(),
                v.as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| v.to_string()),
            ))
        })
        .collect()
}
pub fn load_catalog(doc: &Value) -> Result<Vec<CatalogEntry>, String> {
    if number(doc, "schema_version")? != SCHEMA_VERSION {
        return Err("incompatible catalog schema".into());
    }
    let mut out = Vec::new();
    for m in doc["models"].as_array().ok_or("expected models")? {
        let repo = required(m, "repo")?;
        if !valid_repo(&repo) {
            return Err("invalid or excluded model repository".into());
        }
        let mut variants = Vec::new();
        for v in m["variants"].as_array().ok_or("missing variants")? {
            let files = v["files"]
                .as_array()
                .ok_or("missing files")?
                .iter()
                .map(asset)
                .collect::<Result<Vec<_>, _>>()?;
            let variant = QuantVariant {
                quant: required(v, "quant")?,
                validated: v["validated"] == true,
                files,
                lazy_bytes: v["lazy_bytes"].as_u64().unwrap_or_default(),
            };
            if variant.files.is_empty() || variant.lazy_bytes > variant.size_bytes() {
                return Err("invalid variant".into());
            }
            variants.push(variant);
        }
        if variants.is_empty() {
            return Err("no variants supplied".into());
        }
        let extra = |key: &str| m.get(key).filter(|v| !v.is_null()).map(asset).transpose();
        let e = CatalogEntry {
            n_ctx_train: number(m, "n_ctx_train")?,
            full_layers: number(m, "full_layers")?,
            recurrent_layers: number(m, "recurrent_layers")?,
            per_layer_f16: number(m, "per_layer_f16")?,
            swa_layers: m
                .get("swa_layers")
                .map(|_| number(m, "swa_layers"))
                .transpose()?
                .unwrap_or(0),
            swa_window: m
                .get("swa_window")
                .map(|_| number(m, "swa_window"))
                .transpose()?
                .unwrap_or(0),
            n_vocab: m
                .get("n_vocab")
                .map(|_| number(m, "n_vocab"))
                .transpose()?
                .unwrap_or(0),
            window_compute_bytes: m
                .get("window_compute_bytes")
                .map(|_| number(m, "window_compute_bytes"))
                .transpose()?
                .unwrap_or(0),
            runtime_overhead_bytes: m
                .get("runtime_overhead_bytes")
                .map(|_| number(m, "runtime_overhead_bytes"))
                .transpose()?
                .unwrap_or(0),
            quality: m
                .get("quality")
                .map(|_| number(m, "quality"))
                .transpose()?
                .unwrap_or(0),
            mtp_draft_depth: m
                .get("mtp_draft_depth")
                .map(|_| number(m, "mtp_draft_depth"))
                .transpose()?
                .unwrap_or(3),
            draft_depth: m
                .get("draft_depth")
                .map(|_| number(m, "draft_depth"))
                .transpose()?
                .unwrap_or(3),
            id: required(m, "id")?,
            display_name: required(m, "display_name")?,
            description: required(m, "description")?,
            repo,
            architecture: m["architecture"].as_str().unwrap_or("").into(),
            draft_spec_type: m["draft_spec_type"]
                .as_str()
                .unwrap_or("draft-dspark")
                .into(),
            min_engine: m["min_engine"].as_str().unwrap_or("").into(),
            draft_min_engine: m["draft_min_engine"].as_str().unwrap_or("").into(),
            variants,
            moe: m["moe"] == true,
            mtp: m["mtp"] == true,
            recommend: m["recommend"].as_bool().unwrap_or(true),
            decode_fraction: m["decode_fraction"].as_f64().unwrap_or(1.0),
            mmproj: extra("mmproj")?,
            draft: extra("draft")?,
            mtp_head: extra("mtp_head")?,
            sampling: map(&m["sampling"])?,
            reasoning_effort_overrides: map(&m["reasoning_effort_overrides"])?,
            reasoning_efforts: m["reasoning_efforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect(),
        };
        if e.full_layers
            .saturating_add(e.recurrent_layers)
            .saturating_add(e.swa_layers)
            > 65536
            || e.decode_fraction <= 0.
        {
            return Err("invalid model profile".into());
        }
        out.push(e);
    }
    Ok(out)
}
pub fn packaged_catalog() -> Result<Vec<CatalogEntry>, String> {
    let s = include_str!("catalog.json").trim_start_matches('\u{feff}');
    load_catalog(&serde_json::from_str(s).map_err(|e| e.to_string())?)
}
#[derive(Default)]
pub struct Catalog {
    pub entries: Vec<CatalogEntry>,
    last_attempt: Option<Instant>,
}
impl Catalog {
    pub fn packaged() -> Result<Self, String> {
        Ok(Self {
            entries: packaged_catalog()?,
            last_attempt: None,
        })
    }
    pub fn catalog_by_id(&self) -> BTreeMap<&str, &CatalogEntry> {
        self.entries.iter().map(|e| (e.id.as_str(), e)).collect()
    }
    pub fn find_entry_for_model(&self, id: &str) -> Option<(&CatalogEntry, &QuantVariant)> {
        self.entries.iter().find_map(|e| {
            e.variants
                .iter()
                .find(|v| v.model_id() == id)
                .map(|v| (e, v))
        })
    }
    pub fn entry_for_model(&self, id: &str) -> Option<&CatalogEntry> {
        self.find_entry_for_model(id).map(|(e, _)| e)
    }
    /// The authorized caller supplies trusted catalog data. No default remote or background thread.
    pub fn refresh_catalog(
        &mut self,
        force: bool,
        fetch: impl FnOnce(Duration) -> Result<Value, String>,
    ) -> bool {
        if !force
            && self
                .last_attempt
                .is_some_and(|t| t.elapsed() < Duration::from_secs(21600))
        {
            return false;
        }
        self.last_attempt = Some(Instant::now());
        let Ok(entries) = fetch(Duration::from_secs(10)).and_then(|v| load_catalog(&v)) else {
            return false;
        };
        self.entries = entries;
        true
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    AssetFile {
        path,
        size_bytes,
        local => null,
        repo => null,
        revision => "main",
    }
}

pub const DISCRETE_BANDWIDTH_GB_S: f64 = 1000.0;
pub const UMA_BANDWIDTH_GB_S: f64 = 210.0;
pub const CPU_BANDWIDTH_GB_S: f64 = 105.0;
pub const HOST_BANDWIDTH_GB_S: f64 = 80.0;
pub const REFRESH_TTL_S: usize = 6 * 3600;

crate::native::inputs::required! {
    Doc {
        models,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packaged_and_refresh() {
        let mut c = Catalog::packaged().unwrap();
        let first = &c.entries[0];
        let v = &first.variants[0];
        assert_eq!(c.entry_for_model(v.model_id()).unwrap().id, first.id);
        assert!(first.download_bytes(v) >= v.size_bytes());
        assert!(!c.refresh_catalog(false, |_| Ok(serde_json::json!({"schema_version":3}))));
        assert!(!c.refresh_catalog(false, |_| panic!()));
        assert!(!c.entries.is_empty());
    }
}
