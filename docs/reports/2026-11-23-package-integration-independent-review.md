# Package Integration Independent Review

Date: 2026-11-23, 01:27 +0800.
Range: `feat/package-integration`, HEAD
`14476e0b23d77f362e819be091c94847e9c97f07` plus the current modified and
untracked package implementation. HEAD equals `main`; the implementation is
in the worktree, not a committed branch diff.

Verdict: **Request changes. Four Important findings; no Critical finding.**
All findings below are static traces, not newly executed reproductions.

## Scope And Method

Independent reviewer session, with no implementation authorship in this session.
Read acceptance first: [integration plan](../plans/plan-package-integration.md),
[host contract](../specs/host-api.md), `tests/package_api.rs`, then
`godot/tests/smoke.gd`. Applied ProjectFactory AGENTS and
`code-review-and-quality`. The additional Bits workflow could not run because
its installed `references/general-workflow.md` is missing.

Reviewed all `src/api*.rs`, the complete core diff in `simulation.rs`,
`centerline.rs`, `centerline_edit.rs`, `item_queue.rs`, and `lib.rs`, with
supporting queue, distance, port, planning-cache and branch-planning code.
Also reviewed the Godot binding, smoke acceptance, extension descriptor,
installer, Cargo metadata, license, README changes and metric host example.
Axes: correctness, readability, architecture, boundary safety and static cost.

No build, test, runtime reproduction, Godot invocation, benchmark, commit or
push was performed. Only this new report was written. PF activation,
full verification, real visual acceptance and sequential measurements belong
to the parent task, not this review.

## Important Findings

### I1. Joining A Nonzero-Port Return Connection Leaves Dangling Links

Confidence: high. Location: `src/simulation.rs:1394-1398`,
`1432-1445`; exposed by `src/api.rs:494-514` and Godot `join_segments`.

With default config, import empty 1 m segments A (Single/Single) and B
(Single/Split). Connect `B.output[1] -> A.input[0]`, then call `join(A,B,C)`.
The operated A outlet and B inlet are both free, so this is admitted.
The cycle guard only recognizes `Input::Upstream(B)` and B's output zero;
this link is `Input::UpstreamPort { segment: B, output: 1 }`.

Both objects are retired. C inherits A's input referencing retired B and
B's extra output referencing retired A. `replace_links` visits the original
neighbors, which are now removed, not the newly created C. The edit-only
transaction updates statistics without checking reciprocal links and returns
success. `links()` subsequently indexes the missing target and panics;
snapshot fails with `InvalidSegment`, and planning cannot resolve the links.

Required: preflight every input/output using `Input::source()` and all output
slots, rejecting contractions that would create a single-segment cycle before
mutation. Add public-API tests for output slots 1 and 2, checking unchanged
snapshot and health on rejection, including the weighted join wrapper.

### I2. Removing An Upstream Item Breaks An Immediate Checkpoint

Confidence: high. Location: `src/api.rs:740-769`;
`src/api_snapshot.rs:100-101,380-387`.

Import A length 0.5 with item 1 at position 0, and empty B length 1 with
Merge entry. Connect A to B input zero and tick once. Before motion,
`prepare_center_holds` selects A's head and stores `(item 1, slot 0)` in B.
The item cannot cross A's 0.5 m length in this tick and remains in A.

`remove_segment(A)` frees B's input and deletes item 1, but does not clear
B's `node_hold`. `snapshot()` succeeds and serializes that removed identity.
`restore()` calls `net.locate(item)` for the saved hold and rejects it.
`validate()` does not inspect holds, so it does not expose this invalid
checkpoint. A later tick can clean the hold, but saving immediately after
deletion is a valid between-frame operation.

Required: retire affected neighbor reservations at the successful removal
boundary. Add remove-then-immediate-snapshot/restore coverage, without an
intervening tick. Check explicit extraction for the same stale-hold lifecycle.
Do not weaken missing-identity restore validation to conceal the problem.

### I3. Automatic Production Violates The Inlet Placement Contract

Confidence: high. Location: `src/simulation.rs:2105-2113`;
[contract](../specs/host-api.md), device-event semantics.

The new contract says a Produced identity is inserted at the inlet after
motion, without moving during its creation tick. The reused automatic
producer instead appends a gap of `minimum` whenever the queue is nonempty.
Thus the new position is the previous tail's position minus `minimum`,
not zero.

Exact accepted example: config speed 0, dt 1/60, minimum 0.25; length 1;
seed item 1 at position 0.5; enable producer quota 1 and tick. Produced item 2
is placed at position 0.25, skipping 0.25 m despite zero speed. The same
behavior exists with positive speed and a sufficiently advanced tail.
Quota greater than one can compact multiple new items into the interior.

This is deliberately covered by the legacy
`tests/flow.rs:234-249` compact-placement test, but conflicts with the new
host API. Explicit `insert_items` correctly uses the remaining inlet distance.

Required: preserve legacy behavior where required, but make metric automatic
production obey the published inlet contract, using compensated remaining
distance. Add package tests with nonempty queues and quotas above one,
asserting both actual event IDs and creation positions.

### I4. Rounded Prefixes Can Make Split-Before Cut The Wrong Piece

Confidence: high. Location: `src/api_path.rs:250-278,305-311,481-489`.

Positive finite piece lengths have no minimum representability restriction.
The accepted path `[1.0, 2^-54, 1.0]` has total metric length 2.0.
The middle and last pieces both expose `start == 1.0` after conversion to
binary64. `piece_at(key,1.0)` traverses past the middle piece because the next
compensated boundary also rounds to 1.0, returning the last piece.

`split_before(middle_id,up,down)` first resolves the correct middle identity,
but passes only its rounded start to `split`. `boundary` resolves the last
piece at that coordinate and returns rank 2 rather than rank 1. The call
succeeds, placing the middle piece upstream of the requested cut. Both
resulting metric segments are length 1 and satisfy config constraints.
No items or timing assumptions are needed for this identity error.

Required: split-by-identity must retain the resolved rank and compensated
prefix, rather than rediscovering rank from a rounded coordinate. For the
coordinate API, explicitly reject unrepresentable boundaries or expose a
precision-preserving coordinate contract. Test this accepted three-piece case
for identity ownership, boundary lookup and snapshot continuation.

## Optional

**O1. Whole-network scan on each removal.** `src/api.rs:769` calls
`collect_stats()`, which scans all surviving objects and rebuilds the height
map (`src/simulation.rs:1002-1030`). Removing one empty segment is therefore
O(S), and repeated removals can be quadratic. Consider the local summary
accounting already used by import and edits, or document this extra cost.
This is a static operation-count observation, not a measured latency claim.

## Verification Evidence And Limits

- Located and read `/tmp/rust_conveyor_review_boundary_red_20261123.log`:
  the prior four regressions fail for their stated assertions.
- Located and read the corresponding GREEN log: 17 tests pass.
  The fixes are present; they are not repeated as open findings here.
- `/tmp/rust_conveyor_gap_import_green2_20261123.log` records 19 passing
  package tests. `/tmp/rust_conveyor_install_gap2_20261123.log` records a
  successful release binding build; it predates the final provenance slice.
- `/tmp/rust_conveyor_bridge_red_20261123.log` fails for missing
  `item_entry_route`; the GREEN log prints the contract success marker.
- The author report records 31 passing targeted tests and a final release
  binding build. The current file contains 31 tests. A matching 31-test raw
  log was not found in the searched `/tmp/*.log` or package report paths;
  this count remains author-reported, not independently rerun.
- The earlier workspace log ends during the million-cell edit test and is
  not evidence of a complete workspace pass. Current PF verification is
  underway independently.
- None of the current package tests covers the four traces above. Existing
  tests establish specified-ID exchange limits, committed transfer slots,
  route invalidation after retired-key reuse, failure-stop/no frame publication,
  weighted AVL work bounds and v1/v2 corruption rejection for tested fields.
- The reported PF two-segment reconnect symptom remains unresolved here.
  Its package repro test covers live/restored continuation and creation-order
  variants; this review supplies no new evidence attributing PF activation
  failure to the scheduler.

Still-open delivery scope is not mislabeled as a new defect: arbitrary interior
piece editing, weighted Godot construction, batch topology/versioned cache
contracts from the plan, observer migration, distributable package validation,
CI/platform validation and complete million-scale host measurements.
The installer compiles from this repository; it is not evidence of an exported
standalone plugin bundle. The metric example demonstrates core reuse but does
not exercise the weighted builder or an external packaged consumer.

## Reviewed Worktree Fingerprints

SHA-256 at review boundary:

```text
7d12b72df869db2541088f509dc748b5ae15cb31741347e007dfb034e58bed27 src/api.rs
bced39a03015ad636fe18b49b73940ec550b2493e7632cb0cbb93ea65e98a7d0 src/api_path.rs
e69a04b6ca473bf62f2fa5dabee9a63f13170f705857e3630b1a44e497f74295 src/api_exchange.rs
185886a7b3a8061a8f7eb856205b17fa71a9f1a10a62c5aa5f3d361db86a400b src/api_snapshot.rs
18bea8b0605ae8c0aec4f7f44a8203ad8b05a5e1f191c941fdc8c2c22c7f99dd src/simulation.rs
fcf1acaf80488744fa8d0c297a902a5bb255e9b5b84e3d1538cb94e2e158f462 src/centerline.rs
68a333a42f5499950687308eda4733e15c1fe23ad9d22f0860d893e26b311f62 godot/src/lib.rs
8d8ee6edab485a22444fac43c504b1a1583aa992aa5cb12aeb61d1c34e7d044d tests/package_api.rs
78144d918b956f779e57452afe7efc9daeea3497c063ebbc9d0b6ebbacb33654 godot/tests/smoke.gd
```

## Follow-Up: Final Review Fixes, 2026-11-23

Review boundary: 01:42 +0800, same HEAD `14476e0`, corrective worktree.
Independent, tests-first source review; the original review above is preserved.
Verdict: **Request changes. One remaining Important finding; no Critical
finding.** The original I1-I4 reproductions are addressed, but compensated
item-to-piece lookup remains incorrect.

### Scope And Method

Read the original findings, current host contract, newly added regressions in
`tests/package_api.rs:7-255`, the extraction regression in
`src/api_exchange.rs:199-230`, and `godot/tests/smoke.gd:58-106` before following
the implementation. Applied PF AGENTS and `code-review-and-quality`.
The Bits workflow remains unavailable: its installed
`bits-code-guard/references/general-workflow.md` is missing.

Reviewed return-link join preflight, removal/disconnection reservation cleanup,
metric versus legacy production, weighted identity/coordinate cuts, item
partitioning and lookup, and signed bridge identity-limit restoration.
Distribution, installer/files scripts and platform packaging were excluded;
another reviewer owns that scope. No code was edited. No build, test,
benchmark, Godot process or measurement was run. Only this append was written.

### Important: F-I1. Item-To-Piece Lookup Still Discards Compensation

Confidence: high. Location:
[api_path.rs:488-491](../../src/api_path.rs),
[simulation.rs:927-929](../../src/simulation.rs),
[item_queue.rs:108-119](../../src/item_queue.rs).

`locate_on_path` obtains a rounded global position through `locate`, passes it
to `piece_at`, then subtracts the rounded `PieceLocation.start`. Compensated
piece comparisons cannot recover the item coordinate already discarded by
that chain.

Static accepted example: import the existing `[1.0, 2^-54, 1.0]` weighted
path with `add_path_gaps` and one `SeedGap { id: ItemId(1), distance: 1.0,
correction: -2^-53 }`. The metric segment length is 2.0; the exact item
position is `2 - (1 - 2^-53) = 1 + 2^-53`. It lies after piece 3's
compensated start `1 + 2^-54`, so the result must be
`(PieceId(3), 2^-54)`. `Simulator::locate` instead rounds the position to
1.0; the newly corrected `piece_at(1.0)` returns piece 2, and
`locate_on_path` returns `(PieceId(2), 0.0)`.

There is a second manifestation even with a representable item position:
seed at `1 + 2^-52`. Piece 3 is selected correctly, but its rounded start is
1.0, so the returned local offset is `2^-52` instead of `3 * 2^-54`.
This is an identity/local-coordinate contract defect, not merely imprecise
display formatting. No ticking is needed; snapshot/restore retains the
offending gaps and does not repair the lookup.

Required: use the existing `Index::locate_compensated` to calculate the item
position as a `Distance`, retain it through weighted tree selection, and
subtract the selected piece's compensated prefix before converting the local
offset to `f64`. Preserve the documented terminal-outlet ownership. Add
public regressions for both examples, asserting piece identity and local
offset before and after restore, plus continuity through applicable
split/join operations.

The new `final_review_piece_lookup_uses_compensated_boundaries` checks supplied
binary64 coordinates only. The identity partition regression checks segment
ownership, not `locate_on_path`. Existing item-to-piece tests use exactly
representable half-metre prefixes. None covers this remaining trace.
The blocker was reported immediately during the review.

### Original Findings And Corrective Coverage

- **I1 addressed.** `simulation.rs:1407-1415` examines `Input::source()` and
  every surviving downstream output before either segment is retired.
  The new package test covers return output slots 1 and 2, weighted and
  unweighted joins, exact snapshot preservation, links, health, restore and
  subsequent ticking.
- **I2 addressed.** `api.rs:454-460` clears the reservation attached to a
  detached input; both removal and disconnection use it. Public coverage
  exercises all three Merge3 input slots with immediate restore, removed
  identities/statistics and live/restored continuation. The unit extraction
  test seeds a valid reservation deliberately, verifies the initial checkpoint
  is restorable, disconnects and extracts, then restores without a tick.
  Missing-identity restore validation remains intact.
- **I3 addressed.** `simulation.rs:2137-2144` uses compensated remaining
  inlet distance only for metric production; legacy compact placement remains.
  The new test covers speeds 0 and 1, quotas 1/4/64, actual event identity,
  zero creation position, high-water mark and restored continuation.
  The legacy compact-placement test is present in the supplied passing logs.
- **I4 addressed for the original cut and ensuing partition traces.**
  `split_before` retains identity rank and compensated prefix through
  `split_resolved`; queue classification compares against that prefix.
  Tests cut before both colliding identities, verify ownership/rank, reject
  the ambiguous coordinate cut atomically, and exercise restore/rejoin.
  The item-at-1 regression checks that a cut before piece 3 keeps that item
  upstream and preserves the entrance item. This does not close F-I1.
- **Original O1 addressed.** Removal now updates local object/queue summaries
  and the height map rather than calling whole-network `collect_stats`.
- **Signed bridge restore preservation addressed.**
  `godot/src/lib.rs:553-557` applies
  `min(saved_identity_limit, i64::MAX)` to the staged network before replacing
  the live instance. Smoke coverage checks a saved bound of 7 with byte-exact
  restoration, and `i64::MAX-1` production/exhaustion without a published
  failed-frame batch; stopped-state rejection is checked.

### Optional: F-O1. Cover Native-Wide Snapshot Clamping In The Bridge

The smoke creates snapshots through the signed bridge, so it cannot directly
exercise a saved native bound above `i64::MAX`. Add native-generated fixtures
with that wider bound: one whose keys/items/pieces fit the bridge ceiling and
one whose content exceeds it. Assert successful clamping for the first and
unchanged live state on rejection for the second. The current staged restore
and `set_identity_limit` checks appear correct; this is a coverage suggestion,
not another blocker.

### Supplied Execution Evidence And Limits

Read logs under
[`results/package-review-fixes-20261123`](../../results/package-review-fixes-20261123/):

- `core-red.log`: six intended failures for original I1-I4, compensated
  coordinate lookup and ambiguous coordinate cutting.
- `identity-cut-red.log` and `extraction-red.log`: their intended ownership
  and immediate-restore failures.
- `core-green.log` is an intermediate result, **not a passing suite**:
  36 passed and two old exhaustion tests failed after inlet semantics changed.
  The current fixtures explicitly begin exhausted rather than assuming
  multiple compact creations in one tick.
- `final-limit-core-green.log` and `final-limit-core-release-green.log`:
  11 unit and 38 package tests pass in each. The broader
  `scoped-green.log` and `scoped-release-green.log` also show the legacy
  compact-placement regression passing.
- `bridge-limit-restore-red.log`: assertion failure in the identity-limit
  smoke. `bridge-final-green.log`: Godot 4.7.2 prints
  `RustConveyor GDExtension contract passed`.

These are author-produced execution artifacts inspected by this reviewer,
not independently rerun verification or performance measurements. They do
not cover F-I1. Full host verification, visual acceptance, CPU-isolated parent
measurements and other reviewers' scope are not approved by this follow-up.

Reviewed corrective source fingerprints (SHA-256):

```text
32ac4cc880bf8313caec7699b91083f4568fc6ce507356ba73f0d1e43c8c2aa2 src/api.rs
4ced7700bcade2531a5f2078856c3de99eff1a5e1d5d5d5f39021e40f526b703 src/api_path.rs
67db6821f2ec40384eb0561b7cc5afb0c2bf477e2d9c0e2de60a94b292e58456 src/api_exchange.rs
185886a7b3a8061a8f7eb856205b17fa71a9f1a10a62c5aa5f3d361db86a400b src/api_snapshot.rs
83d224ad9ed6c9818a4e9689e8d27e637c89ac16771060110137aa98d97874fa src/simulation.rs
98c64bb345b85306e19dec3eea9d4435236e8ce21c0353e996546ac4075381d4 src/item_queue.rs
342fbb20e2a550bc53c1a78aef2c3bd95d1b9d336db43b28e142f3ec6bbc9efe src/centerline.rs
457459d6c4cb8cf049d7e9b43049a591c209b4af9a0c01f6b7284b8cece525dd godot/src/lib.rs
37ca143e6c82024a03a08d09099f54dddc7bf4d5f6add2d1a9de7c6a8f2a3a65 tests/package_api.rs
a39a83de44a2d49b52d91d4400487e17d7fed2d9c8b6028a0930a0f5009d5a51 godot/tests/smoke.gd
```

## Follow-Up: Compensated Lookup Fix, 2026-11-23

Review boundary: 01:51 +0800, same HEAD `14476e0`, corrective worktree.
Independent tests-first review of **F-I1 only**, including the new
`MetricBoundary::Cut`/`Join` origin translations. The earlier entries are
preserved. Verdict: **Request changes. Four Important findings; no Critical
finding.** These are static accepted-input traces, not executed reproductions.
The original two lookup examples are fixed, but edit continuity and exact
terminal ownership are not established by that fix.

### Scope And Method

Read PF `AGENTS.md` and `code-review-and-quality`, the existing F-I1 finding,
the weighted host contract, and
`tests/package_api.rs:191-246,249-298,651-692` before the implementation.
Then traced `Paths::at_compensated`, `locate_on_path`, the API edit wrappers,
`split_queue`, and the metric join translations, using the existing
`Distance`, queue and restore checks as supporting evidence.
The additional Bits review references remain unavailable in the installation;
no Bits-generated review or artifacts are claimed.

Only this dated append was written. No implementation or tests were edited;
no build, test, benchmark, runtime reproduction or Godot process was run.
Distribution, benchmark work, other reviewed parent fixes and full host
acceptance are excluded. The parent plans upstream-survivor and terminal
rejection regressions next; those prospective tests are not counted as
existing verification.

### Important: CL-I1. Empty Downstream Join Misplaces Upstream Survivors

Confidence: high. Location:
[simulation.rs:1448-1502](../../src/simulation.rs#L1448-L1502),
[api.rs:539-550](../../src/api.rs#L539-L550).

Let `t = 2^-54`. Import pieces `[1, t, 1]` with one item at the inlet,
then split before piece 3 and rejoin. The split correctly leaves the item
upstream, at position zero. That upstream piece tree has compensated length
`1+t`, its stored metric length is `1`, and the downstream tree/segment has
length `1` and no items.

Join computes new metric length `2`, `front_shift = -t`, and
`offset = 1+t`. The front shift is applied only to a nonempty downstream
queue. With that queue empty, the surviving upstream head is shifted from
distance `1` to `2+t`, so its new position is `-t`.
`locate_on_path` rejects that negative position; immediate snapshot restore
rejects the compensated queue total exceeding length 2. The edit-only
transaction returns success without the strict endpoint check. This is not
hidden rounding in the public `locate` display.

Required: compute the upstream-only translation from the **actual new
metric length minus its old metric length**, retaining compensation. More
generally derive head translations from the desired absolute positions and
the already-translated front queue, not from an offset whose cancellation
depends on front occupancy. Preflight the final compensated tail against
the new metric length. Cover upstream-only and both-sided survivors, inlet
items, restore and exact piece-local offsets without ticking.

### Important: CL-I2. Cut Silently Clamps An Invalid Terminal Translation

Confidence: high. Location:
[simulation.rs:1234-1242](../../src/simulation.rs#L1234-L1242),
[simulation.rs:1366-1381](../../src/simulation.rs#L1366-L1381);
supporting behavior:
[item_queue.rs:862-888](../../src/item_queue.rs#L862-L888).

Import `[1, 3*t, 1]` with an item exactly at the stored outlet `2`.
Split before piece 3. The exact cut is `C = 1+3*t`, rounded cut
`A = 1+4*t`, and new downstream metric length is `1-4*t`.
The downstream head starts at distance zero. The added shift `C-A = -t`
makes it negative.

There is no exact cut-head preflight before `retire`. Instead
`shift_head_compensated` accepts this value within the existing tolerance,
clamps it to zero, and records a numerical repair. The split succeeds,
changing the item's desired local coordinate `1-3*t` to `1-4*t`.
This is an invalid deterministic edit translation, not motion noise.
If translated queue operations fail after retirement instead, the transaction
commits its journals and marks the network stopped; it does not roll back.

Required: before retirement or queue/tree mutation, compute the resulting
compensated heads and tails, reject any negative head, out-of-segment tail
or invalid seam with state unchanged, and leave a healthy network. Do not
use a tolerance or numerical repair to legalize the translation. The planned
terminal rejection test should assert byte-exact snapshot preservation,
unchanged ownership/links, `failure().is_none()`, and immediate restore.
Keep the existing join negative-head preflight strict.

### Important: CL-I3. Exact Outlet Lookup Can Select The Penultimate Piece

Confidence: high. Location:
[api_path.rs:285-305](../../src/api_path.rs#L285-L305),
[api_path.rs:496-510](../../src/api_path.rs#L496-L510).

Import pieces `[1, t, t]` and an item exactly at the outlet. The compensated
tree total is `1+2*t`, while the stored segment length and rounded tree total
are both `1`. `piece_at(key, 1)` maps the terminal to that same rounded
value. Tree descent passes piece 1 at boundary `1`, but stops at piece 2
because the next compensated boundary is `1+t`. It returns piece 2, not
the last piece 3. `locate_on_path` takes the same route for the item whose
remaining distance is exactly zero. Restore preserves the offending input.

Required: handle the documented terminal exception explicitly and select
the rightmost stable piece, retaining its compensated prefix and a consistent
terminal local-coordinate convention. For item lookup, recognize the
terminal by exact compensated equality, not `position.value()` equality:
an interior sub-ULP coordinate can round to the outlet too. Test multiple
tiny trailing pieces, exact terminal identities before/after restore, and
near-terminal interior items that must not receive terminal ownership.

### Important: CL-I4. Cut Shift Omits Ordinary Subtraction Rounding

Confidence: high. Location:
[simulation.rs:1234-1242](../../src/simulation.rs#L1234-L1242),
[simulation.rs:1375-1381](../../src/simulation.rs#L1375-L1381).

Import `[0.3, 10.0]` with an item at position `0.5` and split before piece 2.
Both resulting lengths satisfy the default config. Before cutting,
compensated subtraction reports piece 2's local offset as `0.2`.
The stored original length is binary64 `10.3`; its compensated subtraction
by binary64 `0.3` is slightly larger than 10, but the new downstream geometry
stores the rounded result `10.0`. Here `C == A`, so the new head shift is
zero. Keeping the old remaining distance `10.3 - 0.5` and subtracting it
from 10 instead produces local offset `0.1999999999999993`.

In general, with old stored length `L`, exact cut `C`, rounded cut `A`,
and actual new stored downstream length `D`, the needed front shift is
`Distance(D) - Distance(L) + C`. The implemented `C - Distance(A)` omits
the residual `D - (L-A)`. This persists even without a sub-ULP piece prefix.
An approximate validation of tree/metric totals does not establish exact
item-local continuity.

Required: retain the complete origin subtraction as a `Distance`, using
the actual new segment endpoint, and perform the strict preflight described
above. Add exact local-offset assertions through cut/restore/rejoin for
non-dyadic lengths as well as rounding-up/down compensated prefixes.
Do not widen validation or assertion tolerances.

### Corrective Coverage And Evidence

- The new regression retains compensated item position through tree
  selection and subtracts the compensated selected prefix. Its two original
  examples now match the expected `(PieceId(3), t)` and
  `(PieceId(3), 3*t)` through restore, split and rejoin in the inspected logs.
- That test seeds only a downstream survivor. It does not cover upstream-only
  rejoin, negative terminal cut translations, multiple tiny trailing pieces
  or ordinary fractional subtraction rounding. The existing edit stress
  uses exactly representable half-metre lengths.
- Read `/tmp/rust_compensated_lookup_red_20261123.log`: the new regression
  fails for piece 2 versus the expected piece 3 at local offset `t`.
- Read `/tmp/rust_compensated_lookup_green_20261123.log` and
  `/tmp/rust_compensated_lookup_release_green_20261123.log`: each records
  **39 package tests passed, zero failed**. These are author-produced logs,
  not independent executions or evidence for the four untested traces.
- Blockers were communicated during the review. No tolerance change is
  proposed. The inspected lookup remains logarithmic; no benchmark or
  broader performance approval is implied.

Reviewed source fingerprints (SHA-256) at the boundary above:

```text
e0edb2b294f12ab06f82eebffe644f6b35608b550b1e2c6a9ca4077f678789a4 src/api.rs
8e531d000c85752e48cb7b22ee69af5ee12bc2a62c3fb55cf17a9cb37a077e7a src/api_path.rs
7384c683c1c4a70802f534e95b5fef1b5390f4482a059224ff778b6da7150e17 src/simulation.rs
c818a6ad02f4889ba45ad7d508be916725608a07f907150b49bb481098f9a0d6 tests/package_api.rs
```

## Follow-Up: Weighted Origin Closure Review, 2026-11-23

Review boundary: 01:57 +0800, same HEAD `14476e0`, corrective worktree.
Independent tests-first, read-only review of **CL-I1-CL-I4 only**; prior entries
are preserved. Verdict: **Request changes. One remaining Important finding;
no Critical finding.** CL-I1, CL-I2 and CL-I4 are addressed. CL-I3's original
reproduction is fixed, but exact-terminal lookup after an accepted fractional
cut still fails.

### Scope And Method

Read the four `weighted_origin_*` tests at `tests/package_api.rs:191-322`,
the preceding findings and weighted host acceptance before the implementation.
Then traced cut preflight and queue translations, join head/seam/tail
preflight, exact-terminal tree descent and item lookup. Supporting reads
covered compensated queue prefixes, `Distance`, edit transaction failure
behavior and snapshot endpoint/path checks. Applied PF AGENTS and
`code-review-and-quality`. The installed Bits `references/` directory is
absent, so no Bits workflow or generated artifacts are claimed.

No implementation/test edits, build, tests, benchmark, Godot operation,
commit or push were performed. Only this append was written.
The scope is concrete accepted Rust API inputs, not future weighted Godot
features, distribution or broader host behavior.

### Important: CL-I3 Remains Open After A Fractional Cut

Confidence: high. Location:
[api_path.rs:286-293](../../src/api_path.rs#L286-L293) and
[api_path.rs:507-519](../../src/api_path.rs#L507-L519);
supporting cut behavior:
[simulation.rs:1368-1425](../../src/simulation.rs#L1368-L1425).
This is a static accepted-input trace, not a newly executed reproduction.

With default config, import pieces `(PieceId(1), 0.4)` and
`(PieceId(2), 0.8)` via `add_path`, seeding `ItemId(1)` at position
`1.2000000000000002`, the derived stored outlet. Call
`split_before(PieceId(2), SegmentKey(2), SegmentKey(3))`.
Both resulting lengths satisfy the metric constraints.

The old stored length is `L = 1.2000000000000002`, the exact cut is binary64
`C = 0.4`, and the new downstream stored length is
`D = L - C = 0.8000000000000002`. Here `Distance(D) - Distance(L) + C`
is exactly zero. The item stays at compensated remaining distance zero;
the strict cut preflight correctly accepts it. The downstream piece tree
contains only piece 2, with length `0.8`.

`locate_on_path(ItemId(1))` sets `terminal = true`, but passes position
`D` into `at_compensated`. That helper rejects `D > 0.8` before its
terminal-aware descent, returning `InvalidConfig` instead of
`(PieceId(2), 0.8)`. In contrast, `piece_at(SegmentKey(3), D)` maps the
stored terminal to the tree terminal and succeeds. Snapshot restore
accepts the existing small metric/tree endpoint discrepancy
(`api_snapshot.rs:335-341`), preserves the zero remaining distance, and
therefore preserves the lookup failure.

Required: allow the already-proven exact terminal to reach the rightmost
piece without comparing its metric endpoint against a different rounded
piece-tree endpoint. Preserve finite/nonnegative checks and ordinary interior
bounds; do not infer terminal status from a rounded interior position or widen
tolerances. Add this public cut/restore regression asserting
`(PieceId(2), 0.8)`, retaining the near-terminal interior rejection of terminal
ownership. The blocker was reported immediately during this review.

### Closure Evidence

- **CL-I1 addressed.** Join uses `up_shift = new_metric - old_up_metric`;
  its seam offset subtracts the actual translated downstream queue total,
  explicitly zero for an empty downstream. Negative downstream heads,
  compensated final tails and insufficient seam spacing are rejected before
  retirement. The new upstream-only inlet regression checks exact piece-local
  position and immediate restore; existing coverage supplies downstream
  survivors and ordinary both-sided edits.
- **CL-I2 addressed.** Before `retire`, cut classifies against the exact
  compensated boundary and checks both resulting heads against zero and both
  tails against their actual new stored lengths. Invalid translations return
  `InsufficientSpace` without queue/tree retirement or a stopped instance.
  The new rejection test checks byte-exact snapshot preservation, original
  item ownership, healthy failure state and immediate restore.
- **CL-I4 addressed.** Both preflight and actual downstream translation use
  the complete `Distance(D) - Distance(L) + C`, not merely `C - rounded(C)`.
  The `[0.3, 10.0]` regression preserves the exact `(piece, offset)` tuple
  through cut, restore and rejoin, without a widened assertion tolerance.
- **CL-I3 partially addressed, not closed.** Exact remaining-zero selects the
  rightmost piece and returns `last_piece.length` when the bounds check admits
  it. The `[1, t, t]` test covers both exact terminal and an interior item
  whose displayed position rounds to the outlet, through restore. It does
  not cover the fractional-cut endpoint mismatch above.

Optional coverage: add one non-dyadic/compensated both-sided survivor case
and assert links plus post-rejection live validation directly in the new
terminal-cut test. These gaps are not additional blockers.

### Inspected Execution Evidence And Delivery Limits

- `/tmp/rust_origin_review_red_20261123.log`: all four intended failures,
  including the `0.1999999999999993` versus `0.2` local offset, penultimate
  terminal selection, upstream-only `InvalidConfig`, and unexpected cut success.
- `/tmp/rust_origin_review_green_20261123.log` and
  `/tmp/rust_origin_review_release_green_20261123.log`: each records
  **43 package tests passed, zero failed**, including all four new regressions.

These are parent-produced logs inspected here, not independent executions.
They do not exercise the remaining accepted-input trace. Static cost remains
bounded to a constant number of logarithmic queue/tree traversals; no measured
performance approval is implied. After fixing the remaining blocker, the parent
must rebuild/install the final native library, run full verification and then
perform sequential CPU-isolated measurements. This review approves none of
those pending delivery steps.

Reviewed source fingerprints (SHA-256):

```text
e0edb2b294f12ab06f82eebffe644f6b35608b550b1e2c6a9ca4077f678789a4 src/api.rs
8a1852f332d8ba523c9f487432a932458e00632339cd48b5a29842c08b3bec9e src/api_path.rs
904d2df93f539c6edd5203ad2d9f64d8b5f2aa117cc99f2a278b025862478234 src/simulation.rs
98c64bb345b85306e19dec3eea9d4435236e8ce21c0353e996546ac4075381d4 src/item_queue.rs
fc4314cc98738b11f825013927b42e2e3c398680299f156332efc8be35460762 tests/package_api.rs
```

## Follow-Up: Final CL-I3 Residual Closure, 2026-11-23

Review boundary: 02:02 +0800, RC HEAD `14476e0`, corrective worktree.
Verdict: **CL-I3 closed in this scope. No remaining Critical or Important
finding in this residual.** Previously closed core findings were not reopened.
All earlier entries remain historical evidence.

Independent tests-first review: read PF AGENTS and the quality-review skill,
the preceding fractional-cut finding, weighted terminal acceptance, and
[the regression and near-terminal coverage](../../tests/package_api.rs#L190-L321)
before reading the corrective lookup. No implementation authorship or edits.
The installed Bits workflow references are absent; no automated Bits review
or generated artifacts are claimed.

The `[0.4, 0.8]` regression seeds the derived stored outlet, cuts before
piece 2, and requires exactly `(PieceId(2), 0.8)` both immediately and after
snapshot restore. In
[at_compensated](../../src/api_path.rs#L286-L311), only the upper-bound
comparison is gated by `!terminal`. Finite and nonnegative checks remain
unconditional. Exact-terminal descent reaches the rightmost piece without
comparing the stored metric endpoint to the distinct rounded tree endpoint.
[locate_on_path](../../src/api_path.rs#L509-L525) still recognizes terminal
ownership only by exact compensated remaining-distance equality with zero,
and returns that piece's own length. Interior ownership and bounds are not
relaxed; the existing sub-ULP interior regression remains applicable.

Inspected parent-produced execution evidence, not independently rerun:

- `/tmp/rust_terminal_cut_red_20261123.log`: the named new regression fails
  on lookup with `InvalidConfig`, matching the residual.
- `/tmp/rust_terminal_cut_green_20261123.log` and
  `/tmp/rust_terminal_cut_release_green_20261123.log`: each records
  44 package tests passed, zero failed, including the fractional-cut terminal
  regression and the rounded-interior/nonterminal regression.

Only this dated report append was written. No builds, tests, benchmarks,
Godot processes, full-tree or binary hashing, commit or push were performed.
Fresh bundle/custom-target/provenance acceptance, full host verification,
visual acceptance and final sequential measurements remain parent-owned;
this is residual closure, not delivery or performance approval.

Reviewed small-source SHA-256:

```text
630cea4d2b2bf554c72e7bd8affe4b78c33673bee1e1fb819ca4c2c29eab0ffa src/api_path.rs
968ca62a998e7cbfb1f7f0a17f6631d3530fd9f5b1f0e4ae381da4199853adf1 tests/package_api.rs
```
