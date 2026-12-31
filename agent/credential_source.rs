#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    EntraId,
    VertexOauth,
    KeyCommand,
    MinimaxOauth,
    Manual,
    Environment,
    External,
}
impl Source {
    pub fn parse(source: &str) -> Self {
        match source.trim() {
            "entra-id" => Self::EntraId,
            "vertex-oauth" => Self::VertexOauth,
            "key-cmd" => Self::KeyCommand,
            "minimax-oauth" => Self::MinimaxOauth,
            s if s == "manual" || s.starts_with("manual:") => Self::Manual,
            s if s.starts_with("env:") => Self::Environment,
            _ => Self::External,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::EntraId => "Microsoft Entra ID",
            Self::VertexOauth => "Vertex OAuth",
            Self::KeyCommand => "key command",
            Self::MinimaxOauth => "MiniMax OAuth",
            Self::Manual => "manual",
            Self::Environment => "environment",
            Self::External => "token provider",
        }
    }
}
