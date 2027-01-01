use amateras_agent::{
    hermes_cli::web_routers::skills::{HubCatalog, HubSkill, HubSource, HubTrust},
    tools::skills_hub_models::{Files, SkillMeta},
};
pub fn skill(source: &str, id: &str) -> HubSkill {
    HubSkill {
        meta: SkillMeta {
            name: "Demo".into(),
            source: source.into(),
            identifier: id.into(),
            description: "Sample library".into(),
            tags: vec!["writing".into()],
        },
        repo: Some("owner/tools".into()),
        trust: HubTrust::Community,
        files: Some(Files::from([("SKILL.md".into(), b"Instructions".to_vec())])),
    }
}
pub fn source(id: &str) -> HubSource {
    HubSource {
        id: id.into(),
        available: true,
        entries: vec![skill(id, &format!("{id}/demo"))],
        ..Default::default()
    }
}
pub fn catalog(ids: &[&str]) -> HubCatalog {
    HubCatalog {
        sources: ids.iter().map(|id| source(id)).collect(),
        ..Default::default()
    }
}
