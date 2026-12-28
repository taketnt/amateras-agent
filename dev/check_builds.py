"""Test both variants and compile the original from a patch-free temporary copy."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def cargo(folder, *args):
    subprocess.run(["cargo", *args, "--locked"], cwd=folder, check=True)


def main():
    cargo(ROOT, "test", "--no-default-features")
    cargo(ROOT, "test", "--features", "extended")
    with tempfile.TemporaryDirectory() as tmp:
        copy = Path(tmp)
        for filename in ("Cargo.toml", "Cargo.lock"):
            shutil.copy2(ROOT / filename, copy)
        shutil.copytree(ROOT / "src", copy / "src",
                        ignore=shutil.ignore_patterns("*.patch.rs"))
        target = copy / "target"
        cargo(copy, "build", "--no-default-features", "--target-dir", target)
        exe = target / "debug" / ("amateras.exe" if os.name == "nt" else "amateras")
        version = subprocess.check_output([exe, "--version"], text=True)
        if not version.strip().endswith("(original)"):
            raise RuntimeError(version)
        print("Original built without any patch sources.")


if __name__ == "__main__":
    main()
