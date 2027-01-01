use std::collections::HashMap;
/// Iterative longest common contiguous blocks with SequenceMatcher's popular-item rule.
pub(crate) fn ratio(a: &[char], b: &[char]) -> f64 {
    let mut index = HashMap::<char, Vec<usize>>::new();
    for (i, &c) in b.iter().enumerate() {
        index.entry(c).or_default().push(i);
    }
    if b.len() >= 200 {
        index.retain(|_, p| p.len() <= 1 + b.len() / 100);
    }
    let mut todo = vec![(0, a.len(), 0, b.len())];
    let mut total = 0;
    while let Some((lo, hi, left, right)) = todo.pop() {
        let (mut x, mut y, mut n) = (lo, left, 0);
        let mut prev = HashMap::<usize, usize>::new();
        for (i, &c) in a.iter().enumerate().take(hi).skip(lo) {
            let mut next = HashMap::new();
            for &j in index.get(&c).into_iter().flatten() {
                if j < left {
                    continue;
                }
                if j >= right {
                    break;
                }
                let len = prev.get(&j).copied().unwrap_or(0) + 1;
                next.insert(j + 1, len);
                if len > n {
                    n = len;
                    x = i + 1 - n;
                    y = j + 1 - n;
                }
            }
            prev = next;
        }
        while x > lo && y > left && a[x - 1] == b[y - 1] {
            x -= 1;
            y -= 1;
            n += 1;
        }
        while x + n < hi && y + n < right && a[x + n] == b[y + n] {
            n += 1;
        }
        if n == 0 {
            continue;
        }
        total += n;
        if lo < x && left < y {
            todo.push((lo, x, left, y));
        }
        if x + n < hi && y + n < right {
            todo.push((x + n, hi, y + n, right));
        }
    }
    2.0 * total as f64 / (a.len() + b.len()) as f64
}
