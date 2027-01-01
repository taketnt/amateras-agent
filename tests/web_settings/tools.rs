use amateras_agent::{
    hermes_cli::{
        tools_config::Catalog,
        web_routers::{
            _common::ProfileSettings,
            tools::{ModelCatalog, ToolDashboard, ToolEnvironment, ToolGroup, ToolProfile},
        },
    },
    tools::toolsets::Toolsets,
};
use serde_json::json;
pub fn dashboard<'a>(
    s: &'a dyn ProfileSettings,
    t: &'a Toolsets,
    e: &'a dyn ToolEnvironment,
) -> ToolDashboard<'a> {
    let builtin = [
        "web",
        "browser",
        "image_gen",
        "video_gen",
        "file",
        "tts",
        "computer_use",
    ];
    let mut groups = std::collections::BTreeMap::new();
    for name in builtin.into_iter().chain(["stt"]) {
        let mut g = ToolGroup {
            label: name.to_uppercase(),
            platform: "cli".into(),
            platform_label: "CLI".into(),
            description: format!("Manage {name}"),
            ..Default::default()
        };
        g.providers = match name {
            "web" => vec![
                json!({"name":"Exa","web_backend":"exa","badge":"Cloud","tag":"Search","env_vars":[{"key":"EXA_API_KEY","value":"never_return","url":"https://example.org","prompt":"Access"},{"key":"CUSTOM","aliases":["ALIAS"]}],"alt_env_vars":[{"key":"ALT"}],"token":"never_return"}),
                json!({"name":"Private","managed_nous_feature":"search","web_backend":"exa","env_vars":[{"key":"HIDDEN"}]}),
                json!({"name":"Login","requires_nous_auth":true,"post_setup":"openai_codex"}),
            ],
            "image_gen" | "video_gen" => {
                let field = if name == "image_gen" {
                    "image_gen_plugin_name"
                } else {
                    "video_gen_plugin_name"
                };
                for id in ["alpha", "beta"] {
                    g.models.insert(id.into(),ModelCatalog{entries:[("fast".into(),json!({"display":"Quick","speed":"rapid","strengths":"draft","price":"low","token":"never_return"})),("pro".into(),json!({}))].into(),default:Some("fast".into())});
                }
                vec![
                    json!({"name":"One",(field):"alpha"}),
                    json!({"name":"Two",(field):"beta","post_setup":"openai_codex"}),
                ]
            }
            "browser" => {
                vec![json!({"name":"Local","browser_engine":"auto","post_setup":"chromium"})]
            }
            "computer_use" => vec![
                json!({"name":"Native","computer_use_backend":"native","post_setup":"cua_driver"}),
            ],
            "stt" => vec![json!({"name":"Voice","stt_provider":"local"})],
            "tts" => vec![json!({"name":"Speaker","tts_provider":"speaker"})],
            _ => vec![],
        };
        groups.insert(name.into(), g);
    }
    let profile = ToolProfile {
        settings: s,
        catalog: Catalog {
            groups: t,
            builtin: builtin.map(String::from).into(),
            plugins: Default::default(),
        },
        groups,
        installed: Default::default(),
        environment: e,
        os: "linux",
        auto_stt: Some("local"),
    };
    ToolDashboard {
        profiles: [("home".into(), profile)].into(),
        default_profile: "home",
        writable: true,
    }
}
