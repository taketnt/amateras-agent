pub fn wrap_rows(
    wrap: impl Fn(&str, usize, &str) -> Vec<String>,
    items: &[String],
    width: usize,
    indent: &str,
) -> Vec<(usize, String)> {
    let mut rows = Vec::new();
    for (i, text) in items.iter().enumerate() {
        rows.extend(wrap(text, width, indent).into_iter().map(|row| (i, row)));
    }
    rows
}

pub fn prefix_wrapped_rows(
    wrap: impl FnOnce(&str, usize) -> Vec<String>,
    label: &str,
    width: usize,
    first_prefix: &str,
    indent: &str,
) -> Vec<String> {
    wrap(label, width)
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let prefix = if i == 0 { first_prefix } else { indent };
            format!("{prefix}{row}")
        })
        .collect()
}

pub fn num_prefix(index: usize) -> String {
    match index {
        0..=8 => (index + 1).to_string(),
        9 => "0".into(),
        _ => " ".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_rows_keep_the_item_index() {
        let rows = wrap_rows(
            |s, _, _| vec![s.into(), "next".into()],
            &["a".into()],
            2,
            " ",
        );
        assert_eq!(rows[1].0, 0);
        assert_eq!([8, 9, 10].map(num_prefix), ["9", "0", " "]);
    }
}
