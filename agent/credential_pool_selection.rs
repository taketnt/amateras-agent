use super::credential_pool::{entries::Entry, providers::serves};
#[derive(Clone, Copy, Default)]
pub enum Strategy {
    #[default]
    FillFirst,
    RoundRobin,
    LeastUsed,
    Random,
}
pub fn eligible(e: &Entry, endpoint: &str, model: &str, now: f64, sole: bool) -> bool {
    e.ready
        && !e.dead
        && serves(&e.endpoint, endpoint)
        && e.exhausted_until(sole).is_none_or(|until| now >= until)
        && e.models.until(model, now).is_none()
}
pub fn choose(
    indices: &[usize],
    entries: &[Entry],
    strategy: Strategy,
    cursor: usize,
    random: usize,
) -> Option<usize> {
    if indices.is_empty() {
        return None;
    }
    match strategy {
        Strategy::FillFirst => indices.first().copied(),
        Strategy::RoundRobin => indices
            .iter()
            .copied()
            .find(|&i| i >= cursor)
            .or_else(|| indices.first().copied()),
        Strategy::LeastUsed => indices.iter().copied().min_by_key(|&i| entries[i].count),
        Strategy::Random => Some(indices[random % indices.len()]),
    }
}
