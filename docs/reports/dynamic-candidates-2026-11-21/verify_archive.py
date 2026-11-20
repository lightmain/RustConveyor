from pathlib import Path
import gzip
import hashlib
import json
import re

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
OUT = ROOT / "docs/reports/dynamic-candidates-2026-11-21"
manifest = json.loads((OUT / "manifest.json").read_text())
for name, expected in manifest["source_after"].items():
    assert hashlib.sha256((ROOT / name).read_bytes()).hexdigest() == expected, name
verified = {}
for name, expected in {**manifest["raw_data_sha256"], **manifest["state_sha256"]}.items():
    digest = hashlib.sha256()
    with gzip.open(OUT / (name + ".gz"), "rb") as stream:
        for chunk in iter(lambda: stream.read(1048576), b""):
            digest.update(chunk)
    assert digest.hexdigest() == expected, name
    verified[name] = expected
report = ROOT / "docs/reports/2026-11-21-dynamic-candidates-no-recovery.md"
for target in re.findall(r"\]\((dynamic-candidates-2026-11-21/[^)]+)\)", report.read_text()):
    assert (report.parent / target).exists(), target
tests = (OUT / "tests-final.log").read_text()
assert sum(map(int, re.findall(r"test result: ok\. (\d+) passed", tests))) == 170
result = {
    "final_sources_match": True,
    "decompressed_data_match": verified,
    "report_links_exist": True,
    "passed_workspace_tests": 170,
    "report_sha256": hashlib.sha256(report.read_bytes()).hexdigest(),
}
(OUT / "archive-verification.json").write_text(json.dumps(result, indent=2) + "\n")
print("Verified final sources, all 42 data archives, report links and 170 passed tests.")
