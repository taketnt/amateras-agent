//! `/plan`: build the plan-mode prompt (a saved markdown implementation plan, no execution).

const PLAN_MODE_RULES: &str = r#"For this turn, you are in PLAN MODE — planning only.

- Do not implement code.
- Do not edit project files except the plan markdown file itself.
- Do not run mutating terminal commands, commit, push, or perform external
  actions.
- You may inspect the repo or other context with read-only commands/tools
  when needed.
- Your deliverable is a markdown plan saved inside the active workspace under
  `.amateras/plans/YYYY-MM-DD_HHMMSS-<slug>.md` (create the directory if
  needed; Amateras file tools are backend-aware, so this relative path keeps
  the plan with the workspace on local, docker, ssh, modal, and daytona
  backends). If the runtime provides a specific target path, use that exact
  path instead.
"#;

const PLAN_CRAFT: &str = r#"Write the plan for an implementer with zero context for the codebase and
questionable taste. A good plan makes implementation obvious — if someone has
to guess, the plan is incomplete.

Structure (include the sections that are relevant):
- Goal — one sentence.
- Current context / assumptions.
- Architecture / proposed approach — 2-3 sentences.
- Step-by-step tasks. Each task is bite-sized (2-5 minutes of focused work),
  names exact file paths (`src/models/user.py`, not "the model file"),
  includes complete copy-pasteable code where code is needed, and exact
  commands with expected output for verification.
- Tests / validation — for code tasks, follow the TDD cycle per task: write
  the failing test, run it to verify failure, implement minimally, run to
  verify pass, commit.
- Risks, tradeoffs, and open questions.

Principles: DRY, YAGNI, TDD, frequent commits. Avoid vague tasks ("add
authentication"), incomplete code ("add validation here"), and unverifiable
steps ("test it works" — instead: the exact command and its expected output).

Interaction style:
- If the request is clear enough, write the plan directly.
- If it is genuinely underspecified, ask a brief clarifying question instead
  of guessing.
- After saving the plan, reply briefly with what you planned and the saved
  path, and offer to execute it (e.g. via subagent-driven development) —
  but do not start executing in this turn.
"#;

/// Build the plan-mode prompt; an empty *task* asks the agent to infer it from conversation context.
pub fn build_plan_prompt(task: &str) -> String {
    let task = task.trim_matches(crate::utils::text::whitespace);
    let task_block = if task.is_empty() {
        "No explicit task was given with /plan — infer the task from the current conversation context (the thing we have been discussing or working toward). If the conversation does not imply a task, ask a brief clarifying question.\n".to_owned()
    } else {
        format!("Task to plan:\n{task}\n")
    };
    format!("[/plan — plan mode]\n\n{PLAN_MODE_RULES}\n{task_block}\n{PLAN_CRAFT}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_prompt_frames_the_task() {
        let prompt = build_plan_prompt(" \u{1f}ship it\n");
        assert!(prompt.starts_with("[/plan — plan mode]\n\nFor this turn, you are in PLAN MODE"));
        assert!(prompt.contains("\n\nTask to plan:\nship it\n\nWrite the plan for an implementer"));
        assert!(prompt.contains("`.amateras/plans/YYYY-MM-DD_HHMMSS-<slug>.md`"));
        assert!(prompt.ends_with("but do not start executing in this turn.\n"));
        assert!(build_plan_prompt("").contains("No explicit task was given with /plan"));
        assert!(PLAN_MODE_RULES.ends_with("instead.\n") && !PLAN_MODE_RULES.starts_with('\n'));
    }
}
