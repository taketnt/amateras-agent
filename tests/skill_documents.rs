use amateras_agent::tools::skill_manager_tool::{valid_component, SkillDocument};
fn doc(name: &str, desc: &str) -> String {
    format!("---\nname: {name}\ndescription: {desc}\n---\nInstructions")
}
fn parse(text: &str) -> SkillDocument {
    SkillDocument::parse(text).unwrap()
}

mod components {
    use super::*;
    #[test]
    fn simple() {
        assert!(valid_component("daily"))
    }
    #[test]
    fn numbers() {
        assert!(valid_component("123"))
    }
    #[test]
    fn digit_prefix() {
        assert!(valid_component("2day"))
    }
    #[test]
    fn dots() {
        assert!(valid_component("dev.tools"))
    }
    #[test]
    fn hyphen() {
        assert!(valid_component("a-b"))
    }
    #[test]
    fn underscore() {
        assert!(valid_component("a_b"))
    }
    #[test]
    fn all() {
        assert!(valid_component("a.4_b-x"))
    }
    #[test]
    fn limit() {
        assert!(valid_component(
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
        ))
    }
    #[test]
    fn empty() {
        assert!(!valid_component(""))
    }
    #[test]
    fn leading_dash() {
        assert!(!valid_component("-go"))
    }
    #[test]
    fn leading_dot() {
        assert!(!valid_component(".go"))
    }
    #[test]
    fn leading_underscore() {
        assert!(!valid_component("_go"))
    }
    #[test]
    fn capital() {
        assert!(!valid_component("Daily"))
    }
    #[test]
    fn unicode() {
        assert!(!valid_component("日報"))
    }
    #[test]
    fn slash() {
        assert!(!valid_component("a/b"))
    }
    #[test]
    fn backslash() {
        assert!(!valid_component("a\\b"))
    }
    #[test]
    fn absolute() {
        assert!(!valid_component("/tmp"))
    }
    #[test]
    fn escape() {
        assert!(!valid_component("../demo"))
    }
    #[test]
    fn trailing_space() {
        assert!(!valid_component("a "))
    }
    #[test]
    fn infix_space() {
        assert!(!valid_component("a b"))
    }
    #[test]
    fn colon() {
        assert!(!valid_component("file:path"))
    }
    #[test]
    fn tab() {
        assert!(!valid_component("a\tb"))
    }
    #[test]
    fn newline() {
        assert!(!valid_component("a\n"))
    }
    #[test]
    fn long() {
        assert!(!valid_component(
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx"
        ))
    }
    #[test]
    fn dollar() {
        assert!(!valid_component("a$b"))
    }
}

mod rejected {
    use super::*;
    #[test]
    fn empty() {
        assert_eq!(SkillDocument::parse(""), Err(400))
    }
    #[test]
    fn plain() {
        assert_eq!(SkillDocument::parse("Some text"), Err(400))
    }
    #[test]
    fn missing_end() {
        assert_eq!(
            SkillDocument::parse("---\nname: x\ndescription: test"),
            Err(400)
        )
    }
    #[test]
    fn missing_name() {
        assert_eq!(
            SkillDocument::parse("---\ndescription: demo\n---\nexample"),
            Err(400)
        )
    }
    #[test]
    fn missing_desc() {
        assert_eq!(SkillDocument::parse("---\nname: x\n---\ntext"), Err(400))
    }
    #[test]
    fn invalid_name() {
        assert_eq!(
            SkillDocument::parse("---\nname: ../demo\ndescription: test\n---\ntext"),
            Err(400)
        )
    }
    #[test]
    fn duplicate() {
        assert_eq!(
            SkillDocument::parse("---\nname: x\nname: y\ndescription: z\n---\ntext"),
            Err(400)
        )
    }
    #[test]
    fn sequence() {
        assert_eq!(SkillDocument::parse("---\n- x\n- z\n---\ntext"), Err(400))
    }
    #[test]
    fn mapping() {
        assert_eq!(
            SkillDocument::parse("---\nname: x\ndescription: [1,2]\n---\ntext"),
            Err(400)
        )
    }
    #[test]
    fn empty_body() {
        assert_eq!(
            SkillDocument::parse("---\nname: x\ndescription: y\n---\n  "),
            Err(400)
        )
    }
    #[test]
    fn malformed() {
        assert_eq!(
            SkillDocument::parse("---\nname: x\ndescription: y\nno colon\n---\ntext"),
            Err(400)
        )
    }
    #[test]
    fn merge() {
        assert_eq!(
            SkillDocument::parse("---\nname: x\ndescription: y\n<<: hidden\n---\nbody"),
            Err(400)
        )
    }
    #[test]
    fn tab() {
        assert_eq!(
            SkillDocument::parse("---\nname: x\n\tdescription: y\n---\ntext"),
            Err(400)
        )
    }
    #[test]
    fn blank_name() {
        assert_eq!(
            SkillDocument::parse("---\nname: ''\ndescription: test\n---\ntext"),
            Err(400)
        )
    }
}

mod documents {
    use super::*;
    #[test]
    fn basic() {
        assert_eq!(parse(&doc("demo", "Hello")).declared, "demo")
    }
    #[test]
    fn japanese() {
        assert_eq!(
            parse(&doc("demo", "日本語の説明")).description,
            "日本語の説明"
        )
    }
    #[test]
    fn bom() {
        assert_eq!(
            parse(&format!("\u{feff}{}", doc("demo", "Hello"))).declared,
            "demo"
        )
    }
    #[test]
    fn crlf() {
        assert_eq!(
            parse(&doc("demo", "Hello").replace('\n', "\r\n")).description,
            "Hello"
        )
    }
    #[test]
    fn nul() {
        assert!(SkillDocument::parse(&(doc("demo", "Hello") + "\0")).is_err())
    }
    #[test]
    fn folded() {
        assert_eq!(
            parse(&doc("demo", ">\n  hello\n  there")).description,
            "hello there"
        )
    }
    #[test]
    fn literal() {
        assert_eq!(
            parse(&doc("demo", "|\n  hello\n  there")).description,
            "hello\nthere"
        )
    }
    #[test]
    fn description_max() {
        assert_eq!(
            parse(&doc("demo", &"文".repeat(1024)))
                .description
                .chars()
                .count(),
            1024
        )
    }
    #[test]
    fn description_over() {
        assert_eq!(
            SkillDocument::parse(&doc("demo", &"文".repeat(1025))),
            Err(400)
        )
    }
    #[test]
    fn body_max() {
        let mut s = doc("a", "b");
        s.push_str(&"日".repeat(100000 - s.len()));
        assert_eq!(parse(&s).declared, "a")
    }
    #[test]
    fn body_over() {
        let s = doc("a", "b") + "日".repeat(100000).as_str();
        assert_eq!(SkillDocument::parse(&s), Err(400))
    }
    #[test]
    fn budget_equal() {
        assert!(parse(&doc("a", "読書")).check_budget(2, None).is_ok())
    }
    #[test]
    fn budget_over() {
        assert_eq!(parse(&doc("a", "読書")).check_budget(1, None), Err(400))
    }
    #[test]
    fn unchanged() {
        let old = doc("a", "Long");
        assert!(parse(&old).check_budget(1, Some(&old)).is_ok())
    }
    #[test]
    fn changed() {
        let old = doc("a", "Long");
        assert_eq!(
            parse(&doc("a", "New")).check_budget(1, Some(&old)),
            Err(400)
        )
    }
    #[test]
    fn invalid_old() {
        assert_eq!(
            parse(&doc("a", "Long")).check_budget(1, Some("missing")),
            Err(400)
        )
    }
}
