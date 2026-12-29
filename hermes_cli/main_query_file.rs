//! Read a single prompt verbatim, without shell interpolation.
use std::{fs, io::Read};

#[derive(Debug, PartialEq, Eq)]
pub struct QueryFileError {
    pub exit_code: i32,
    pub message: String,
}

impl std::fmt::Display for QueryFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for QueryFileError {}

pub fn read_query_file(
    query: &mut Option<String>,
    query_file: Option<&str>,
    stdin: impl Read,
) -> Result<(), QueryFileError> {
    let Some(path) = query_file.filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    if path == "-" {
        read_with(query, path, stdin, false)
    } else {
        check_exclusive(query)?;
        let file = fs::File::open(path).map_err(|e| read_error(path, e))?;
        read_with(query, path, file, true)
    }
}

fn check_exclusive(query: &Option<String>) -> Result<(), QueryFileError> {
    if query.as_ref().is_some_and(|s| !s.is_empty()) {
        return Err(QueryFileError {
            exit_code: 2,
            message: "Error: -q/--query and --query-file are mutually exclusive".into(),
        });
    }
    Ok(())
}

fn read_error(path: &str, err: std::io::Error) -> QueryFileError {
    QueryFileError {
        exit_code: 2,
        message: format!("Error: cannot read --query-file {path}: {err}"),
    }
}

fn read_with(
    query: &mut Option<String>,
    path: &str,
    mut input: impl Read,
    file: bool,
) -> Result<(), QueryFileError> {
    check_exclusive(query)?;
    let mut bytes = vec![];
    input
        .read_to_end(&mut bytes)
        .map_err(|e| read_error(path, e))?;
    let mut text = String::from_utf8_lossy(&bytes);
    if file {
        let stripped = text.strip_prefix('\u{feff}').unwrap_or(&text);
        text = stripped.replace("\r\n", "\n").replace('\r', "\n").into();
    }
    if text.trim().is_empty() {
        return Err(QueryFileError {
            exit_code: 2,
            message: format!("Error: --query-file {path} is empty"),
        });
    }
    *query = Some(text.into_owned());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_decoding_and_stdin_do_not_interpolate() {
        let mut query = None;
        let bytes = b"\xef\xbb\xbf\"$(literal)\"\r\n\xff\r";
        read_with(&mut query, "prompt", &bytes[..], true).unwrap();
        assert_eq!(query.as_deref(), Some("\"$(literal)\"\n\u{fffd}\n"));
        query = None;
        read_query_file(&mut query, Some("-"), &bytes[..]).unwrap();
        assert_eq!(
            query.as_deref(),
            Some("\u{feff}\"$(literal)\"\r\n\u{fffd}\r")
        );
    }

    #[test]
    fn errors_have_cli_exit_status_and_do_not_replace_a_query() {
        let mut query = Some("old".to_string());
        read_query_file(&mut query, None, std::io::empty()).unwrap();
        let err = read_query_file(&mut query, Some("missing"), std::io::empty()).unwrap_err();
        assert!(err.message.contains("mutually exclusive"));
        assert_eq!(err.exit_code, 2);
        assert_eq!(query.as_deref(), Some("old"));
        let err = read_query_file(&mut None, Some("-"), &b" \t\n"[..]).unwrap_err();
        assert_eq!(err.exit_code, 2);
        assert!(err.message.contains("empty"));
    }
}
