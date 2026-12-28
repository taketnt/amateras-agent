use super::{Finding, Path};

pub(in super::super) fn check(path: &Path, text: &str, line: usize, out: &mut Vec<Finding>) {
    super::check_original(path, text, line, out);
    if text
        .split("-----BEGIN ")
        .skip(1)
        .any(|s| s.starts_with("PRIVATE KEY-----") || s.contains(" PRIVATE KEY-----"))
    {
        out.push(Finding {
            id: "secret.pem.v1",
            line,
            advice: "Keep private keys in a secret store.",
        });
    }
    if path.extension().is_some_and(|ext| ext == "rs")
        && !text.starts_with("//")
        && text
            .split("//")
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<String>()
            .contains(".danger_accept_invalid_certs(true)")
    {
        out.push(Finding {
            id: "rust.tls.v1",
            line,
            advice: "Keep certificate checks enabled and add the required root certificate.",
        });
    }
}
