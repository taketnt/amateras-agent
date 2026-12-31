//! Wording of non-final acknowledgements. A user handoff takes precedence
//! over a plan: the synthetic follow-up is never user consent.
use regex_lite::Regex;
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($source).expect(stringify!($name)));
    };
}

pattern!(QUOTES, r#""[^"\n]*"|“[^”\n]*”|`[^`\n]*`|‘[^’\n]*’"#);
pattern!(
    FUTURE,
    r"\b(i['’]ll|i will|let me|i can do that|i can help with that)\b"
);
pattern!(
    ACTION,
    concat!(
        r"\b(?:re-?)?(?:look into|look at|inspect|scan|check|analyz|review|explore|read|open",
        r"|run|test|fix|debug|search|find|walkthrough|report back|summarize)"
    )
);
pattern!(
    WORKSPACE,
    concat!(
        r"directory|current dir|cwd|repo(?:sitories|sitory|s)?|codebases?|projects?|folders?",
        r"|filesystems?|file tree|files|path(?:s|names?)?"
    )
);

pub(crate) fn unquoted(text: &str) -> String {
    QUOTES.replace_all(text, "\"\"").into_owned()
}

fn future(text: &str) -> bool {
    FUTURE
        .find_iter(text)
        .any(|m| m.as_str() != "let me" || !text[m.end()..].starts_with(" know"))
}
fn actions(text: &str) -> impl Iterator<Item = &str> {
    ACTION
        .find_iter(text)
        .filter(move |m| {
            !m.as_str().ends_with("read")
                || !["y", "ily", "iness"]
                    .iter()
                    .any(|s| text[m.end()..].starts_with(s))
        })
        .map(|m| m.as_str())
}

pub(crate) fn workspace(text: &str) -> bool {
    WORKSPACE.find_iter(text).any(|m| {
        let in_profiles = m.as_str() == "files" && text[..m.start()].ends_with("pro");
        let has_suffix = text[m.end()..].starts_with(|c: char| c.is_ascii_alphabetic());
        !(in_profiles || has_suffix)
    })
}

macro_rules! reply {
    () => {concat!(r"(?:explicit |clear |next |final )?(?:approval|permission|go-ahead|go|ok|okay|confirmation|consent",
    r"|authori[sz]ation|decision|choice|selection|answer|reply|response|input|instructions?|signal|call|word)\b")};
}
pattern!(
    GATE,
    concat!(
        r"\b(?:once|after|until|as soon as)\s+you\s+(?:decide|choose|pick|reply|respond|let me know)\b",
        r"|\b(?:once|after|until|as soon as|when|whenever|if|unless)\s+you(?:\s+(?:explicitly\s+|separately\s+)?",
        r#"(?:approve|confirm|authori[sz]e|agree|say (?:so|go|yes|the word)|give (?:me|the go|your)|tell me)\b"#,
        r#"|(?:['’]ve| have)\s+(?:approved|confirmed|authori[sz]ed|agreed|decided|replied|responded|told me|given me)\b"#,
        r#"|(?:['’]d| would)\s+(?:like|prefer|rather)\b|\s+(?:want|prefer)\b| say "")"#,
        r"|\b(?:once|as soon as)\s+you\s+(?:send|share|provide|upload)\b",
        r"|\b(?:once|after|when|as soon as) i (?:have|get) your ",
        reply!(),
        r"|\b(?:pending|only with|with) your ",
        reply!(),
        r"|\bif (?:that|this|it)(?:['’]s| is| works| sounds) (?:ok|okay|fine|good|all right|alright|for) (?:with |by |to )?you\b"
    )
);
pattern!(
    EVENT,
    concat!(
        r"\b(?:that|which|what|where|how|why|whether)\b.*\b(?:happens?|fails?|crash(?:es)?|breaks?|appears?|shows?",
        r"|opens?|runs?|fires?|occurs?|changes?|loads?|renders?|is|are|gets?)\b"
    )
);
pattern!(
    UI_OBJECT,
    r"^ (?:the|a|an) (?:[\w-]+ ){0,2}(?:dialog|popup|modal|window|menu|button|form)\b"
);
pattern!(LIMIT, r"\b(?:without|not|nothing|no|never)\b|n['’]t\b");
pattern!(LEAD, r"\b(?:will|can|let me)\b|['’]ll\b");

pattern!(
    GREEN_LIGHT,
    r"\b(?:give|send)\s+(?:me\s+)?(?:a\s+|the\s+|your\s+)?(?:clear\s+|explicit\s+)?(?:go-ahead|go|green light)\b"
);
pattern!(READY, r"\bwhen(?:ever)? ready\b");
pattern!(SELF, r"^(?:then |next,? |now )?(?:i\b|let me\b)");
pattern!(
    ASK,
    concat!(
        r"(?:^|[,;:—–-]\s*|\b(?:please|just|and|or|then|so)\s+)(?:(?:let me know|tell me)\s+(?:when|once|which|whether|what|how|if you)\b",
        r#"|(?:say|reply|respond)\s+(?:with\b|when\b|once\b|go\b|the word\b|["“'‘`*]))"#,
        r"|\b(?:please|explicitly)\s+(?:explicitly\s+)?(?:confirm|approve|authori[sz]e|initiate|choose|pick|select|decide|reply|respond)\b",
        r"|\b(?:when|whenever|once|if)\s+you(?:['’]re| are)\s+(?:ready|happy|good to go)\b|\bready when you are\b",
        r"|^(?:which|what|where|when|how)\b[^?]*\b(?:do|would|will|can|could|did|are) you\b[^?]*\?",
        r"|\b(?:shall|should|may|can) i\b[^?]*\?|\b(?:do you want|would you like|want) me to\b[^?]*\?",
        r"|^(?:can|could) you\b[^?]*\?|\bok(?:ay)? to (?:proceed|start|continue|go)\b[^?]*\?",
        r"|^(?:(?:for now|next|now|so|then),?\s+)?(?:i['’]ll |i will |i['’]m |i am |let me )?(?:now )?",
        r"(?:(?:pause|stop|hold)(?: here)? and )?(?:(?:wait|hold|holding|pause|pausing|waiting)(?: here)? (?:for|on|until) (?:you\b|your ",
        reply!(),
        r")|await(?:ing)? your ",
        reply!(),
        r")",
        r"|^(?:(?:next|now|so),? )?i(?: will|['’]ll)?(?: now)? need (?:you to\b|your ",
        reply!(),
        r")",
        r"|\bi (?:won['’]t|will not) .*\b(?:until|unless|before) you\b"
    )
);
pattern!(
    OPTIONAL,
    r"\b(?:let me know|tell me) if you(?:['’]d| would)? (?:want|like|need|have|prefer|see|notice|find|spot) "
);
pattern!(REQUIRED, r"^(?:me to|that|it|this)\b");
pattern!(
    REQUEST,
    r"^(?:please|give|send|say|reply|respond|tell me|let me know)\b"
);
pattern!(
    CHANGE,
    r"\b(?:chang|edit|modif|writ|delet|remov|deploy|push|commit|merg|install|touch|appl(?:y|i)|publish|releas|migrat|production)"
);
pattern!(
    MEANWHILE,
    r"\b(?:meanwhile|in the meantime|while (?:you|i wait)|right now)\b"
);
pattern!(
    WORKS,
    r"\bi (?:will|can)\b|\blet me\b|\bi['’]ll\b|\bi(?:['’]m| am) \w+ing\b"
);
pattern!(ONGOING, r"^\w+ing\b.*\bnow$");
pattern!(BREAK, r#"([.!?…])["'”’)*_`]*\s+|;\s+|\n+|,? but (i\b)"#);

pattern!(
    EXPLICIT_WAIT,
    r"\b(?:await(?:ing)?|wait(?:ing)? for|pending|subject to) (?:your )?(?:approval|permission|confirmation|consent|authori[sz]ation)\b"
);

fn asks(s: &str) -> bool {
    ASK.is_match(s)
        || EXPLICIT_WAIT.is_match(s)
        || (READY.is_match(s) && !SELF.is_match(s))
        || GREEN_LIGHT
            .find_iter(s)
            .any(|m| !s[..m.start()].ends_with("you "))
}

fn announces(s: &str) -> bool {
    actions(s).next().is_some()
        && (future(s) || ONGOING.is_match(s.trim_end_matches(['.', '!', '…'])))
}

fn gated(s: &str) -> bool {
    let Some(gate) = GATE.find(s) else {
        return false;
    };
    let (before, after) = (&s[..gate.start()], &s[gate.end()..]);
    if !LEAD.is_match(s) || EVENT.is_match(before) || UI_OBJECT.is_match(after) {
        return false;
    }
    let separate = LEAD.is_match(after) && !actions(before).any(|a| actions(after).any(|b| a == b));
    !(announces(before) && (LIMIT.is_match(before) || separate))
}

fn later_change(s: &str, earlier: &str) -> bool {
    if OPTIONAL
        .find_iter(s)
        .any(|m| !REQUIRED.is_match(&s[m.end()..]))
    {
        return true;
    }
    if REQUEST.is_match(s) && !s.contains(" before ") {
        return false;
    }
    CHANGE.is_match(s) && !CHANGE.find_iter(s).any(|m| earlier.contains(m.as_str()))
}

/// A handoff is a veto, never a cue to act. Ignore quoted examples and
/// distinguish permission for a later change from work already announced.
pub fn waits_on_user(text: &str) -> bool {
    let plain = unquoted(&text.to_lowercase());
    waits_in_plain(&plain)
}

pub(crate) fn waits_in_plain(plain: &str) -> bool {
    let separated = BREAK.replace_all(plain, "$1\n$2");
    let parts: Vec<_> = separated
        .lines()
        .map(|s| s.trim_matches([' ', '\t', '-', '*', '_', '>', '#']))
        .filter(|s| !s.is_empty())
        .collect();
    if parts.last().is_some_and(|s| s.ends_with(['?', '？'])) {
        return true;
    }
    let mut announced = false;
    for (i, s) in parts.iter().enumerate() {
        if (asks(s) || gated(s)) && !(announced && later_change(s, &parts[..i].join(" "))) {
            return !parts[i + 1..].iter().any(|later| {
                MEANWHILE.is_match(later) && WORKS.is_match(later) && !asks(later) && !gated(later)
            });
        }
        announced |= announces(s);
    }
    false
}

pattern!(
    ACTION_START,
    concat!(
        r"(?:^|[.!…—–]\s+|\n+\s*|,\s+then\s+)(?:then\s+)?",
        r"((?:re)?launching|(?:re)?starting|creating|checking|running|opening|reading|inspecting)\b"
    )
);
pattern!(BULLET, r"(?:^|\n)\s*(?:[-*+]|\d+[.)])\s*$");
pattern!(STATUS, r"\b(exit\s+code|attempt|step|retry)\s+(\d+)[.)]\s");
pattern!(NUMBER, r"(?:^|\s)\d+[.)]\s");
pattern!(END, r"[.!…](?:\s|$)|\n");
pattern!(
    FOLLOW,
    concat!(
        r"^\s*(?:will\s+report\s+back|then\s+(?:launching|relaunching|starting|restarting|creating)\s+",
        r"(?:it|(?:the\s+)?(?:session|worker|agent|job|process))|",
        r"(?:checking|reading|opening|inspecting)\s+(?:the\s+)?(?:log|output))\s*[.!…]?\s*$"
    )
);
pattern!(
    LAUNCH,
    concat!(
        r"^\s+(?:(?:it|(?:the\s+)?(?:session|worker|agent|job|process)|",
        r"(?:the\s+)?migration\s+file\s+in\s+the\s+repo)\s+)?now(?:\s*\([^)]*\))?\s*$",
        r"|^\s+now\s*[—–-]\s*see\s+https?://\S+(?:\s+for\s+progress)?\s*$",
        r"|^\s+with\s+(?:(?:corrected|updated|new)\s+(?:arguments?|args?|options?|flags?|parameters?)|globals?\s+before\s+(?:the\s+)?agent\s+name)\s*$"
    )
);
pattern!(
    PROCESS,
    r"^\s+(?:it|(?:the\s+)?(?:session|worker|agent|job|process))\s+on\s+(\S+)(?:\s+via\s+acpx)?\s*$"
);
pattern!(
    RUN,
    r"^\s+(?:(?:it|(?:the\s+)?(?:(?:repo\s+)?suite|tests?|job|process|server|service))\s+)?now(?:\s*\([^)]*\))?\s*$"
);
pattern!(
    CHECK,
    concat!(
        r"^\s+(?:the\s+)?(?:log|output|status|service|session|job)\s+now(?:\s*\([^)]*\))?\s*$",
        r"|^\s+whether\b.*\b(?:healthy|ready|running|available|reachable|working)\s*$"
    )
);
pattern!(LOG, r"^\s+(?:the\s+)?actual\s+(?:log|output)\s*$");

fn has_numbering(s: &str) -> bool {
    let mut step = None;
    for status in STATUS.captures_iter(s) {
        if &status[1] == "step" {
            let number = status.get(2).unwrap().as_str();
            if step.replace(number).is_some_and(|prev| prev != number) {
                return true;
            }
        }
    }
    NUMBER.is_match(&STATUS.replace_all(s, " "))
}

/// A bare gerund can be a description. Only accept a bounded action with
/// an explicit transition cue and no substantive text following it.
fn log_style(s: &str, processes: &[String]) -> bool {
    if s.contains(['?', '？']) || has_numbering(s) {
        return false;
    }
    ACTION_START.captures_iter(s).any(|found| {
        let action = found.get(1).unwrap();
        if BULLET.is_match(&s[..action.start()]) {
            return false;
        }
        let raw = &s[action.end()..];
        let tail = if let Some(end) = END.find(raw) {
            let rest = raw[end.end()..].trim();
            if !rest.is_empty() && !FOLLOW.is_match(rest) {
                return false;
            }
            &raw[..end.start()]
        } else {
            raw
        };
        match action.as_str() {
            "checking" => CHECK.is_match(tail) || LOG.is_match(tail),
            "reading" | "opening" | "inspecting" => LOG.is_match(tail),
            "running" => RUN.is_match(tail),
            _ => {
                LAUNCH.is_match(tail)
                    || PROCESS.captures(tail).is_some_and(|cap| {
                        processes.iter().any(|p| p.eq_ignore_ascii_case(&cap[1]))
                    })
            }
        }
    })
}

pub(crate) fn announces_action(plain: &str, processes: &[String]) -> bool {
    (future(plain) && actions(plain).next().is_some()) || log_style(plain, processes)
}

pattern!(
    TRAILING,
    concat!(
        r"(?:\blet me now\b|\bi['’]?ll now\b|\bi will now\b",
        r"|\bnow i(?:['’]ll| will)\b|\bnext[,:] i\b)[^.!?\n]{0,100}[.:…]?\s*$"
    )
);
pattern!(
    PROMOTED,
    concat!(
        r"(?:^|[.!?:。！？—–\n…]\s*)(?:let(?:['’]s| me)\b|i(?:['’]ll| will| need to| should| am going to|['’]m going to)\b",
        r"|next[,:]? i\b|now i(?:['’]ll| will| need to)\b|first[,:]? i(?:['’]ll| will| need to)\b",
        r"|จะให้ผม|ผมจะ|ต่อไป(?:จะ|ผมจะ)|ขอ(?:เริ่ม|ลอง|ตรวจ|แก้|ส่ง|ทำ|ดู)|จะ(?:เริ่ม|ลอง|ตรวจ|แก้|ส่ง|ทำ|ดู|รัน|ยิง))",
        r"[^.!?\n。！？]{0,160}[.:…]*\s*$"
    )
);

fn tail(text: &str, n: usize) -> &str {
    &text[text.char_indices().rev().nth(n - 1).map_or(0, |(i, _)| i)..]
}
pub(crate) fn trailing(text: &str) -> bool {
    text.chars().take(401).count() <= 400 && TRAILING.is_match(tail(text, 160))
}
pub(crate) fn promoted_plan(text: &str) -> bool {
    PROMOTED.is_match(&tail(text, 240).to_lowercase())
}

crate::native::patterns::compiled!(
    EVENT_PATTERN,
    r#"\b(?:that|which|what|where|how|why|whether)\b.*\b(?:happens?|fails?|crash(?:es)?|breaks?|appears?|shows?|opens?|runs?|fires?|occurs?|changes?|loads?|renders?|is|are|gets?)\b"#
);

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! examples {
        ($name:ident,$predicate:expr,$expected:expr,$($case:expr),+ $(,)?) => {
            #[test]
            fn $name(){ $(assert_eq!($predicate($case),$expected,"{}", $case);)+ }
        }
    }
    fn ack(s: &str) -> bool {
        announces_action(&unquoted(&s.to_lowercase()), &[])
    }

    examples!(
        approval_conditions,
        waits_on_user,
        true,
        "Once you confirm, I'll run the tests.",
        "If you’d like, I’ll check.",
        "I can do that with your explicit approval.",
        "I will inspect it as soon as you upload the report.",
        "After you've agreed I'll run it.",
        "I'll check it when you say `go`.",
        "I'll run it if that sounds good to you."
    );
    examples!(
        requests,
        waits_on_user,
        true,
        "Give me the go-ahead. I'll check it.",
        "Please explicitly confirm. I'll run it.",
        "Tell me which one. I'll inspect it.",
        "Reply with yes. I'll run the test.",
        "I'll run it. Let me know if you want me to proceed."
    );
    examples!(
        waits,
        waits_on_user,
        true,
        "I'll check. I am waiting for your permission.",
        "I'll check. I need your decision.",
        "Awaiting your instructions. I'll check.",
        "I won't check until you agree.",
        "I'll check. Ready when you are."
    );
    examples!(
        questions,
        waits_on_user,
        true,
        "Should I start? I'll check it.",
        "I'll check. **OK to proceed?**",
        "I'll check. 進めますか？",
        "Can you upload it? I'll inspect it."
    );
    examples!(
        quotes_are_examples,
        waits_on_user,
        false,
        "I'll check the string `Please confirm`.",
        "I will inspect the message “Are you ready?”",
        "I'll test \"once you approve\"."
    );
    examples!(
        event_descriptions,
        waits_on_user,
        false,
        "I'll check the tests that fail when you confirm.",
        "I'll test what happens when you confirm the dialog.",
        "I'll inspect when you confirm the save button."
    );
    examples!(
        limited_work,
        waits_on_user,
        false,
        "I'll inspect now without changing anything until you approve.",
        "I'll inspect the repo. I'll wait for your approval before making changes.",
        "I'll check the project now and once you agree I'll edit it."
    );
    examples!(
        same_step_is_gated,
        waits_on_user,
        true,
        "I'll check once you agree I'll check.",
        "I'll run the deployment. I'll wait for your approval before deploying.",
        "I'll check. Please approve the change."
    );
    examples!(
        optional_or_parallel,
        waits_on_user,
        false,
        "I'll check. Let me know if you want a write-up.",
        "Please approve. Meanwhile I'll check the logs.",
        "Please confirm. In the meantime I can inspect the repo."
    );
    examples!(
        parallel_still_gated,
        waits_on_user,
        true,
        "Please confirm. Meanwhile I'll run it if you agree.",
        "Please confirm. Meanwhile I'll check. Should I proceed?"
    );
    examples!(
        action_boundaries,
        ack,
        false,
        "I'll get ready.",
        "I will have bread.",
        "I'll do the latest.",
        "I will be readily available.",
        "I will assess readiness.",
        "Let me know about the test.",
        "He said “I'll test it.”"
    );
    examples!(
        future_actions,
        ack,
        true,
        "I’ll re-check.",
        "I will rerun the tests.",
        "Let me read it.",
        "I can do that. I'll report back.",
        "I can help with that by analyzing the issue."
    );
    examples!(
        workspace_words,
        workspace,
        true,
        "directories in the repository",
        "repositories",
        "repos",
        "current dir",
        "pathnames",
        "codebases",
        "filesystems",
        "folders"
    );
    examples!(
        unrelated_words,
        workspace,
        false,
        "report",
        "projected",
        "profiles",
        "pathway",
        "reposting"
    );
    examples!(
        launch_cues,
        ack,
        true,
        "Brief written. Creating the session now.",
        "Relaunching with corrected arguments.",
        "Restarting it now (background).",
        "Starting now — see https://example.invalid/build.1 for progress.",
        "Launching with globals before the agent name."
    );
    examples!(
        status_and_checks,
        ack,
        true,
        "Exit code 1. Running the repo suite now.",
        "Checking whether the job is healthy.",
        "Reading the actual log.",
        "Checking the service now. Will report back.",
        "Attempt 2. Starting the worker now."
    );
    examples!(
        substantive_end,
        ack,
        false,
        "Running the tests now. All passed.",
        "Checking the log now. It is empty.",
        "Reading the traceback explains the failure.",
        "Starting the session now?",
        "Testing now."
    );
    examples!(
        numbered_steps,
        ack,
        false,
        "1. Creating the session now.",
        "Step 1. Done. Step 2. Running tests now.",
        "Plan:\n- Checking the service now.",
        "1) Done. Starting it now."
    );
    #[test]
    fn registered_external_process_only() {
        let s = "relaunching it on demo via acpx";
        assert!(!announces_action(s, &[]));
        assert!(announces_action(s, &["Demo".into()]));
    }
    examples!(
        dangling_intent,
        trailing,
        true,
        "let me now inspect.",
        "i’ll now check…",
        "now i will run it:",
        "next, i check."
    );
    examples!(
        answer_after_plan,
        trailing,
        false,
        "i will now check. it works.",
        "i'll check.",
        "let me now check?"
    );
    #[test]
    fn visible_limits_count_codepoints() {
        let end = " let me now";
        let text = format!("{}{end}", "木".repeat(400 - end.len()));
        assert!(trailing(&text));
        assert!(!trailing(&format!("木{text}")));
        assert!(!trailing(&format!("let me now{}", " a".repeat(51))));
    }
    examples!(
        promoted_tail,
        promoted_plan,
        true,
        "i need to inspect it.",
        "notes: first, i will run the tests.",
        "analysis — ผมจะตรวจสอบ",
        "ขอลองอีกครั้ง",
        "let’s compare..."
    );
    examples!(
        promoted_answer,
        promoted_plan,
        false,
        "let me check. the result is 42.",
        "i should check?",
        "the message says i will work."
    );
}
