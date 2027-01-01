//! Decode owned snapshots. These conversions do not grant authority or
//! perform the caller's domain checks. Never expose input values in errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordError {
    NotObject,
    Missing(&'static str),
    Invalid(&'static str),
    UnexpectedField,
}

macro_rules! record {
    (pub struct $name:ident { $($key:ident $([$shape:ident $($id:ident)?])? : $ty:ty $(=> $default:tt)?,)+ }) => {
        pub struct $name { $(pub $key: $ty,)+ }
        $crate::native::records::record!($name { $($key $([$shape $($id)?])? $(=> $default)?,)+ });
    };
    (@default $key:ident) => { return Err($crate::native::records::RecordError::Missing(stringify!($key))) };
    (@default $key:ident $default:tt) => { serde_json::json!($default) };
    (@read $value:ident nested) => { std::convert::TryFrom::try_from($value) };
    (@read $value:ident bytes) => {
        match $value {
            serde_json::Value::String(s)=>Ok(s.into_bytes()),
            v=>serde_json::from_value::<Vec<u8>>(v),
        }
    };
    (@read $value:ident pairs) => {
        match $value {
            serde_json::Value::Array(_)=>serde_json::from_value::<Vec<(String,String)>>($value).map(|pairs|pairs.into_iter().collect()),
            v=>serde_json::from_value(v),
        }
    };
    (@read $value:ident) => { serde_json::from_value($value) };
    (@read $value:ident one $id:ident) => {
        serde_json::from_value($value).map($id)
    };
    (@read $value:ident optional $id:ident) => {
        serde_json::from_value::<Option<_>>($value).map(|v| v.map($id))
    };
    (@read $value:ident many $id:ident) => {
        serde_json::from_value::<Vec<_>>($value).map(|v| v.into_iter().map($id).collect())
    };
    ($name:ident { $($key:ident $([$shape:ident $($id:ident)?])? $(=> $default:tt)?,)+ }) => {
        impl TryFrom<serde_json::Value> for $name {
            type Error = $crate::native::records::RecordError;
            fn try_from(input:serde_json::Value)->std::result::Result<Self,Self::Error>{
                use $crate::native::records::{record,RecordError};
                let serde_json::Value::Object(mut fields)=input else{return Err(RecordError::NotObject)};
                let item=Self {
                    $($key:{
                        let value=match fields.remove(stringify!($key)){
                            Some(v)=>v,
                            None=>record!(@default $key $($default)?),
                        };
                        record!(@read value $($shape $($id)?)?).map_err(|_|RecordError::Invalid(stringify!($key)))?
                    },)+
                };
                if !fields.is_empty(){return Err(RecordError::UnexpectedField)}
                Ok(item)
            }
        }
    };
}
pub(crate) use record;

macro_rules! labels {
    (pub enum $name:ident { $($item:ident => $label:literal,)+ })=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
        pub enum $name { $($item,)+ }
        $crate::native::records::labels!($name { $($item => $label,)+ });
    };
    ($name:ident { $($item:ident => $label:literal,)+ })=>{
        impl $name {
            pub fn from_wire_label(label:&str)->Option<Self>{
                match label { $($label=>Some(Self::$item),)+ _=>None }
            }
            pub fn wire_label(&self)->&'static str{
                match self { $(Self::$item=>$label,)+ }
            }
        }
    };
}
pub(crate) use labels;

/// Local copies for hosts that already own the data. These are not a public
/// response format or a log-safe projection. No environment or file access.
pub trait LocalRecord: TryFrom<serde_json::Value, Error = RecordError> {
    const FIELD_NAMES: &'static [&'static str];
    fn to_record(&self) -> Result<serde_json::Value, RecordError>;
    /// Replace only named fields. All values are decoded before the first write.
    fn update_fields(&mut self, changes: serde_json::Value) -> Result<(), RecordError>;
}

// serde_json represents non-finite floats as null, which would erase a
// present optional value on the next decode.
pub(crate) fn validate_number(
    value: &dyn std::any::Any,
    key: &'static str,
) -> Result<(), RecordError> {
    let number = value
        .downcast_ref::<f64>()
        .or_else(|| value.downcast_ref::<Option<f64>>().and_then(Option::as_ref));
    if number.is_some_and(|n| !n.is_finite()) {
        return Err(RecordError::Invalid(key));
    }
    Ok(())
}

/// Construction rules for records with a generated initializer. Field order
/// is declaration order, independent of the JSON object's iteration order.
/// Frozen applies to assignment through this API. LocalRecord still provides
/// low-level access to the host's own snapshot.
pub trait DataClass: LocalRecord {
    const FROZEN: bool;
    const KEYWORD_ONLY: bool;

    fn construct(
        positional: Vec<serde_json::Value>,
        named: serde_json::Value,
    ) -> Result<Self, ConstructionError> {
        let serde_json::Value::Object(mut fields) = named else {
            return Err(RecordError::NotObject.into());
        };
        if positional.len() > Self::FIELD_NAMES.len()
            || (Self::KEYWORD_ONLY && !positional.is_empty())
        {
            return Err(ConstructionError::TooManyArguments);
        }
        for (&key, value) in Self::FIELD_NAMES.iter().zip(positional) {
            if fields.insert(key.to_owned(), value).is_some() {
                return Err(ConstructionError::Duplicate(key));
            }
        }
        Ok(Self::try_from(serde_json::Value::Object(fields))?)
    }

    fn as_tuple(&self) -> Result<Vec<serde_json::Value>, RecordError> {
        let serde_json::Value::Object(mut fields) = self.to_record()? else {
            return Err(RecordError::NotObject);
        };
        Self::FIELD_NAMES
            .iter()
            .map(|&key| fields.remove(key).ok_or(RecordError::Missing(key)))
            .collect()
    }

    /// Return an independent instance, including for frozen records.
    fn replaced(&self, changes: serde_json::Value) -> Result<Self, RecordError> {
        let mut copy = Self::try_from(self.to_record()?)?;
        copy.update_fields(changes)?;
        Ok(copy)
    }

    fn assign(&mut self, changes: serde_json::Value) -> Result<(), ConstructionError> {
        if Self::FROZEN {
            return Err(ConstructionError::Frozen);
        }
        Ok(self.update_fields(changes)?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConstructionError {
    Duplicate(&'static str),
    TooManyArguments,
    Frozen,
    Record(RecordError),
}

impl From<RecordError> for ConstructionError {
    fn from(error: RecordError) -> Self {
        Self::Record(error)
    }
}

macro_rules! snapshot {
    (@class $frozen:literal $kw:literal $name:ident) => {
        impl $crate::native::records::DataClass for $name {
            const FROZEN:bool=$frozen;
            const KEYWORD_ONLY:bool=$kw;
        }
    };
    (dataclass(frozen=$frozen:literal, keyword_only=$kw:literal) pub struct $name:ident $fields:tt) => {
        $crate::native::records::snapshot!(pub struct $name $fields);
        $crate::native::records::snapshot!(@class $frozen $kw $name);
    };
    (dataclass(frozen=$frozen:literal, keyword_only=$kw:literal) $name:ident $fields:tt) => {
        $crate::native::records::snapshot!($name $fields);
        $crate::native::records::snapshot!(@class $frozen $kw $name);
    };
    (@write $value:expr, $key:expr, one $id:ident) => { serde_json::to_value(&$value.0).map_err(|_| $crate::native::records::RecordError::Invalid($key)) };
    (@write $value:expr, $key:expr, optional $id:ident) => { serde_json::to_value($value.as_ref().map(|item|&item.0)).map_err(|_| $crate::native::records::RecordError::Invalid($key)) };
    (@write $value:expr, $key:expr, many $id:ident) => { serde_json::to_value($value.iter().map(|item|&item.0).collect::<Vec<_>>()).map_err(|_| $crate::native::records::RecordError::Invalid($key)) };
    (@write $value:expr, $key:expr, nested) => { $crate::native::records::LocalRecord::to_record(&$value).map_err(|_| $crate::native::records::RecordError::Invalid($key)) };
    (@write $value:expr, $key:expr, $($shape:ident)?) => {{ $crate::native::records::validate_number(&$value, $key)?; serde_json::to_value(&$value).map_err(|_| $crate::native::records::RecordError::Invalid($key)) }};
    (@impl $name:ident { $($key:ident $([$shape:ident $($id:ident)?])?,)+ }) => {
        impl $crate::native::records::LocalRecord for $name {
            const FIELD_NAMES: &'static [&'static str] = &[$(stringify!($key),)+];
            fn to_record(&self) -> std::result::Result<serde_json::Value, $crate::native::records::RecordError> {
                use $crate::native::records::snapshot;
                let mut fields = serde_json::Map::new();
                $(
                    fields.insert(stringify!($key).to_owned(),snapshot!(@write self.$key,stringify!($key),$($shape $($id)?)?)?);
                )+
                Ok(serde_json::Value::Object(fields))
            }
            fn update_fields(&mut self, changes: serde_json::Value) -> std::result::Result<(), $crate::native::records::RecordError> {
                use $crate::native::records::{record, RecordError};
                let serde_json::Value::Object(mut changes) = changes else { return Err(RecordError::NotObject)};
                $(
                    let $key = match changes.remove(stringify!($key)) {
                        Some(value) => Some(record!(@read value $($shape $($id)?)?).map_err(|_| RecordError::Invalid(stringify!($key)))?),
                        None => None
                    };
                )+
                if !changes.is_empty() { return Err(RecordError::UnexpectedField)}
                $(if let Some(value)=$key{self.$key=value;})+
                Ok(())
            }
        }
    };
    (pub struct $name:ident { $($key:ident $([$shape:ident $($id:ident)?])? :$ty:ty $(=> $default:tt)?,)+ })=> {
        $crate::native::records::record!(pub struct $name { $($key $([$shape $($id)?])?: $ty $(=> $default)?,)+ });
        $crate::native::records::snapshot!(@impl $name { $($key $([$shape $($id)?])?,)+ });
    };
    ($name:ident { $($key:ident $([$shape:ident $($id:ident)?])? $(=> $default:tt)?,)+ })=> {
        $crate::native::records::record!($name { $($key $([$shape $($id)?])? $(=> $default)?,)+ });
        $crate::native::records::snapshot!(@impl $name { $($key $([$shape $($id)?])?,)+ });
    };
}
pub(crate) use snapshot;
