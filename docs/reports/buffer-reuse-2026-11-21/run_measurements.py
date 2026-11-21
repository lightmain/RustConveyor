from pathlib import Path
import argparse, subprocess, time, json

OUT=Path("/tmp/rust-conveyor-buffer-reuse")
DATA=OUT/"data"
checks=json.loads((OUT/"checks.json").read_text())
assert checks[-1].get("conditional_faults")==8
assert sum(c.get("frames",0) for c in checks)==8300
assert len({c["case"] for c in checks if "case" in c})==9
cases=[("cohort",2000),("centerline_merges",2000),("long_ring",2000),
       ("centerline_long_ring",2000),("segments_empty",2000),("segments_stable",2000)]
parser=argparse.ArgumentParser()
parser.add_argument("--case",choices=[c for c,_ in cases])
parser.add_argument("--repeat",type=int,choices=[1,2])
parser.add_argument("--alloc",action="store_true")
args=parser.parse_args()
partial=args.case or args.repeat or args.alloc
runs=json.loads((OUT/"runs.json").read_text()) if partial and (OUT/"runs.json").exists() else []
for repeat,order in [(1,["before","after"]),(2,["after","before"])]:
    if args.alloc or (args.repeat and args.repeat!=repeat):
        continue
    for case,frames in cases:
        if args.case and args.case!=case:
            continue
        for label in order:
            path=DATA/f"time-r{repeat}-{label}-{case}.csv"
            command=[str(OUT/f"target-{label}/release/examples/query_retest"),
                     "time",case,str(path),str(frames)]
            t=time.time()
            with (path.with_suffix(".log")).open("w") as log:
                subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,check=True)
            runs.append(dict(kind="clean_time",repeat=repeat,label=label,case=case,
                             frames=frames,seconds=time.time()-t,command=command))
            (OUT/"runs.json").write_text(json.dumps(runs,indent=2))
            print(f"Completed clean time r{repeat} {label} {case} ({time.time()-t:.1f}s)",flush=True)
for case in ([name for name,_ in cases] if not partial or args.alloc else []):
    if args.case and args.case!=case:
        continue
    for label in ["before","after"]:
        path=DATA/f"alloc-{label}-{case}.txt"
        command=[str(OUT/f"target-{label}-alloc/release/examples/query_retest"),
                 "count",case,str(path),"400"]
        with (path.with_suffix(".log")).open("w") as log:
            subprocess.run(command,stdout=log,stderr=subprocess.STDOUT,check=True)
        runs.append(dict(kind="untimed_alloc",label=label,case=case,frames=400,command=command))
        (OUT/"runs.json").write_text(json.dumps(runs,indent=2))
        print(f"Completed allocator {label} {case}",flush=True)
print("Requested serial measurements completed.",flush=True)
