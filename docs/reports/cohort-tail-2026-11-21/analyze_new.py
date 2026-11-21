from pathlib import Path
import csv
import json
import re
import statistics as st
from collections import defaultdict
import urllib.request

OUT = Path("/tmp/rust-conveyor-cohort-tail")
def load(path):
    with path.open() as f:
        rows = list(csv.DictReader(l for l in f if not l.startswith("#")))
    assert rows and all(all(v is not None for v in r.values()) for r in rows)
    return rows

def fields(line):
    return {k: int(v) for k, v in re.findall(r"(\w+): (\d+)", line)}

def percentile(v, p):
    s = sorted(v)
    a = (len(s)-1)*p
    lo = int(a)
    return s[lo] + (s[min(lo+1,len(s)-1)]-s[lo])*(a-lo)

def summary(rows):
    keys = [k for k in rows[0] if k.endswith("_ns") or k.startswith("tail_")]
    keys += ["K", "I", "requests", "retries", "tentative_replacements", "rejections",
             "predictions", "candidates", "outlet_probes", "trajectory_queries",
             "trajectory_buffers", "max_trajectory_intervals", "read_nodes", "graph_visits",
             "allocated_nodes", "released_nodes", "visited_nodes", "undo_entries"]
    return {"n":len(rows), **{k: st.mean(r[k] for r in rows) for k in sorted(set(keys))},
            "p99_ns":percentile([r["wall_ns"] for r in rows],.99),
            "max_ns":max(r["wall_ns"] for r in rows),
            "over10":sum(r["wall_ns"]>10e6 for r in rows)}

all_rows = []
result = {}
for label in ["clean", "probe"]:
    rows = []
    for repeat in [1, 2]:
        base = OUT / f"time-{label}-r{repeat}.csv"
        metric = load(base)
        clock = load(Path(str(base)+".clocks"))
        work = [fields(l) for l in Path(str(base)+".work").read_text().splitlines()]
        assert len(metric) == len(clock) == len(work) == 1000
        prev = dict(produced=0,consumed=0,transferred=0)
        for r,c,w in zip(metric,clock,work):
            r.update(c)
            r = {k:int(v) if v.isdecimal() else v for k,v in r.items()}
            r.update(w)
            r.update(label=label,run=repeat)
            for k in prev:
                r["delta_"+k]=r[k]-prev[k]
                prev[k]=r[k]
            rows.append(r)
    result[label] = {
        "all":summary(rows),
        "steady_quiet":summary([r for r in rows if r["attempt"]>=121 and r["K"]==0]),
        "steady_heavy":summary([r for r in rows if r["K"]==16384]),
        "per_run":{str(i):summary([r for r in rows if r["run"]==i]) for i in [1,2]},
        "top5":sorted(rows,key=lambda r:r["wall_ns"],reverse=True)[:5],
        "frame_examples":[r for r in rows if r["run"]==1 and r["attempt"] in
                          [0,1,16,31,46,60,61,76,91,106,120,121,122,136,991]],
    }
    all_rows.extend(rows)

# Compare all ordinary counters between four timed runs on every frame.
ordinary = [k for k in fields((OUT / "time-clean-r1.csv.work").read_text().splitlines()[0])]
for tick in range(1000):
    frame = [r for r in all_rows if r["attempt"]==tick]
    assert len(frame)==4
    assert all(all(r[k]==frame[0][k] for k in ordinary) for r in frame)
result["timed_work_match"] = dict(frames=1000, runs=4, fields=ordinary)

clean = (OUT / "check-clean.states").read_text().splitlines()[1:]
probe = (OUT / "check-probe.states").read_text().splitlines()[1:]
assert len(clean)==len(probe)==1000
for a,b in zip(clean,probe):
    assert a.split(",")[:2]==b.split(",")[:2], (a[:50],b[:50])
    wa,wb=fields(a),fields(b)
    assert all(wb[k]==v for k,v in wa.items())
result["exact_check"] = dict(frames=1000,public_state_hash_match=True,
                             ordinary_work_match=True,validate_each_frame=True)
(OUT/"new-analysis.json").write_text(json.dumps(result,indent=2))
for label in ["clean","probe"]:
    print(label)
    for category in ["all","steady_quiet","steady_heavy","per_run"]:
        print(category,json.dumps(result[label][category],indent=2))
print("timed work and exact state: all matched")
for h,data in [("A",result["probe"]["steady_heavy"]),
               ("B",{k:result["probe"]["steady_heavy"][k] for k in
                    ["requests","retries","tentative_replacements","rejections",
                     "tail_groups","tail_largest_group","tail_components","tail_cyclic","graph_visits"]}),
               ("C",result["probe"]["steady_heavy"]),
               ("D",result["clean"]["all"])]:
    event = dict(sessionId="cohort-tail",runId="paired-replay",hypothesisId=h,
                 location="buffered replay summary",
                 msg="[DEBUG] frame phases and ordinary counts verified by exact replay",data=data)
    req=urllib.request.Request("http://127.0.0.1:7777/event",
         data=json.dumps(event).encode(),headers={"Content-Type":"application/json"})
    with urllib.request.urlopen(req,timeout=2) as r:
        assert r.status==200
