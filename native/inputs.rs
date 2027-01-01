//! Borrowed JSON field views. Each declaration belongs to one input object.
//! Missing-only defaults preserve explicit null, false and empty values.
//! The || form selects the fallback for all false values, including 0, ""
//! and empty containers. No merging, string conversion or environment access.
macro_rules! fields {
    (@key $name:ident) => { stringify!($name) };
    (@key $name:ident [$key:literal]) => { $key };
    (@value ($raw:ident)) => { $raw.unwrap_or(&serde_json::Value::Null) };
    (@value ($raw:expr) => $fallback:tt) => {{
        static DEFAULT: std::sync::LazyLock<serde_json::Value> =
            std::sync::LazyLock::new(|| serde_json::json!($fallback));
        match $raw { Some(value) => value, None => &*DEFAULT }
    }};
    (@value ($raw:expr) || $fallback:tt) => {
        $crate::native::inputs::fields!(@value ($raw.filter(|v| $crate::native::json_truthy(v))) => $fallback)
    };
    ($scope:ident $fields:tt $($rest:tt)*) => {
        $crate::native::inputs::fields!(@module wire_inputs; $scope $fields $($rest)*);
    };
    (@module $module:ident; $($scope:ident { $($name:ident $([$key:literal])? $(=> $default:tt)? $(|| $fallback:tt)?,)+ })+) => {
        /// Per-object reads only. The caller retains validation and redaction duties.
        pub mod $module {
            use $crate::native::inputs::fields;
            $(
                #[derive(Clone, Copy)]
                pub struct $scope<'a>(pub &'a serde_json::Value);
                impl<'a> $scope<'a> {
                    $(
                        pub fn $name(self) -> &'a serde_json::Value {
                            let raw = self.0.get(fields!(@key $name $([$key])?));
                            fields!(@value (raw) $(=> $default)? $(|| $fallback)?)
                        }
                    )+
                }
            )+
        }
    };
}
pub(crate) use fields;
