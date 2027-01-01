#[derive(Default)]
pub struct Tips {
    tips: Option<Vec<String>>,
    placeholders: Option<Vec<String>>,
}

impl Tips {
    pub fn reset_tips_cache(&mut self) {
        *self = Self::default();
    }

    pub fn keys(
        &mut self,
        placeholder: bool,
        mut default_translation: impl FnMut(&str) -> String,
    ) -> &[String] {
        let (cache, prefix, width) = if placeholder {
            (&mut self.placeholders, "tips.placeholder.p", 2usize)
        } else {
            (&mut self.tips, "tips.t", 3usize)
        };
        cache.get_or_insert_with(|| {
            (1..10_000)
                .map(|i| format!("{prefix}{i:0width$}"))
                .take_while(|key| default_translation(key) != key.as_str())
                .collect()
        })
    }

    pub fn pick(
        &mut self,
        placeholder: bool,
        default_translation: impl FnMut(&str) -> String,
        localize: impl FnOnce(&str) -> String,
        choose: impl FnOnce(usize) -> usize,
    ) -> String {
        let keys = self.keys(placeholder, default_translation);
        if keys.is_empty() {
            return String::new();
        }
        keys.get(choose(keys.len()))
            .map(|key| localize(key))
            .unwrap_or_default()
    }
}

#[test]
fn keys_stop_at_first_missing_entry_and_cache_separately() {
    let mut tips = Tips::default();
    assert_eq!(
        tips.keys(false, |k| if k.ends_with("001") {
            "ok".into()
        } else {
            k.into()
        })
        .len(),
        1
    );
    assert_eq!(
        tips.pick(false, |_| panic!(), str::to_owned, |_| 0),
        "tips.t001"
    );
    assert!(tips.keys(true, str::to_owned).is_empty());
    tips.reset_tips_cache();
    assert!(tips.keys(false, str::to_owned).is_empty());
}

pub const TIP_KEY_WIDTH: usize = 3;
pub const PLACEHOLDER_KEY_WIDTH: usize = 2;
pub const MAX_KEYS: usize = 10_000;
