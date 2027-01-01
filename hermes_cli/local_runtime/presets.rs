//! Local preset planning only. No engine or model process is started.
use super::{
    bootstrap::staged_in,
    catalog::{AssetFile, Catalog, CatalogEntry},
    context_policy::{self as cp, Estimator, LaunchPlan},
    estimator::{self, HardwareBudget, ModelProfile},
    gguf::{model_id_from_stem, read_gguf_header},
    growth::load_window_overrides,
    hardware::{prompt_cache_bytes, usable_beside_prompt_cache},
    sideload::{atomic_text, Sideload},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};
type Keys = BTreeMap<String, String>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetEntry {
    pub model_id: String,
    pub window: u64,
    pub spilled: bool,
    pub refusal: Option<String>,
    pub keys: Option<Keys>,
}
pub fn args_to_keys(args: &[String]) -> Keys {
    let mut keys = Keys::new();
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let k = match flag.as_str() {
            "-c" => "ctx-size",
            "-b" => "batch-size",
            "-ub" => "ubatch-size",
            "-ctk" => "cache-type-k",
            "-ctv" => "cache-type-v",
            "-fa" => "flash-attn",
            "-ot" => "override-tensor",
            "--spec-type" => "spec-type",
            "--spec-draft-n-max" => "spec-draft-n-max",
            _ => continue,
        };
        if let Some(v) = it.next() {
            keys.insert(k.into(), v.clone());
        }
    }
    keys
}
fn engine_build(tag: &str) -> Option<u64> {
    tag.strip_prefix('b').unwrap_or(tag).parse().ok()
}
fn asset(root: &Path, a: Option<&AssetFile>) -> Option<PathBuf> {
    let file = root.join(a?.local_name());
    file.is_file().then_some(file)
}
fn draft_fits(
    path: &Path,
    p: &ModelProfile,
    plan: &LaunchPlan,
    b: &HardwareBudget,
    window: u64,
) -> bool {
    let Ok(draft) = read_gguf_header(path).and_then(|h| estimator::profile_from_gguf(&h)) else {
        return false;
    };
    let overhead =
        cp::RUNTIME_OVERHEAD_BYTES.saturating_add(cp::ub_logits_bytes(draft.n_vocab, false, true));
    let need = estimator::footprint_bytes(&draft, window, false, overhead);
    let main = p.footprint_bytes(&plan.profile, window, true, plan.overhead_bytes);
    main.saturating_add(need) <= b.usable_vram_bytes.saturating_add(b.ram_available_bytes)
        && p.ctx_bytes(&plan.profile, window, true)
            .saturating_add(plan.overhead_bytes)
            .saturating_add(need)
            <= b.usable_vram_bytes
}
pub struct Planner<'a> {
    pub catalog: &'a Catalog,
    pub files: Sideload<'a>,
    pub budget: &'a HardwareBudget,
    pub live: Option<&'a HardwareBudget>,
    pub engine_tag: Option<&'a str>,
    pub residents: u64,
    pub mtp_capable: BTreeSet<String>,
}
struct Model<'a> {
    p: ModelProfile,
    id: String,
    entry: Option<&'a CatalogEntry>,
    fixed: u64,
    mtp: bool,
    projector: Option<PathBuf>,
    head: Option<PathBuf>,
    draft: Option<PathBuf>,
    sampling: Keys,
    requested: Option<u64>,
}
impl Model<'_> {
    fn plan(
        &self,
        b: &HardwareBudget,
        live: Option<cp::HardwareBudget>,
        req: Option<u64>,
        flash_draft: bool,
    ) -> LaunchPlan {
        let mut base = self.p.policy.clone();
        let mut fixed = self.fixed;
        if flash_draft {
            base.kv_scale = 1.;
            if let Some(e) = self.entry {
                fixed = fixed
                    .saturating_add(e.draft.as_ref().map_or(0, |a| a.size_bytes))
                    .saturating_add(
                        self.p
                            .recurrent_state_bytes
                            .saturating_mul(e.draft_depth.saturating_add(1)),
                    )
                    .saturating_add(512 << 20);
            }
        }
        let mtp = self.mtp && !flash_draft;
        let plan = cp::plan_launch(&self.p, &base, b.policy(), mtp, fixed, req, flash_draft);
        if let Some(now) = live {
            if flash_draft
                && cp::plan_launch(&self.p, &base, now, false, fixed, None, true)
                    .decision
                    .as_ref()
                    .map_or(true, |d| d.spilled())
            {
                return LaunchPlan {
                    decision: Err("draft does not fit live memory".into()),
                    ..plan
                };
            }
            cp::fit_to_free_memory(&self.p, plan, &base, now, mtp, fixed, flash_draft)
        } else {
            plan
        }
    }
    fn dflash(
        &self,
        b: &HardwareBudget,
        live: Option<cp::HardwareBudget>,
        tag: Option<&str>,
        window: u64,
    ) -> Option<LaunchPlan> {
        let e = self.entry?;
        if self.draft.is_none()
            || e.draft_spec_type != "draft-dflash"
            || engine_build(tag?)? < engine_build(&e.draft_min_engine).unwrap_or(0)
        {
            return None;
        }
        let plan = self.plan(b, live, self.requested, true);
        let d = plan.decision.as_ref().ok()?;
        let native = if self.p.n_ctx_train == 0 {
            d.window
        } else {
            self.p.n_ctx_train
        };
        if d.spilled()
            || d.window < self.requested.unwrap_or(0).min(native)
            || d.window < window.min(native / 2)
        {
            return None;
        }
        Some(plan)
    }
    fn footprint(&self, plan: &LaunchPlan, window: u64) -> u64 {
        self.p
            .footprint_bytes(&plan.profile, window, true, plan.overhead_bytes)
    }
}
impl Planner<'_> {
    fn model(&self, path: &Path) -> Option<Model<'_>> {
        let id = model_id_from_stem(path.file_stem()?.to_str()?).to_owned();
        let header = read_gguf_header(path).ok()?;
        let mut p = estimator::as_loaded(&estimator::profile_from_gguf(&header).ok()?, self.budget);
        let entry = self.catalog.entry_for_model(&id);
        let mut sampling = header.sampling_defaults();
        let (projector, head, draft, fixed) = if let Some(e) = entry {
            p = e.as_measured(p);
            let proj = asset(self.files.assets, e.mmproj.as_ref());
            let head = asset(self.files.assets, e.mtp_head.as_ref());
            let mut fixed = e.runtime_overhead();
            if proj.is_some() {
                fixed = fixed.saturating_add(e.mmproj.as_ref()?.size_bytes);
            }
            if head.is_some() {
                fixed = fixed.saturating_add(e.mtp_head.as_ref()?.size_bytes);
            }
            for (k, v) in &e.sampling {
                sampling.entry(k.clone()).or_insert_with(|| v.clone());
            }
            (
                proj,
                head,
                asset(self.files.assets, e.draft.as_ref()),
                fixed,
            )
        } else {
            let mut files = self.files.companions_for(path);
            let fixed = files.values().fold(cp::RUNTIME_OVERHEAD_BYTES, |n, p| {
                n.saturating_add(p.metadata().map_or(0, |m| m.len()))
            });
            (
                files.remove("mmproj"),
                files.remove("mtp_head"),
                None,
                fixed,
            )
        };
        let mtp = head.is_some() || entry.is_some_and(|e| e.mtp);
        let requested = load_window_overrides(self.files.root).get(&id).copied();
        Some(Model {
            p,
            id,
            entry,
            fixed,
            mtp,
            projector,
            head,
            draft,
            sampling,
            requested,
        })
    }
    pub fn preset_for_model(&self, path: &Path, requested: Option<u64>) -> Option<PresetEntry> {
        let mut m = self.model(path)?;
        m.requested = requested.or(m.requested);
        m.mtp |= m.entry.is_none() && self.mtp_capable.contains(&m.id);
        let live = self.live.map(|b| {
            let mut budget = b.policy();
            if b.commit_room_bytes.is_some() {
                budget.usable_vram_bytes = usable_beside_prompt_cache(b, self.residents);
            }
            budget
        });
        let mut plan = m.plan(self.budget, live, m.requested, false);
        let first = match &plan.decision {
            Ok(d) => d,
            Err(e) => {
                return Some(PresetEntry {
                    model_id: m.id,
                    window: 0,
                    spilled: false,
                    refusal: Some(e.clone()),
                    keys: None,
                })
            }
        };
        let draft = if first.spilled() {
            None
        } else {
            m.dflash(self.budget, live, self.engine_tag, first.window)
        };
        let dflash = draft.is_some();
        if let Some(next) = draft {
            plan = next;
        }
        let d = plan.decision.as_ref().ok()?;
        let depth = m
            .entry
            .map_or(3, |e| e.mtp_draft_depth.min(u32::MAX as u64) as u32);
        let mut keys = args_to_keys(&cp::launch_args(
            &m.p.policy,
            d,
            true,
            m.mtp && !dflash,
            depth,
            self.budget.uma,
            plan.prefill,
        ));
        keys.insert("model".into(), path.to_str()?.to_owned());
        if let Some(cache) =
            prompt_cache_bytes(self.live, m.footprint(&plan, d.window), self.residents)
        {
            keys.insert("cache-ram".into(), (cache >> 20).to_string());
        }
        if m.p.lazy_bytes > 0 {
            keys.insert("lazy-mode".into(), "on".into());
        }
        if m.mtp && (m.entry.is_some() || m.head.is_some()) {
            for k in ["backend-sampling", "spec-draft-backend-sampling"] {
                keys.insert(k.into(), "on".into());
            }
        }
        for (k, v) in m.sampling {
            keys.entry(k).or_insert(v);
        }
        if let Some(p) = m.projector {
            keys.insert("mmproj".into(), p.to_str()?.into());
        }
        if !dflash {
            if let Some(p) = m.head {
                keys.insert("model-draft".into(), p.to_str()?.into());
            }
        }
        if let (Some(e), Some(p)) = (m.entry, m.draft) {
            let dspark = d.spilled()
                && e.draft_spec_type == "draft-dspark"
                && draft_fits(&p, &m.p, &plan, self.budget, d.window);
            if dflash || dspark {
                keys.insert("model-draft".into(), p.to_str()?.into());
                keys.insert("spec-type".into(), e.draft_spec_type.clone());
                keys.insert(
                    "spec-draft-n-max".into(),
                    (if dflash { e.draft_depth } else { 3 }).to_string(),
                );
                if dflash {
                    keys.insert("parallel".into(), "1".into());
                }
            }
        }
        Some(PresetEntry {
            model_id: m.id,
            window: d.window,
            spilled: d.spilled(),
            refusal: None,
            keys: Some(keys),
        })
    }
    pub fn resident_footprint(&self, path: &Path, window: u64, drafting: bool) -> Option<u64> {
        let m = self.model(path)?;
        let enabled = drafting
            && m.draft.is_some()
            && m.entry.is_some_and(|e| e.draft_spec_type == "draft-dflash");
        let p = m.plan(self.budget, None, Some(window), enabled);
        Some(m.footprint(&p, window))
    }
    fn launch_footprint(&self, path: &Path) -> Option<u64> {
        let m = self.model(path)?;
        let p = m.plan(self.budget, None, m.requested, false);
        let d = p.decision.as_ref().ok()?;
        let mut price = m.footprint(&p, d.window);
        if !d.spilled() {
            if let Some(extra) = m.dflash(self.budget, None, self.engine_tag, d.window) {
                price = price.max(m.footprint(&extra, extra.decision.as_ref().ok()?.window));
            }
        }
        Some(price)
    }
    pub fn admitted_residency_count(&self, dir: &Path, configured: u64) -> u64 {
        let mut usable = self.budget.usable_vram_bytes;
        if configured <= 1 || usable == 0 {
            return configured;
        }
        let largest = staged_in(dir, true)
            .iter()
            .filter_map(|p| self.launch_footprint(p))
            .max()
            .unwrap_or(0);
        if largest == 0 {
            return configured;
        }
        if let Some(b) = self.live.filter(|b| b.commit_room_bytes.is_some()) {
            usable = usable.min(b.usable_vram_bytes);
        }
        configured.min(usable / largest).max(1)
    }
    pub fn plan_presets(&self, dir: &Path) -> Vec<PresetEntry> {
        staged_in(dir, true)
            .iter()
            .filter_map(|p| self.preset_for_model(p, None))
            .collect()
    }
    pub fn generate_presets(&self, dir: &Path, path: &Path) -> io::Result<Vec<PresetEntry>> {
        let entries = self.plan_presets(dir);
        write_presets(&entries, path)?;
        Ok(entries)
    }
}

const MARKER: &str = "# amateras-decision: ";
pub fn render_presets(entries: &[PresetEntry]) -> io::Result<String> {
    let mut sections = Vec::new();
    let mut seen = BTreeSet::new();
    for e in entries {
        if e.model_id.trim().is_empty()
            || e.model_id.contains(['[', ']'])
            || e.model_id.chars().any(char::is_control)
            || !seen.insert(&e.model_id)
        {
            return Err(io::Error::other("invalid or duplicate preset section"));
        }
        let fact = json!({"model_id":e.model_id,"window":e.window,"spilled":e.spilled,"refusal":e.refusal});
        sections.push(format!("{MARKER}{fact}\n"));
        if let Some(keys) = &e.keys {
            let mut section = format!("[{}]\n", e.model_id);
            for (k, v) in keys {
                if k.is_empty()
                    || !k
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_-.".contains(&c))
                    || v.chars().any(char::is_control)
                {
                    return Err(io::Error::other("invalid preset entry"));
                }
                section.push_str(&format!("{k} = {v}\n"));
            }
            sections.push(section);
        }
    }
    Ok(sections.join("\n"))
}
pub fn write_presets(entries: &[PresetEntry], path: &Path) -> io::Result<()> {
    atomic_text(path, &render_presets(entries)?)
}
fn parse_presets(raw: &str) -> Option<BTreeMap<String, PresetEntry>> {
    let mut entries = BTreeMap::new();
    let mut facts = BTreeMap::new();
    let mut sections = BTreeMap::new();
    let mut current = None;
    for raw_line in raw.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim();
        if let Some(value) = line.strip_prefix(MARKER) {
            let fact: Value = serde_json::from_str(value).ok()?;
            let id = fact["model_id"].as_str()?.to_owned();
            facts.insert(id.clone(), fact["spilled"].as_bool()?);
            if let Some(reason) = fact["refusal"].as_str() {
                entries.insert(
                    id.clone(),
                    PresetEntry {
                        model_id: id,
                        window: fact["window"].as_u64()?,
                        spilled: fact["spilled"].as_bool()?,
                        refusal: Some(reason.into()),
                        keys: None,
                    },
                );
            }
        } else if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        } else if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if sections.insert(section, Keys::new()).is_some() {
                return None;
            }
            current = Some(section);
        } else {
            let (key, v) = line.split_once(['=', ':'])?;
            if sections
                .get_mut(current?)?
                .insert(key.trim().to_lowercase(), v.trim().into())
                .is_some()
            {
                return None;
            }
        }
    }
    for (id, keys) in sections {
        let window = keys
            .get("ctx-size")
            .map(|s| s.parse::<u64>())
            .transpose()
            .ok()?
            .unwrap_or(0);
        let spilled = facts
            .get(id)
            .copied()
            .unwrap_or_else(|| keys.contains_key("override-tensor"));
        entries.insert(
            id.to_owned(),
            PresetEntry {
                model_id: id.to_owned(),
                window,
                spilled,
                refusal: None,
                keys: Some(keys),
            },
        );
    }
    Some(entries)
}
pub fn read_preset_decisions(path: &Path) -> BTreeMap<String, PresetEntry> {
    if path.is_symlink() {
        return BTreeMap::new();
    }
    fs::read_to_string(path)
        .ok()
        .and_then(|s| parse_presets(&s))
        .unwrap_or_default()
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Companions {
        mmproj: Option<std::path::PathBuf> => null,
        mtp_head: Option<std::path::PathBuf> => null,
        nbytes: i64 => 0,
    }
}

pub const DRAFT_CONTEXT_BYTES: usize = 512 << 20;

crate::native::inputs::required! {
    Fact {
        model_id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Fact {
        refusal,
    }
    Found {
        mmproj,
        mtp_head,
    }
}

crate::native::inputs::assign! {
    Keys {
        set_backend_sampling ["backend-sampling"] => "on",
        set_cache_ram ["cache-ram"],
        set_lazy_mode ["lazy-mode"] => "on",
        set_mmproj ["mmproj"],
        set_model ["model"],
        set_model_draft ["model-draft"],
        set_parallel ["parallel"] => "1",
        set_spec_draft_backend_sampling ["spec-draft-backend-sampling"] => "on",
        set_spec_draft_n_max ["spec-draft-n-max"],
        set_spec_type ["spec-type"],
    }
}

crate::native::inputs::checks! {
    Fact {
        has_refusal ["refusal"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decision_roundtrip_and_injection_guard() {
        let mut e = PresetEntry {
            model_id: "ok".into(),
            window: 4096,
            spilled: true,
            refusal: None,
            keys: Some(args_to_keys(
                &["-c", "4096", "--unknown", "-fa", "on"].map(String::from),
            )),
        };
        let denied = PresetEntry {
            model_id: "large".into(),
            window: 0,
            spilled: false,
            refusal: Some("not enough memory".into()),
            keys: None,
        };
        let data = render_presets(&[e.clone(), denied.clone()]).unwrap();
        let out = parse_presets(&data).unwrap();
        assert_eq!(out["ok"], e);
        assert_eq!(out["large"], denied);
        e.model_id = "bad]\n[other".into();
        assert!(render_presets(&[e]).is_err());
    }
}
