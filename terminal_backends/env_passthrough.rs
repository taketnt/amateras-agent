use super::{local_env_policy::{is_always_strip,child_environment},local_secret_handoff::{SecretScope,valid_env_name},terminal_scope::Variables};
use serde_json::Value;
use std::collections::BTreeSet;
#[derive(Default)]
pub struct EnvPassthrough{allowed:BTreeSet<String>}
impl EnvPassthrough{
pub fn register_env_passthrough(&mut self,name:&str)->bool{
valid_env_name(name)&&!is_always_strip(name)&&self.allowed.insert(name.to_owned())
}
pub fn is_env_passthrough(&self,name:&str)->bool{self.allowed.contains(name)&&!is_always_strip(name)}
pub fn filter(&self,source:&Variables,config:&Value,scope:&SecretScope,generation:u64)->Variables{
child_environment(source,config).into_iter().filter(|(key,_)|self.is_env_passthrough(key)&&!scope.blocked(key,generation)).collect()
}
}
