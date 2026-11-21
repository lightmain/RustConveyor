# Current authorization and next implementation

User “可以 开始” authorized actual safe buffer reuse optimization and verification.
No commit/push, no goal/subagents, no extra permissions. Preserve previous query-reuse
changes in 5 production files. Current implemented v2 safe arrays + reuse compiles;
170 existing release tests pass, clippy -D warnings passes.

Root: /Users/bytedance/home/Develop/PlayGround/RustConveyor.
All intermediate data under /tmp/rust-conveyor-buffer-reuse.
No commands currently in flight. Last command mvveysopzg completed exit0.

## What is implemented
- New `inline_vec.rs`: generic [Option<T>;N]+len, Default/Clone, push ->Result Error,
  iter/refs IntoIterator, sort/index/first. Candidate max3, departures max2.
- `branch_plan::Graph` static sorted targets and group_of/local_of maps.
- `BatchBuffers`: candidates/next/selected/queue/held dense bytarget/motions retained.
  Reset only current group held targets, publish motions.drain, all errors return buffers.
- motion_plan::Buffers per sim Rc<RefCell> reused global motions/frontiers/gates/
  winners/producers/ready/pending/seeds/objects + BatchBuffers.
- FramePlan::Drop returns cleared objects Vec to sim pool even error.
- simulation commit targetwinner via cached portslot, no winners BTreeMap or collected IDs.
- Cache.candidates fills retained seed Vec.
- v2 skips whole buffers.clear at prepare (previous contents cleaned at end),
  skips motions fillNone on success (all have been taken), initializes gates only
  ordinary path, counts retained unused gates/seeds/batch/pending and queue growth.

## Why further refinement is required
v1 formal check 8300 frames +8 condition faults+all nonmemorywork exactly match baseline.
Clean serial 2x2000 frames/6 cases done; original v1 results preserved `pilot/`.
alloc v1 K0 cohort 29745->2 (realloc21->11), K16384 49233->2048.
BUT cohort mean only4.654->4.628 ms, P99 9.771->8.578, max16.670->13.199.
long_ring mean+11.1%, empty+11.6%, stable+3.5%, productmerges-6.8%.
Large InlineVec<Departure,2> embedded in Motion expands all hot motions/object arrays
even empty frames; fixed array + two full clears nearly cancel pooling gains.
v2 reset reductions passed tests/clippy, copied/rebuilt after and after-alloc.
No formal replay/timing run yet for v2. Don't finalize with v1 or hide regressions.

## Agreed next design (already told user)
Safe per-Simulator pool of boxed fixed two-slot InlineVec event containers;
Motion carries a compact optional owned lease only while nonempty.
Candidates remain direct inline3. No customunsafe/deps. Preserve all decisions.

Suggested implementation:
- pool type `DeparturePool(Rc<RefCell<Vec<Box<InlineVec<Departure,2>>>>>>)` clone/default.
  default initialized once per Simulator (separate field easiest; planning Buffers
  are memtaken so do not obtain pool through temporarily empty sim.planning_buffers).
- Departures storage `Option<(Box<InlineVec<Departure,2>>,DeparturePool)>`.
  Empty default no allocation/no Rcclone. push(event, Option<&pool>):
  acquire pool.pop or newbox only when first event; fallback new local pool if no
  pool supplied in existing test-facing predict wrappers. Capacity2 enforced.
- Departures Drop: clear InlineVec events (add InlineVec::clear -> take values,len0),
  return Box to associated pool (no event remains in retained container).
- Clone needs acquire same pool and clone only valid entries; handoff currently
  clones departures then replaces motion, so avoid shared mutable lease.
- iter, is_empty, first, refs IntoIterator must preserve existing uses.
  Iterator can use OptionIntoIter+flatten over InlineVec.iter; mutable equivalent.
- segment existing predict / predict_with_start used by tests must retain signatures.
  Add pooled internal entry points with extra pool arg, route both through one
  internal predictor with optional pool. branch uses predict_pooled; ordinary uses
  predict_with_start_pooled; ordinary arbitrate manually adds Departure with pool.
  No test edits required, no tests generated (user did not ask unit tests).
- Update Motion field to new Departures; poolbytes separately from work scratch.
  scratch sizeof Motion automatically compact again. Retained boxed pool is extra
  memory; preferably add pool.capacity_bytes method and count after final object
  planning; be careful active leases also retained until execute done. At minimum
  report allocator net retained deltas with explicit scope as script does.

## Inputs and baseline
Before exact original inputs54 hashes before-sources.json. before/src unchanged
preexisting optimization checkpoint. before Cargo converted standalone; original
Cargo is root unchanged with matching SHA. driver modifications same in before/after.
after v2 src and after-sources.json match root; builds in target-before, target-after,
target-before-alloc, target-after-alloc. Driver `examples/query_retest` cfg alloc_probe.
Don't rerun checkpoint.py (would replace current baseline).
refresh_after.py ALREADY RUN and PILOT exists; cannot rerun as written; adapt refresh
with new version label or just copy new src/hash over after and rebuild targets.

## Verification and artifact scripts
`run_checks.py`: nine cases total8300frames, check public hashes+validate and every
PlanningWork except memory; compares conditional eight faults actual triggers.
`run_measurements.py`: requires checks.json final faults; before-after and reverse,
six cases2000each version repeat, then separate allocator400each. Saves data CSV/
clocks/work; script exits if existing outputfiles because driver create_new.
`analyze.py`: compare all corresponding CSV non-time/non-memory fields, pooled and
repeat/perK mean/P99 nearest-rank/max wall/cpu/plan, allocator group and net400bytes.
`write_report.py`: generates docs/reports/2026-11-21-buffer-reuse.md, full tables,
memory caveats, existing170tests, evidence links. Adjust opening conclusion with
final measured benefit and report any remaining regression clearly. No section
heading in chat final required; artifact markdown headings okay.
`archive.py`: generates docs/reports/buffer-reuse-2026-11-21 dir; input tar snapshots
with hashes and implementation-only patch vsbefore; includes logs/data and scripts.
Keep original before manifest; finalafter hash must matchroot. Need include new
refresh helper and optional firstpilot summary/data evidence (existing pilot folder).
`verify.py`: checks archived manifest/decompressed hashes/source snapshots/exact
states+faults/all pooledwall summaries. `reproduce.py`: rebuild from sources tar
and shareddriver then recheck, --measure fully repeat. Scripts pycompiled once
before newer analysis/report edits; run again to confirm.

Tests/logs: v2 tests `/tmp/.../test-v2.log`, clippy-v2.log;
v1 test-release.log/clippy-release.log/fmt.log moved inside pilot.
Report script says fmtcheckpasses; rerun fmt --check final and record fmt.log.
Final all required evidence archive workspace; intermediate builds/logs `/tmp`.
Cleanup own temp srccopies/probe binaries after final archive verification, keep
report/evidence and user existing reports intact. No git destructive/no commit.
Final should mention mean/P99/max for cohort and allocations, tests and material
memory/regression limitation, link report file:/// (developer rendering guidance).

## Tool behavior
Shell background60s notifications are delivered on later calls (observed).
Do not repeatedly poll output. Run checks/timing serial; can chain checks&&measure&&
analysis; no concurrent builds/timing. Need progress updates in Chinese <=60s.
Do not load debugger/test/review skills automatically; coding task is authorized
implementation, no explicitly requested debug/unit-test-generation/review.
