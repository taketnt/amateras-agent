pub fn declared_deadline_floor(declared: Option<f64>) -> Option<f64> {
    declared.map(|d| d + 5.0)
}
pub fn deadline_with_floor(generic: Option<f64>, floor: Option<f64>) -> Option<f64> {
    match (generic, floor) {
        (Some(g), Some(f)) => Some(g.max(f)),
        _ => generic,
    }
}
pub fn batch_deadline(
    generic: Option<f64>,
    parsed_floors: impl IntoIterator<Item = Option<f64>>,
) -> Option<f64> {
    parsed_floors.into_iter().fold(generic, |g, f| {
        deadline_with_floor(g, declared_deadline_floor(f))
    })
}
