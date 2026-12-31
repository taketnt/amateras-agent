//! pairing argument definitions. Execution belongs to the registered handler.

const SPEC: &str = r###"[
  {
    "name": "pairing",
    "aliases": [],
    "help": "Manage DM pairing codes for user authorization",
    "args": [],
    "children": [
      {
        "name": "list",
        "aliases": [],
        "help": "Show pending + approved users",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      },
      {
        "name": "approve",
        "aliases": [],
        "help": "Approve a pairing request",
        "args": [
          {
            "key": "platform",
            "flags": [],
            "help": "Platform name (telegram, discord, slack, whatsapp)"
          },
          {
            "key": "code",
            "flags": [],
            "help": "Request ID from 'pairing list', or the code the bot DM'd the user",
            "metavar": "request-id|code"
          }
        ],
        "children": [],
        "defaults": {
          "platform": null,
          "code": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "revoke",
        "aliases": [],
        "help": "Revoke user access",
        "args": [
          {
            "key": "platform",
            "flags": [],
            "help": "Platform name"
          },
          {
            "key": "user_id",
            "flags": [],
            "help": "User ID to revoke"
          }
        ],
        "children": [],
        "defaults": {
          "platform": null,
          "user_id": null
        },
        "dest": "",
        "groups": []
      },
      {
        "name": "clear-pending",
        "aliases": [],
        "help": "Clear all pending codes",
        "args": [],
        "children": [],
        "defaults": {},
        "dest": "",
        "groups": []
      }
    ],
    "defaults": {},
    "dest": "pairing_action",
    "groups": []
  }
]"###;

super::_shared::define_commands!(SPEC);
