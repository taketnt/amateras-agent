"""Read-only upstream review helper. No network, code import, or automatic merge."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
NATIVE = {"lib.rs", "native/stdio.rs"}


def oid(value):
    if not re.fullmatch("[0-9a-f]{40}", value):
        raise ValueError(f"invalid object ID: {value!r}")
    return value


def validate(data, root=ROOT):
    if data["repository"] != "NousResearch/hermes-agent":
        raise ValueError("wrong upstream repository")
    oid(data["baseline"])
    index = {}
    targets = set()
    patches = set()
    for row in data["files"]:
        path, rust = row["upstream"], row["rust"]
        if not path.endswith(".py") or rust != path[:-3] + ".rs":
            raise ValueError(f"non-mirroring path: {path!r} -> {rust!r}")
        if path in index or rust in targets or rust in NATIVE:
            raise ValueError(f"duplicate or reserved path: {rust!r}")
        oid(row["blob"])
        if row["status"] not in ("partial", "ported"):
            raise ValueError(f"unsupported status for {path}")
        index[path] = row
        targets.add(rust)
        if "patch" in row or "overrides" in row:
            patch = row.get("patch")
            functions = row.get("overrides")
            if (patch != rust[:-3] + ".patch.rs" or not isinstance(functions, list)
                    or not functions or any(not isinstance(f, str) or
                    not re.fullmatch("[a-z_][a-z0-9_]*", f) for f in functions)
                    or len(set(functions)) != len(functions)):
                raise ValueError(f"invalid patch mapping for {rust}")
            patches.add(patch)
    if targets & patches:
        raise ValueError("patch cannot be a baseline source")
    actual = {p.relative_to(root).as_posix()
              for child in root.iterdir() if child.name not in {".git", "tests", "target"}
              for p in ([child] if child.is_file() else child.rglob("*.rs"))
              if p.suffix == ".rs"}
    mismatch = actual ^ (targets | patches | NATIVE)
    if mismatch:
        raise ValueError(f"missing or unmapped Rust sources: {sorted(mismatch)}")
    return index


def git(repo, *args):
    env = dict(os.environ, GIT_NO_LAZY_FETCH="1", GIT_TERMINAL_PROMPT="0")
    return subprocess.check_output(["git", "-C", repo, *args], env=env)


def review(repo, baseline, revision, index):
    target = oid(git(repo, "rev-parse", "--verify", "--end-of-options",
                     revision + "^{commit}").decode().strip())
    for path, entry in index.items():
        found = git(repo, "rev-parse", "--verify", baseline + ":" + path).decode().strip()
        if found != entry["blob"]:
            raise ValueError(f"baseline blob mismatch: {path}")
    raw = git(repo, "diff", "--no-ext-diff", "--no-textconv", "--name-status",
              "-z", "--find-renames=50%", baseline, target, "--")
    fields = iter(raw.decode("utf-8").split("\0")[:-1])
    changes = []
    for status in fields:
        paths = [next(fields)]
        if status.startswith(("R", "C")):
            paths.append(next(fields))
        mapped = [index[p]["rust"] for p in paths if p in index]
        patches = [index[p]["patch"] for p in paths if p in index and "patch" in index[p]]
        changes.append({"patches": patches, "status": status, "paths": paths, "rust": mapped,
                        "review": "port" if mapped else "triage"})
    return {"baseline": baseline, "target": target, "changes": changes}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", nargs="?", type=Path)
    parser.add_argument("--ref", default="HEAD")
    options = parser.parse_args()
    data = json.loads((ROOT / "dev/upstream.json").read_text(encoding="utf-8"))
    index = validate(data)
    if options.checkout is None:
        print(f"{len(index)} mappings OK (local paths only)")
        return
    report = review(options.checkout, data["baseline"], options.ref, index)
    print(json.dumps(report, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
