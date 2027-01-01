//! Local automation templates. Rendering a spec does not install a skill or run a job.
use super::jobs_normalize::{truthy, value_text};
use serde_json::{json, Value};
use std::sync::LazyLock;

pub type AutomationBlueprint = Value;
pub type BlueprintSlot = Value;
pub const WEEKDAY_PRESETS: [(&str, &str); 3] =
    [("everyday", "*"), ("weekdays", "1-5"), ("weekends", "0,6")];
const DAYS: [&str; 7] = [
    "sunday",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
];
pub static CATALOG: LazyLock<Vec<AutomationBlueprint>> = LazyLock::new(|| {
    serde_json::from_str(r###"
[
  {
    "key": "morning-brief",
    "title": "Morning briefing",
    "description": "A short daily briefing: today's calendar, weather, and anything urgent waiting on you.",
    "category": "daily",
    "schedule_template": "{minute} {hour} * * *",
    "prompt_template": "Produce a concise morning briefing for the user: today's calendar events, the local weather, and any urgent items. Read calendar and mail from whatever the user has connected (connected apps such as Gmail, Google Calendar or Outlook, or a set-up mail/calendar skill). Use today's exact local day window; flag overlapping or back-to-back meetings; note prep for meetings that a recent email relates to; list mail that needs a reply or has a deadline today. Suggest actions in the brief, but do not send mail, edit events, or create tasks. Keep it short and scannable. If no calendar or mail source is connected, give a brief good-morning with the date and weather and offer to connect calendar/email.",
    "slots": [
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "08:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "daily",
      "briefing"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "important-mail",
    "title": "Important-mail monitor",
    "description": "Check your inbox periodically and ping you ONLY about mail that actually needs attention.",
    "category": "email",
    "schedule_template": "*/{interval_min} * * * *",
    "prompt_template": "Check the user's inbox for new messages since the last run. Surface ONLY mail matching: {criteria}. Report only urgent messages. if nothing does, respond with [SILENT]. Requires a connected mail source; if none is configured, explain how to connect one and stop.",
    "slots": [
      {
        "name": "interval_min",
        "type": "enum",
        "label": "How often?",
        "default": "30",
        "options": [
          "15",
          "30",
          "60"
        ],
        "help": "minutes between checks",
        "optional": false,
        "strict": true
      },
      {
        "name": "criteria",
        "type": "text",
        "label": "Only notify me if the mail…",
        "default": "needs a reply today, is from my manager or family, or mentions a deadline",
        "help": "",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "skills": [],
    "tags": [
      "email",
      "monitor"
    ],
    "deliver_default": "origin",
    "plugin": ""
  },
  {
    "key": "weekly-review",
    "title": "Weekly review",
    "description": "A weekly recap: what got done, what's still open, and what's coming up.",
    "category": "weekly",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Review the completed week and coming 1-2 weeks across connected calendar, tasks, notes, and email; surface commitments, stalled projects, and waiting items; build a capacity-aware plan for next week. Recommendations and drafts only — no mutations without approval.",
    "slots": [
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "18:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "day",
        "type": "enum",
        "label": "Which day?",
        "default": "sunday",
        "options": [
          "sunday",
          "monday",
          "friday",
          "saturday"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "skills": [],
    "tags": [
      "weekly",
      "review"
    ],
    "deliver_default": "origin",
    "plugin": ""
  },
  {
    "key": "workday-start",
    "title": "Workday start reminder",
    "description": "A weekday nudge with your agenda and top priorities.",
    "category": "daily",
    "schedule_template": "{minute} {hour} * * 1-5",
    "prompt_template": "Give the user a brief weekday start-of-day nudge: today's calendar and the 1-3 highest-priority things to focus on, inferred from recent context and any task tools. Encouraging, short, one message.",
    "slots": [
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "09:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "daily",
      "focus"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "custom-reminder",
    "title": "Custom reminder",
    "description": "A recurring reminder in your own words, on your schedule.",
    "category": "general",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Remind the user: {what}",
    "slots": [
      {
        "name": "what",
        "type": "text",
        "label": "Remind me to…",
        "default": "take a break and stretch",
        "help": "",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "14:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "recurrence",
        "type": "weekdays",
        "label": "Repeat on",
        "default": "everyday",
        "options": [
          "everyday",
          "weekdays",
          "weekends"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "reminder"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "evening-winddown",
    "title": "Evening wind-down",
    "description": "An end-of-day check-in: tomorrow's calendar at a glance and anything you should prep tonight.",
    "category": "daily",
    "schedule_template": "{minute} {hour} * * *",
    "prompt_template": "Give the user a short evening wind-down: tomorrow's calendar, any early commitments to prep for, and one gentle nudge to wrap up loose ends from today. Keep it calm and brief — one message. If no calendar is connected, just offer a friendly sign-off and the weather for tomorrow.",
    "slots": [
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "21:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "daily",
      "evening"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "news-digest",
    "title": "Topic news digest",
    "description": "A recurring digest on a topic you care about — deduped against what was already sent, so only genuinely new items land.",
    "category": "general",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Search the web for new and noteworthy items about: {topic}. Dedupe against what you sent in previous runs — only include genuinely new developments. Deliver a tight digest of at most {count} bullets, each one line with a link. If nothing new since last run, respond with [SILENT].",
    "slots": [
      {
        "name": "topic",
        "type": "text",
        "label": "What topic?",
        "default": "AI and technology",
        "help": "a subject, product, person, or search phrase",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "18:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "recurrence",
        "type": "weekdays",
        "label": "Repeat on",
        "default": "weekdays",
        "options": [
          "everyday",
          "weekdays",
          "weekends"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "count",
        "type": "enum",
        "label": "How many bullets?",
        "default": "5",
        "options": [
          "3",
          "5",
          "8"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "digest",
      "research"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "bill-renewal-watch",
    "title": "Bills & renewals reminder",
    "description": "A heads-up before a recurring payment, subscription renewal, or due date — so nothing auto-charges by surprise.",
    "category": "general",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Remind the user about an upcoming payment or renewal: {what}. Phrase it as an actionable heads-up (e.g. 'review or cancel before it renews'), not just a notification. One short message.",
    "slots": [
      {
        "name": "what",
        "type": "text",
        "label": "What's due?",
        "default": "my streaming subscription renews soon",
        "help": "",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "10:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "recurrence",
        "type": "weekdays",
        "label": "Repeat on",
        "default": "everyday",
        "options": [
          "everyday",
          "weekdays",
          "weekends"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "reminder",
      "finance"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "price-watch",
    "title": "Price & availability watch",
    "description": "Watch an exact product, flight, hotel, or listing and alert when your price or availability condition is met.",
    "category": "general",
    "schedule_template": "0 */{interval_h} * * *",
    "prompt_template": "Monitor {item}. Alert condition: {condition}. Compare the normalized all-in price/availability against stored state, suppress duplicate alerts, and never overwrite last-known-good state with a failed fetch. If no condition is met, respond with [SILENT]. On the first run, pin the exact item, verify one live fetch, and write the watch contract state file.",
    "slots": [
      {
        "name": "item",
        "type": "text",
        "label": "What exactly to watch?",
        "default": "a product URL or exact flight/hotel/listing description",
        "help": "URL or precise description — variant, dates, seller",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "condition",
        "type": "text",
        "label": "Alert me when…",
        "default": "the all-in price drops below my target",
        "help": "threshold price (state the currency), availability, or terms change",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "interval_h",
        "type": "enum",
        "label": "How often?",
        "default": "6",
        "options": [
          "1",
          "3",
          "6",
          "12",
          "24"
        ],
        "help": "hours between checks — be gentle with rate limits",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "skills": [],
    "tags": [
      "prices",
      "shopping",
      "travel",
      "monitor"
    ],
    "deliver_default": "origin",
    "plugin": ""
  },
  {
    "key": "competitor-watch",
    "title": "Competitor news watch",
    "description": "Track named companies for material news — launches, pricing, funding, filings — with a cited digest.",
    "category": "general",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Monitor companies {companies}; event categories {categories}. Collect incrementally from the last cutoff, deduplicate by underlying event, score materiality against the watch contract, and deliver a cited digest of material events only. If there are no material events, respond with [SILENT]. On the first run, freeze the watchlist, build source coverage, and write the watch contract state file.",
    "slots": [
      {
        "name": "companies",
        "type": "text",
        "label": "Which companies?",
        "default": "two or three competitors, by canonical name",
        "help": "canonical names and domains; aliases help dedup",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "categories",
        "type": "text",
        "label": "Which events matter?",
        "default": "product launches, pricing changes, funding, partnerships, executive moves, incidents",
        "help": "",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "09:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "recurrence",
        "type": "weekdays",
        "label": "Repeat on",
        "default": "monday",
        "options": [
          "everyday",
          "weekdays",
          "weekends"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "skills": [],
    "tags": [
      "competitors",
      "news",
      "monitor",
      "research"
    ],
    "deliver_default": "origin",
    "plugin": ""
  },
  {
    "key": "habit-checkin",
    "title": "Habit check-in",
    "description": "A recurring nudge to keep a habit on track and reflect on whether you did it.",
    "category": "general",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Nudge the user about their habit: {habit}. Ask whether they did it today, keep it warm and non-judgmental, and offer a one-line word of encouragement. One short message.",
    "slots": [
      {
        "name": "habit",
        "type": "text",
        "label": "Which habit?",
        "default": "20 minutes of reading",
        "help": "",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "20:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "recurrence",
        "type": "weekdays",
        "label": "Repeat on",
        "default": "everyday",
        "options": [
          "everyday",
          "weekdays",
          "weekends"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "habit",
      "wellbeing"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "hydration-move",
    "title": "Hydration & movement nudge",
    "description": "A periodic nudge during the day to drink water, stand up, and stretch.",
    "category": "general",
    "schedule_template": "0 {start_hour}-{end_hour}/{interval_hours} * * 1-5",
    "prompt_template": "Send the user a brief, friendly nudge to drink some water, stand up, and stretch for a moment. Vary the wording each time so it doesn't feel robotic. One short line.",
    "slots": [
      {
        "name": "interval_hours",
        "type": "enum",
        "label": "How often?",
        "default": "1",
        "options": [
          "1",
          "2",
          "3"
        ],
        "help": "hours between nudges",
        "optional": false,
        "strict": true
      },
      {
        "name": "start_hour",
        "type": "enum",
        "label": "Start hour",
        "default": "9",
        "options": [
          "7",
          "8",
          "9",
          "10"
        ],
        "help": "first hour of the active window (24h)",
        "optional": false,
        "strict": true
      },
      {
        "name": "end_hour",
        "type": "enum",
        "label": "End hour",
        "default": "17",
        "options": [
          "16",
          "17",
          "18",
          "19"
        ],
        "help": "last hour of the active window (24h)",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "wellbeing",
      "focus"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "meal-plan",
    "title": "Weekly meal plan",
    "description": "A weekly meal plan plus a consolidated grocery list, tuned to your diet and how much time you have to cook.",
    "category": "weekly",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Build the user a meal plan for the coming week: {meals} per day, suited to a {diet} diet and roughly {effort} cooking effort. Include a consolidated grocery list grouped by aisle. Keep blueprints simple and skimmable.",
    "slots": [
      {
        "name": "diet",
        "type": "enum",
        "label": "Diet?",
        "default": "no restrictions",
        "options": [
          "no restrictions",
          "vegetarian",
          "vegan",
          "high-protein",
          "low-carb"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "meals",
        "type": "enum",
        "label": "Meals per day?",
        "default": "dinner only",
        "options": [
          "dinner only",
          "lunch and dinner",
          "all three"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "effort",
        "type": "enum",
        "label": "Cooking effort?",
        "default": "quick",
        "options": [
          "quick",
          "medium",
          "ambitious"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "17:00",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "day",
        "type": "enum",
        "label": "Which day?",
        "default": "sunday",
        "options": [
          "sunday",
          "monday",
          "friday",
          "saturday"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "weekly",
      "food"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "learn-daily",
    "title": "Daily learning drip",
    "description": "One bite-sized lesson a day on a topic you want to learn, building progressively over time.",
    "category": "daily",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Teach the user one bite-sized lesson about: {topic}. Build on earlier lessons so it progresses rather than repeating. Keep it to a couple of short paragraphs with one concrete example, and end with a single question to check understanding.",
    "slots": [
      {
        "name": "topic",
        "type": "text",
        "label": "Learn about…",
        "default": "Spanish vocabulary",
        "help": "",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "08:30",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "recurrence",
        "type": "weekdays",
        "label": "Repeat on",
        "default": "weekdays",
        "options": [
          "everyday",
          "weekdays",
          "weekends"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "learning",
      "daily"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "gratitude-journal",
    "title": "Gratitude & reflection prompt",
    "description": "A gentle evening prompt to reflect on the day and note what went well.",
    "category": "general",
    "schedule_template": "{minute} {hour} * * {dow}",
    "prompt_template": "Send the user a short, warm reflection prompt for the end of the day — invite them to note one thing that went well, one thing they are grateful for, and one small win. If they reply, acknowledge it kindly. One message.",
    "slots": [
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "21:30",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "recurrence",
        "type": "weekdays",
        "label": "Repeat on",
        "default": "everyday",
        "options": [
          "everyday",
          "weekdays",
          "weekends"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "wellbeing",
      "reflection"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  },
  {
    "key": "on-this-day",
    "title": "On-this-day discovery",
    "description": "A daily dose of curiosity: a notable historical event, fact, or word for the day.",
    "category": "daily",
    "schedule_template": "{minute} {hour} * * *",
    "prompt_template": "Give the user one interesting '{flavor}' item for today — keep it short, surprising, and genuinely interesting. One or two sentences, no filler.",
    "slots": [
      {
        "name": "flavor",
        "type": "enum",
        "label": "What kind?",
        "default": "on this day in history",
        "options": [
          "on this day in history",
          "word of the day",
          "science fact",
          "quote of the day"
        ],
        "help": "",
        "optional": false,
        "strict": true
      },
      {
        "name": "time",
        "label": "What time?",
        "type": "time",
        "default": "07:30",
        "help": "24h local time, e.g. 08:00",
        "optional": false,
        "strict": true,
        "options": []
      },
      {
        "name": "deliver",
        "label": "Where to deliver?",
        "type": "enum",
        "options": [
          "origin",
          "local",
          "slack",
          "a2a",
          "teams",
          "google_chat",
          "line"
        ],
        "strict": false,
        "default": "origin",
        "help": "Choose a connected platform, origin, or local storage.",
        "optional": false
      }
    ],
    "tags": [
      "daily",
      "curiosity"
    ],
    "deliver_default": "origin",
    "plugin": "",
    "skills": []
  }
]
"###).expect("valid built-in automation catalog")
});

pub fn list_blueprints(plugins: &[AutomationBlueprint]) -> Vec<AutomationBlueprint> {
    CATALOG.iter().chain(plugins).cloned().collect()
}
pub fn get_blueprint<'a>(
    key: &str,
    plugins: &'a [AutomationBlueprint],
) -> Option<&'a AutomationBlueprint> {
    CATALOG.iter().find(|b| b["key"] == key).or_else(|| {
        plugins
            .iter()
            .find(|b| key.contains(':') && b["key"] == key)
    })
}

fn slots(bp: &Value) -> &[Value] {
    bp["slots"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub fn blueprint_form_schema(bp: &Value) -> Value {
    json!({"key":bp["key"],"title":bp["title"],"description":bp["description"],
        "category":bp["category"],"tags":bp["tags"],"fields":slots(bp)})
}

pub fn blueprint_slash_command(bp: &Value, values: &Value) -> String {
    let mut parts = vec![format!("/blueprint {}", value_text(&bp["key"]))];
    for s in slots(bp) {
        let name = s["name"].as_str().unwrap_or_default();
        let v = values.get(name).unwrap_or(&s["default"]);
        let mut text = if v.is_null() {
            String::new()
        } else {
            value_text(v)
        };
        if text.is_empty() && s["optional"] == true {
            continue;
        }
        if s["type"] == "text" || text.contains(' ') {
            text = format!("\"{}\"", text.replace('"', "\\\""));
        }
        parts.push(format!("{name}={text}"));
    }
    parts.join(" ")
}

fn encode(value: &str, query: bool) -> String {
    use std::fmt::Write;
    let mut result = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (!query && b == b'/') {
            result.push(b as char);
        } else if query && b == b' ' {
            result.push('+');
        } else {
            write!(result, "%{b:02X}").unwrap();
        }
    }
    result
}
pub fn blueprint_deeplink(bp: &Value, values: &Value) -> String {
    let mut url = format!(
        "amateras://blueprint/{}",
        encode(&value_text(&bp["key"]), false)
    );
    let mut sep = '?';
    for slot in slots(bp) {
        let name = slot["name"].as_str().unwrap_or_default();
        let v = values.get(name).unwrap_or(&slot["default"]);
        if v.is_null() || v == "" {
            continue;
        }
        url.push(sep);
        sep = '&';
        url.push_str(&encode(name, true));
        url.push('=');
        url.push_str(&encode(&value_text(v), true));
    }
    url
}

fn humanize_schedule(bp: &Value) -> String {
    let sched = bp["schedule_template"].as_str().unwrap_or_default();
    let default = |names: &[&str]| {
        slots(bp)
            .iter()
            .find(|s| names.contains(&s["name"].as_str().unwrap_or("")))
            .and_then(|s| s["default"].as_str())
            .filter(|v| !v.is_empty())
    };
    if let Some(mins) = sched.strip_prefix("*/") {
        let every = default(&["interval_min"])
            .unwrap_or_else(|| mins.split_whitespace().next().unwrap_or(""));
        return format!("every {every} minutes");
    }
    let weekdays = sched.contains("* * 1-5");
    if sched.contains("{interval_hours}") {
        let scope = if weekdays { "weekdays, " } else { "" };
        let n = default(&["interval_hours"]).unwrap_or("1");
        return if n == "1" {
            format!("{scope}every hour")
        } else {
            format!("{scope}every {n} hours")
        };
    }
    let when = slots(bp)
        .iter()
        .find(|s| s["type"] == "time")
        .and_then(|s| s["default"].as_str());
    let Some(time) = when else {
        return if weekdays {
            "every weekday"
        } else {
            "on a schedule"
        }
        .into();
    };
    if weekdays {
        return format!("weekdays at {time}");
    }
    if sched.contains("{dow}") {
        let scope = default(&["day", "recurrence"]).unwrap_or("");
        return format!("{scope} at {time}").trim().into();
    }
    format!("daily at {time}")
}
pub fn blueprint_catalog_entry(bp: &Value) -> Value {
    let mut entry = blueprint_form_schema(bp);
    let plugin = truthy(&bp["plugin"]);
    entry["source"] = if plugin { "plugin" } else { "builtin" }.into();
    entry["plugin"] = if plugin {
        bp["plugin"].clone()
    } else {
        Value::Null
    };
    entry["schedule"] = bp["schedule_template"].clone();
    entry["scheduleHuman"] = humanize_schedule(bp).into();
    entry["command"] = blueprint_slash_command(bp, &Value::Null).into();
    entry["appUrl"] = blueprint_deeplink(bp, &Value::Null).into();
    entry
}

/// Expand plain placeholders once, without evaluating field expressions.
pub(super) fn render(
    template: &str,
    mut resolve: impl FnMut(&str) -> Result<String, String>,
) -> Result<String, String> {
    let mut out = String::new();
    let mut it = template.chars().peekable();
    while let Some(c) = it.next() {
        if matches!(c, '{' | '}') && it.peek() == Some(&c) {
            it.next();
            out.push(c);
            continue;
        }
        if c == '}' {
            return Err("unmatched closing brace".into());
        }
        if c != '{' {
            out.push(c);
            continue;
        }
        let mut name = String::new();
        loop {
            match it.next() {
                Some('}') => break,
                Some(ch) => name.push(ch),
                None => return Err("unterminated placeholder".into()),
            }
        }
        out.push_str(&resolve(&name)?);
    }
    Ok(out)
}

fn resolve_schedule(bp: &Value, values: &Value) -> Result<String, String> {
    if truthy(&values["schedule"]) {
        return Ok(value_text(&values["schedule"]));
    }
    render(
        bp["schedule_template"].as_str().unwrap_or_default(),
        |name| match name {
            "hour" | "minute" => {
                let t = values["time"].as_str().ok_or("a time is required")?.trim();
                let (h, m) = t.split_once(':').ok_or("invalid time")?;
                let parse = |s: &str, max: u8| {
                    s.parse::<u8>()
                        .ok()
                        .filter(|v| *v <= max && s.bytes().all(|b| b.is_ascii_digit()))
                };
                let (Some(hour), Some(minute)) = (parse(h, 23), parse(m, 59)) else {
                    return Err("invalid time".into());
                };
                if h.len() > 2 || m.len() != 2 {
                    return Err("invalid time".into());
                }
                Ok(if name == "hour" { hour } else { minute }.to_string())
            }
            "dow" => {
                if let Some(preset) = values.get("recurrence") {
                    return WEEKDAY_PRESETS
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case(&value_text(preset)))
                        .map(|p| p.1.into())
                        .ok_or_else(|| "unknown recurrence".into());
                }
                if let Some(day) = values.get("day") {
                    return DAYS
                        .iter()
                        .position(|d| d.eq_ignore_ascii_case(&value_text(day)))
                        .map(|i| i.to_string())
                        .ok_or_else(|| "unknown day".into());
                }
                Ok("*".into())
            }
            "interval_min" => {
                let raw = value_text(&values[name]);
                let raw = raw.trim();
                if !raw.bytes().all(|b| b.is_ascii_digit())
                    || raw.trim_start_matches('0').is_empty()
                {
                    return Err("invalid interval".into());
                }
                Ok(raw.into())
            }
            _ => values
                .get(name)
                .map(value_text)
                .ok_or_else(|| format!("missing schedule value {name}")),
        },
    )
}

pub fn fill_blueprint(bp: &Value, values: &Value, origin: Option<&Value>) -> Result<Value, String> {
    let supplied = values.as_object().ok_or("slot values must be a mapping")?;
    if let Some(key) = supplied.keys().find(|k| {
        !slots(bp)
            .iter()
            .any(|s| s["name"].as_str() == Some(k.as_str()))
    }) {
        return Err(format!("unknown slot: {key}"));
    }
    let mut resolved = json!({});
    for s in slots(bp) {
        let name = s["name"].as_str().ok_or("missing slot name")?;
        let v = supplied.get(name).unwrap_or(&s["default"]);
        if v.is_null() || v == "" {
            if s["optional"] == true {
                continue;
            }
            return Err(format!("missing required value: {name}"));
        }
        if s["type"] == "enum"
            && s["strict"] != false
            && s["options"].as_array().is_some_and(|opts| {
                !opts.is_empty() && !opts.iter().any(|o| value_text(o) == value_text(v))
            })
        {
            return Err(format!("invalid value for {name}"));
        }
        resolved[name] = v.clone();
    }
    let schedule = resolve_schedule(bp, &resolved)?;
    let prompt = render(
        bp["prompt_template"].as_str().ok_or("missing prompt")?,
        |k| {
            resolved
                .get(k)
                .map(value_text)
                .ok_or_else(|| format!("missing prompt value {k}"))
        },
    )?;
    let mut spec = json!({"name":bp["title"],"schedule":schedule,"prompt":prompt,
        "deliver":resolved.get("deliver").unwrap_or(&bp["deliver_default"])});
    if truthy(&bp["skills"]) {
        spec["skills"] = bp["skills"].clone()
    }
    if let Some(source) = origin {
        spec["origin"] = source.clone()
    }
    Ok(spec)
}
pub fn blueprint_prefill(bp: &Value) -> Option<Value> {
    fill_blueprint(bp, &json!({}), None).ok()
}

crate::native::failure::named! {
    BlueprintFillError: ["ValueError", "Exception"],
}

pub fn lookup_day_to_dow(key: &str) -> Option<&'static str> {
    match key {
        "sunday" => Some("0"),
        "monday" => Some("1"),
        "tuesday" => Some("2"),
        "wednesday" => Some("3"),
        "thursday" => Some("4"),
        "friday" => Some("5"),
        "saturday" => Some("6"),
        _ => None,
    }
}

crate::native::patterns::compiled!(TIME_PATTERN, r#"\A(?:^([01]?\d|2[0-3]):([0-5]\d)$)"#);

crate::native::inputs::fields! {
    @module runtime_inputs;
    Values {
        day => "",
        interval_min => "",
        recurrence => "everyday",
        schedule,
        time,
    }
}

crate::native::inputs::required! {
    Values {
        schedule,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Values {
        day ["day"],
        recurrence ["recurrence"],
    }
}

crate::native::inputs::assign! {
    Repl {
        set_dow ["dow"],
        set_hour ["hour"],
        set_interval_min ["interval_min"],
        set_minute ["minute"],
    }
    Spec {
        set_origin ["origin"],
        set_skills ["skills"],
    }
}

crate::native::inputs::checks! {
    Values {
        has_schedule ["schedule"] truthy,
    }
}

crate::native::inputs::normalized! {
    Values {
        day_lower ["day"] lower true false => "",
        interval_min_strip ["interval_min"] trim true false => "",
        recurrence_lower ["recurrence"] lower true false => "everyday",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn render_does_not_expand_user_input() {
        let bp = get_blueprint("custom-reminder", &[]).unwrap();
        let values = json!({"time":"9:03","recurrence":"weekdays","what":"{time} & tea"});
        let spec = fill_blueprint(bp, &values, None).unwrap();
        assert_eq!(spec["schedule"], "3 9 * * 1-5");
        assert!(spec["prompt"].as_str().unwrap().contains("{time} & tea"));
        assert!(blueprint_deeplink(bp, &values).contains("%7Btime%7D+%26+tea"));
        assert!(fill_blueprint(bp, &json!({"time":"24:00"}), None).is_err());
        assert!(fill_blueprint(bp, &json!({"command":"unknown"}), None).is_err());
        assert_eq!(CATALOG.len(), 16);
        assert!(CATALOG.iter().all(|b| !truthy(&b["skills"])));
    }
}
