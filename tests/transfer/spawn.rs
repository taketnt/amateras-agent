pub use amateras_agent::agent::subagents::registry::{
    Instance, SpawnNode, SpawnTree, MAX_ANCESTOR_HOPS,
};
pub fn node(id: u64, parent: Option<u64>) -> SpawnNode {
    SpawnNode {
        instance: Instance(id),
        parent: parent.map(Instance),
        store: "database".into(),
        session: format!("session-{id}"),
        fallback_route: None,
    }
}
pub fn chain(depth: u64) -> Vec<SpawnNode> {
    (1..=depth)
        .map(|id| node(id, (id > 1).then_some(id - 1)))
        .collect()
}
