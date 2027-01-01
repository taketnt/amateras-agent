use amateras_agent::hermes_cli::github_pr_preview::{body_excerpt, PublicGithub, Reference, Reply};
use serde_json::{json, Value};
use std::time::Duration;

fn reference() -> Reference {
    Reference::new("Owner", "repo", "18").unwrap()
}
fn normalized(raw: Value) -> Value {
    reference().normalize(&raw).unwrap()
}
mod validation {
    use super::*;
    #[test]
    fn url() {
        assert_eq!(
            reference().api_url(),
            "https://api.github.com/repos/Owner/repo/pulls/18"
        )
    }
    #[test]
    fn trim() {
        assert_eq!(
            Reference::new(" Owner ", " repo\t", "\n18 ").unwrap(),
            reference()
        )
    }
    #[test]
    fn min() {
        assert!(Reference::new("a", "b", "1").is_ok())
    }
    #[test]
    fn max() {
        assert!(Reference::new(&"a".repeat(39), &"x".repeat(100), "2147483647").is_ok())
    }
    #[test]
    fn combined() {
        assert!(Reference::new("a-b-C1", ".test_x-7", "999").is_ok())
    }
    #[test]
    fn name_limit() {
        assert_eq!(Reference::new(&"a".repeat(40), "repo", "1"), Err(400))
    }
    #[test]
    fn repo_limit() {
        assert_eq!(Reference::new("a", &"b".repeat(101), "1"), Err(400))
    }
    #[test]
    fn name_chars() {
        for owner in [
            "", "-name", "name-", "a--b", "a_b", "a/b", ".", "a b", "a:b", "試験", "a.b", "a\nb",
            "%2F",
        ] {
            assert_eq!(Reference::new(owner, "r", "1"), Err(400), "{owner}")
        }
    }
    #[test]
    fn repo_chars() {
        for repo in [
            "",
            ".",
            "..",
            "a b",
            "a/b",
            "a\\b",
            "x?query",
            "repo#fragment",
            "user@name",
            "a:repo",
            "abc%0a",
            "文",
        ] {
            assert_eq!(Reference::new("x", repo, "1"), Err(400), "{repo}")
        }
    }
    #[test]
    fn number_range() {
        for number in [
            "",
            "0",
            "01",
            "00001",
            "-1",
            "+1",
            "1.0",
            "1e2",
            "2147483648",
            "4294967296",
            "12345678901",
            "２",
            "²",
            "1\n2",
            "1/2",
        ] {
            assert_eq!(Reference::new("x", "repo", number), Err(400), "{number}")
        }
    }
}
mod excerpts {
    use super::*;
    fn excerpt(s: &str) -> String {
        body_excerpt(s, 280)
    }
    #[test]
    fn empty() {
        assert_eq!(excerpt("  \r\n\t"), "")
    }
    #[test]
    fn whitespace() {
        assert_eq!(
            excerpt("  one   two\nthree\t  four  "),
            "one two three four"
        )
    }
    #[test]
    fn unicode_space() {
        assert_eq!(excerpt("one\u{3000}two"), "one two")
    }
    #[test]
    fn comment() {
        assert_eq!(excerpt("one<!-- ignore -->two"), "one two")
    }
    #[test]
    fn repeated() {
        assert_eq!(excerpt("a<!-- x -->b<!--y-->c"), "a b c")
    }
    #[test]
    fn unclosed() {
        assert_eq!(excerpt("keep <!-- do not show"), "keep")
    }
    #[test]
    fn multiline() {
        assert_eq!(excerpt("ok<!-- line\nline -->after"), "ok after")
    }
    #[test]
    fn link() {
        assert_eq!(
            excerpt("Open [the issue](https://example.invalid) now"),
            "Open the issue now"
        )
    }
    #[test]
    fn images() {
        assert_eq!(
            excerpt("A![alt](https://example.invalid/img.png)B![](x)"),
            "A B"
        )
    }
    #[test]
    fn tags() {
        assert_eq!(
            excerpt("one<br>two<a href='test'>three</a>"),
            "one two three"
        )
    }
    #[test]
    fn headings() {
        assert_eq!(excerpt("# Title\n## Details\nbody\n   ###### Foot"), "body")
    }
    #[test]
    fn hash() {
        assert_eq!(
            excerpt("fixed #45\n#12 bug\n####### many"),
            "fixed #45 #12 bug ####### many"
        )
    }
    #[test]
    fn code_heading() {
        assert_eq!(excerpt("    # example"), "# example")
    }
    #[test]
    fn emphasis() {
        assert_eq!(
            excerpt("**hello** __world__ \u{60}code\u{60}"),
            "hello world code"
        )
    }
    #[test]
    fn combinations() {
        assert_eq!(
            excerpt("## Changes\n<!-- template -->\n**new** [docs](url) ![img](x)\n\n<em>now</em>"),
            "new docs now"
        )
    }
    #[test]
    fn short_limit() {
        assert_eq!(body_excerpt("one two three", 8), "one two…")
    }
    #[test]
    fn punctuation() {
        assert_eq!(body_excerpt("one, two three", 6), "one…")
    }
    #[test]
    fn no_space() {
        assert_eq!(body_excerpt("abcdef", 3), "abc…")
    }
    #[test]
    fn exact() {
        assert_eq!(body_excerpt("hello", 5), "hello")
    }
    #[test]
    fn unicode_cut() {
        assert_eq!(body_excerpt("日本語🦀", 3), "日本語…")
    }
    #[test]
    fn input_bound() {
        let body = format!("{}hidden", "a".repeat(8192));
        assert_eq!(body_excerpt(&body, 10000), "a".repeat(8192))
    }
    #[test]
    fn malformed_html() {
        assert_eq!(excerpt("3 < 4 > 2"), "3 < 4 > 2")
    }
    #[test]
    fn incomplete_link() {
        assert_eq!(excerpt("[left](open"), "[left](open")
    }
    #[test]
    fn image_limit() {
        let body = format!("![{}](img)", "a".repeat(257));
        assert_eq!(excerpt(&body), body)
    }
}
mod fields {
    use super::*;
    #[test]
    fn minimum() {
        let result = normalized(json!({"title":"  Test "}));
        assert_eq!(
            result,
            json!({"owner":"Owner","repo":"repo","number":18,"title":"Test","state":"open","draft":false,
"merged":false,"headRef":"","baseRef":"","author":"","bodyExcerpt":"","url":"https://github.com/Owner/repo/pull/18",
"isPrivate":false,"additions":null,"deletions":null,"changedFiles":null,"updatedAt":""})
        )
    }
    #[test]
    fn full() {
        let r = normalized(
            json!({"title":"t","user":{"login":"alice"},"head":{"ref":"feature"},"base":{"ref":"main","repo":{"full_name":"Org/Project","private":true}},"updated_at":"2026-01-02","body":"hello","changed_files":1,"additions":4,"deletions":2}),
        );
        assert_eq!(r["owner"], "Org");
        assert_eq!(r["repo"], "Project");
        assert_eq!(r["isPrivate"], true);
        assert_eq!(r["author"], "alice");
        assert_eq!(r["baseRef"], "main");
        assert_eq!(r["headRef"], "feature");
        assert_eq!(r["bodyExcerpt"], "hello");
        assert_eq!(r["updatedAt"], "2026-01-02");
        assert_eq!(r["additions"], 4);
        assert_eq!(r["deletions"], 2);
        assert_eq!(r["changedFiles"], 1)
    }
    #[test]
    fn draft() {
        assert_eq!(
            normalized(json!({"title":"t","draft":true}))["state"],
            "draft"
        )
    }
    #[test]
    fn closed() {
        assert_eq!(
            normalized(json!({"title":"t","draft":true,"state":"CLOSED"}))["state"],
            "closed"
        )
    }
    #[test]
    fn merged() {
        assert_eq!(
            normalized(json!({"title":"t","draft":true,"state":"closed","merged":true}))["state"],
            "merged"
        )
    }
    #[test]
    fn merged_at() {
        let r = normalized(json!({"title":"t","merged_at":"now"}));
        assert_eq!(r["merged"], true);
        assert_eq!(r["state"], "merged")
    }
    #[test]
    fn null_merge() {
        assert_eq!(
            normalized(json!({"title":"t","merged_at":null}))["merged"],
            false
        )
    }
    #[test]
    fn wrong_types() {
        let r = normalized(
            json!({"title":"t","body":1,"base":false,"user":null,"head":[],"additions":true,"deletions":"1","changed_files":3.5}),
        );
        for key in ["additions", "deletions", "changedFiles"] {
            assert!(r[key].is_null())
        }
        for key in ["headRef", "author", "baseRef", "bodyExcerpt"] {
            assert_eq!(r[key], "")
        }
    }
    #[test]
    fn title_required() {
        for v in [
            json!(null),
            json!([]),
            json!({}),
            json!({"title":""}),
            json!({"title":" "}),
            json!({"title":1}),
        ] {
            assert_eq!(reference().normalize(&v), Err(502))
        }
    }
    #[test]
    fn ignores_foreign_url() {
        let r = normalized(json!({"title":"t","html_url":"https://example.invalid","number":22}));
        assert_eq!(r["url"], "https://github.com/Owner/repo/pull/18")
    }
    #[test]
    fn bad_canonical() {
        let r = normalized(json!({"title":"t","base":{"repo":{"full_name":"bad/x/y"}}}));
        assert_eq!(r["repo"], "repo")
    }
    #[test]
    fn bounded_body() {
        let r = normalized(json!({"title":"t","body":"x".repeat(300)}));
        assert_eq!(r["bodyExcerpt"].as_str().unwrap().chars().count(), 281)
    }
    #[test]
    fn extra_fields() {
        let r = normalized(
            json!({"title":"t","labels":["private"],"user":{"email":"private"},"comments_url":"private"}),
        );
        assert!(!r.to_string().contains("private"))
    }
}
mod headers {
    use super::*;
    fn response(status: u16, headers: &[(&str, &str)]) -> Reply {
        Reply {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }
    fn delay(status: u16, headers: &[(&str, &str)]) -> Option<u64> {
        response(status, headers)
            .cooldown(1000.)
            .map(|d| d.as_secs())
    }
    #[test]
    fn limited() {
        assert_eq!(delay(429, &[]), Some(60))
    }
    #[test]
    fn plain_forbidden() {
        assert_eq!(delay(403, &[]), None)
    }
    #[test]
    fn forbidden_limit() {
        assert_eq!(delay(403, &[("x-ratelimit-remaining", "0")]), Some(60))
    }
    #[test]
    fn mixed_case() {
        assert_eq!(delay(403, &[("Retry-AFTER", " 130 ")]), Some(130))
    }
    #[test]
    fn lower_bound() {
        assert_eq!(delay(429, &[("retry-after", "2")]), Some(60))
    }
    #[test]
    fn upper_bound() {
        assert_eq!(delay(429, &[("retry-after", "99999")]), Some(3600))
    }
    #[test]
    fn reset() {
        assert_eq!(delay(429, &[("X-RateLimit-Reset", "1500")]), Some(500))
    }
    #[test]
    fn past() {
        assert_eq!(delay(429, &[("X-RateLimit-Reset", "500")]), Some(60))
    }
    #[test]
    fn date() {
        assert_eq!(
            delay(429, &[("Retry-After", "Thu, 01 Jan 1970 00:20:00 GMT")]),
            Some(200)
        )
    }
    #[test]
    fn invalid() {
        assert_eq!(
            delay(
                429,
                &[("Retry-After", "bad"), ("x-ratelimit-reset", "1310")]
            ),
            Some(310)
        )
    }
    #[test]
    fn non_finite() {
        assert_eq!(delay(429, &[("Retry-After", "NaN")]), Some(60))
    }
    #[test]
    fn precedence() {
        assert_eq!(
            delay(429, &[("Retry-After", "70"), ("x-ratelimit-reset", "1350")]),
            Some(70)
        )
    }
    #[test]
    fn reserve() {
        assert_eq!(
            delay(
                200,
                &[("X-RateLimit-Remaining", "9"), ("X-RateLimit-Limit", "100")]
            ),
            Some(60)
        )
    }
    #[test]
    fn exact_reserve() {
        assert_eq!(
            delay(
                200,
                &[
                    ("X-RateLimit-Remaining", "10"),
                    ("X-RateLimit-Limit", "100")
                ]
            ),
            None
        )
    }
    #[test]
    fn unknown_limit() {
        assert_eq!(delay(200, &[("X-RateLimit-Remaining", "0")]), None)
    }
    #[test]
    fn zero_limit() {
        assert_eq!(
            delay(
                200,
                &[("X-RateLimit-Remaining", "0"), ("X-RateLimit-Limit", "0")]
            ),
            None
        )
    }
    #[test]
    fn no_cooldown() {
        assert_eq!(delay(500, &[("retry-after", "120")]), None)
    }
    #[test]
    fn success() {
        let r = PublicGithub::parse(
            b"HTTP/2 200\r\nContent-Type: application/json\r\n\r\n{\"title\":\"test\"}",
        )
        .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.data["title"], "test");
        assert!(r.headers.is_empty())
    }
    #[test]
    fn interim() {
        let r = PublicGithub::parse(b"HTTP/1.1 100 Continue\r\n\r\nHTTP/2 200\r\n\r\n{}").unwrap();
        assert_eq!(r.status, 200)
    }
    #[test]
    fn restricted() {
        let r = PublicGithub::parse(
            b"HTTP/2 403\r\nRetry-After: 171\r\nSet-Cookie: private\r\n\r\nerror",
        )
        .unwrap();
        assert!(r.limited());
        assert_eq!(r.cooldown(0.), Some(Duration::from_secs(171)));
        assert_eq!(r.headers.len(), 1);
        assert!(r.data.is_null())
    }
    #[test]
    fn not_json() {
        assert!(PublicGithub::parse(b"HTTP/2 200\r\n\r\nnot json").is_none())
    }
    #[test]
    fn broken() {
        for data in ["", "bad\r\n\r\nfoo", "HTTP/1.1 200", "HTTP/2 bad\r\n\r\n{}"] {
            assert!(PublicGithub::parse(data.as_bytes()).is_none())
        }
    }
}
