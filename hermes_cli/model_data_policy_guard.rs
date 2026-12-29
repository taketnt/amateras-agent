//! A locally evaluated warning for explicit training tiers, including custom routes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DataTrainingWarning {
    pub model: String,
    pub provider: String,
    pub message: &'static str,
}

const CONTRIBUTOR_MESSAGE: &str = "!!! CONTRIBUTOR TIER — TRAINS ON YOUR DATA !!!\n\n\
Selecting Meta's contributor tier permits Meta to use your prompts and completions to train \
future models. Do not use confidential, proprietary, personal or otherwise sensitive data. \
Choose the standard variant without the -contributor suffix to avoid this training tier.\n\n\
Confirm only if training on your prompts and completions is acceptable.";

pub fn data_training_warning(
    model_name: &str,
    provider: Option<&str>,
    _base_url: Option<&str>,
) -> Option<DataTrainingWarning> {
    let model = model_name.trim();
    model
        .split('-')
        .any(|part| part.eq_ignore_ascii_case("contributor"))
        .then(|| DataTrainingWarning {
            model: model.to_owned(),
            provider: provider.unwrap_or_default().trim().to_owned(),
            message: CONTRIBUTOR_MESSAGE,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_segment_survives_routing() {
        let w = data_training_warning(" meta/muse-Contributor-v2 ", Some(" custom "), None)
            .unwrap();
        assert_eq!(w.provider, "custom");
        assert_eq!(w.model, "meta/muse-Contributor-v2");
        assert!(data_training_warning("muse-contributor", None, None).is_some());
        for name in ["", " ", "muse-contributors", "noncontributor"] {
            assert!(data_training_warning(name, None, None).is_none());
        }
    }
}
