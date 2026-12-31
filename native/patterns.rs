//! Fixed expressions shared by callers of each parser. The engine uses
//! ASCII character classes and word boundaries. Text matches are hints,
//! never permission checks. No runtime-supplied expressions are compiled.
macro_rules! compiled {
    ($name:ident, $expression:literal) => {
        #[doc = "Compiled text pattern with ASCII character classes and boundaries."]
        pub static $name: std::sync::LazyLock<regex_lite::Regex> = std::sync::LazyLock::new(|| {
            regex_lite::Regex::new($expression).expect(stringify!($name))
        });
    };
}
pub(crate) use compiled;
