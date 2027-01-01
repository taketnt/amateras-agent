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

/// The operand determines whether membership checks an object key, an array
/// element or a substring. Non-containers have no membership operation.
pub fn contains_literal(container: &serde_json::Value, key: &str) -> Option<bool> {
    use serde_json::Value;
    match container {
        Value::Object(map) => Some(map.contains_key(key)),
        Value::Array(items) => Some(items.iter().any(|item| item == key)),
        Value::String(text) => Some(text.contains(key)),
        _ => None,
    }
}

/// Ordered alternatives preserve the final value even if it is false or empty.
pub fn first_available<'a>(obj: &'a serde_json::Value, keys: &[&str]) -> &'a serde_json::Value {
    let mut last = &serde_json::Value::Null;
    for key in keys {
        last = obj.get(*key).unwrap_or(&serde_json::Value::Null);
        if crate::native::json_truthy(last) {
            break;
        }
    }
    last
}

macro_rules! selectors {
    (@module $module:ident; $($scope:ident { $($method:ident [$($key:literal),+],)+ })+) => {
        pub mod $module {
            $(
                #[derive(Clone,Copy)]
                pub struct $scope<'a>(pub &'a ::serde_json::Value);
                impl<'a> $scope<'a> {
                    $(
                        $crate::native::inputs::selectors!(@method $module $method $($key),+);
                    )+
                }
            )+
        }
    };
    (@method membership $method:ident $key:literal)=>{
        pub fn $method(self)->::std::option::Option<bool>{
            $crate::native::inputs::contains_literal(self.0,$key)
        }
    };
    (@method alternatives $method:ident $($key:literal),+)=>{
        pub fn $method(self)->&'a ::serde_json::Value{
            $crate::native::inputs::first_available(self.0,&[$($key),+])
        }
    };
}
pub(crate) use selectors;

/// In-place edits use only literal keys declared by their owning module.
/// Removing a missing key without a default is an error. Inserting a
/// default returns the stored value, even if the caller supplied null.
macro_rules! edits {
    (@method $method:ident remove $key:literal) => {
        pub fn $method(&mut self)->::std::result::Result<::serde_json::Value,$crate::native::inputs::FieldError>{
            self.0.as_object_mut().ok_or($crate::native::inputs::FieldError::NotObject)?
                .remove($key).ok_or($crate::native::inputs::FieldError::Missing($key))
        }
    };
    (@method $method:ident remove $key:literal $default:tt) => {
        pub fn $method(&mut self)->::std::result::Result<::serde_json::Value,$crate::native::inputs::FieldError>{
            ::std::result::Result::Ok(self.0.as_object_mut().ok_or($crate::native::inputs::FieldError::NotObject)?
                .remove($key).unwrap_or_else(||::serde_json::json!($default)))
        }
    };
    (@method $method:ident insert $key:literal $default:tt) => {
        pub fn $method(&mut self)->::std::result::Result<&mut ::serde_json::Value,$crate::native::inputs::FieldError>{
            ::std::result::Result::Ok(self.0.as_object_mut().ok_or($crate::native::inputs::FieldError::NotObject)?
                .entry($key).or_insert_with(||::serde_json::json!($default)))
        }
    };
    ($($scope:ident { $($method:ident $action:ident [$key:literal] $(=> $default:tt)?,)+ })+) => {
        pub mod object_edits {
            $(
                pub struct $scope<'a>(pub &'a mut ::serde_json::Value);
                impl $scope<'_> {
                    $(
                        $crate::native::inputs::edits!(@method $method $action $key $($default)?);
                    )+
                }
            )+
        }
    };
}
pub(crate) use edits;

/// A single upstream assignment. Dynamic right-hand sides are calculated
/// by the caller. Fixed right-hand sides are fresh values on each write.
macro_rules! assign {
    (@one $name:ident $key:literal $value:tt) => {
        pub fn $name(&mut self){
            self.0.insert($key.to_owned(),::serde_json::json!($value));
        }
    };
    (@one $name:ident $key:literal) => {
        pub fn $name(&mut self,value: ::serde_json::Value){
            self.0.insert($key.to_owned(),value);
        }
    };
    ($($scope:ident { $($name:ident [$key:literal] $(=> $value:tt)?,)+ })+) => {
        pub mod assignments {
            $(
                pub struct $scope<'a>(pub &'a mut ::serde_json::Map<::std::string::String,::serde_json::Value>);
                impl $scope<'_> {
                    $($crate::native::inputs::assign!(@one $name $key $($value)?);)+
                }
            )+
        }
    };
}
pub(crate) use assign;
