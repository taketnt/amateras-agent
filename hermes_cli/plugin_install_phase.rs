//! Stable progress identifiers shared by plugin installation and gateway clients.
use std::fmt;
use std::str::FromStr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstallPhase {
    Downloading,
    PythonPackages,
    LoadingTools,
}

impl InstallPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Downloading => "downloading",
            Self::PythonPackages => "python_packages",
            Self::LoadingTools => "loading_tools",
        }
    }
}

impl fmt::Display for InstallPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for InstallPhase {
    type Err = &'static str;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "downloading" => Ok(Self::Downloading),
            "python_packages" => Ok(Self::PythonPackages),
            "loading_tools" => Ok(Self::LoadingTools),
            _ => Err("unknown plugin installation phase"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_names_round_trip() {
        for name in ["downloading", "python_packages", "loading_tools"] {
            assert_eq!(name.parse::<InstallPhase>().unwrap().to_string(), name);
        }
        assert!("loading".parse::<InstallPhase>().is_err());
    }
}
