use serde_json::{json, Value};
pub const REPO: &str = "https://example.org/org/search.git";
pub fn pin() -> Value {
    json!({"name":"exa","repo":REPO,"sha":"a".repeat(40),"platforms":["macos"]})
}
pub fn request() -> Value {
    json!({"catalog_name":"exa","ref":"a".repeat(40)})
}
pub fn inventory() -> Value {
    json!({"generation":5,"installed":{},"staged":{"exa":{
        "files":["plugin.yaml","__init__.rs","desktop/plugin.js"],
        "manifest":{"name":"exa","capabilities":["tools.override","PRIVATE","tools.override"]},
        "verified":true,"local":true,"revoked":false,"compatible":true,"scan":"clean",
        "repo":REPO,"class":"catalog","catalog_pin":"a".repeat(40),"revision":"a".repeat(40),
        "digest":"b".repeat(64),"desktop_digest":"c".repeat(64),"desktop_regular":true,"desktop_bytes":1024
    }},"desktop_installed":{},"desktop_root":"/profile/desktop-plugins"})
}
pub fn old() -> Value {
    json!({"regular":true,"owned":true,"digest":"d".repeat(64),"desktop_digest":"c".repeat(64)})
}
