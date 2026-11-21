from pathlib import Path
import gzip
import hashlib
import json

OUT = Path(__file__).resolve().parent
manifest = json.loads((OUT / "manifest.json").read_text())
for name, expected in manifest["files"].items():
    assert hashlib.sha256((OUT / name).read_bytes()).hexdigest() == expected, name
for name, expected in manifest["uncompressed_sha256"].items():
    with gzip.open(OUT / (name + ".gz"), "rb") as f:
        h = hashlib.file_digest(f, "sha256").hexdigest()
    assert h == expected, name
data = json.loads((OUT / "analysis.json").read_text())
assert all(r["semantic_differences"] == 0 for r in data["runs"].values())
assert all(r.get("every_frame_match", r.get("exact_match")) for r in data["verification"].values())
print("Archive hashes, public state replays and timed semantic rows verified.")
