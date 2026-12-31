//! update argument definitions. Execution belongs to the registered handler.
use serde_json::Value;
use std::sync::OnceLock;

const SPEC: &str = r###"[
  {
    "name": "update",
    "aliases": [],
    "help": "Update Amateras Agent to the latest version",
    "args": [
      {
        "key": "gateway",
        "flags": [
          "--gateway"
        ],
        "action": "store_true",
        "help": "Gateway mode: use file-based IPC for prompts instead of stdin (used internally by /update)"
      },
      {
        "key": "check",
        "flags": [
          "--check"
        ],
        "action": "store_true",
        "help": "Check whether an update is available without installing anything"
      },
      {
        "key": "plan",
        "flags": [
          "--plan"
        ],
        "action": "store_true",
        "help": "Show the update plan and exit without changing anything: install kind (git/docker/nix), every running Amateras service across all profiles with its supervisor and running code version, and how each will be restarted. Read-only; safe on a live fleet."
      },
      {
        "key": "list_venv_holders",
        "flags": [
          "--list-venv-holders"
        ],
        "action": "store_true"
      },
      {
        "key": "check_state_compat",
        "flags": [
          "--check-state-compat"
        ],
        "action": "store_true",
        "help": "Check whether every profile's saved state database is compatible with this running build, print a JSON report, and exit: 0 when compatible, 4 when blocked or unverified. Read-only; never creates or modifies state databases."
      },
      {
        "key": "no_backup",
        "flags": [
          "--no-backup"
        ],
        "action": "store_true",
        "help": "Skip ALL pre-update backups for this run (both the quick state snapshot and the full zip; overrides updates.pre_update_backup)"
      },
      {
        "key": "backup",
        "flags": [
          "--backup"
        ],
        "action": "store_true",
        "help": "Force a FULL pre-update backup (quick state snapshot + AMATERAS_HOME zip) for this run, regardless of updates.pre_update_backup"
      },
      {
        "key": "yes",
        "flags": [
          "--yes",
          "-y"
        ],
        "action": "store_true",
        "help": "Run without blocking on prompts: accepts the config-migration and stash-restore prompts, skips the fork-upstream prompt without adding a remote. API-key entry is skipped; run 'amateras config migrate' separately for those."
      },
      {
        "key": "keep_stash",
        "flags": [
          "--keep-stash"
        ],
        "action": "store_true",
        "help": "Do NOT re-apply local changes after the update. Uncommitted changes are still stashed so the update can proceed, but they stay parked in git stash instead of being restored onto the updated code. Used by the desktop updater so local source edits never silently ride along across updates."
      },
      {
        "key": "branch",
        "flags": [
          "--branch"
        ],
        "help": "Update against this branch instead of the default (main). If the local checkout is on a different branch, amateras will switch to the requested branch first (auto-stashing any uncommitted changes)."
      },
      {
        "key": "switch_branch",
        "flags": [
          "--switch-branch"
        ],
        "action": "store_true",
        "help": "With updates.parked_branch_strategy: update_in_place configured, override it for this run: switch to the update target and update THERE instead of merging the target into the checked-out branch. The branch is left exactly as it was — no merge commit is written into its history. Use on long-lived feature branches where an update-driven merge commit would pollute the branch. No effect under the default strategy (switch), which already switches. Still refuses to touch a dirty tree."
      },
      {
        "key": "force",
        "flags": [
          "--force"
        ],
        "action": "store_true"
      },
      {
        "key": "force_venv",
        "flags": [
          "--force-venv"
        ],
        "action": "store_true",
        "help": "Windows: mutate the venv even while other processes are running from its interpreter (desktop backend, gateway, terminals). Those processes keep native .pyd files locked, so the dependency sync will likely fail partway and strand the install half-updated. Use only if you know the detected holders are false positives."
      },
      {
        "key": "set_channel",
        "flags": [
          "--set-channel"
        ],
        "type": "validate_name",
        "help": "Persist the update channel for THIS install (recorded per install in config.yaml under update.installs). Names are resolved from the release archive, not a built-in list. Official source checkouts default to 'stable' (the latest published vX.Y.Z release, exact commit); 'main' follows the source branch. Package channels are baked into their identities."
      },
      {
        "key": "install_id",
        "flags": [
          "--install-id"
        ],
        "action": "store_true",
        "help": "Print this install's id and path (the id keys its per-install channel record in config.yaml) and exit."
      },
      {
        "key": "channel",
        "flags": [
          "--channel"
        ],
        "type": "validate_name",
        "help": "Track CHANNEL for this run only (transient override; --set-channel persists). 'stable' and 'canary' select published releases, 'main' the branch tip. Source installs only."
      },
      {
        "key": "no_gateway_restart",
        "flags": [
          "--no-gateway-restart"
        ],
        "action": "store_true",
        "help": "Update code and dependencies but defer the fleet restart. Use for updates running inside a gateway cgroup, then restart gateways separately."
      }
    ],
    "children": [],
    "defaults": {
      "gateway": false,
      "check": false,
      "plan": false,
      "list_venv_holders": false,
      "check_state_compat": false,
      "no_backup": false,
      "backup": false,
      "yes": false,
      "keep_stash": false,
      "branch": null,
      "switch_branch": false,
      "force": false,
      "force_venv": false,
      "set_channel": null,
      "install_id": false,
      "channel": null,
      "no_gateway_restart": false
    },
    "dest": "",
    "groups": []
  }
]"###;

pub fn commands() -> &'static [Value] {
    static SCHEMA: OnceLock<Vec<Value>> = OnceLock::new();
    SCHEMA.get_or_init(|| serde_json::from_str(SPEC).expect("invalid update argument schema"))
}

pub fn parse(words: &[&str]) -> super::_shared::ParseResult {
    super::_shared::parse(commands(), words)
}
