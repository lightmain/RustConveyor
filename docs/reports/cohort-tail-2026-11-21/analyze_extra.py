from pathlib import Path
import json
import re
import csv
import statistics as st
import urllib.request

OUT=Path("/tmp/rust-conveyor-cohort-tail")
def parse(p):
    return [{k:int(v) for k,v in re.findall(r"(\w+): (\d+)",l)}
            for l in p.read_text().splitlines()]
a=parse(OUT/"alloc-refined.csv.work")
b=parse(OUT/"time-clean-r1.csv.work")[:400]
assert len(a)==len(b)==400
for left,right in zip(a,b):
    assert all(left[k]==v for k,v in right.items())
with (OUT/"alloc-refined.csv").open() as f:
    rows=list(csv.DictReader(l for l in f if not l.startswith("#")))
summary={}
for name,keep in [("steady_quiet",lambda i,r:i>=121 and r["K"]=="0"),
                  ("steady_heavy",lambda i,r:r["K"]=="16384")]:
    group=[w for i,(r,w) in enumerate(zip(rows,a)) if keep(i,r)]
    keys=[k for k in group[0] if "_alloc" in k or k.endswith("_frees")]
    summary[name]={"n":len(group),**{k:st.mean(w[k] for w in group) for k in keys}}
    summary[name]["ranges"]={k:dict(min=min(w[k] for w in group),
                                  max=max(w[k] for w in group),
                                  distinct=len({w[k] for w in group})) for k in keys}
summary["ordinary_work_match"]=dict(frames=400,fields=list(b[0]))
with (OUT/"public-phases.csv").open() as f:
    phases=list(csv.DictReader(f))
for tick in sorted({r["attempt"] for r in phases}):
    frame=[r for r in phases if r["attempt"]==tick]
    assert len(frame)==2 and all(int(r["count"])==4096 for r in frame)
summary["synchronized_phase_check"]=dict(observed_attempts=len({r["attempt"] for r in phases}),
                                       all_sources_equal=True,all_targets_equal=True,
                                       source_count=4096,target_count=4096)
(OUT/"extra-analysis.json").write_text(json.dumps(summary,indent=2))
print(json.dumps(summary,indent=2))
print((OUT/"public-phases.csv").read_text())
event=dict(sessionId="cohort-tail",runId="allocation-and-phase",hypothesisId="C",
           location="separate allocation replay",msg="[DEBUG] measured allocation counts and synchronized head phases",data=summary)
request=urllib.request.Request("http://127.0.0.1:7777/event",data=json.dumps(event).encode(),
                             headers={"Content-Type":"application/json"})
with urllib.request.urlopen(request,timeout=2) as r:
    assert r.status==200
