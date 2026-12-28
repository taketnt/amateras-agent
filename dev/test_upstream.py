import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from upstream import ROOT, git, review, validate


class MappingTests(unittest.TestCase):
    def test_manifest(self):
        data = json.loads((ROOT / "dev/upstream.json").read_text())
        validate(data)
        data["files"].append(data["files"][0])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            validate(data)

    def test_missing_and_unmapped(self):
        data = json.loads((ROOT / "dev/upstream.json").read_text())
        data["files"].pop()
        with self.assertRaisesRegex(ValueError, "unmapped"):
            validate(data)

    def test_mismatched_patch(self):
        data = json.loads((ROOT / "dev/upstream.json").read_text())
        row = next(r for r in data["files"] if "patch" in r)
        row["patch"] = "src/wrong.patch.rs"
        with self.assertRaisesRegex(ValueError, "invalid patch"):
            validate(data)

    def test_git_diff(self):
        with TemporaryDirectory() as folder:
            repo = Path(folder)
            git(repo, "init", "-q")
            git(repo, "config", "user.name", "Fixture")
            git(repo, "config", "user.email", "fixture@example.invalid")
            names = ["a.py", "old name.py", "gone.py"]
            for name in names:
                (repo / name).write_text(name)
            git(repo, "add", ".")
            git(repo, "commit", "-qm", "baseline")
            base = git(repo, "rev-parse", "HEAD").decode().strip()
            index = {p: {"blob": git(repo, "rev-parse", "HEAD:" + p).decode().strip(),
                         "rust": "src/" + p[:-3] + ".rs"} for p in names}
            index["a.py"]["patch"] = "src/a.patch.rs"
            self.assertFalse(review(repo, base, "HEAD", index)["changes"])
            (repo / "a.py").write_text("changed")
            (repo / "gone.py").unlink()
            (repo / "old name.py").rename(repo / "new name.py")
            (repo / "new.py").write_text("added")
            git(repo, "add", "-A")
            git(repo, "commit", "-qm", "next")
            changes = review(repo, base, "HEAD", index)["changes"]
            result = {c["status"][0]: c for c in changes}
            self.assertEqual(set(result), set("ADMR"))
            self.assertEqual(result["A"]["review"], "triage")
            self.assertEqual(result["R"]["paths"], ["old name.py", "new name.py"])
            self.assertEqual(result["R"]["rust"], ["src/old name.rs"])
            self.assertEqual(result["D"]["rust"], ["src/gone.rs"])
            self.assertEqual(result["M"]["rust"], ["src/a.rs"])
            self.assertEqual(result["M"]["patches"], ["src/a.patch.rs"])
            index["a.py"]["blob"] = "0" * 40
            with self.assertRaisesRegex(ValueError, "blob mismatch"):
                review(repo, base, "HEAD", index)


if __name__ == "__main__":
    unittest.main()
