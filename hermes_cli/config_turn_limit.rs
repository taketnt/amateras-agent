pub const TURN_LIMIT_UNLIMITED: isize = isize::MAX;

pub fn turn_limit_label(limit: isize) -> String {
    if limit == TURN_LIMIT_UNLIMITED {
        "unlimited".into()
    } else {
        limit.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_resolved_sentinel_means_unlimited() {
        assert_eq!(turn_limit_label(isize::MAX), "unlimited");
        assert_eq!(turn_limit_label(0), "0");
        assert_eq!(turn_limit_label(-1), "-1");
    }
}
