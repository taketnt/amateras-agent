//! Initialize runtime settings from one profile's explicit configuration snapshot.
use super::{platform_env::PublicEnv,run_config_loaders::{load_prefill_messages,human_delay_from_config,busy_modes_from_config,busy_text_timing_from_config},run_common::{ShutdownState,WatcherNaps},run_startup_liveness::Guards};
use crate::amateras_state_loop_guard::LoopGuard;
use std::{path::Path,time::Instant};
use serde_json::Value;
pub struct RuntimeSettings{
pub prefill:Vec<Value>,pub busy_input:String,pub busy_text:String,pub busy_timing:(f64,f64),pub human_delay:Option<(u64,u64)>,
}
pub fn init_runtime_settings(home:&Path,cfg:&Value,env:&PublicEnv,timing_defaults:(f64,f64))->RuntimeSettings{
let (busy_input,busy_text)=busy_modes_from_config(cfg,env,("interrupt","interrupt"));
RuntimeSettings{prefill:load_prefill_messages(home,cfg,env),busy_input,busy_text,busy_timing:busy_text_timing_from_config(cfg,timing_defaults),human_delay:human_delay_from_config(cfg)}
}
pub struct Lifecycle{
pub running:bool,pub clean_exit:bool,pub failure:bool,pub exit_reason:Option<String>,pub exit_code:Option<i32>,pub started:Instant,pub shutdown:ShutdownState,pub naps:WatcherNaps,pub guards:Guards,pub sessiondb_guard:LoopGuard
}
pub fn init_lifecycle_state(config:&Value)->Lifecycle{
let sessiondb_guard=LoopGuard::default();
sessiondb_guard.install_from_config(config);
Lifecycle{running:false,clean_exit:false,failure:false,exit_reason:None,exit_code:None,started:Instant::now(),shutdown:ShutdownState::default(),naps:WatcherNaps::default(),guards:Guards::default(),sessiondb_guard}
}
