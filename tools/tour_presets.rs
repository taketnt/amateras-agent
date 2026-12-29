#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TourPreset {
    Quick,
    Full,
}
impl TourPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quick => "quick",
            Self::Full => "full",
        }
    }
}
impl std::str::FromStr for TourPreset {
    type Err = &'static str;
    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "quick" => Ok(Self::Quick),
            "full" => Ok(Self::Full),
            _ => Err("unknown tour preset"),
        }
    }
}
impl std::fmt::Display for TourPreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
#[test]
fn preset_round_trip() {
    for label in ["quick", "full"] {
        assert_eq!(label.parse::<TourPreset>().unwrap().to_string(), label);
    }
    assert!("Quick".parse::<TourPreset>().is_err());
}
