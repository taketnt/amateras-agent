//! Validation of locally supplied channel records. No registry or remote lookup.
use serde_json::Value;

pub const MAX_SEQUENCE: u64 = u32::MAX as u64;
pub const MAX_METADATA: usize = 4 * 1024 * 1024;

fn reserved(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || matches!(
            lower.as_bytes(),
            [b'c', b'o', b'm', b'1'..=b'9'] | [b'l', b'p', b't', b'1'..=b'9']
        )
}

pub fn validate_name(name: &str) -> Result<&str, &'static str> {
    if name.len() > 32
        || reserved(name)
        || !name.split('-').all(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
        })
    {
        return Err("invalid channel name");
    }
    Ok(name)
}

fn identifier(s: &str, punctuation: &[u8]) -> bool {
    s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || punctuation.contains(&c))
}

pub fn validate_repository(repo: &str) -> bool {
    repo.split_once('/')
        .is_some_and(|(user, name)| identifier(user, b"_-") && identifier(name, b"_.-"))
}

fn hex(s: &str, length: usize) -> bool {
    s.len() == length
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn require_commit(s: &str) -> bool {
    hex(s, 40)
}
pub fn require_sha256(s: &str) -> bool {
    hex(s, 64)
}

pub fn channel_key(name: &str) -> Result<String, &'static str> {
    Ok(format!("releases/channels/{}.json", validate_name(name)?))
}

pub fn artifact_key(key: &str) -> Result<&str, &'static str> {
    if !key.starts_with("releases/")
        || key.split('/').any(|p| {
            p.is_empty()
                || p.ends_with('.')
                || reserved(p.split('.').next().unwrap_or_default())
                || !p
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
        })
    {
        return Err("invalid artifact key");
    }
    Ok(key)
}

pub fn package_versions(sequence: u64) -> Option<(String, String)> {
    (1..=MAX_SEQUENCE).contains(&sequence).then(|| {
        (
            format!("0.0.{sequence}"),
            format!("0.{}.{}.0", sequence / 65536, sequence % 65536),
        )
    })
}

pub fn valid_branch(branch: &str) -> bool {
    identifier(branch, b"_./-")
        && !branch.contains("..")
        && !branch.contains("//")
        && !branch.ends_with(['/', '.'])
        && !branch.ends_with(".lock")
}

fn head_sequence(head: &Value) -> Result<u64, &'static str> {
    let id = head["buildId"].as_str().ok_or("missing build ID")?;
    if !hex(id, 32)
        || head["manifestKey"] != format!("releases/channel-builds/{id}/build.json")
        || !head["sha256"].as_str().is_some_and(require_sha256)
    {
        return Err("invalid channel head");
    }
    head["sequence"]
        .as_u64()
        .filter(|n| (1..=MAX_SEQUENCE).contains(n))
        .ok_or("invalid head sequence")
}

fn valid_identity(v: &Value) -> bool {
    let field = |key: &str| v[key].as_str().unwrap_or("");
    let check = |s: &str, min: usize, max: usize, extra: &[u8], lower: bool| {
        (min..=max).contains(&s.len())
            && identifier(s, extra)
            && (!lower || !s.bytes().any(|b| b.is_ascii_uppercase()))
    };
    let alpha = |s: &str| s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic);
    hex(field("token"), 16)
        && check(field("displayName"), 1, 80, b" ._-", false)
        && ["appNamePascal", "artifactNamePascal"]
            .iter()
            .all(|k| alpha(field(k)) && check(field(k), 1, 64, b"", false))
        && alpha(field("appId"))
        && check(field("appId"), 3, 128, b".-", true)
        && alpha(field("msixAppIdWithOrg"))
        && check(field("msixAppIdWithOrg"), 3, 50, b".-", false)
        && alpha(field("cliName"))
        && check(field("cliName"), 1, 64, b"-", true)
        && alpha(field("windowsExecutableName"))
        && check(field("windowsExecutableName"), 1, 80, b" ._-", false)
}

pub fn validate_record(record: &Value, name: &str, repository: &str) -> Result<(), &'static str> {
    if record["schema"].as_u64() != Some(1)
        || record["name"] != validate_name(name)?
        || !validate_repository(repository)
        || !record["repository"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(repository))
        || record.get("identity").is_none()
        || record.get("head").is_none()
        || !record["revision"]
            .as_u64()
            .is_some_and(|n| (1..(1u64 << 53)).contains(&n))
        || !matches!(record["state"].as_str(), Some("active" | "retired"))
    {
        return Err("invalid channel record or authority");
    }
    let next = record["nextSequence"]
        .as_u64()
        .filter(|n| (1..=MAX_SEQUENCE + 1).contains(n))
        .ok_or("invalid allocation sequence")?;
    if !record["head"].is_null() && head_sequence(&record["head"])? >= next {
        return Err("head was not allocated");
    }
    match record["policy"].as_str() {
        Some("source-branch")
            if record["head"].is_null()
                && record["identity"].is_null()
                && record["delivery"]["kind"] == "source-branch"
                && record["delivery"]["branch"]
                    .as_str()
                    .is_some_and(valid_branch) => {}
        Some("preview" | "stable-release" | "canary-release")
            if valid_identity(&record["identity"]) => {}
        _ => return Err("invalid channel delivery"),
    }
    if record["state"] == "retired" {
        validate_name(
            record["destination"]
                .as_str()
                .ok_or("missing destination")?,
        )?;
        head_sequence(&record["destinationHead"])?;
        let version = record["minimumVersion"].as_str().unwrap_or("");
        if version.split('.').count() != 3
            || !version.split('.').all(|s| {
                !s.is_empty()
                    && (s == "0" || !s.starts_with('0'))
                    && s.bytes().all(|b| b.is_ascii_digit())
            })
            || record["receiverProtocol"].as_u64() != Some(1)
            || !matches!(
                record["receiver"]["kind"].as_str(),
                Some("in-place" | "discontinued")
            )
            || record["lastHead"] != record["head"]
        {
            return Err("invalid retirement");
        }
    }
    Ok(())
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ChannelResolution {
        requested: serde_json::Map<String, serde_json::Value>,
        terminal: serde_json::Map<String, serde_json::Value>,
        manifest: Option<serde_json::Map<String, serde_json::Value>>,
    }
}

crate::native::failure::named! {
    ChannelError: ["ValueError", "Exception"],
    ChannelNotFound: ["ChannelError", "ValueError", "Exception"],
}

crate::native::inputs::fields! {
    Request {
        archive_ref ["archiveRef"],
        build_id ["buildId"],
        bundle_env ["bundleEnv"],
        channel,
        commit,
        identity,
        public_base ["publicBase"],
        release_tag ["releaseTag"],
        repository,
        sequence,
        source_version ["sourceVersion"],
        version,
        windows_version ["windowsVersion"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        delivery,
        destination,
        destination_head ["destinationHead"],
        head,
        last_head ["lastHead"],
        minimum_version ["minimumVersion"],
        name,
        next_sequence ["nextSequence"],
        policy,
        receiver,
        receiver_protocol ["receiverProtocol"],
        repository,
        revision,
        state,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        packages,
        receiver_protocol ["receiverProtocol"],
        request,
    }
    Value {
        app_id ["appId"],
        build_id ["buildId"],
        cli_name ["cliName"],
        display_name ["displayName"],
        msix_app_id_with_org ["msixAppIdWithOrg"],
        schema,
        sequence,
        sha256,
        windows_executable_name ["windowsExecutableName"],
    }
}

crate::native::inputs::required! {
    Head {
        manifest_key ["manifestKey"],
        sequence,
        sha256,
    }
    Manifest {
        receiver_protocol ["receiverProtocol"],
        request,
    }
    Record {
        destination,
        head,
        identity,
        name,
        next_sequence ["nextSequence"],
        policy,
        receiver_protocol ["receiverProtocol"],
        repository,
        state,
    }
    Request {
        build_id ["buildId"],
        channel,
        controller_commit ["controllerCommit"],
        identity,
        release_tag ["releaseTag"],
        version,
    }
    Requested {
        destination_head ["destinationHead"],
        minimum_version ["minimumVersion"],
        receiver_protocol ["receiverProtocol"],
        repository,
        state,
    }
    Value {
        schema,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Manifest {
        receiver_protocol ["receiverProtocol"],
    }
    Request {
        controller_commit ["controllerCommit"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Artifact {
        key,
        sha256,
        size,
    }
    Delivery {
        branch,
        kind,
    }
    Feed {
        channel,
        key,
    }
    Package {
        artifact,
        feed,
        identity,
        version,
    }
    Receiver {
        kind,
    }
    Record {
        identity,
    }
    Value {
        manifest_key ["manifestKey"],
    }
}

crate::native::inputs::checks! {
    Delivery {
        kind_is_not_source_branch ["kind"] ne => "source-branch",
    }
    Feed {
        channel_is_not_stable ["channel"] ne => "stable",
    }
    Record {
        identity_is_not_null ["identity"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validate_paths_and_versions() {
        for bad in ["", "COM1", "con", "beta--test", "aux", "lpt9"] {
            assert!(validate_name(bad).is_err());
        }
        for bad in [
            "releases/../secret",
            "releases/NUL.txt",
            "releases/a//x",
            "releases/a.",
        ] {
            assert!(artifact_key(bad).is_err());
        }
        assert_eq!(package_versions(65537).unwrap().1, "0.1.1.0");
        assert_eq!(package_versions(MAX_SEQUENCE + 1), None);
    }

    #[test]
    fn source_channels_have_no_artifacts() {
        let mut v = json!({"schema":1,"name":"main","repository":"taketnt/amateras-agent",
            "revision":1,"nextSequence":1,"state":"active","head":null,"identity":null,
            "policy":"source-branch","delivery":{"kind":"source-branch","branch":"main"}});
        assert!(validate_record(&v, "main", "taketnt/amateras-agent").is_ok());
        v["delivery"]["branch"] = json!("../main");
        assert!(validate_record(&v, "main", "taketnt/amateras-agent").is_err());
    }
}
