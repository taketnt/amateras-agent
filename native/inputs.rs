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

/// Failure to address one object member. Never attach the input document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldError {
    NotObject,
    Missing(&'static str),
}

impl std::fmt::Display for FieldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotObject => f.write_str("expected a JSON object"),
            Self::Missing(key) => write!(f, "missing field: {key}"),
        }
    }
}
impl std::error::Error for FieldError {}

/// A direct lookup at the point of use, not a schema for the whole request.
/// A member used only in one branch need not exist in another.
macro_rules! required {
    ($($scope:ident { $($name:ident $([$key:literal])?,)+ })+) => {
        pub mod required_inputs {
            $(
                #[derive(Clone,Copy)]
                pub struct $scope<'a>(pub &'a ::serde_json::Value);
                impl<'a> $scope<'a> {
                    $(
                        pub fn $name(self)->::std::result::Result<&'a ::serde_json::Value,$crate::native::inputs::FieldError>{
                            let key = $crate::native::inputs::fields!(@key $name $([$key])?);
                            self.0.as_object().ok_or($crate::native::inputs::FieldError::NotObject)?
                                .get(key).ok_or($crate::native::inputs::FieldError::Missing(key))
                        }
                    )+
                }
            )+
        }
    };
}
pub(crate) use required;
