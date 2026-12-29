//! Session-scoped compression state in the same SQLite file as the transcript.
use crate::agent::context_compressor::{Cooldown,CooldownStore};
use crate::persistence::sqlite::_schema_ddl::ensure_compression_schema;
use rusqlite::{params,Connection,OptionalExtension,Result};
use crate::agent::compaction::conversation_compression_store as rollback;

#[derive(Clone,Debug,PartialEq)]
pub struct CooldownSnapshot{
 pub until:Option<f64>,
 pub error:Option<String>,
}

fn snapshot(db:&Connection,sid:&str)->Result<Option<CooldownSnapshot>>{
 if sid.is_empty(){return Ok(None);}
 db.query_row("SELECT compression_failure_cooldown_until,compression_failure_error FROM sessions WHERE id=?1",[sid],
 |r|Ok(CooldownSnapshot{until:r.get(0)?,error:r.get(1)?})).optional()
}

pub struct CompressionStore<'a>{db:&'a Connection}
impl<'a> CompressionStore<'a>{
 pub fn new(db:&'a mut Connection)->Result<Self>{
 ensure_compression_schema(db)?;
 Ok(Self{db})
 }
 pub fn get_compression_failure_cooldown_row(&self,sid:&str)->Result<Option<CooldownSnapshot>>{
 snapshot(self.db,sid)
 }
 /// A deleted session has no cooldown to restore. A newly created row must
 /// never inherit the failed attempt's state.
 pub fn restore_compression_failure_cooldown_row(&self,sid:&str,before:Option<&CooldownSnapshot>)->Result<()>{
 let tx=self.db.unchecked_transaction()?;
 if let Some(row)=before{
 tx.execute("UPDATE sessions SET compression_failure_cooldown_until=?1,compression_failure_error=?2 WHERE id=?3",params![row.until,row.error,sid])?;
 }
 if let Some(actual)=snapshot(&tx,sid)?{
 if Some(&actual)!=before{return Err(rusqlite::Error::InvalidParameterName("compression cooldown restore mismatch".into()));}
 }
 tx.commit()
 }
 pub fn get_compression_recovery_deadline(&self,sid:&str)->Result<f64>{
 Ok(self.db.query_row("SELECT compression_recovery_deadline FROM sessions WHERE id=?1",[sid],|r|r.get::<_,Option<f64>>(0)).optional()?.flatten().unwrap_or_default())
 }
 pub fn set_compression_recovery_deadline(&self,sid:&str,deadline:Option<f64>)->Result<()>{
 if !sid.is_empty(){
 self.db.execute("UPDATE sessions SET compression_recovery_deadline=?1 WHERE id=?2",params![deadline.filter(|t|*t>0.),sid])?;
 }
 Ok(())
 }
 pub fn increment_compression_overload_streak(&self,sid:&str)->Result<Option<i64>>{
 if sid.is_empty(){return Ok(None);}
 self.db.query_row("UPDATE sessions SET compression_overload_streak=compression_overload_streak+1 WHERE id=?1 RETURNING compression_overload_streak",[sid],|r|r.get(0)).optional()
 }
}
macro_rules! counter{
 ($get:ident,$set:ident,$column:literal)=>{
 impl CompressionStore<'_>{
 pub fn $get(&self,sid:&str)->Result<i64>{
 if sid.is_empty(){return Ok(0);}
 Ok(self.db.query_row(concat!("SELECT ",$column," FROM sessions WHERE id=?1"),[sid],|r|r.get(0)).optional()?.unwrap_or_default())
 }
 pub fn $set(&self,sid:&str,n:i64)->Result<()>{
 if !sid.is_empty(){self.db.execute(concat!("UPDATE sessions SET ",$column,"=?1 WHERE id=?2"),params![n.max(0),sid])?;}
 Ok(())
 }
 }
 };
}
counter!(get_compression_fallback_streak,set_compression_fallback_streak,"compression_fallback_streak");
counter!(get_compression_ineffective_count,set_compression_ineffective_count,"compression_ineffective_count");
counter!(get_compression_overload_streak,set_compression_overload_streak,"compression_overload_streak");

impl CooldownStore for CompressionStore<'_>{
 type Error=rusqlite::Error;
 fn read(&mut self,sid:&str,now:f64)->Result<Option<Cooldown>>{
 Ok(snapshot(self.db,sid)?.and_then(|r|r.until.filter(|t|*t>now).map(|until|Cooldown{until,error:r.error})))
 }
 fn record(&mut self,sid:&str,row:Cooldown)->Result<()>{
 if !sid.is_empty(){
 self.db.execute("UPDATE sessions SET compression_failure_cooldown_until=CASE WHEN compression_failure_cooldown_until>?1 THEN compression_failure_cooldown_until ELSE ?1 END,compression_failure_error=?2 WHERE id=?3",params![row.until,row.error,sid])?;
 }
 Ok(())
 }
 fn clear(&mut self,sid:&str)->Result<()>{
 if !sid.is_empty(){
 self.db.execute("UPDATE sessions SET compression_failure_cooldown_until=NULL,compression_failure_error=NULL WHERE id=?1",[sid])?;
 }
 Ok(())
 }
}

impl rollback::CooldownStore for CompressionStore<'_>{
 fn read_snapshot(&self,sid:&str)->std::result::Result<rollback::CooldownSnapshot,String>{
 let row=snapshot(self.db,sid).map_err(|e|e.to_string())?;
 Ok(rollback::CooldownSnapshot{session_exists:row.is_some(),cooldown_until:row.as_ref().and_then(|r|r.until),error:row.and_then(|r|r.error)})
 }
 fn restore(&self,sid:&str,previous:&rollback::CooldownSnapshot)->std::result::Result<(),String>{
 let row=previous.session_exists.then(||CooldownSnapshot{until:previous.cooldown_until,error:previous.error.clone()});
 self.restore_compression_failure_cooldown_row(sid,row.as_ref()).map_err(|e|e.to_string())
 }
 fn record(&self,sid:&str,until:f64,error:Option<&str>)->std::result::Result<(),String>{
 CooldownStore::record(&mut CompressionStore{db:self.db},sid,Cooldown{until,error:error.map(str::to_owned)}).map_err(|e|e.to_string())
 }
 fn clear(&self,sid:&str)->std::result::Result<(),String>{
 CooldownStore::clear(&mut CompressionStore{db:self.db},sid).map_err(|e|e.to_string())
 }
}
