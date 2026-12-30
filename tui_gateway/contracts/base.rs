pub const PROTOCOL: &str = "hermes-gateway-v1";
pub trait Request: serde::Serialize {
    const METHOD: &'static str;
}

use serde_json::Value;
use std::marker::PhantomData;

/// A concrete wire type. Keeping the original JSON preserves absent fields,
/// explicit nulls and the extension fields of open records.
pub trait Spec {
    const MODEL: Model;
}

pub struct Checked<T: Spec> {
    value: Value,
    marker: PhantomData<T>,
}

impl<T: Spec> Checked<T> {
    pub fn parse(value: Value) -> Result<Self, Violation> {
        T::MODEL.check(&value)?;
        Ok(Self {
            value,
            marker: PhantomData,
        })
    }

    pub fn value(&self) -> &Value {
        &self.value
    }
    pub fn into_value(self) -> Value {
        self.value
    }
}

impl<T: Spec> serde::Serialize for Checked<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.value.serialize(serializer)
    }
}

impl<'de, T: Spec> serde::Deserialize<'de> for Checked<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::parse(Value::deserialize(deserializer)?)
            .map_err(|_| serde::de::Error::custom(T::MODEL.name))
    }
}

macro_rules! wire_type {
    ($name:ident, $shape:expr) => {
        $crate::contracts::base::wire_type!($name, $shape, None);
    };
    ($name:ident, $shape:expr, $rule:expr) => {
        pub enum $name {}
        impl $crate::contracts::base::Spec for $name {
            const MODEL: $crate::contracts::base::Model = $crate::contracts::base::Model {
                name: stringify!($name),
                shape: &$shape,
                rule: $rule,
            };
        }
    };
}
pub(crate) use wire_type;

pub struct Model {
    pub name: &'static str,
    pub(crate) shape: &'static Shape,
    pub(crate) rule: Option<fn(&Value) -> Option<&'static str>>,
}

pub(crate) struct Field(&'static str, &'static Shape, bool);
pub(crate) const fn required(name: &'static str, shape: &'static Shape) -> Field {
    Field(name, shape, true)
}
pub(crate) const fn optional(name: &'static str, shape: &'static Shape) -> Field {
    Field(name, shape, false)
}

pub(crate) enum Shape {
    Any,
    Text,
    Integer,
    Number,
    Boolean,
    Null,
    NonNegative,
    NonNegativeInteger,
    HexId,
    BoundedText(usize, usize),
    LiteralBool(bool),
    Strings(&'static [&'static str]),
    Named(&'static Model),
    List(&'static Shape, usize),
    Map(&'static Shape, usize),
    Object(&'static [Field], bool),
    Union(&'static [Shape]),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Problem {
    Unknown,
    Missing,
    Invalid,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Violation {
    pub model: &'static str,
    pub path: String,
    pub problem: Problem,
}

impl Model {
    pub fn check(&self, value: &Value) -> Result<(), Violation> {
        let mut first = None;
        self.visit(value, "", &mut |path, problem| {
            first.get_or_insert_with(|| Violation {
                model: self.name,
                path: path.to_owned(),
                problem,
            });
        });
        first.map_or(Ok(()), Err)
    }

    pub(crate) fn visit(&self, v: &Value, path: &str, report: &mut dyn FnMut(&str, Problem)) {
        self.shape.visit(v, path, report);
        if !v.is_object() {
            return;
        }
        if let Some(field) = self.rule.and_then(|check| check(v)) {
            if field.is_empty() {
                report(path, Problem::Invalid)
            } else {
                report(&child(path, field), Problem::Invalid)
            }
        }
    }
}

fn child(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

impl Shape {
    fn visit(&self, v: &Value, path: &str, report: &mut dyn FnMut(&str, Problem)) {
        use Shape::*;
        let valid = match self {
            Any => true,
            Text => v.is_string(),
            Integer => v.is_i64() || v.is_u64(),
            Number => v.is_number(),
            Boolean => v.is_boolean(),
            Null => v.is_null(),
            NonNegative => v.as_f64().is_some_and(|n| n >= 0.0),
            NonNegativeInteger => v.is_u64(),
            LiteralBool(b) => v.as_bool() == Some(*b),
            Strings(options) => v.as_str().is_some_and(|s| options.contains(&s)),
            BoundedText(min, max) => v
                .as_str()
                .is_some_and(|s| (*min..=*max).contains(&s.chars().count())),
            HexId => v.as_str().is_some_and(|s| {
                s.len() == 32
                    && s.bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            }),
            Named(model) => return model.visit(v, path, report),
            List(item, max) => v.as_array().is_some_and(|items| {
                if items.len() > *max {
                    return false;
                }
                for (i, entry) in items.iter().enumerate() {
                    item.visit(entry, &child(path, &i.to_string()), report)
                }
                true
            }),
            Map(item, max) => v.as_object().is_some_and(|entries| {
                if entries.len() > *max {
                    return false;
                }
                for (key, entry) in entries {
                    item.visit(entry, &child(path, key), report)
                }
                true
            }),
            Object(fields, open) => v.as_object().is_some_and(|obj| {
                for Field(key, shape, required) in *fields {
                    if let Some(value) = obj.get(*key) {
                        shape.visit(value, &child(path, key), report)
                    } else if *required {
                        report(&child(path, key), Problem::Missing)
                    }
                }
                if !open {
                    for key in obj.keys() {
                        if !fields.iter().any(|f| f.0 == key) {
                            report(&child(path, key), Problem::Unknown)
                        }
                    }
                }
                true
            }),
            Union(variants) => {
                // For Option<T> keep the exact path of errors inside T.
                if let [inner, Null] = *variants {
                    if !v.is_null() {
                        inner.visit(v, path, report)
                    }
                    return;
                }
                variants.iter().any(|option| {
                    let mut ok = true;
                    option.visit(v, path, &mut |_, _| ok = false);
                    ok
                })
            }
        };
        if !valid {
            report(path, Problem::Invalid)
        }
    }
}
