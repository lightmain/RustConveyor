from pathlib import Path
import os
import shutil
import subprocess

ROOT = Path("/Users/bytedance/home/Develop/PlayGround/RustConveyor")
BASE = Path("/tmp/rust-conveyor-dynamic-no-recovery-20261121")
for name in ["examples/trajectory_leaf_retest.rs", "examples/trajectory_direct_check.rs",
             "examples/support/dynamic_fixture.rs"]:
    dest = BASE / "baseline" / name
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.exists():
        initial = BASE / "initial-drivers" / name
        initial.parent.mkdir(parents=True, exist_ok=True)
        if not initial.exists():
            shutil.copy2(dest, initial)
    shutil.copy2(ROOT / name, dest)
env = dict(os.environ, CARGO_TARGET_DIR=str(BASE / "baseline-target"))
with (BASE / "build-before.log").open("wb") as log:
    subprocess.run(["cargo", "build", "--release", "--example", "trajectory_leaf_retest",
                    "--example", "trajectory_direct_check"],
                   cwd=BASE / "baseline", env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
for old, new in [("before", "historical-before"), ("check-before", "historical-check-before")]:
    if not (BASE / new).exists():
        shutil.copy2(BASE / old, BASE / new)
for variant, target in [("before", BASE / "baseline-target"), ("after", ROOT / "target")]:
    for example, prefix in [("trajectory_leaf_retest", ""), ("trajectory_direct_check", "check-")]:
        shutil.copy2(target / "release/examples" / example, BASE / f"{prefix}{variant}")
print("Prepared identical benchmark drivers against both source versions.")
