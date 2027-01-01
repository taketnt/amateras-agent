use serde_json::{json, Value};
pub fn state(names: &[&str]) -> Value {
    let mut v = json!({"generation":1,"installed":{},"staged":{},"mcp_owners":{}});
    for name in names.iter().copied() {
        let repo = format!("https://example.org/org/{name}");
        v["installed"][name] = json!({"class":"git","source":repo,"revision":"a".repeat(40),"manifest":{"name":name},
            "owned":true,"running":false,"dirty":false,"pinned":false,"revoked":false,"aliases":[],
            "ownership_complete":true,"portable_servers":[],"remaining_keys":[],"toolset_shared":false});
        v["staged"][name] = json!({"class":"git","repo":repo,"revision":"b".repeat(40),"digest":"c".repeat(64),
            "manifest":{"name":name},"scan":"clean","local":true,"revoked":false,"compatible":true,"verified":true});
    }
    v
}
