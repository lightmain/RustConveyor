from pathlib import Path
import hashlib
import json
import shutil
import subprocess

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = Path("/tmp/rust-conveyor-query-reuse")


def snapshot(label):
    dest = OUT / label
    dest.mkdir(parents=True, exist_ok=True)
    for name in ["Cargo.toml", "Cargo.lock", "src", "examples", "tests", "viewer"]:
        source = ROOT / name
        target = dest / name
        if source.is_dir():
            shutil.copytree(source, target, ignore=shutil.ignore_patterns("target", "results"))
        else:
            shutil.copy2(source, target)
    hashes = {str(p.relative_to(dest)): hashlib.sha256(p.read_bytes()).hexdigest()
              for name in ["src", "examples", "tests", "viewer"]
              for p in (dest / name).rglob("*.rs")}
    (OUT / f"{label}-sources.json").write_text(json.dumps(hashes, indent=2))
    return dest


if __name__ == "__main__":
    import sys
    snapshot(sys.argv[1])
    (OUT / "baseline-commit.txt").write_text(
        subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True))
