use sha2::{Digest, Sha256};

pub fn sanitize_task_id_for_path(task_id: &str) -> String {
    if task_id.is_empty() {
        return "default".into();
    }
    let cleaned: String = task_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned == task_id && cleaned.len() <= 128 && !cleaned.ends_with('.') {
        return cleaned;
    }
    let digest = format!("{:x}", Sha256::digest(task_id.as_bytes()));
    let stem = cleaned[..cleaned.len().min(115)].trim_matches(['.', '_']);
    format!(
        "{}-{}",
        if stem.is_empty() { "task" } else { stem },
        &digest[..12]
    )
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn task_component() {
        let clean = sanitize_task_id_for_path;
        assert_eq!(clean(""), "default");
        assert_eq!(clean("a:b"), "a_b-6783a31eabf6");
        assert_eq!(clean(&"a".repeat(128)), "a".repeat(128));
        assert_eq!(clean(&"a".repeat(129)).len(), 128);
        assert!(clean("..").starts_with("task-"));
        assert!(clean("abc.").starts_with("abc-"));
        assert!(clean("日本/a").starts_with("a-"));
    }
}
