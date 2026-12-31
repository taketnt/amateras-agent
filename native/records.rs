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
    (pub struct $name:ident { $($key:ident : $ty:ty $(=> $default:tt)?,)+ }) => {
        pub struct $name { $(pub $key: $ty,)+ }
        $crate::native::records::record!($name { $($key $(=> $default)?,)+ });
    };
    (@default $key:ident) => { return Err($crate::native::records::RecordError::Missing(stringify!($key))) };
    (@default $key:ident $default:tt) => { serde_json::json!($default) };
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
