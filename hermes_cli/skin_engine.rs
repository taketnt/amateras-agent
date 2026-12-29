//! Per-profile theme resolution and terminal styles.
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, sync::OnceLock};

pub type SkinConfig = Value;

const BUILTINS: &str = r####"[
  {
    "name": "default",
    "description": "Classic Amateras — gold and kawaii",
    "colors": {
      "banner_border": "#CD7F32",
      "banner_title": "#FFD700",
      "banner_accent": "#FFBF00",
      "banner_dim": "#B8860B",
      "banner_text": "#FFF8DC",
      "ui_accent": "#FFBF00",
      "ui_label": "#DAA520",
      "ui_ok": "#4caf50",
      "ui_error": "#ef5350",
      "ui_warn": "#ffa726",
      "prompt": "#FFF8DC",
      "input_rule": "#CD7F32",
      "response_border": "#FFD700",
      "status_bar_bg": "#1a1a2e",
      "status_bar_text": "#C0C0C0",
      "status_bar_strong": "#FFD700",
      "status_bar_dim": "#8A7A4A",
      "status_bar_good": "#8FBC8F",
      "status_bar_warn": "#FFD700",
      "status_bar_bad": "#FF8C00",
      "status_bar_critical": "#FF6B6B",
      "session_label": "#DAA520",
      "session_border": "#8B8682",
      "completion_menu_bg": "#1a1a2e",
      "completion_menu_current_bg": "#333355",
      "selection_bg": "#3a3a55",
      "shell_dollar": "#4dabf7",
      "voice_status_bg": "#1a1a2e"
    },
    "light_colors": {
      "banner_title": "#C8961E",
      "banner_accent": "#D89B04",
      "banner_dim": "#B8860B",
      "banner_text": "#5C4718",
      "ui_accent": "#D89B04",
      "ui_label": "#A97E10",
      "ui_ok": "#2E7D32",
      "ui_error": "#C62828",
      "ui_warn": "#D97706",
      "prompt": "#5C4718",
      "response_border": "#C8961E",
      "session_label": "#A97E10",
      "status_bar_text": "#6F6F6F",
      "status_bar_strong": "#C8961E",
      "status_bar_dim": "#9A8A5A",
      "status_bar_good": "#2E7D32",
      "status_bar_warn": "#C8961E",
      "status_bar_bad": "#C2410C",
      "status_bar_critical": "#B91C1C",
      "shell_dollar": "#1E6FC0",
      "completion_menu_bg": "#F5F5F5",
      "completion_menu_current_bg": "#E0D1BF",
      "selection_bg": "#D4E4F7",
      "status_bar_bg": "#F5F5F5",
      "voice_status_bg": "#F5F5F5"
    },
    "spinner": {},
    "branding": {
      "agent_name": "Amateras Agent",
      "welcome": "Welcome to Amateras Agent! Type your message or /help for commands.",
      "goodbye": "Goodbye! ☤",
      "response_label": " ☤ Amateras ",
      "prompt_symbol": "❯",
      "help_header": "(^_^)? Available Commands"
    },
    "tool_prefix": "┊"
  },
  {
    "name": "ares",
    "description": "War-god theme — crimson and bronze",
    "colors": {
      "banner_border": "#A93333",
      "banner_title": "#C7A96B",
      "banner_accent": "#DD4A3A",
      "banner_dim": "#905151",
      "banner_text": "#F1E6CF",
      "ui_accent": "#DD4A3A",
      "ui_label": "#C7A96B",
      "ui_ok": "#4caf50",
      "ui_error": "#ef5350",
      "ui_warn": "#ffa726",
      "prompt": "#F1E6CF",
      "input_rule": "#A93333",
      "response_border": "#C7A96B",
      "status_bar_bg": "#2A1212",
      "status_bar_text": "#F1E6CF",
      "status_bar_strong": "#C7A96B",
      "status_bar_dim": "#756054",
      "status_bar_good": "#7BC96F",
      "status_bar_warn": "#C7A96B",
      "status_bar_bad": "#DD4A3A",
      "status_bar_critical": "#EF5350",
      "session_label": "#C7A96B",
      "session_border": "#6E584B",
      "completion_menu_bg": "#2A1212",
      "completion_menu_current_bg": "#5C221D",
      "selection_bg": "#692620",
      "shell_dollar": "#DD4A3A",
      "voice_status_bg": "#2A1212"
    },
    "spinner": {
      "waiting_faces": [
        "(⚔)",
        "(⛨)",
        "(▲)",
        "(<>)",
        "(/)"
      ],
      "thinking_faces": [
        "(⚔)",
        "(⛨)",
        "(▲)",
        "(⌁)",
        "(<>)"
      ],
      "thinking_verbs": [
        "forging",
        "marching",
        "sizing the field",
        "holding the line",
        "hammering plans",
        "tempering steel",
        "plotting impact",
        "raising the shield"
      ],
      "wings": [
        [
          "⟪⚔",
          "⚔⟫"
        ],
        [
          "⟪▲",
          "▲⟫"
        ],
        [
          "⟪╸",
          "╺⟫"
        ],
        [
          "⟪⛨",
          "⛨⟫"
        ]
      ]
    },
    "branding": {
      "agent_name": "Ares Agent",
      "welcome": "Welcome to Ares Agent! Type your message or /help for commands.",
      "goodbye": "Farewell, warrior! ⚔",
      "response_label": " ⚔ Ares ",
      "prompt_symbol": "⚔",
      "help_header": "(⚔) Available Commands"
    },
    "tool_prefix": "╎",
    "banner_logo": "[bold #A3261F] █████╗ ██████╗ ███████╗███████╗       █████╗  ██████╗ ███████╗███╗   ██╗████████╗[/]\n[bold #B73122]██╔══██╗██╔══██╗██╔════╝██╔════╝      ██╔══██╗██╔════╝ ██╔════╝████╗  ██║╚══██╔══╝[/]\n[#C93C24]███████║██████╔╝█████╗  ███████╗█████╗███████║██║  ███╗█████╗  ██╔██╗ ██║   ██║[/]\n[#D84A28]██╔══██║██╔══██╗██╔══╝  ╚════██║╚════╝██╔══██║██║   ██║██╔══╝  ██║╚██╗██║   ██║[/]\n[#E15A2D]██║  ██║██║  ██║███████╗███████║      ██║  ██║╚██████╔╝███████╗██║ ╚████║   ██║[/]\n[#EB6C32]╚═╝  ╚═╝╚═╝  ╚═╝╚══════╝╚══════╝      ╚═╝  ╚═╝ ╚═════╝ ╚══════╝╚═╝  ╚═══╝   ╚═╝[/]",
    "banner_hero": "[#9F1C1C]⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣤⣤⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#9F1C1C]⠀⠀⠀⠀⠀⠀⠀⠀⠀⢀⣴⣿⠟⠻⣿⣦⡀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#C7A96B]⠀⠀⠀⠀⠀⠀⠀⣠⣾⡿⠋⠀⠀⠀⠙⢿⣷⣄⠀⠀⠀⠀⠀⠀⠀[/]\n[#C7A96B]⠀⠀⠀⠀⠀⢀⣾⡿⠋⠀⠀⢠⡄⠀⠀⠙⢿⣷⡀⠀⠀⠀⠀⠀[/]\n[#DD4A3A]⠀⠀⠀⠀⣰⣿⠟⠀⠀⠀⣰⣿⣿⣆⠀⠀⠀⠻⣿⣆⠀⠀⠀⠀[/]\n[#DD4A3A]⠀⠀⠀⢰⣿⠏⠀⠀⢀⣾⡿⠉⢿⣷⡀⠀⠀⠹⣿⡆⠀⠀⠀[/]\n[#9F1C1C]⠀⠀⠀⣿⡟⠀⠀⣠⣿⠟⠀⠀⠀⠻⣿⣄⠀⠀⢻⣿⠀⠀⠀[/]\n[#9F1C1C]⠀⠀⠀⣿⡇⠀⠀⠙⠋⠀⠀⚔⠀⠀⠙⠋⠀⠀⢸⣿⠀⠀⠀[/]\n[#6B1717]⠀⠀⠀⢿⣧⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⣼⡿⠀⠀⠀[/]\n[#6B1717]⠀⠀⠀⠘⢿⣷⣄⠀⠀⠀⠀⠀⠀⠀⠀⠀⣠⣾⡿⠃⠀⠀⠀[/]\n[#C7A96B]⠀⠀⠀⠀⠈⠻⣿⣷⣦⣤⣀⣀⣤⣤⣶⣿⠿⠋⠀⠀⠀⠀[/]\n[#C7A96B]⠀⠀⠀⠀⠀⠀⠀⠉⠛⠿⠿⠿⠿⠛⠉⠀⠀⠀⠀⠀⠀⠀[/]\n[#DD4A3A]⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⚔⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[dim #6B1717]⠀⠀⠀⠀⠀⠀⠀⠀war god online⠀⠀⠀⠀⠀⠀⠀⠀[/]"
  },
  {
    "name": "mono",
    "description": "Monochrome — clean grayscale",
    "colors": {
      "banner_border": "#5E5E5E",
      "banner_title": "#e6edf3",
      "banner_accent": "#aaaaaa",
      "banner_dim": "#606060",
      "banner_text": "#c9d1d9",
      "ui_accent": "#aaaaaa",
      "ui_label": "#888888",
      "ui_ok": "#888888",
      "ui_error": "#cccccc",
      "ui_warn": "#999999",
      "prompt": "#c9d1d9",
      "input_rule": "#606060",
      "response_border": "#aaaaaa",
      "status_bar_bg": "#1F1F1F",
      "status_bar_text": "#C9D1D9",
      "status_bar_strong": "#E6EDF3",
      "status_bar_dim": "#777777",
      "status_bar_good": "#B5B5B5",
      "status_bar_warn": "#AAAAAA",
      "status_bar_bad": "#D0D0D0",
      "status_bar_critical": "#F0F0F0",
      "session_label": "#888888",
      "session_border": "#5E5E5E",
      "completion_menu_bg": "#1F1F1F",
      "completion_menu_current_bg": "#464646",
      "selection_bg": "#505050",
      "shell_dollar": "#aaaaaa",
      "voice_status_bg": "#1F1F1F"
    },
    "spinner": {},
    "branding": {
      "agent_name": "Amateras Agent",
      "welcome": "Welcome to Amateras Agent! Type your message or /help for commands.",
      "goodbye": "Goodbye! ☤",
      "response_label": " ☤ Amateras ",
      "prompt_symbol": "❯",
      "help_header": "[?] Available Commands"
    },
    "tool_prefix": "┊"
  },
  {
    "name": "slate",
    "description": "Cool blue — developer-focused",
    "colors": {
      "banner_border": "#4169e1",
      "banner_title": "#7eb8f6",
      "banner_accent": "#8EA8FF",
      "banner_dim": "#545E6B",
      "banner_text": "#c9d1d9",
      "ui_accent": "#7eb8f6",
      "ui_label": "#8EA8FF",
      "ui_ok": "#63D0A6",
      "ui_error": "#F7A072",
      "ui_warn": "#e6a855",
      "prompt": "#c9d1d9",
      "input_rule": "#4169e1",
      "response_border": "#7eb8f6",
      "status_bar_bg": "#151C2F",
      "status_bar_text": "#C9D1D9",
      "status_bar_strong": "#7EB8F6",
      "status_bar_dim": "#5D6672",
      "status_bar_good": "#63D0A6",
      "status_bar_warn": "#E6A855",
      "status_bar_bad": "#F7A072",
      "status_bar_critical": "#FF7A7A",
      "session_label": "#7eb8f6",
      "session_border": "#545E6B",
      "completion_menu_bg": "#151C2F",
      "completion_menu_current_bg": "#324867",
      "selection_bg": "#3A5375",
      "shell_dollar": "#7eb8f6",
      "voice_status_bg": "#151C2F"
    },
    "spinner": {},
    "branding": {
      "agent_name": "Amateras Agent",
      "welcome": "Welcome to Amateras Agent! Type your message or /help for commands.",
      "goodbye": "Goodbye! ☤",
      "response_label": " ☤ Amateras ",
      "prompt_symbol": "❯",
      "help_header": "(^_^)? Available Commands"
    },
    "tool_prefix": "┊"
  },
  {
    "name": "daylight",
    "description": "Light theme for bright terminals with dark text and cool blue accents",
    "colors": {
      "banner_border": "#2563EB",
      "banner_title": "#0F172A",
      "banner_accent": "#1D4ED8",
      "banner_dim": "#475569",
      "banner_text": "#111827",
      "ui_accent": "#2563EB",
      "ui_label": "#0F766E",
      "ui_ok": "#15803D",
      "ui_error": "#B91C1C",
      "ui_warn": "#B45309",
      "prompt": "#111827",
      "input_rule": "#6E94BE",
      "response_border": "#2563EB",
      "status_bar_bg": "#E5EDF8",
      "status_bar_text": "#111827",
      "status_bar_strong": "#2563EB",
      "status_bar_dim": "#838890",
      "status_bar_good": "#15803D",
      "status_bar_warn": "#B45309",
      "status_bar_bad": "#B45309",
      "status_bar_critical": "#B91C1C",
      "session_label": "#1D4ED8",
      "session_border": "#64748B",
      "completion_menu_bg": "#F8FAFC",
      "completion_menu_current_bg": "#DBEAFE",
      "completion_menu_meta_bg": "#EEF2FF",
      "completion_menu_meta_current_bg": "#BFDBFE",
      "selection_bg": "#D3E0FB",
      "shell_dollar": "#2563EB",
      "voice_status_bg": "#E5EDF8"
    },
    "spinner": {},
    "branding": {
      "agent_name": "Amateras Agent",
      "welcome": "Welcome to Amateras Agent! Type your message or /help for commands.",
      "goodbye": "Goodbye! ☤",
      "response_label": " ☤ Amateras ",
      "prompt_symbol": "❯",
      "help_header": "[?] Available Commands"
    },
    "tool_prefix": "│"
  },
  {
    "name": "warm-lightmode",
    "description": "Warm light mode — dark brown/gold text for light terminal backgrounds",
    "colors": {
      "banner_border": "#8B6914",
      "banner_title": "#5C3D11",
      "banner_accent": "#8B4513",
      "banner_dim": "#8B7355",
      "banner_text": "#2C1810",
      "ui_accent": "#8B4513",
      "ui_label": "#5C3D11",
      "ui_ok": "#2E7D32",
      "ui_error": "#C62828",
      "ui_warn": "#E65100",
      "prompt": "#2C1810",
      "input_rule": "#8B6914",
      "response_border": "#8B6914",
      "status_bar_bg": "#F5F0E8",
      "status_bar_text": "#2C1810",
      "status_bar_strong": "#8B4513",
      "status_bar_dim": "#8A8F98",
      "status_bar_good": "#2E7D32",
      "status_bar_warn": "#E65100",
      "status_bar_bad": "#DA4D00",
      "status_bar_critical": "#C62828",
      "session_label": "#5C3D11",
      "session_border": "#A0845C",
      "completion_menu_bg": "#F5EFE0",
      "completion_menu_current_bg": "#E8DCC8",
      "completion_menu_meta_bg": "#F0E8D8",
      "completion_menu_meta_current_bg": "#DFCFB0",
      "selection_bg": "#E8DAD0",
      "shell_dollar": "#8B4513",
      "voice_status_bg": "#F5F0E8"
    },
    "spinner": {},
    "branding": {
      "agent_name": "Amateras Agent",
      "welcome": "Welcome to Amateras Agent! Type your message or /help for commands.",
      "goodbye": "Goodbye! ☤",
      "response_label": " ☤ Amateras ",
      "prompt_symbol": "❯",
      "help_header": "(^_^)? Available Commands"
    },
    "tool_prefix": "┊"
  },
  {
    "name": "poseidon",
    "description": "Ocean-god theme — deep blue and seafoam",
    "colors": {
      "banner_border": "#2A6FB9",
      "banner_title": "#A9DFFF",
      "banner_accent": "#5DB8F5",
      "banner_dim": "#44638F",
      "banner_text": "#EAF7FF",
      "ui_accent": "#5DB8F5",
      "ui_label": "#A9DFFF",
      "ui_ok": "#4caf50",
      "ui_error": "#ef5350",
      "ui_warn": "#ffa726",
      "prompt": "#EAF7FF",
      "input_rule": "#2A6FB9",
      "response_border": "#5DB8F5",
      "status_bar_bg": "#0F2440",
      "status_bar_text": "#EAF7FF",
      "status_bar_strong": "#A9DFFF",
      "status_bar_dim": "#52708A",
      "status_bar_good": "#6ED7B0",
      "status_bar_warn": "#5DB8F5",
      "status_bar_bad": "#3576BC",
      "status_bar_critical": "#D94F4F",
      "session_label": "#A9DFFF",
      "session_border": "#496884",
      "completion_menu_bg": "#0F2440",
      "completion_menu_current_bg": "#254D73",
      "selection_bg": "#2A587F",
      "shell_dollar": "#5DB8F5",
      "voice_status_bg": "#0F2440"
    },
    "spinner": {
      "waiting_faces": [
        "(≈)",
        "(Ψ)",
        "(∿)",
        "(◌)",
        "(◠)"
      ],
      "thinking_faces": [
        "(Ψ)",
        "(∿)",
        "(≈)",
        "(⌁)",
        "(◌)"
      ],
      "thinking_verbs": [
        "charting currents",
        "sounding the depth",
        "reading foam lines",
        "steering the trident",
        "tracking undertow",
        "plotting sea lanes",
        "calling the swell",
        "measuring pressure"
      ],
      "wings": [
        [
          "⟪≈",
          "≈⟫"
        ],
        [
          "⟪Ψ",
          "Ψ⟫"
        ],
        [
          "⟪∿",
          "∿⟫"
        ],
        [
          "⟪◌",
          "◌⟫"
        ]
      ]
    },
    "branding": {
      "agent_name": "Poseidon Agent",
      "welcome": "Welcome to Poseidon Agent! Type your message or /help for commands.",
      "goodbye": "Fair winds! Ψ",
      "response_label": " Ψ Poseidon ",
      "prompt_symbol": "Ψ",
      "help_header": "(Ψ) Available Commands"
    },
    "tool_prefix": "│",
    "banner_logo": "[bold #B8E8FF]██████╗  ██████╗ ███████╗███████╗██╗██████╗  ██████╗ ███╗   ██╗       █████╗  ██████╗ ███████╗███╗   ██╗████████╗[/]\n[bold #97D6FF]██╔══██╗██╔═══██╗██╔════╝██╔════╝██║██╔══██╗██╔═══██╗████╗  ██║      ██╔══██╗██╔════╝ ██╔════╝████╗  ██║╚══██╔══╝[/]\n[#75C1F6]██████╔╝██║   ██║███████╗█████╗  ██║██║  ██║██║   ██║██╔██╗ ██║█████╗███████║██║  ███╗█████╗  ██╔██╗ ██║   ██║[/]\n[#4FA2E0]██╔═══╝ ██║   ██║╚════██║██╔══╝  ██║██║  ██║██║   ██║██║╚██╗██║╚════╝██╔══██║██║   ██║██╔══╝  ██║╚██╗██║   ██║[/]\n[#2E7CC7]██║     ╚██████╔╝███████║███████╗██║██████╔╝╚██████╔╝██║ ╚████║      ██║  ██║╚██████╔╝███████╗██║ ╚████║   ██║[/]\n[#1B4F95]╚═╝      ╚═════╝ ╚══════╝╚══════╝╚═╝╚═════╝  ╚═════╝ ╚═╝  ╚═══╝      ╚═╝  ╚═╝ ╚═════╝ ╚══════╝╚═╝  ╚═══╝   ╚═╝[/]",
    "banner_hero": "[#2A6FB9]⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢀⣀⡀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#5DB8F5]⠀⠀⠀⠀⠀⠀⠀⠀⠀⣠⣾⣿⣷⣄⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#5DB8F5]⠀⠀⠀⠀⠀⠀⠀⢠⣿⠏⠀Ψ⠀⠹⣿⡄⠀⠀⠀⠀⠀⠀⠀[/]\n[#A9DFFF]⠀⠀⠀⠀⠀⠀⠀⣿⡟⠀⠀⠀⠀⠀⢻⣿⠀⠀⠀⠀⠀⠀⠀[/]\n[#A9DFFF]⠀⠀⠀≈≈≈≈≈⣿⡇⠀⠀⠀⠀⠀⢸⣿≈≈≈≈≈⠀⠀⠀[/]\n[#5DB8F5]⠀⠀⠀⠀⠀⠀⠀⣿⡇⠀⠀⠀⠀⠀⢸⣿⠀⠀⠀⠀⠀⠀⠀[/]\n[#2A6FB9]⠀⠀⠀⠀⠀⠀⠀⢿⣧⠀⠀⠀⠀⠀⣼⡿⠀⠀⠀⠀⠀⠀⠀[/]\n[#2A6FB9]⠀⠀⠀⠀⠀⠀⠀⠘⢿⣷⣄⣀⣠⣾⡿⠃⠀⠀⠀⠀⠀⠀⠀[/]\n[#153C73]⠀⠀⠀⠀⠀⠀⠀⠀⠈⠻⣿⣿⡿⠟⠁⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#153C73]⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠈⠁⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#5DB8F5]⠀⠀⠀⠀⠀≈≈≈≈≈≈≈≈≈≈≈≈≈≈≈⠀⠀⠀⠀⠀[/]\n[#A9DFFF]⠀⠀⠀⠀⠀⠀≈≈≈≈≈≈≈≈≈≈≈≈≈⠀⠀⠀⠀⠀⠀[/]\n[dim #153C73]⠀⠀⠀⠀⠀⠀⠀deep waters hold⠀⠀⠀⠀⠀⠀⠀[/]"
  },
  {
    "name": "sisyphus",
    "description": "Sisyphean theme — austere grayscale with persistence",
    "colors": {
      "banner_border": "#B7B7B7",
      "banner_title": "#F5F5F5",
      "banner_accent": "#E7E7E7",
      "banner_dim": "#5C5C5C",
      "banner_text": "#D3D3D3",
      "ui_accent": "#E7E7E7",
      "ui_label": "#D3D3D3",
      "ui_ok": "#919191",
      "ui_error": "#E7E7E7",
      "ui_warn": "#B7B7B7",
      "prompt": "#F5F5F5",
      "input_rule": "#656565",
      "response_border": "#B7B7B7",
      "status_bar_bg": "#202020",
      "status_bar_text": "#D3D3D3",
      "status_bar_strong": "#F5F5F5",
      "status_bar_dim": "#6D6D6D",
      "status_bar_good": "#B7B7B7",
      "status_bar_warn": "#D3D3D3",
      "status_bar_bad": "#E7E7E7",
      "status_bar_critical": "#F5F5F5",
      "session_label": "#919191",
      "session_border": "#656565",
      "completion_menu_bg": "#202020",
      "completion_menu_current_bg": "#585858",
      "selection_bg": "#666666",
      "shell_dollar": "#E7E7E7",
      "voice_status_bg": "#202020"
    },
    "spinner": {
      "waiting_faces": [
        "(◉)",
        "(◌)",
        "(◬)",
        "(⬤)",
        "(::)"
      ],
      "thinking_faces": [
        "(◉)",
        "(◬)",
        "(◌)",
        "(○)",
        "(●)"
      ],
      "thinking_verbs": [
        "finding traction",
        "measuring the grade",
        "resetting the boulder",
        "counting the ascent",
        "testing leverage",
        "setting the shoulder",
        "pushing uphill",
        "enduring the loop"
      ],
      "wings": [
        [
          "⟪◉",
          "◉⟫"
        ],
        [
          "⟪◬",
          "◬⟫"
        ],
        [
          "⟪◌",
          "◌⟫"
        ],
        [
          "⟪⬤",
          "⬤⟫"
        ]
      ]
    },
    "branding": {
      "agent_name": "Sisyphus Agent",
      "welcome": "Welcome to Sisyphus Agent! Type your message or /help for commands.",
      "goodbye": "The boulder waits. ◉",
      "response_label": " ◉ Sisyphus ",
      "prompt_symbol": "◉",
      "help_header": "(◉) Available Commands"
    },
    "tool_prefix": "│",
    "banner_logo": "[bold #F5F5F5]███████╗██╗███████╗██╗   ██╗██████╗ ██╗  ██╗██╗   ██╗███████╗       █████╗  ██████╗ ███████╗███╗   ██╗████████╗[/]\n[bold #E7E7E7]██╔════╝██║██╔════╝╚██╗ ██╔╝██╔══██╗██║  ██║██║   ██║██╔════╝      ██╔══██╗██╔════╝ ██╔════╝████╗  ██║╚══██╔══╝[/]\n[#D7D7D7]███████╗██║███████╗ ╚████╔╝ ██████╔╝███████║██║   ██║███████╗█████╗███████║██║  ███╗█████╗  ██╔██╗ ██║   ██║[/]\n[#BFBFBF]╚════██║██║╚════██║  ╚██╔╝  ██╔═══╝ ██╔══██║██║   ██║╚════██║╚════╝██╔══██║██║   ██║██╔══╝  ██║╚██╗██║   ██║[/]\n[#8F8F8F]███████║██║███████║   ██║   ██║     ██║  ██║╚██████╔╝███████║      ██║  ██║╚██████╔╝███████╗██║ ╚████║   ██║[/]\n[#626262]╚══════╝╚═╝╚══════╝   ╚═╝   ╚═╝     ╚═╝  ╚═╝ ╚═════╝ ╚══════╝      ╚═╝  ╚═╝ ╚═════╝ ╚══════╝╚═╝  ╚═══╝   ╚═╝[/]",
    "banner_hero": "[#B7B7B7]⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⢀⣀⣀⣀⡀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#D3D3D3]⠀⠀⠀⠀⠀⠀⠀⣠⣾⣿⣿⣿⣿⣷⣄⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#E7E7E7]⠀⠀⠀⠀⠀⠀⣾⣿⣿⣿⣿⣿⣿⣿⣷⠀⠀⠀⠀⠀⠀⠀[/]\n[#F5F5F5]⠀⠀⠀⠀⠀⢸⣿⣿⣿⣿⣿⣿⣿⣿⣿⡇⠀⠀⠀⠀⠀⠀[/]\n[#E7E7E7]⠀⠀⠀⠀⠀⠀⣿⣿⣿⣿⣿⣿⣿⣿⣿⠀⠀⠀⠀⠀⠀⠀[/]\n[#D3D3D3]⠀⠀⠀⠀⠀⠀⠘⢿⣿⣿⣿⣿⣿⡿⠃⠀⠀⠀⠀⠀⠀⠀[/]\n[#B7B7B7]⠀⠀⠀⠀⠀⠀⠀⠀⠙⠿⣿⠿⠋⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#919191]⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#656565]⠀⠀⠀⠀⠀⠀⠀⠀⠀⣰⡄⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#656565]⠀⠀⠀⠀⠀⠀⠀⠀⣰⣿⣿⣆⠀⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#4A4A4A]⠀⠀⠀⠀⠀⠀⠀⣰⣿⣿⣿⣿⣆⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#4A4A4A]⠀⠀⠀⠀⠀⣀⣴⣿⣿⣿⣿⣿⣿⣦⣀⠀⠀⠀⠀⠀⠀[/]\n[#656565]⠀⠀⠀━━━━━━━━━━━━━━━━━━━━━━━⠀⠀⠀[/]\n[dim #4A4A4A]⠀⠀⠀⠀⠀⠀⠀⠀⠀the boulder⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]"
  },
  {
    "name": "charizard",
    "description": "Volcanic theme — burnt orange and ember",
    "colors": {
      "banner_border": "#C75B1D",
      "banner_title": "#FFD39A",
      "banner_accent": "#F29C38",
      "banner_dim": "#C58A45",
      "banner_text": "#FFF0D4",
      "ui_accent": "#F29C38",
      "ui_label": "#FFD39A",
      "ui_ok": "#4caf50",
      "ui_error": "#ef5350",
      "ui_warn": "#ffa726",
      "prompt": "#FFF0D4",
      "input_rule": "#C75B1D",
      "response_border": "#F29C38",
      "status_bar_bg": "#2B160E",
      "status_bar_text": "#FFF0D4",
      "status_bar_strong": "#FFD39A",
      "status_bar_dim": "#826144",
      "status_bar_good": "#6BCB77",
      "status_bar_warn": "#F29C38",
      "status_bar_bad": "#E2832B",
      "status_bar_critical": "#EF5350",
      "session_label": "#FFD39A",
      "session_border": "#7B593A",
      "completion_menu_bg": "#0B0503",
      "completion_menu_current_bg": "#4A1B07",
      "completion_menu_meta_bg": "#120806",
      "completion_menu_meta_current_bg": "#5A260D",
      "selection_bg": "#5A260D",
      "shell_dollar": "#F29C38",
      "voice_status_bg": "#2B160E"
    },
    "spinner": {
      "waiting_faces": [
        "(✦)",
        "(▲)",
        "(◇)",
        "(<>)",
        "(🔥)"
      ],
      "thinking_faces": [
        "(✦)",
        "(▲)",
        "(◇)",
        "(⌁)",
        "(🔥)"
      ],
      "thinking_verbs": [
        "banking into the draft",
        "measuring burn",
        "reading the updraft",
        "tracking ember fall",
        "setting wing angle",
        "holding the flame core",
        "plotting a hot landing",
        "coiling for lift"
      ],
      "wings": [
        [
          "⟪✦",
          "✦⟫"
        ],
        [
          "⟪▲",
          "▲⟫"
        ],
        [
          "⟪◌",
          "◌⟫"
        ],
        [
          "⟪◇",
          "◇⟫"
        ]
      ]
    },
    "branding": {
      "agent_name": "Charizard Agent",
      "welcome": "Welcome to Charizard Agent! Type your message or /help for commands.",
      "goodbye": "Flame out! ✦",
      "response_label": " ✦ Charizard ",
      "prompt_symbol": "✦",
      "help_header": "(✦) Available Commands"
    },
    "tool_prefix": "│",
    "banner_logo": "[bold #FFF0D4] ██████╗██╗  ██╗ █████╗ ██████╗ ██╗███████╗ █████╗ ██████╗ ██████╗        █████╗  ██████╗ ███████╗███╗   ██╗████████╗[/]\n[bold #FFD39A]██╔════╝██║  ██║██╔══██╗██╔══██╗██║╚══███╔╝██╔══██╗██╔══██╗██╔══██╗      ██╔══██╗██╔════╝ ██╔════╝████╗  ██║╚══██╔══╝[/]\n[#F29C38]██║     ███████║███████║██████╔╝██║  ███╔╝ ███████║██████╔╝██║  ██║█████╗███████║██║  ███╗█████╗  ██╔██╗ ██║   ██║[/]\n[#E2832B]██║     ██╔══██║██╔══██║██╔══██╗██║ ███╔╝  ██╔══██║██╔══██╗██║  ██║╚════╝██╔══██║██║   ██║██╔══╝  ██║╚██╗██║   ██║[/]\n[#C75B1D]╚██████╗██║  ██║██║  ██║██║  ██║██║███████╗██║  ██║██║  ██║██████╔╝      ██║  ██║╚██████╔╝███████╗██║ ╚████║   ██║[/]\n[#7A3511] ╚═════╝╚═╝  ╚═╝╚═╝  ╚═╝╚═╝  ╚═╝╚═╝╚══════╝╚═╝  ╚═╝╚═╝  ╚═╝╚═════╝       ╚═╝  ╚═╝ ╚═════╝ ╚══════╝╚═╝  ╚═══╝   ╚═╝[/]",
    "banner_hero": "[#FFD39A]⠀⠀⠀⠀⠀⠀⠀⠀⣀⣤⠶⠶⠶⣤⣀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#F29C38]⠀⠀⠀⠀⠀⠀⣴⠟⠁⠀⠀⠀⠀⠈⠻⣦⠀⠀⠀⠀⠀⠀[/]\n[#F29C38]⠀⠀⠀⠀⠀⣼⠏⠀⠀⠀✦⠀⠀⠀⠀⠹⣧⠀⠀⠀⠀⠀[/]\n[#E2832B]⠀⠀⠀⠀⢰⡟⠀⠀⣀⣤⣤⣤⣀⠀⠀⠀⢻⡆⠀⠀⠀⠀[/]\n[#E2832B]⠀⠀⣠⡾⠛⠁⣠⣾⠟⠉⠀⠉⠻⣷⣄⠀⠈⠛⢷⣄⠀⠀[/]\n[#C75B1D]⠀⣼⠟⠀⢀⣾⠟⠁⠀⠀⠀⠀⠀⠈⠻⣷⡀⠀⠻⣧⠀[/]\n[#C75B1D]⢸⡟⠀⠀⣿⡟⠀⠀⠀🔥⠀⠀⠀⠀⢻⣿⠀⠀⢻⡇[/]\n[#7A3511]⠀⠻⣦⡀⠘⢿⣧⡀⠀⠀⠀⠀⠀⢀⣼⡿⠃⢀⣴⠟⠀[/]\n[#7A3511]⠀⠀⠈⠻⣦⣀⠙⢿⣷⣤⣤⣤⣾⡿⠋⣀⣴⠟⠁⠀⠀[/]\n[#C75B1D]⠀⠀⠀⠀⠈⠙⠛⠶⠤⠭⠭⠤⠶⠛⠋⠁⠀⠀⠀⠀[/]\n[#F29C38]⠀⠀⠀⠀⠀⠀⠀⠀⣰⡿⢿⣆⠀⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[#F29C38]⠀⠀⠀⠀⠀⠀⠀⣼⡟⠀⠀⢻⣧⠀⠀⠀⠀⠀⠀⠀⠀[/]\n[dim #7A3511]⠀⠀⠀⠀⠀⠀⠀tail flame lit⠀⠀⠀⠀⠀⠀⠀⠀[/]"
  }
]"####;

fn builtins() -> &'static [Value] {
    static SKINS: OnceLock<Vec<Value>> = OnceLock::new();
    SKINS.get_or_init(|| serde_json::from_str(BUILTINS).expect("embedded skin definitions"))
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 240
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn scalar(s: &str) -> Result<Value, String> {
    let s = s.trim();
    if s.is_empty() || s.starts_with('#') {
        return Ok(json!({}));
    }
    if let Some(t) = s.strip_prefix('\'') {
        let (v, tail) = t.rsplit_once('\'').ok_or("unclosed string")?;
        if tail.trim().is_empty() || tail.trim().starts_with('#') {
            return Ok(Value::String(v.replace("''", "'")));
        }
        return Err("unsupported quoted value".into());
    }
    if s.starts_with(['"', '[', '{']) {
        let mut stream = serde_json::Deserializer::from_str(s).into_iter::<Value>();
        if let Some(Ok(value)) = stream.next() {
            let rest = s[stream.byte_offset()..].trim();
            if rest.is_empty() || rest.starts_with('#') {
                return Ok(value);
            }
        }
        return Err("unsupported YAML flow value".into());
    }
    if s.starts_with(['&', '*', '!', '|', '>']) {
        return Err("unsupported YAML scalar".into());
    }
    let s = s.split_once(" #").map_or(s, |v| v.0).trim();
    Ok(serde_json::from_str(s).unwrap_or_else(|_| Value::String(s.into())))
}

// Accept JSON documents and ordinary YAML mappings. Track source lines to
// preserve comments and unrelated config blocks during one-field edits.
#[derive(Default)]
pub(super) struct Document {
    pub data: Value,
    pub json: bool,
    pub rows: BTreeMap<(String, String), usize>,
}

pub(super) fn document(raw: &str, config: bool) -> Result<Document, String> {
    let raw = raw.trim_start_matches('\u{feff}');
    let mut doc = Document {
        data: json!({}),
        ..Default::default()
    };
    if raw.trim_start().starts_with('{') {
        doc.data = serde_json::from_str(raw).map_err(|_| "invalid JSON mapping")?;
        doc.json = true;
        return Ok(doc);
    }
    let mut section = String::new();
    let mut indent = 0;
    let lines: Vec<_> = raw.lines().collect();
    let mut skip = 0;
    for (i, line) in lines.iter().enumerate() {
        if i < skip || line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces > 0 && ((config && section != "display") || (indent > 0 && spaces > indent)) {
            continue;
        }
        let (k, val) = line
            .trim_start_matches(' ')
            .split_once(':')
            .ok_or("expected mapping")?;
        let key = k.trim_end().trim_matches(['\'', '"']);
        if !valid_name(key) {
            return Err("unsupported YAML key".into());
        }
        let slot = if spaces == 0 {
            section = key.to_owned();
            indent = 0;
            (section.clone(), String::new())
        } else {
            if section.is_empty()
                || (indent > 0 && indent != spaces)
                || !doc.data[&section].is_object()
            {
                return Err("invalid nested mapping".into());
            }
            indent = spaces;
            (section.clone(), key.to_owned())
        };
        if doc.rows.insert(slot, i).is_some() {
            return Err("duplicate YAML key".into());
        }
        if config && section != "display" {
            continue;
        }
        if config && spaces > 0 && key != "skin" {
            continue;
        }
        let value = if !config && matches!(val.trim(), "|" | "|-" | "|+" | ">" | ">-") {
            let mut block = Vec::new();
            for (j, row) in lines.iter().enumerate().skip(i + 1) {
                if !row.trim().is_empty() && row.len() - row.trim_start().len() <= spaces {
                    break;
                }
                block.push(*row);
                skip = j + 1;
            }
            let width = block
                .iter()
                .filter(|r| !r.trim().is_empty())
                .map(|r| r.len() - r.trim_start_matches(' ').len())
                .min()
                .unwrap_or(0);
            let mut text = block
                .iter()
                .map(|r| r.get(width..).unwrap_or(""))
                .collect::<Vec<_>>()
                .join(if val.trim().starts_with('>') {
                    " "
                } else {
                    "\n"
                });
            if !val.trim().ends_with('-') {
                text.push('\n');
            }
            Value::String(text)
        } else {
            scalar(val)?
        };
        if spaces == 0 {
            doc.data[key] = value;
        } else {
            doc.data[&section][key] = value;
        }
    }
    Ok(doc)
}

fn from_file(path: &Path) -> Option<Value> {
    if path.is_symlink() || !path.is_file() {
        return None;
    }
    let data = document(&fs::read_to_string(path).ok()?, false).ok()?.data;
    valid_name(data["name"].as_str()?).then_some(data)
}

pub fn build_skin_config(data: &Value) -> SkinConfig {
    let base = &builtins()[0];
    let mut skin = json!({
        "name": data["name"].as_str().unwrap_or("unknown"),
        "tool_prefix": data["tool_prefix"].as_str().unwrap_or("┊"),
        "custom_css": data["customCSS"].as_str().unwrap_or("").trim().chars().take(32768).collect::<String>()
    });
    for key in ["description", "banner_logo", "banner_hero"] {
        skin[key] = Value::from(data[key].as_str().unwrap_or(""));
    }
    for key in [
        "colors",
        "spinner",
        "branding",
        "light_colors",
        "dark_colors",
        "tool_emojis",
    ] {
        let mut map = if matches!(key, "colors" | "spinner" | "branding") {
            base[key].as_object().cloned().unwrap_or_default()
        } else {
            Default::default()
        };
        if let Some(values) = data[key].as_object() {
            map.extend(values.clone());
        }
        skin[key] = Value::Object(map);
    }
    skin
}

pub fn load_skin(home: &Path, name: &str) -> SkinConfig {
    let dir = home.join("skins");
    if valid_name(name) && !dir.is_symlink() {
        if let Some(data) = from_file(&dir.join(format!("{name}.yaml"))) {
            return build_skin_config(&data);
        }
    }
    build_skin_config(
        builtins()
            .iter()
            .find(|v| v["name"] == name)
            .unwrap_or(&builtins()[0]),
    )
}

pub fn list_skins(home: &Path) -> Vec<Value> {
    let entry = |v: &Value, source: &str| {
        json!({
            "name": v["name"], "description":v["description"].as_str().unwrap_or(""), "source":source
        })
    };
    let mut result: Vec<_> = builtins().iter().map(|v| entry(v, "builtin")).collect();
    let dir = home.join("skins");
    if !dir.is_symlink() {
        let mut paths: Vec<_> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        paths.sort();
        for path in paths {
            if path.extension().and_then(|e| e.to_str()) == Some("yaml") {
                if let Some(v) = from_file(&path) {
                    if !result.iter().any(|s| s["name"] == v["name"]) {
                        result.push(entry(&v, "user"));
                    }
                }
            }
        }
    }
    result
}

pub fn configured_skin_name(config: &Value) -> &str {
    config["display"]["skin"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
}

pub fn get_active_skin(home: &Path) -> SkinConfig {
    let path = home.join("config.yaml");
    let config = if !path.is_symlink() && path.is_file() {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| document(&s, true).ok())
            .map(|d| d.data)
    } else {
        None
    };
    load_skin(home, configured_skin_name(&config.unwrap_or_default()))
}

pub fn get_spinner_wings(skin: &Value) -> Vec<(String, String)> {
    skin["spinner"]["wings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| match pair.as_array()?.as_slice() {
            [left, right] => Some((left.as_str()?.to_owned(), right.as_str()?.to_owned())),
            _ => None,
        })
        .collect()
}

pub fn get_active_prompt_symbol(skin: &Value, fallback: &str) -> String {
    let symbol = skin["branding"]["prompt_symbol"]
        .as_str()
        .unwrap_or("")
        .trim();
    format!(
        "{} ",
        if symbol.is_empty() {
            fallback.trim()
        } else {
            symbol
        }
    )
}

const PALETTE: &[(&str, &str, &str)] = &[
    ("prompt", "prompt", ""),
    ("input_rule", "input_rule", "#CD7F32"),
    ("title", "banner_title", "#FFD700"),
    ("text", "banner_text", "#FFF8DC"),
    ("dim", "banner_dim", "#555555"),
    ("label", "ui_label", "@title"),
    ("warn", "ui_warn", "#FF8C00"),
    ("error", "ui_error", "#FF6B6B"),
    ("status_bg", "status_bar_bg", "#1a1a2e"),
    ("status_text", "status_bar_text", "@text"),
    ("status_strong", "status_bar_strong", "@title"),
    ("status_dim", "status_bar_dim", "@dim"),
    ("ok", "ui_ok", "#8FBC8F"),
    ("status_good", "status_bar_good", "@ok"),
    ("status_warn", "status_bar_warn", "@warn"),
    ("accent", "banner_accent", "@warn"),
    ("status_bad", "status_bar_bad", "@accent"),
    ("status_critical", "status_bar_critical", "@error"),
    ("voice_bg", "voice_status_bg", "@status_bg"),
    ("menu_bg", "completion_menu_bg", "#1a1a2e"),
    ("menu_current_bg", "completion_menu_current_bg", "#333355"),
    ("menu_meta_bg", "completion_menu_meta_bg", "@menu_bg"),
    (
        "menu_meta_current_bg",
        "completion_menu_meta_current_bg",
        "@menu_current_bg",
    ),
];
const STYLES: &[(&str, &str)] = &[
    ("input-area", ""),
    ("placeholder", "{dim} italic"),
    ("prompt", "{prompt}"),
    ("prompt-working", "{dim} italic"),
    ("hint", "{dim} italic"),
    ("status-bar", "bg:{status_bg} {status_text}"),
    ("status-bar-strong", "bg:{status_bg} {status_strong} bold"),
    ("status-bar-session-title", "bg:{badge_bg} {badge_fg} bold"),
    ("status-bar-dim", "bg:{status_bg} {status_dim}"),
    ("status-bar-good", "bg:{status_bg} {status_good} bold"),
    ("status-bar-warn", "bg:{status_bg} {status_warn} bold"),
    ("status-bar-bad", "bg:{status_bg} {status_bad} bold"),
    (
        "status-bar-critical",
        "bg:{status_bg} {status_critical} bold",
    ),
    ("subagent-dock", "bg:{status_bg} {status_text}"),
    (
        "subagent-dock.heading",
        "bg:{status_bg} {status_strong} bold",
    ),
    ("subagent-dock.selected", "bg:{menu_current_bg} {text} bold"),
    ("input-rule", "{input_rule}"),
    ("image-badge", "{label} bold"),
    ("completion-menu", "bg:{menu_bg} {text}"),
    ("completion-menu.completion", "bg:{menu_bg} {text}"),
    (
        "completion-menu.completion.current",
        "bg:{menu_current_bg} {title}",
    ),
    ("completion-menu.meta.completion", "bg:{menu_meta_bg} {dim}"),
    (
        "completion-menu.meta.completion.current",
        "bg:{menu_meta_current_bg} {label}",
    ),
    ("clarify-border", "{input_rule}"),
    ("clarify-title", "{title} bold"),
    ("clarify-question", "{text} bold"),
    ("clarify-choice", "{dim}"),
    ("clarify-selected", "{title} bold"),
    ("clarify-active-other", "{title} italic"),
    ("clarify-countdown", "{input_rule}"),
    ("sudo-prompt", "{error} bold"),
    ("sudo-border", "{input_rule}"),
    ("sudo-title", "{error} bold"),
    ("sudo-text", "{text}"),
    ("approval-border", "{input_rule}"),
    ("approval-title", "{warn} bold"),
    ("approval-desc", "{text} bold"),
    ("approval-cmd", "{dim} italic"),
    ("approval-choice", "{dim}"),
    ("approval-selected", "{title} bold"),
    ("voice-status", "bg:{voice_bg} {label}"),
    ("voice-status-recording", "bg:{voice_bg} {error} bold"),
];

pub fn get_prompt_toolkit_style_overrides(skin: &Value) -> BTreeMap<String, String> {
    let colors = &skin["colors"];
    let mut palette: BTreeMap<&str, &str> = BTreeMap::new();
    for &(name, key, fallback) in PALETTE {
        let default = fallback
            .strip_prefix('@')
            .and_then(|k| palette.get(k).copied())
            .unwrap_or(fallback);
        palette.insert(name, colors[key].as_str().unwrap_or(default));
    }
    palette.insert(
        "badge_bg",
        colors["status_bar_strong"]
            .as_str()
            .or_else(|| colors["banner_title"].as_str())
            .unwrap_or("#FFD700"),
    );
    palette.insert(
        "badge_fg",
        colors["status_bar_bg"].as_str().unwrap_or("#1a1a2e"),
    );
    STYLES
        .iter()
        .map(|&(name, template)| {
            let mut style = template.to_owned();
            for (key, val) in &palette {
                style = style.replace(&format!("{{{key}}}"), val);
            }
            (name.into(), style)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polarity_and_branding() {
        assert_eq!(builtins().len(), 9);
        let ares = build_skin_config(&builtins()[1]);
        assert_eq!(ares["light_colors"], json!({}));
        assert_eq!(get_spinner_wings(&ares)[2], ("⟪╸".into(), "╺⟫".into()));
        let skin = build_skin_config(&json!({"customCSS":"あ".repeat(33000)}));
        assert_eq!(skin["custom_css"].as_str().unwrap().chars().count(), 32768);
        assert_eq!(get_active_prompt_symbol(&skin, ">"), "❯ ");
        assert_eq!(get_prompt_toolkit_style_overrides(&skin)["input-area"], "");
    }

    #[test]
    fn malformed_display_and_duplicate_keys() {
        assert_eq!(
            configured_skin_name(&json!({"display":{"skin":true}})),
            "default"
        );
        assert!(document("name: red\nname: blue", false).is_err());
    }
}
