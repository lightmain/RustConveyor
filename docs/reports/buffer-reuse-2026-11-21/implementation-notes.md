# Authorized implementation

User: “可以 开始” after explanation of fixed candidate/departure storage,
batch/workspace reuse, removal of redundant mappings/lists, and lower priority node pools.
Implement first group and verify actual state/performance; no node/trajectory pools
or diagnostic API overhaul in this round. No commit or push requested.

Preserve preexisting query-reuse modifications in five production files.
Baseline is the current workspace, not HEAD. Exact copy and SHA-256 are in before/,
before-sources.json; prior-optimization.patch records initial diff to HEAD.

Implementation design to complete:

- Bounded per-object Candidate max3 and Departure max2 storage, safe Rust.
  Current project zero direct dependencies; smallvec transitive already in Cargo.lock,
  arrayvec absent. Consider safe bounded helper or arrayvec; inspect actual API if adding.
  Prefer no custom unsafe. Departure loops require iter/iter_mut/first/is_empty/clone;
  candidates need indexing, len and sort_by.
- Shared per-Simulator scratch for global nonborrowed arrays (motions/frontiers/gates/
  producers/winners/pending/ready, final PlannedObject Vec) and branch batch scratch.
  Take buffers out while planning, reset logical values on each use, return on
  success AND failure. FramePlan owns object buffer until motion/commit are done;
  early faults must also return or safely drop buffers. No stale state on next frame.
- Cache topology-static per-group merge target list (sorted same as current BTreeSet),
  group/local membership mapping. Use dense target-indexed held scratch with touched
  reset/epochs, preserve producer and request order; never clear whole N array per batch.
  Same merge's sources are unioned into one group; targets independent across cohorts,
  but test faults/three outlets/replacement/cycles explicitly.
- Batch scratch next/selected/queue/candidates/motions uses preserved capacity;
  drain motions rather than consuming Vec. Noncenterline handoff can skip mapping.
- Remove redundant winners BTreeMap in simulation via known target slot or captured
  winner metadata; plan.objects are in slot order in both planners. Target IDs still
  required for object lookup. Remove post-stats collected ID Vec by iterating plan objects.
- Ordinary seeds copied by Cache.candidates() can fill retained Vec preserving ordering.
- Do NOT pool borrowed FrameViews across frames without lifetime redesign; do not alter
  candidate decisions, physics, graph traversal, priority, quota, capture or fault semantics.
- Update scratch/cache byte accounting for changed actual storage. Ordinary other work
  counters should match baseline exactly (except memory and rebuilt graph traversal costs
  if precomputed targets add legitimate first-frame graph visits). Timing and allocation
  differences must use same driver/order/frames; no concurrent compiles during measurement.

Verification:
Full cargo test --workspace --release, cargo clippy --workspace --all-targets --release
-- -D warnings, cargo fmt --all -- --check with full logs outside workspace.
Existing tests cover 2 endpoint departures, 3 outputs, competing producer, retries and
replacements, centerline handoff/edits/cycles/hold/fault-stop. Do not edit tests unless needed.
Independent before/after check driver fingerprints all public items/positions/owners,
port priorities, reservations/diagnostics; validate each frame. Cases cohort1000,
centerline_dynamic1000, three dynamic ordinary fixtures, centerline_merges/long ring;
failure mode covers eight faults with actual conditional triggers. Same timed fields match.
Serial paired release timing before→after and after→before for cohort1000+ each,
centerline_merges product, long_ring abstract, centerline_long_ring product,
empty/stable samples; sufficient frames and per-K groups. Separate counting allocator
replays (no timing claims) baseline and after confirm allocation reduction.
Save full raw CSV/clocks/work and outcomes. Report measured P99/max, mean/CPU and
allocation counts, memory tradeoff. Final deliverable and required evidence under
docs/reports in workspace; intermediate scripts/builds/logs/tmp probes outside except
required archived reproducibility evidence. computer:/// final report link.
