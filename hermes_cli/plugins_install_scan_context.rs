//! Structural context for host-supplied scanner results. Classification alone never suppresses a finding.
fn parts(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .map(str::to_ascii_lowercase)
        .collect()
}

pub fn is_doc_prose(path: &str) -> bool {
    let p = parts(path);
    let Some((file, dirs)) = p.split_last() else {
        return false;
    };
    matches!(
        file.rsplit_once('.').map(|x| x.1),
        Some("md" | "txt" | "rst" | "html")
    ) && !matches!(file.as_str(), "skill.md" | "after-install.md")
        && !dirs
            .iter()
            .any(|d| matches!(d.as_str(), "skills" | "optional-skills"))
}

fn yaml(name: &str) -> bool {
    name.ends_with(".yaml") || name.ends_with(".yml")
}

pub fn is_ci_workflow(path: &str) -> bool {
    let p = parts(path);
    p.last().is_some_and(|s| s == ".gitlab-ci.yml")
        || (p.len() == 3 && p[0] == ".github" && p[1] == "workflows" && yaml(&p[2]))
}

pub fn is_locale_catalog(path: &str) -> bool {
    let p = parts(path);
    p.len() == 2 && p[0] == "locales" && yaml(&p[1])
}

pub fn is_test_tree(path: &str) -> bool {
    let p = parts(path);
    let Some((file, dirs)) = p.split_last() else {
        return false;
    };
    dirs.first().is_some_and(|d| {
        matches!(
            d.as_str(),
            "tests" | "test" | "testing" | "spec" | "specs" | "fixtures"
        )
    }) || dirs
        .iter()
        .any(|d| matches!(d.as_str(), "__tests__" | "__fixtures__" | "__mocks__"))
        || file.starts_with("test_")
        || file.starts_with("tests_")
        || file.rsplit_once('.').is_some_and(|(base, ext)| {
            !ext.is_empty()
                && ["_test", "_tests", ".test", ".spec"]
                    .iter()
                    .any(|suffix| base.ends_with(*suffix))
        })
}

pub fn logical_line(lines: &[&str], index: usize) -> String {
    let mut out = Vec::new();
    for part in lines.iter().skip(index).take(9) {
        let line = part.trim_end();
        out.push(line.trim_end_matches('\\'));
        if !line.ends_with('\\') {
            break;
        }
    }
    out.join(" ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Context {
    pub documentation: bool,
    pub workflow: bool,
    pub catalog: bool,
    pub test: bool,
    pub code: bool,
}

pub fn classify(path: &str) -> Context {
    Context {
        documentation: is_doc_prose(path),
        workflow: is_ci_workflow(path),
        catalog: is_locale_catalog(path),
        test: is_test_tree(path),
        code: matches!(
            path.to_ascii_lowercase().rsplit_once('.').map(|x| x.1),
            Some("py" | "js" | "ts" | "sh" | "bash" | "rb" | "pl" | "php" | "rs")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instruction_files_are_not_documentation() {
        assert!(!is_doc_prose("skills/tool/readme.md"));
        assert!(!is_doc_prose("docs/AFTER-INSTALL.md"));
        assert!(is_doc_prose("docs/a.rst"));
        assert!(is_ci_workflow(".github/workflows/ci.yml"));
        assert!(is_test_tree("src/a.test.ts"));
        assert_eq!(logical_line(&["a\\", "b", "c"], 0), "a b");
    }
}
