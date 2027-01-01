//! peer argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "peer",
    "aliases": [],
    "help": "Bot-to-bot DMs across machines (peer Amateras gateways)",
    "args": [],
    "children": [
      {
        "name": "add",
        "aliases": [
          "set"
        ],
        "help": "Register (or update) a peer gateway",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Peer name (lowercase slug, e.g. spark, homelab)"
          },
          {
            "key": "url",
            "flags": [
              "--url"
            ],
            "required": true
          },
          {
            "key": "key",
            "flags": [
              "--key"
            ],
            "help": "The peer's API_SERVER_KEY (stored in ~/.amateras/.env)"
          },
          {
            "key": "note",
            "flags": [
              "--note"
            ],
            "help": "Optional description"
          }
        ],
        "children": [],
        "defaults": {
          "name": null,
          "url": null,
          "key": "",
          "note": ""
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "list",
        "aliases": [
          "ls"
        ],
        "help": "List registered peers",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "remove",
        "aliases": [
          "rm"
        ],
        "help": "Remove a peer",
        "args": [
          {
            "key": "name",
            "flags": [],
            "help": "Peer name"
          }
        ],
        "children": [],
        "defaults": {
          "name": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "dm",
        "aliases": [],
        "help": "Message an agent on a peer gateway and print its reply",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "message",
            "flags": [],
            "n": "?",
            "help": "Message text (or stdin)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "message": null,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "run",
        "aliases": [],
        "help": "Start a long peer turn asynchronously and return its run ID",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "message",
            "flags": [],
            "n": "?",
            "help": "Message text (or stdin)"
          },
          {
            "key": "idempotency_key",
            "flags": [
              "--idempotency-key"
            ],
            "help": "Stable retry key (generated when omitted)"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "message": null,
          "idempotency_key": null,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "status",
        "aliases": [],
        "help": "Read the status and final output of an asynchronous peer run",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "run_id",
            "flags": [],
            "help": "Run ID returned by 'amateras peer run'"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "run_id": null,
          "json": false
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "stop",
        "aliases": [],
        "help": "Stop one asynchronous peer run without affecting another turn",
        "args": [
          {
            "key": "target",
            "flags": [],
            "help": "<peer> or <peer>/<agent> (named profile on a multiplexed peer)"
          },
          {
            "key": "run_id",
            "flags": [],
            "help": "Run ID returned by 'amateras peer run'"
          },
          {
            "key": "json",
            "flags": [
              "--json"
            ],
            "action": "store_true",
            "help": "Emit a JSON result"
          }
        ],
        "children": [],
        "defaults": {
          "target": null,
          "run_id": null,
          "json": false
        },
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "peer_action",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);

crate::hermes_cli::config::readers! {
    Cfg {
        bot_peers,
    }
}

crate::native::patterns::compiled!(PEER_NAME_PATTERN, r#"^[a-z0-9][a-z0-9_-]{0,63}$"#);

crate::native::patterns::compiled!(PROFILE_PATTERN, r#"^[a-zA-Z0-9][a-zA-Z0-9_-]{0,63}$"#);

crate::native::inputs::fields! {
    Body {
        error,
    }
    Msg {
        content || "",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        note,
    }
    Result {
        delivery_id,
        error,
        message,
        object,
        output,
        replayed => false,
        run_id || "",
        session_id,
    }
    Session {
        session_id || "",
        title || "",
    }
}

pub const DM_TIMEOUT_S: usize = 600;
pub const LIST_TIMEOUT_S: usize = 30;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Capabilities {
        features,
    }
    Features {
        runs_idempotency,
    }
    Parsed {
        error => {},
    }
}

crate::native::inputs::required! {
    Body {
        code,
    }
    Payload {
        replayed,
        status,
    }
    Result {
        error,
        output,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Body {
        code ["code"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Session {
        id_or_session_id ["id", "session_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        bot_peers,
    }
    Contract {
        durable,
        supported,
    }
    Created {
        session,
    }
    Listing {
        data || [],
    }
    Result {
        status => "unknown",
    }
}

crate::native::inputs::assign! {
    Cfg {
        set_bot_peers ["bot_peers"],
    }
}

crate::native::inputs::normalized! {
    Session {
        title_strip ["title"] trim false true => "",
    }
}
