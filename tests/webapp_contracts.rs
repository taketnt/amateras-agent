use amateras_agent::hermes_cli::{
    web_deps::Invocation,
    web_models,
    web_server::{resolve, routes, Matched},
    web_server_app::App,
    web_server_surface::AppState,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
fn app(surface: &str) -> Value {
    App::new("https://gateway.example", "/mount/", 100_000, surface)
        .unwrap()
        .openapi()
}
fn call(request: &Matched) -> Invocation<'_> {
    Invocation {
        request,
        principal: None,
        json: None,
        raw: &[],
        content_type: None,
    }
}
#[test]
fn schema_routes() {
    for surface in ["gateway", "webapp"] {
        let doc = app(surface);
        let state = AppState {
            ui_surface: Some(surface),
            gateway_runner: true,
            auth_required: true,
        };
        assert_eq!(doc["servers"][0]["url"], "/mount");
        let mut ids = BTreeSet::new();
        for route in routes() {
            assert!(!route.router.is_empty());
            let path = route.pattern.replace(":path}", "}");
            let op = if route.method == "WEBSOCKET" {
                &doc["x-websockets"][&path]
            } else {
                &doc["paths"][&path][route.method.to_ascii_lowercase()]
            };
            assert_eq!(!op.is_null(), state.visible(route), "{route:?}");
            if op.is_null() {
                continue;
            }
            assert!(ids.insert(op["operationId"].as_str().unwrap()));
            assert_eq!(op["x-handler"], route.operation);
            let mut names = BTreeSet::new();
            for p in op["parameters"].as_array().unwrap() {
                let name = p["name"].as_str().unwrap();
                assert!(names.insert(name));
                if p["in"] == "path" {
                    assert!(path.contains(&format!("{{{name}}}")));
                    assert_eq!(p["required"], true)
                }
            }
        }
    }
}
#[test]
fn schema_references() {
    fn visit(v: &Value, doc: &Value) {
        if let Some(r) = v["$ref"].as_str() {
            assert!(doc.pointer(r.strip_prefix('#').unwrap()).is_some(), "{r}")
        }
        match v {
            Value::Object(o) => {
                for x in o.values() {
                    visit(x, doc)
                }
            }
            Value::Array(a) => {
                for x in a {
                    visit(x, doc)
                }
            }
            _ => {}
        }
    }
    let doc = app("webapp");
    visit(&doc, &doc);
    let schemas = &doc["components"]["schemas"];
    for &(name, strict, fields) in web_models::MODELS {
        let s = &schemas[name];
        assert_eq!(s["additionalProperties"], !strict);
        for field in fields {
            assert_eq!(
                s["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(field.name)),
                field.required
            );
            assert!(s["properties"][field.name].is_object());
        }
    }
}
#[test]
fn schema_limits_and_access() {
    let doc = app("gateway");
    let paths = &doc["paths"];
    assert_eq!(paths["/api/health"]["get"]["x-auth-required"], false);
    assert_eq!(paths["/api/sessions"]["get"]["x-auth-required"], true);
    assert_eq!(
        paths["/auth/native/token"]["post"]["x-max-body-bytes"],
        65536
    );
    assert_eq!(
        paths["/api/peer/{path}"]["get"]["parameters"][0]["x-capture-path"],
        true
    );
    assert!(paths["/api/chat/file-upload"].is_null());
    assert!(doc["x-websockets"]["/api/ws"].is_object());
    assert!(paths["/api/ws"]["websocket"].is_null());
}
#[test]
fn schema_upload() {
    let doc = app("webapp");
    let schema = &doc["paths"]["/api/files/upload-stream"]["post"]["requestBody"]["content"]
        ["multipart/form-data"]["schema"];
    assert_eq!(schema["required"], json!(["file", "path"]));
    assert_eq!(schema["properties"]["overwrite"]["default"], true);
}
#[test]
fn request_defaults() {
    for r in routes() {
        for p in r.params.iter().chain(r.form) {
            if let Some(s) = p.default {
                assert!(!p.required && p.decode(s).is_some(), "{r:?}")
            }
        }
    }
    let req = resolve("GET", "/api/sessions?full=yes&source=cli&other=unused", "").unwrap();
    let args = call(&req).arguments().unwrap();
    assert_eq!(
        args,
        json!({"limit":20,"offset":0,"min_messages":0,"archived":"exclude","order":"created","full":true,"source":"cli"})
    );
    assert!(!req.query.contains_key("limit"));
}
#[test]
fn request_reject_invalid() {
    for target in [
        "/api/sessions?limit=101",
        "/api/sessions?full=maybe",
        "/api/sessions?offset=-1",
    ] {
        let req = resolve("GET", target, "").unwrap();
        assert_eq!(call(&req).arguments(), Err(422));
    }
    let req = resolve("GET", "/api/peer/a/b?path=other", "").unwrap();
    assert_eq!(call(&req).arguments(), Err(400));
}
#[test]
fn request_form() {
    let req = resolve("POST", "/api/files/upload-stream?overwrite=false", "").unwrap();
    let host = call(&req);
    assert_eq!(host.arguments().unwrap(), json!({}));
    assert_eq!(host.form_arguments(&Default::default()), Err(422));
    let mut fields = [("path".into(), "dest".into())].into();
    assert_eq!(
        host.form_arguments(&fields).unwrap(),
        json!({"path":"dest","overwrite":true})
    );
    fields.insert("overwrite".into(), "0".into());
    assert_eq!(host.form_arguments(&fields).unwrap()["overwrite"], false);
}
#[test]
fn request_socket() {
    let req = resolve(
        "WEBSOCKET",
        "/api/ws?token=hidden&ticket=one&internal=true",
        "",
    )
    .unwrap();
    assert_eq!(call(&req).arguments().unwrap(), json!({}));
}

fn scoped(method: &str, target: &str) -> Result<(), u16> {
    use amateras_agent::hermes_cli::dashboard_auth::{
        base::{Principal, Source},
        native_http,
    };
    let p = Principal {
        provider: "local".into(),
        user: "alice".into(),
        profile: Some("work".into()),
        source: Source::Native,
        local_owner: false,
    };
    native_http::check_profile_scope(&p, &resolve(method, target, "")?, None)
}
#[test]
fn policy_collections() {
    let doc = app("webapp");
    for (method, suffix, key) in [
        ("GET", "sessions", "profile"),
        ("GET", "sessions/sidebar", "recents_profile"),
        ("GET", "projects/tree", "profile"),
        ("POST", "sessions/pull-requests", "profile"),
    ] {
        let path = format!("/api/profiles/{suffix}");
        assert_eq!(
            doc["paths"][&path][method.to_ascii_lowercase()]["x-scoped-profile-selector"],
            key
        );
        assert_eq!(scoped(method, &path), Err(403));
        for name in ["other", "all", "current", ""] {
            assert_eq!(scoped(method, &format!("{path}?{key}={name}")), Err(403));
        }
        assert_eq!(scoped(method, &format!("{path}?{key}=work")), Ok(()));
    }
}
#[test]
fn policy_registry() {
    for (method, path) in [
        ("POST", "/api/profiles"),
        ("POST", "/api/profiles/active"),
        ("POST", "/api/profiles/import"),
        ("DELETE", "/api/profiles/work"),
        ("PATCH", "/api/profiles/work"),
    ] {
        assert_eq!(scoped(method, path), Err(403))
    }
    assert_eq!(scoped("GET", "/api/profiles/active"), Ok(()));
    assert_eq!(scoped("GET", "/api/profiles/work/soul"), Ok(()));
}
#[test]
fn policy_backup() {
    let target = "/api/ops/backup/chunk?archive=demo";
    let req = resolve("GET", target, "").unwrap();
    assert_eq!(call(&req).arguments().unwrap()["length"], 8388608);
    for field in ["length=0", "length=8388609", "offset=-1"] {
        let req = resolve("GET", &format!("{target}&{field}"), "").unwrap();
        assert_eq!(call(&req).arguments(), Err(422))
    }
}
