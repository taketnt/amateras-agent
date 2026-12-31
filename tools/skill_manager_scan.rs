use super::skills_guard::Finding;
use std::collections::BTreeMap;
pub fn introduced_findings<'a>(before: &[Finding], after: &'a [Finding]) -> Vec<&'a Finding> {
    let mut counts = BTreeMap::new();
    for f in before {
        *counts.entry(f).or_insert(0usize) += 1
    }
    after
        .iter()
        .filter(|f| match counts.get_mut(*f) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .collect()
}
