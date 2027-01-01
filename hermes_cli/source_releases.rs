//! Resolve only published releases of the configured public project.
use super::{github_api::Reader, release_channels::require_commit};
use serde_json::Value;

pub const OFFICIAL_REPOSITORY: &str = "taketnt/amateras-agent";

fn version(s: &str) -> bool {
    let Some(numbers) = s.strip_prefix('v') else {
        return false;
    };
    numbers.split('.').count() == 3
        && numbers
            .split('.')
            .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
}

fn timestamp(s: &str) -> bool {
    s.len() == 16
        && s.starts_with("20")
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 => b == b'T',
            15 => b == b'Z',
            _ => b.is_ascii_digit(),
        })
}

pub fn valid_tag(tag: &str, channel: &str) -> bool {
    match channel {
        "stable" => version(tag),
        "canary" => {
            tag.strip_prefix("canary.")
                .and_then(|s| s.split_once('-'))
                .is_some_and(|(date, v)| timestamp(date) && version(v))
                || tag
                    .split_once("+canary.")
                    .is_some_and(|(v, date)| version(v) && timestamp(date))
        }
        _ => false,
    }
}

pub fn published(release: &Value, channel: &str) -> bool {
    release["draft"] == false
        && release["prerelease"] == (channel == "canary")
        && release["tag_name"]
            .as_str()
            .is_some_and(|s| valid_tag(s, channel))
}

fn published_tag(reader: &mut impl Reader, channel: &str) -> Result<String, String> {
    if channel == "stable" {
        let row = reader.get("releases/latest")?;
        if published(&row, channel) {
            return Ok(row["tag_name"].as_str().unwrap().into());
        }
    } else if channel == "canary" {
        for page in 1..=10 {
            let data = reader.get(&format!("releases?per_page=100&page={page}"))?;
            let rows = data.as_array().ok_or("invalid release list")?;
            if let Some(row) = rows.iter().find(|r| published(r, channel)) {
                return Ok(row["tag_name"].as_str().unwrap().to_owned());
            }
            if rows.len() < 100 {
                break;
            }
        }
    }
    Err("no published release for this channel".into())
}

pub fn resolve_source_release(
    reader: &mut impl Reader,
    channel: &str,
) -> Result<(String, String), String> {
    let tag = published_tag(reader, channel)?;
    let commit = reader.get(&format!("commits/{tag}"))?;
    let sha = commit["sha"]
        .as_str()
        .filter(|s| require_commit(s))
        .ok_or("invalid release commit")?;
    let reference = reader.get(&format!("git/ref/tags/{tag}"))?;
    if reference["ref"] != format!("refs/tags/{tag}") {
        return Err("unexpected release reference".into());
    }
    let mut object = reference["object"].clone();
    for _ in 0..5 {
        let id = object["sha"]
            .as_str()
            .filter(|s| require_commit(s))
            .ok_or("invalid tag object")?;
        match object["type"].as_str() {
            Some("commit") if sha == id => return Ok((tag, sha.to_owned())),
            Some("tag") => {
                let nested = reader.get(&format!("git/tags/{id}"))?;
                if nested["sha"] != id {
                    return Err("unexpected tag identity".into());
                }
                object = nested["object"].clone();
            }
            _ => return Err("published commit and tag disagree".into()),
        }
    }
    Err("too many nested release tags".into())
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct SourceTarget {
        requested_channel: String,
        channel: String,
        repository: String,
        commit: Option<String> => null,
        branch: Option<String> => null,
        version: Option<String> => null,
        build_id: Option<String> => null,
        ahead: bool => false,
        ahead_proven: bool => false,
    }
}

crate::native::patterns::compiled!(
    GITHUB_ORIGIN_PATTERN,
    r#"(?i)\A(?:^(?:https://github\.com/|git@github\.com:|ssh://git@github\.com/)([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+?)(?:\.git)?/?$)\z"#
);

crate::native::patterns::compiled!(SHA_PATTERN, r#"\A(?:[0-9a-f]{40})\z"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        commit,
        tag,
    }
}

pub const TAG_PROBE_ATTEMPTS: usize = 3;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Fields {
        content,
        name,
    }
}

crate::native::inputs::required! {
    Current {
        commit,
    }
    CurrentManifest {
        request,
    }
    Data {
        commit,
        tag,
    }
    Delivery {
        branch,
        kind,
    }
    Release {
        tag_name,
    }
    Request {
        build_id ["buildId"],
        commit,
        repository,
        sequence,
        source_version ["sourceVersion"],
    }
    Terminal {
        head,
        name,
        policy,
        repository,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Commit {
        sha,
    }
    Project {
        version,
    }
    Release {
        draft,
        prerelease,
        tag_name,
    }
}

crate::native::inputs::checks! {
    Release {
        draft_is_false ["draft"] eq => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tags_are_not_evidence_of_publication() {
        assert!(!published(
            &json!({"tag_name":"v1.2.3","draft":true,"prerelease":false}),
            "stable"
        ));
        assert!(valid_tag("canary.20260101T011001Z-v1.2.3", "canary"));
        assert!(!valid_tag("v1.2.3", "canary"));
    }

    #[test]
    fn reject_retargeted_release() {
        struct Mock;
        impl Reader for Mock {
            fn get(&mut self, path: &str) -> Result<Value, String> {
                Ok(match path {
                    "releases/latest" => {
                        json!({"tag_name":"v1.2.3","draft":false,"prerelease":false})
                    }
                    "commits/v1.2.3" => json!({"sha":"a".repeat(40)}),
                    "git/ref/tags/v1.2.3" => {
                        json!({"ref":"refs/tags/v1.2.3","object":{"type":"commit","sha":"b".repeat(40)}})
                    }
                    _ => panic!(),
                })
            }
        }
        assert!(resolve_source_release(&mut Mock, "stable").is_err());
    }
}
