//! Keep the bottom rows visible when the preferred layout no longer fits.
pub fn divide_heights(
    normal: Option<Vec<usize>>,
    height: usize,
    width: usize,
    children: usize,
    preferred_min: impl Fn(usize, usize, usize) -> usize,
    invalidate: impl FnOnce(),
) -> Vec<usize> {
    if let Some(sizes) = normal {
        return sizes;
    }
    let mut rows = vec![0; children];
    let mut remaining = height;
    for i in (0..children).rev() {
        rows[i] = preferred_min(i, width, remaining).min(remaining);
        remaining -= rows[i];
    }
    invalidate();
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_survives_a_short_terminal() {
        let mut redraw = false;
        let rows = divide_heights(None, 3, 80, 3, |_, _, _| 2, || redraw = true);
        assert_eq!(rows, [0, 1, 2]);
        assert!(redraw);
    }
}
