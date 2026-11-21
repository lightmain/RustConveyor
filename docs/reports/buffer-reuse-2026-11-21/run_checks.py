from pathlib import Path
import argparse, subprocess, json, re, time

OUT=Path("/tmp/rust-conveyor-buffer-reuse")
DATA=OUT/"data"
DATA.mkdir(exist_ok=True)
cases=[("cohort",1000),("centerline_dynamic",1000),("candidate_changes",1000),
       ("zero_speed",1000),("multi_gaps",1000),("centerline_merges",1000),
       ("long_ring",1000),("centerline_long_ring",1000),("centerline_empty_ring",300)]
parser=argparse.ArgumentParser()
parser.add_argument("--case",choices=[c for c,_ in cases])
parser.add_argument("--faults",action="store_true")
args=parser.parse_args()
partial=args.case or args.faults
summary=json.loads((OUT/"checks.json").read_text()) if partial and (OUT/"checks.json").exists() else []
for case,frames in cases:
    if args.faults or (args.case and args.case!=case):
        continue
    paths=[]
    for label in ["before","after"]:
        path=DATA/f"check-{label}-{case}.states"
        paths.append(path)
        t=time.time()
        with (DATA/f"check-{label}-{case}.log").open("w") as log:
            subprocess.run([str(OUT/f"target-{label}/release/examples/query_retest"),
                            "check",case,str(path),str(frames)],
                           stdout=log,stderr=subprocess.STDOUT,check=True)
        print(f"Completed check {label} {case} {frames} ({time.time()-t:.1f}s)",flush=True)
    a,b=[p.read_text().splitlines()[1:] for p in paths]
    assert len(a)==len(b)==frames
    for tick,(left,right) in enumerate(zip(a,b)):
        la,lw=left.split(",PlanningWork {",1)
        ra,rw=right.split(",PlanningWork {",1)
        assert la==ra, (case,tick,"state/diagnostics",la,ra)
        def normalize(s):
            d=dict(re.findall(r"(\w+): (\d+)",s))
            for name in ["scratch_bytes","cache_bytes"]:
                d.pop(name,None)
            return d
        assert normalize(lw)==normalize(rw), (case,tick,normalize(lw),normalize(rw))
    summary.append(dict(case=case,frames=frames,state_diagnostics_and_nonmemory_work_equal=True))
    (OUT/"checks.json").write_text(json.dumps(summary,indent=2))
if not partial or args.faults:
    for label in ["before","after"]:
        with (DATA/f"failure-{label}.log").open("w") as log:
            subprocess.run([str(OUT/f"target-{label}/release/examples/query_retest"),
                            "failure","faults",str(DATA/f"failure-{label}.txt"),"1000"],
                           stdout=log,stderr=subprocess.STDOUT,check=True)
    assert (DATA/"failure-before.txt").read_bytes()==(DATA/"failure-after.txt").read_bytes()
    summary.append(dict(conditional_faults=8,failure_tick_partial_state_and_diagnostics_equal=True))
    (OUT/"checks.json").write_text(json.dumps(summary,indent=2))
print("Requested state, non-memory work or conditional failure replays match.",flush=True)
