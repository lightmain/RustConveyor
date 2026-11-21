"""Save the completed verification record and refresh artifact hashes."""
from pathlib import Path
import hashlib
import json
import shutil

OUT = Path("/tmp/rust-conveyor-buffer-reuse")
DEST = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor/docs/reports/buffer-reuse-2026-11-21")
shutil.copy2(OUT / "verify-final.log", DEST / "verification.log")
shutil.copy2(Path(__file__), DEST / Path(__file__).name)
manifest = json.loads((DEST / "manifest.json").read_text())
for p in DEST.iterdir():
    if p.is_file() and p.name != "manifest.json":
        record = manifest["files"].setdefault(p.name, {})
        record.update(sha256=hashlib.sha256(p.read_bytes()).hexdigest(), bytes=p.stat().st_size)
(DEST / "manifest.json").write_text(json.dumps(manifest, indent=2))
print("Saved verification record and final artifact hashes.")
