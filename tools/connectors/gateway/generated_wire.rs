//! Search and guide payload fields. Each tuple defines Rust name, wire alias, shape and default JSON.
pub type Field = (&'static str, &'static str, &'static str, &'static str);
pub fn fields(model: &str) -> Option<&'static [Field]> {
    Some(match model {
        "ConnectorSearchQuery" => &[
            ("use_case", "useCase", "str", ""),
            ("known_fields", "knownFields", "?str", "null"),
        ],
        "ConnectorSearchRequest" => &[("queries", "queries", "list[ConnectorSearchQuery]", "")],
        "ConnectorToolSchema" => &[
            ("connector", "connector", "str", ""),
            ("tool", "tool", "str", ""),
            ("description", "description", "str", "\"\""),
            ("input_schema", "inputSchema", "dict[str, Any]", "{}"),
            ("file_downloadable", "fileDownloadable", "?bool", "null"),
        ],
        "SearchToolSchema" => &[
            ("connector", "connector", "str", ""),
            ("tool", "tool", "str", ""),
            ("description", "description", "str", "\"\""),
            ("input_schema", "inputSchema", "dict[str, Any]", "{}"),
            ("file_downloadable", "fileDownloadable", "?bool", "null"),
            ("source", "source", "str", "\"composio\""),
            ("search_hint", "searchHint", "?str", "null"),
            ("display_name", "displayName", "?str", "null"),
            ("skill", "skill", "?str", "null"),
            ("toolkit_complete", "toolkitComplete", "bool", "false"),
        ],
        "ConnectorSearchResult" => &[
            ("index", "index", "int", ""),
            ("use_case", "useCase", "?str", "null"),
            ("tools", "tools", "?list[str]", "null"),
            ("related_tools", "relatedTools", "list[str]", "[]"),
            ("connectors", "connectors", "list[str]", "[]"),
            ("guidance", "guidance", "?str", "null"),
            ("plan_steps", "planSteps", "?list[str]", "null"),
            ("pitfalls", "pitfalls", "?list[str]", "null"),
            ("error", "error", "?str", "null"),
        ],
        "ConnectorConnectionStatus" => &[
            ("connector", "connector", "str", ""),
            ("connected", "connected", "?bool", "null"),
            ("description", "description", "str", "\"\""),
            ("display_name", "displayName", "?str", "null"),
        ],
        "SearchSourceStatus" => &[
            ("status", "status", "str", ""),
            ("code", "code", "?str", "null"),
        ],
        "ConnectorSearchResponse" => &[
            ("results", "results", "list[ConnectorSearchResult]", "[]"),
            ("schemas", "schemas", "dict[str, SearchToolSchema]", "{}"),
            (
                "known_connectors",
                "knownConnectors",
                "list[status_or_name]",
                "[]",
            ),
            ("sources", "sources", "dict[str, SearchSourceStatus]", "{}"),
            (
                "connections",
                "connections",
                "list[ConnectorConnectionStatus]",
                "[]",
            ),
            ("next_steps", "nextSteps", "list[str]", "[]"),
        ],
        "GatewaySkillLinkedFiles" => &[
            ("references", "references", "list[str]", "[]"),
            ("examples", "examples", "list[str]", "[]"),
        ],
        "GatewaySkillGuideResponse" => &[
            ("format", "format", "int", ""),
            ("name", "name", "str", ""),
            ("version", "version", "str", ""),
            ("content", "content", "str", ""),
            (
                "linked_files",
                "linked_files",
                "GatewaySkillLinkedFiles",
                "",
            ),
        ],
        "GatewaySkillFileResponse" => &[
            ("format", "format", "int", ""),
            ("name", "name", "str", ""),
            ("version", "version", "str", ""),
            ("content", "content", "str", ""),
            ("file", "file", "str", ""),
        ],
        "GatewaySkillNotFoundResponse" => &[("error", "error", "str", "")],
        _ => return None,
    })
}
