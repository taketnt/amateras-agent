//! One FileTools per approved workspace. Use a trusted task identifier, never a model-supplied task.
use super::{native::{Workspace,digest,MAX_BYTES},guards,models,state::FileLedger,tracking::Tracker,
    lint::{self,LocalLint},extract::LocalDecoder,search::{self,SearchRequest},v4a::{self,PatchShape,OperationType},fuzzy,operations};
use crate::approval::context::{ApprovalContext,ScopedGate};
use serde_json::{json,Value};
use std::{collections::BTreeMap,time::Instant,sync::atomic::{AtomicBool,Ordering}};
pub struct Access<'a>{
    pub task:&'a str,pub ctx:&'a ApprovalContext,pub gate:&'a mut ScopedGate,
    pub readable:&'a dyn Fn(&str)->bool,pub writable:&'a dyn Fn(&str)->bool,
    pub approve_protected:&'a dyn Fn(&str,Option<&str>,Option<&str>)->bool,
    pub lint:&'a dyn LocalLint,pub decoder:Option<&'a dyn LocalDecoder>,pub matcher:Option<&'a dyn Fn(&str,&str)->bool>,
    pub cancel:&'a AtomicBool,pub deadline:Instant
}
impl Access<'_>{
    fn check(&self)->Result<(),String>{
        if self.task.trim().is_empty()||self.cancel.load(Ordering::Acquire)||Instant::now()>=self.deadline{return Err("file operation cancelled or expired".into());}
        Ok(())
    }
}
pub struct FileTools{workspace:Workspace,ledger:FileLedger,tracking:BTreeMap<String,Tracker>}
struct Edit{original:Option<String>,updated:Option<String>,blind:bool}
impl FileTools{
    pub fn new(workspace:Workspace)->Self{Self{workspace,ledger:FileLedger::default(),tracking:BTreeMap::new()}}
    pub fn forget_task(&mut self,task:&str){self.ledger.forget_task(task);self.tracking.remove(task);}
    pub fn call(&mut self,name:&str,args:&Value,a:&mut Access<'_>)->Result<Value,String>{
        a.check()?;
        if !args.is_object()||!matches!(name,"read_file"|"search_files"|"write_file"|"patch"){return Err("invalid file invocation".into());}
        let mut request=args.clone();
        request["workspace"]=json!(self.workspace.root().to_str().ok_or("workspace path is not UTF-8")?);
        request["task"]=json!(a.task);
        a.gate.authorize(a.ctx,name,&request)?;a.check()?;
        let path=args["path"].as_str().unwrap_or("");
        match name{
            "read_file"=>{
                if path!="."{guards::validate_relative(path)?;}
                if !(a.readable)(path){return Err("file read denied".into());}
                let tracker=self.tracking.entry(a.task.into()).or_default();
                let value=operations::read_file(&self.workspace,&mut self.ledger,tracker,a.task,path,args,a.decoder,a.readable)?;
                a.check()?;Ok(value)
            }
            "search_files"=>{
                let (offset,limit)=models::normalize_search_pagination(&args["offset"],&args["limit"]);
                let path=if args.get("path").is_none(){"."}else{path};
                if path!="."{guards::validate_relative(path)?;}
                if !(a.readable)(path){return Err("search denied".into());}
                let order=args["order"].as_str().unwrap_or("discovery");
                if !matches!(order,"discovery"|"modified"){return Err("invalid order".into());}
                let q=SearchRequest{pattern:args["pattern"].as_str().ok_or("missing pattern")?,path,target:args["target"].as_str().unwrap_or("content"),
                    output_mode:args["output_mode"].as_str().unwrap_or("content"),file_glob:args["file_glob"].as_str(),
                    context:args["context"].as_u64().unwrap_or(0)as usize,offset,limit,hidden:args["hidden"]==true,modified:order=="modified"};
                let result=search::search(&self.workspace,&q,a.readable,a.matcher,a.deadline,a.cancel)?;
                Ok(result.to_dict(args["densify"]==true))
            }
            _=>self.edit(name,args,path,a)
        }
    }
    fn stage(&self,edits:&mut BTreeMap<String,Edit>,path:&str,a:&Access<'_>,whole:bool)->Result<(),String>{
        a.check()?;guards::validate_relative(path)?;
        if !(a.readable)(path)||!(a.writable)(path){return Err("workspace edit denied".into());}
        if edits.contains_key(path){return Ok(());}
        let original=operations::read_file_raw(&self.workspace,path)?;
        let version=original.as_ref().map(|v|digest(v.as_bytes()));
        self.ledger.decide(a.task,path,version.as_deref(),whole).map_err(|r|format!("stale write blocked ({r:?}), re-read the file"))?;
        let blind=!whole&&original.is_some()&&!self.ledger.has_complete_view(a.task,path);
        let bytes=edits.values().map(|e|e.original.as_ref().map_or(0,String::len)+e.updated.as_ref().map_or(0,String::len)).sum::<usize>();
        if bytes+original.as_ref().map_or(0,String::len)*2>MAX_BYTES*3{return Err("patch working set too large".into());}
        edits.insert(path.into(),Edit{updated:original.clone(),original,blind});Ok(())
    }
    fn edit(&mut self,name:&str,args:&Value,path:&str,a:&Access<'_>)->Result<Value,String>{
        let mut edits=BTreeMap::new();let mut note=None;
        if name=="write_file"{
            self.stage(&mut edits,path,a,true)?;
            let edit=edits.get_mut(path).ok_or("missing target")?;
            edit.updated=Some(operations::preserve(edit.original.as_deref(),args["content"].as_str().ok_or("missing content")?,true));
        }else{
            match v4a::patch_shape(args).ok_or("invalid patch shape")?{
                PatchShape::Replace=>{
                    self.stage(&mut edits,path,a,false)?;
                    let edit=edits.get_mut(path).ok_or("missing target")?;
                    let old=edit.original.as_deref().ok_or("missing file")?;
                    let change=fuzzy::fuzzy_find_and_replace(models::strip_bom(old),args["old_string"].as_str().ok_or("missing target")?,
                        args["new_string"].as_str().ok_or("missing replacement")?,args["replace_all"]==true)
                        .map_err(|err|{self.tracking.entry(a.task.into()).or_default().record_patch_failure(path);err})?;
                    note=Some(change.correction.unwrap_or(change.strategy));
                    edit.updated=Some(operations::preserve(Some(old),&change.content,false));
                }
                PatchShape::V4a=>{
                    for op in v4a::parse_v4a_patch(args["patch"].as_str().ok_or("missing patch")?)?{
                        self.stage(&mut edits,&op.path,a,false)?;
                        let edit=edits.get_mut(&op.path).ok_or("missing target")?;
                        match op.operation{
                            OperationType::Add=>{
                                if edit.updated.is_some(){return Err("target exists".into());}
                                edit.updated=Some(v4a::added_text(&op));
                            }
                            OperationType::Delete=>{edit.updated.take().ok_or("delete source missing")?;}
                            OperationType::Move=>{
                                let content=edit.updated.take().ok_or("move source missing")?;
                                let dst=op.new_path.as_deref().ok_or("missing move destination")?;
                                if dst==op.path{return Err("identical move paths".into());}
                                self.stage(&mut edits,dst,a,false)?;
                                let dest=edits.get_mut(dst).ok_or("missing move destination")?;
                                if dest.updated.is_some(){return Err("move destination exists".into());}
                                dest.updated=Some(content);
                            }
                            OperationType::Update=>{
                                let old=edit.updated.as_deref().ok_or("update source missing")?;
                                let changed=v4a::apply_update(&op,models::strip_bom(old))?;
                                edit.updated=Some(operations::preserve(Some(old),&changed,false));
                            }
                        }
                    }
                }
            }
        }
        edits.retain(|_,v|v.updated!=v.original);
        let mut lint_results=serde_json::Map::new();
        for (path,e) in &edits{
            if guards::protected_instruction(path)&&!(a.approve_protected)(path,e.original.as_deref(),e.updated.as_deref()){return Err("protected instruction approval required".into());}
            if let Some(text)=&e.updated{
                guards::check_write(path,text)?;
                if text.len()>MAX_BYTES{return Err("output too large".into());}
                lint_results.insert(path.clone(),lint::check(path,text,a.lint)?);
            }
            if self.workspace.sha256_of(path).map_err(|_|"cannot verify target")?!=e.original.as_ref().map(|s|digest(s.as_bytes())){return Err("target changed during validation".into());}
        }
        let mut modified=vec![];let mut created=vec![];let mut deleted=vec![];let mut written=0usize;
        // Write destinations before removing sources. Each replacement is atomic, a group is not.
        for (path,e) in edits.iter().filter(|(_,e)|e.updated.is_some()).chain(edits.iter().filter(|(_,e)|e.updated.is_none())){
            a.check()?;
            if !(a.writable)(path){return Err("write permission revoked".into());}
            let expected=e.original.as_ref().map(|s|digest(s.as_bytes()));
            let outcome=if let Some(new)=&e.updated{self.workspace.atomic_write(path,new.as_bytes(),expected.as_deref())}
                else{self.workspace.remove(path,expected.as_deref().ok_or("missing source")?)};
            for tracker in self.tracking.values_mut(){tracker.invalidate(path);}
            if outcome.is_err(){
                self.ledger.invalidate(path);
                return Ok(json!({"success":false,"error":"mutation failed, re-read affected paths","unverified_path":path,"files_modified":modified,"files_created":created,"files_deleted":deleted}));
            }
            if let Some(new)=&e.updated{
                self.ledger.wrote(a.task,path,&digest(new.as_bytes()),e.blind);
                written+=new.len();if expected.is_some(){modified.push(path.clone());}else{created.push(path.clone());}
            }else{self.ledger.invalidate(path);deleted.push(path.clone());}
        }
        Ok(json!({"success":true,"bytes_written":written,"verified":true,"files_modified":modified,"files_created":created,
            "files_deleted":deleted,"no_change":edits.is_empty(),"note":note,"lint":lint_results}))
    }
}
