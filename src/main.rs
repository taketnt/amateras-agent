#![forbid(unsafe_code)]
use amateras_agent::{session, Agent, Provider};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

struct Stdio;
impl Provider for Stdio {
    fn complete(&mut self, history: &[Value]) -> Result<Value, String> {
        let request = json!({"messages":history,"tools":[{"type":"function","function":{
            "name":"todo_list","description":"Read, replace, or merge the session task list by id.",
            "parameters":{"type":"object","properties":{"merge":{"type":"boolean"},"todos":{"type":"array","items":{"type":"object","properties":{
                "id":{"type":"string"},"content":{"type":"string"},"parent":{"type":"string"},"status":{"enum":["pending","in_progress","completed","cancelled"]}
            }}}}}
        }}]});
        let mut out = io::stdout().lock();
        writeln!(out, "{request}")
            .and_then(|_| out.flush())
            .map_err(|e| e.to_string())?;
        drop(out);
        let mut line = String::new();
        let n = io::stdin()
            .lock()
            .take(1048577)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if n == 0 || n > 1048576 {
            return Err("missing or oversized response".into());
        }
        let msg: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        Ok(if msg.get("choices").is_some() {
            msg["choices"][0]["message"].clone()
        } else {
            msg
        })
    }
}
use std::io::Read;
fn run() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, prompt] if cmd == "chat" => {
            let answer = Agent::default().turn(prompt, &mut Stdio, 12)?;
            println!("{}", json!({"answer":answer}));
        }
        [cmd, key] if cmd == "profile" => println!(
            "{}",
            json!({"gateway":session::profile_from_session_key(key),"storage":session::session_key_profile(key)})
        ),
        [cmd] if cmd == "--help" => {
            println!("amateras chat PROMPT (JSON Lines over stdio) | profile KEY")
        }
        _ => return Err("usage: amateras chat PROMPT | profile KEY".into()),
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1)
    }
}
