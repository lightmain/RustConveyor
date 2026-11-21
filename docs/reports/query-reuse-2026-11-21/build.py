from pathlib import Path
import json
import os
import shutil
import subprocess
import sys

OUT = Path("/tmp/rust-conveyor-query-reuse")
label = sys.argv[1]
source = OUT / label
for name in ["query_retest.rs"]:
    shutil.copy2(OUT / name, source / "examples" / name)
centerline = (source / "examples/centerline_ring_retest.rs").read_text()
assert centerline.count("fn build(case: &str)") == 1
(source / "examples/query_centerline_fixture.rs").write_text(
    centerline.replace("fn build(case: &str)", "pub fn build(case: &str)"))
env = dict(os.environ, CARGO_TARGET_DIR=str(OUT / f"{label}-target"))
with (OUT / f"build-{label}.log").open("w") as log:
    subprocess.run(["cargo", "build", "--release", "--example", "query_retest"],
                   cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
shutil.copy2(OUT / f"{label}-target/release/examples/query_retest", OUT / label / "timing")
