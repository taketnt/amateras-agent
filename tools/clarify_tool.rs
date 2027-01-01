//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "clarify",
    {
      "name": "clarify",
      "description": "Ask the user one or more questions when you need a decision or feedback. Pass every question in `questions` — a single question is a one-entry array, and several INDEPENDENT questions belong in ONE call (one form beats a chain of clarify calls; if one answer would change another question, ask separately). Per question: single-select (put your recommended option FIRST, the UI marks it '(Recommended)' and auto-appends an 'Other' free-text row), multi-select (multi_select=true), or open-ended (omit choices). Options go ONLY in `choices`, never enumerated inside the question text (choices render as pickable rows; options written into the question are dead prose the user can't click). Result: {responses: [...], outcome} in question order. Each response has status answered, skipped or unanswered (user_response is null unless answered); outcome is submitted, cancelled, timed_out or undelivered, with a notice saying why when the wait ended without a submit. Prefer deciding low-stakes questions yourself; don't use this for dangerous-command confirmation (the terminal tool handles that).",
      "parameters": {
        "type": "object",
        "properties": {
          "questions": {
            "type": "array",
            "minItems": 1,
            "maxItems": 5,
            "description": "The question(s). Each: question text (options excluded), optional choices (recommended first; omit for free-text), optional multi_select. Responses come back in question order with the question text echoed.",
            "items": {
              "type": "object",
              "properties": {
                "question": {
                  "type": "string"
                },
                "choices": {
                  "type": "array",
                  "items": {
                    "type": "string"
                  },
                  "maxItems": 4
                },
                "multi_select": {
                  "type": "boolean"
                }
              },
              "required": [
                "question"
              ]
            }
          }
        },
        "required": [
          "questions"
        ]
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "clarify",
            icon: "❓",
            compatibility: &[],
            handler_checked: &["questions"],
            result_limit: None,
            asynchronous: false,
        }],
    )
};

crate::native::inputs::fields! {
    Args {
        questions,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        choices,
        multi_select,
        question || "",
    }
    Reply {
        answers || {},
        notice,
        outcome || "",
    }
}

pub const MAX_CHOICES: usize = 4;
pub const MAX_QUESTIONS: usize = 5;
pub const MAX_CHOICE_CHARS: usize = 8000;

crate::native::inputs::required! {
    Entry {
        choices_offered,
        multi_select,
        qid,
        question,
    }
    Reply {
        notice,
        outcome,
    }
    Seen {
        choices_offered,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Kw {
        callback,
    }
}

crate::native::inputs::assign! {
    Result {
        set_notice ["notice"],
    }
}

crate::native::inputs::checks! {
    Reply {
        has_notice ["notice"] truthy,
    }
}

crate::native::inputs::normalized! {
    Item {
        question_strip ["question"] trim true true => "",
    }
}
