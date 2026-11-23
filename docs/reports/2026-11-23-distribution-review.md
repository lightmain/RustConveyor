# Distribution And Benchmark Accounting Review

Date: 2026-11-23.

Verdict: **Request changes. Five Important findings; no Critical finding.**
Findings are static traces, not executed reproductions. No additional Optional
finding is retained.

## Scope And Evidence

Independent review session; no implementation authorship or implementation
edits. Only this report was written.

Repository abbreviations:

- RC: `/Users/bytedance/home/Develop/PlayGround/RustConveyor`
- PF: `/Users/bytedance/home/Develop/PlayGround/Godot/project-factory`

Reviewed the current worktree versions of RC `Cargo.toml`,
`.github/workflows/package.yml`, `godot/package.sh`, `godot/install.sh`,
`godot/README.md`, `examples/metric_host.rs`, and PF
`scripts/run_native_pressure.sh`, `scripts/pressure_native_benchmark.gd`.
RC HEAD was `14476e0`; PF HEAD was `393c219`. These are uncommitted additions
and changes, not behavior reproducible from HEAD alone.

Read PF `AGENTS.md` and `.trae/skills/code-review-and-quality/SKILL.md`.
Read acceptance before scoped implementation: RC
`docs/specs/host-api.md`, `docs/plans/plan-package-integration.md`, public
package tests; PF `docs/features/prealpha-2/002-rust-conveyor-integration.md`,
especially lines 92-107. Also inspected existing pressure/save acceptance
tests. Supporting implementation was read only to resolve public symbols,
source-file dependencies, and the meanings/costs of reported counters.
The installed Bits skill's `references/general-workflow.md` and
`references/review-rule.md` are absent; its automated workflow was not run.

The four core Important findings in
`2026-11-23-package-integration-independent-review.md`, and their corrective
implementation, are explicitly excluded. No simulation-fix findings are
repeated here.

## Important Findings

### I1. Installer And Bundler Can Copy A Different Build Than Cargo Just Produced

Confidence: high.
References: RC `godot/package.sh:16-25`, `godot/install.sh:13-22`.

Both scripts let Cargo inherit its target/output configuration, but copy from
`${CARGO_TARGET_DIR:-$ROOT/target}/$PROFILE/$LIBRARY`, selecting the filename
from the build host's `uname`. For example, on macOS arm64 with
`CARGO_BUILD_TARGET=aarch64-apple-darwin`, Cargo builds into
`target/aarch64-apple-darwin/release/`, even though this is a native target.
The scripts instead read `target/release/`.

With a clean target directory, installation fails after a successful build.
With a prior default-target build, it silently packages that older library.
A configured `build.target` has the same problem; a configured
`build.target-dir` without `CARGO_TARGET_DIR` also invalidates the assumed path.
Cross-compiling additionally makes host-derived filename/architecture claims
wrong. This affects ordinary Cargo configurations, not just unsupported hosts.

Required: resolve the actual Cargo artifact from machine-readable build output,
or explicitly constrain and validate target/output configuration. Copy the
artifact produced by that invocation, and derive bundle compatibility from its
target. Reject unsupported cross targets before creating an apparently valid
bundle. Cover a native explicit target and a stale default-target artifact.

### I2. The Documented Addon Copy Drops Its License Notice

Confidence: high.
References: RC `godot/package.sh:23-28`, `godot/install.sh:20-22`,
`godot/README.md:14-18`; supporting RC `LICENSE:3-13`.

The bundler puts `LICENSE` at the bundle root, outside
`addons/rust_conveyor/`. The receiving-game instructions copy only that addon
directory. The installed binary then has no accompanying copyright/permission
notice. The direct installer likewise copies only descriptor and binary.
Following either documented installation path loses the notice the project's
MIT license explicitly requires in copies/substantial portions.

Required: include the license inside the addon directory in both delivery
paths, so the documented directory copy preserves it. Carry applicable
third-party binary notices there too; this review does not claim a completed
dependency-license audit.

### I3. Timing Samples And Wall-Time Accounting Use Different Windows

Confidence: high.
References: PF `scripts/pressure_native_benchmark.gd:104-115`, `121-130`,
`143-156`; supporting PF `scripts/core/logistics_data.gd:279-285`.

`process_interval` is measured from the preceding callback's start to the
current callback's start, but appended alongside the current tick's CPU
sample. Its first retained interval therefore includes the last warmup tick,
or mounting-to-first-callback time when warmup is zero. Its last interval
ends before the last measured tick executes. The engine/scheduling work
following that last tick is never sampled.

For callback starts `s0` (last warmup), `s1` (first measured), through `sN`,
the retained intervals are `s1-s0, ..., sN-s(N-1)`, while CPU samples are
ticks 1 through N. With one sample and zero warmup, the reported interval
does not include the measured tick's CPU at all. Tail latency or an
over-budget final frame can consequently be missed by the interval summary.

Separately, `wall_seconds` is captured only after final metadata and
`total_ore()` collection. For GDScript, that count walks all machines;
for Rust, the supporting `total()` uses native item statistics plus devices
(`scripts/core/rust_belt_transport.gd:372-376`). The denominator therefore
includes a backend-dependent post-measurement audit, notably at million scale.
It is not just the stated tick/view/scheduling window.

Required: explicitly associate intervals with the preceding measured tick,
exclude the warmup interval, and observe the boundary after the final measured
tick when claiming engine-inclusive intervals. Capture the chosen wall-window
endpoint before report/audit work, timing that work separately. Keep CPU-only
and engine-inclusive windows explicitly distinct. Validate zero-warmup and
one-sample boundary cases without requiring a large benchmark.

### I4. Measurement Outputs Do Not Identify The Tested Code Or Native Artifact

Confidence: high.
References: PF `scripts/run_native_pressure.sh:23-34`,
`scripts/pressure_native_benchmark.gd:144-166`.
Acceptance: RC `docs/plans/plan-package-integration.md:341-344`;
PF 002 performance requirements.

The runner records sizes/backend/display in a brief progress line and invokes
Godot, but neither its logs nor the JSON reports capture either repository's
source revision/worktree identity, the loaded native binary hash, Cargo lock
identity, Rust toolchain, or native build profile/target. JSON includes engine,
CPU, renderer and display only. The runner does not build or identify the
installed addon, so an older ignored binary can be measured against a newer
source tree without the result revealing that mismatch.

This is already material here: both repositories contain uncommitted
implementation, so even recording HEAD alone would not identify the tested
code. Retaining the bank save and timings does not identify the executable
that produced them.

Required: write a provenance manifest outside the timed window, with the exact
invocation, both source identities including dirty-worktree fingerprints, and
the actual loaded binary's hash/build identity. Include toolchain/profile/target
when available, explicitly marking unknown provenance rather than inferring it
from current sources. Reference that manifest from each measurement report.

### I5. Last-Frame Counters Cannot Establish The Measured Window's Workload

Confidence: high.
References: PF `scripts/pressure_native_benchmark.gd:82`, `112-115`,
`127-139`, `148-159`, `167-177`.
Acceptance: PF 002 `:94-102`; RC integration plan `:343-351`.

Raw samples retain durations only. `last_work` and `last_view` retain a
single final-frame snapshot; no window baseline, per-tick workload rows or
window aggregates are saved. `initial_ores` is captured before warmup and
counts total inventory, not a measurement-start on-belt population.
`consumed_during_window` counts sink arrivals, but does not record window
production or belt-to-belt exchanges.

Consequently the outputs cannot pair a timing spike with its candidate/sample
or movement/transaction load, distinguish warmup-inclusive cumulative work
from measured-window work, or show whether low timings correspond to less
actual transport. The final native `rust_items` count and final visible-item
count do not reconstruct those quantities across 300 samples. Identical map
labels are expressly insufficient for a speed comparison under these specs.

Required: record measurement-start and end inventory/on-belt state, window
transaction deltas, and per-tick or suitable window summaries for candidates,
returned samples, logical segments/ports and available movement work. Mark
unavailable counters as unavailable. Preserve the timing-to-workload
association, and explicitly label differing backend semantics; do not claim
aligned workload or acceleration from these current outputs.

## Checks Without An Open Defect

- RC `Cargo.toml:8` matches the queried Git remote repository.
- The core package has no dependencies. Its include list covers the source,
  nested Rust test/example support, license, and metric example. Inspected
  `#[path]` references resolve within those included Rust files; no compile-time
  external file include or viewer dependency was found. Cargo normally
  normalizes the packaged manifest rather than retaining checkout workspace
  membership, so excluded viewer/Godot directories alone are not a standalone
  core-package defect.
- `examples/metric_host.rs` imports only `rust_conveyor::api`, uses exported
  weighted-path/snapshot/edit/query methods, and keeps geometry in the host.
  Its one-second description matches the current default 60 Hz configuration.
  No public-symbol mismatch was found statically.
- The pressure runner executes cases sequentially and rejects engine error
  logs or a missing result marker. The benchmark actually saves, reloads,
  audits, mounts, warms up and checks the measured logical tick count.
- Nanoseconds-to-milliseconds conversion is correct. p95/p99 use nearest rank,
  and the over-budget threshold is the fixed logic-step duration. Binding is
  explicitly documented as containing core time, not an additive peer stage.
  Headless rasterization and fixed-tick visualization limits are disclosed.

## Verification Limits And Next Acceptance

No tests, builds, package extraction, benchmark, engine invocation, CPU-heavy
analysis, commit or push was performed. Scoped tracked `git diff --check`
returned clean; most scoped files are untracked, so that is not their validation.
There is no runtime claim about package installability or timing correctness.

The parent owns the independently executed package-extraction consumer and
fresh Godot-bundle fixture. The current CI runs `cargo package` with its normal
verification, but does not run the metric example as an extracted external
consumer or load a fresh standalone addon. Those acceptance results remain
pending, not claimed failures. Parent validation should include I1's configured
target/stale-artifact case and preservation of notices in the installed addon.

## Scoped Worktree SHA-256

```text
RC
b968d7b4c588ff93449de640fbc2fe9c9e9cbd7f4011331899c8563e894cedff Cargo.toml
fadc4918e122e1d1a55a0c6afe18a26bcb1df066d43cdfa3a8eee413245525a2 .github/workflows/package.yml
58bcbe4f255c221fc709d207bdb249e208a16d220242d1fc3f72649ee19982e7 godot/package.sh
7134787748a9e9b42d8a702bc586c9dbc61eeab2a908febb2f2044ae1fb3c254 godot/install.sh
1e83db8604092dfb0ddaf59e4a14c1c084f1be774e28f5e977b70eca68cad05a godot/README.md
ffac280df64720817d12294f90ec4a3b3b0524c09b2b55dfd36916cbc66e1359 examples/metric_host.rs
PF
3b9f29ab052baa3c77179844b73e0aee860016ce6f20e281a90a7891c905cfcb scripts/run_native_pressure.sh
7a7fbe1dd69531b18956027911d13cb64f32786c6b37855416f3a2f606f58a78 scripts/pressure_native_benchmark.gd
```

## 2026-11-23 Independent Follow-Up: Distribution Fixes

Verdict: **Request changes. I1, I3 and I5 closed in the scoped review;
I2 and I4 partially resolved, with Important residual findings below.
No Critical finding or additional independent Important finding.**
Closure here is not release approval or completion of pending acceptance.
The original review above remains historical evidence.

### Scope And Method

Independent follow-up reviewer, without authorship of the corrective
implementation. Source was read only; only this dated section was appended.
The core integration review and its findings were excluded and not edited.
RC HEAD remains `14476e0`; PF HEAD remains `393c219`; the reviewed fixes are
worktree changes, not reproducible from those revisions alone.

Read PF `AGENTS.md`, README, quality-review skill and the relevant performance
acceptance before implementation. Read RC integration-plan acceptance and
public package/bridge tests, PF pressure/save tests, and the new
`check_native_pressure_report.py` assertions. Then traced RC `godot/build.py`,
install/package wrappers, descriptor and delivery documentation, and PF
benchmark, provenance writer and runner. Supporting counter accessors were
read only to establish snapshot ownership and counter semantics.
The installed Bits workflow references remain absent; its automated workflow
was not run.

Read the parent-provided installation/accounting logs, both accounting report
directories, and the existing installed addon's `build.json`, license and
third-party inventory. Read the relevant cached dependency notices, not
dependency implementation for a core review. No builds, tests, benchmarks,
Godot invocation, extraction fixture, full source-tree/binary hashing or
CPU-heavy analysis was performed by this reviewer.

### Original Finding Disposition

| Finding | Follow-up disposition | Evidence and remaining acceptance |
| --- | --- | --- |
| I1: Cargo artifact selection | Closed statically, with supplied native-install evidence | `godot/build.py:43-63` explicitly selects the supported native `rustc` host and consumes that invocation's Cargo JSON shared-library filename. Neither wrapper guesses a target directory. Inherited cross-target configuration is deliberately overridden and documented, not used to label a cross artifact as native. Parent log `/tmp/rust_provenance_install_20261123.log` records a successful native installation; installed metadata records `--target aarch64-apple-darwin`. Custom target-directory/stale-default-artifact and fresh-bundle consumer fixtures remain pending with the parent. |
| I2: Notices survive addon copy | Partially resolved; Important residual | `godot/build.py:68,82-101` puts RC's MIT license and collected notices inside the copied addon. This fixes loss of RC's own notice in both delivery paths. The collector still silently omits applicable dependency notices described below. |
| I3: Timing and wall windows | Closed | `pressure_native_benchmark.gd:115-134,173-178` excludes the preceding warmup/mount interval, associates each retained interval with its preceding measured tick, observes the callback after the last tick, and captures wall time before end audit/report work. Start/end audits are separately timed. Both supplied one-sample boundary cases support this trace; this is not a new performance result. |
| I4: Executed-code provenance | Partially resolved; Important residual | The runner writes invocation/source provenance before measurement and passes its path to every case. The build manifest identifies target/profile/toolchain/lock/source inputs; PF verifies its named binary hash. Unknown source/build information is explicit. Actual Godot library selection is not established, as detailed below. End-to-end runner provenance acceptance remains pending. |
| I5: Window workload | Closed within the disclosed counter limits | `pressure_native_benchmark.gd:125-129,146-161,164-186` records start/end total, device inventory and on-belt populations, a start work baseline, chronological per-tick work/view rows, production/arrival totals and cumulative native transaction deltas. Per-tick rows permit differencing cumulative counters and pairing work with timing samples. Logical crossings versus voxel crossings and unavailable per-item moving distance are explicitly disclosed. No aligned-workload or acceleration claim follows from these fixes alone. |

### Important Residual: I2 Dependency Notices Are Still Incomplete

Confidence: high. References: RC `godot/build.py:89-101`,
`godot/README.md:24-25`; inspected PF
`addons/rust_conveyor/THIRD_PARTY.json` and `notices/`.

The collector accepts only root filenames beginning `LICENSE`, `COPYING` or
`COPYRIGHT`, plus an explicit Cargo `license_file`. This misses `glam`
0.32.1's `ATTRIBUTION.md`, which contains the separate MIT copyright and
permission notices for DirectXMath, Realtime Math and GLM. The installed
inventory records only glam's two own license files; its nested attributions
are absent. Copying the complete documented addon does not preserve them.

Additionally, the inventory emits empty notice arrays for runtime dependencies
`godot-core`, `godot-ffi` and `godot-cell` 0.5.5. Their cached source headers
identify godot-rust/Bromeon and contributors and MPL-2.0, but their crate roots
do not supply a license file matching the heuristic. The addon supplies
neither their license notice nor a recipient-facing location for obtaining
their corresponding MPL source. An SPDX label alone is not a source
availability notice for executable distribution.

Required: preserve dependency attribution/NOTICE files and supply explicit
license/source-availability notices for applicable runtime dependencies whose
crate archives omit standalone notices. Make unresolved notice coverage
explicit or fail packaging rather than silently treating an empty list as
complete. Verify preservation in the parent fresh-bundle/addon-copy fixture.
This is a concrete gap, not a claim of a completed dependency-license audit
or that every build-only dependency must ship its source.

### Important Residual: I4 Hashing A Manifest Candidate Is Not Loaded Provenance

Confidence: high. References: PF
`scripts/native_pressure_provenance.py:15-23,29-45`,
`scripts/run_native_pressure.sh:34,41-48`;
RC `godot/build.py:64-67,102-110`.

The provenance writer hashes `addon / build["binary"]` and calls the result
`loaded_binary_sha256`, but does not read or validate the installed
`.gdextension` descriptor. Godot selects the loaded library using that
descriptor, not `build.json`. The entire installed addon is ignored by PF
Git, so the source-input fingerprint also excludes descriptor edits.

A concrete static counterexample is an installed binary A with its valid
manifest, an older compatible binary B kept in the addon, and the descriptor's
active platform/debug entry changed to B. The preflight still verifies A and
records A's source/build/hash; Godot loads B and can pass the existing
contract/result/accounting checks. No source fingerprint reveals the changed
ignored descriptor. This counterexample was traced, not executed; the
currently inspected descriptor names the expected native library.

Required: establish and hash the library selected for the actual Godot
features, and bind the descriptor identity to that record. Alternatively,
enforce a validated single-artifact installation and reject descriptor/target
mismatches before recording loaded provenance. Report only an installed
candidate or unknown loaded identity when selection has not been verified.
Add parent acceptance for a redirected descriptor/stale compatible library;
the happy-path binary-hash check alone does not close this requirement.

### Supplied Boundary Evidence And Pending Checks

The parent reports accounting GREEN for
`/tmp/pf_accounting_zero_20261123` and
`/tmp/pf_accounting_warm_20261123`. This reviewer inspected their raw reports
and sample/work files without running the checker:

| Case | Measured tick | CPU frame | Following interval | Wall seconds | Native window deltas: produced/consumed/transferred |
| --- | --- | --- | --- | --- | --- |
| Zero warmup, one sample | 1 | 31.573 ms | 34.407 ms | 0.034407 | 0 / 1 / 3 |
| One warmup, one sample | 2 | 22.632 ms | 41.346 ms | 0.041346 | 0 / 0 / 0 |

Both report one timing/work row, 1,124 visited/total belts and 2,248 total
items. The warmed case starts and ends with 2,247 on-belt items and one sink
item; its cumulative native consumed/transferred counters remain 1/3 while
its measured-window deltas correctly remain zero. Thus warmup work is not
misreported as window transactions. Both reports explicitly identify direct
invocation provenance as unavailable; they do not validate I4's runner path.

`/tmp/pf_pressure_accounting_red_20261123.log` rejects the older report because
`work_samples.json` is missing. This is evidence for the workload-output
regression gate, not an executed reproduction of the original timing bug.
The current checker checks cardinality, contiguous ticks, interval >= CPU
frame, interval-sum/wall agreement, population arithmetic and native deltas.
It does not validate provenance or dependency notices.

Parent-owned custom target-directory/stale-artifact, extracted crate consumer,
fresh standalone addon, end-to-end provenance, multi-sample/default-backend
and larger pressure acceptance remain unverified here. No million-scale,
visual, cross-platform or performance-comparison conclusion is made.

Optional delivery-document consistency: copied `host-api.md` retains the
source-relative `../plans/plan-package-integration.md` link from
`docs/specs/host-api.md:6`, but neither delivery path includes that destination.
Use a recipient-resolvable source link or label it as checkout-only. The
bundled contract itself is present; this is not an additional Important finding.

### Follow-Up Source SHA-256

Only the small scoped source files were hashed, not repositories or binaries.

```text
RC
6d742b364b07521fdf1d26148856cb28e083264d0d7afd6546aba8e98f6d4666 godot/build.py
f1d9a98e44c105318043b5aafb712ff6ca1e915d4e7fd86703bc270b0acd461f godot/install.sh
2c21fffb53c0619d8ffe0cfb06348503ec4b62d1066e7dfd5855fc1dfa7a3642 godot/package.sh
e56b5c7a43f607b1cd21a86d0a4cd08677d95a044c2457f20cdb6f2d77c3a95a godot/README.md
f6857f3d7a94661b7a642505fbd3df6936facf003f9eeb05c52dc786e372efe3 godot/addons/rust_conveyor/rust_conveyor.gdextension
PF
2c1b20a8b1e151eb2d97179ca3b41a24d3df7b49443374748a5b08883dcfb14d scripts/pressure_native_benchmark.gd
5410d35375b86e4aa13814801ea8c42cc71a34b2236d64207becd79c46ca2d3b scripts/check_native_pressure_report.py
ea37c92c6a1fd9216edeb43db95fb43c412f6af9ffeb905ae4bb59294f49f276 scripts/native_pressure_provenance.py
ed1f3293b48ebee318e99201d63d2324af9cc4bb83ff2a03e7106c4fe18083d0 scripts/run_native_pressure.sh
```

## 2026-11-23 Final Independent Residual Review

Review boundary: 02:02 +0800, RC HEAD `14476e0`, PF HEAD `393c219`,
corrective worktrees. Verdict: **I2 closed; I4 remains partially resolved
with one Important residual. No Critical finding.** I1, I3 and I5 were not
reopened. All previous entries are preserved.

### Scope And Method

Independent tests-first, source-read-only review of I2 and I4 only. Read PF
AGENTS, README, quality-review skill, the preceding residual acceptance,
delivery instructions and provenance/accounting assertions before the fixes.
There is no supplied I4-specific execution result; redirected-descriptor and
fresh-bundle/custom-target acceptance remain parent-owned. The installed Bits
workflow references are absent; no automated Bits artifacts are claimed.

Only this dated report append was written. No implementation/test edits,
builds, test execution, benchmarks, Godot invocation, fixture extraction,
full-tree or binary hashing, commit or push were performed. Read the supplied
install log, installed inventory/notices/build/descriptor, and small original
source-header excerpts directly from three installed MPL archives without
extracting files to disk. No complete dependency-license audit is claimed.

### I2 Closed: Attribution And Corresponding Source Survive Addon Copy

[build.py:90-126](../../godot/build.py#L90-L126) now copies root `NOTICE`
and `ATTRIBUTION` files as well as license/copyright files. The installed
glam attribution preserves the DirectXMath, Realtime Math and GLM MIT notices.
For the MPL dependencies, it archives the complete metadata-selected source
directory without rewriting source files and emits a recipient notice naming
the local source archive and Mozilla's MPL-2.0 URL. The installed godot-core,
godot-ffi and godot-cell archives retain their original godot-rust/Bromeon and
contributors copyright/MPL headers. Archive presence and those headers were
inspected; whole-archive byte equivalence was not independently verified.

The nanoserde-derive fallback copies its parent nanoserde 0.2.1 MIT notice;
the installed notice compares byte-identically with that cached parent file.
The current dependency inventory has no empty notice arrays. Unresolved
coverage now raises `SystemExit` instead of publishing a successful empty
inventory entry. This failure branch was traced, not executed here.

Both delivery wrappers use the same builder, placing notices and `sources/`
inside the documented complete-addon copy boundary.
`/tmp/rust_final_notices_install_20261123.log` records a successful release
native installation; the installed addon contains the new notices, source
archives and descriptor-bound build metadata. This is parent-produced
installation evidence, not this reviewer's fresh-bundle consumer acceptance.

### Important: I4 Validates The Build Platform, Not The Running Platform

Confidence: high. Location: PF `scripts/native_pressure_provenance.py:41-57`;
supporting [build.py:65-68](../../godot/build.py#L65-L68) and the unchanged
multi-platform descriptor. This is a static trace, not an executed reproduction.

Descriptor SHA validation, both debug/release entry checks, actual candidate
binary SHA validation and output descriptor binding are now present. They
close the preceding simple same-platform redirected-descriptor counterexample.
However, the entries being checked are selected from `build["target"]`, not
from the platform/architecture of the Godot process about to run.

Concrete case: a macOS project already contains a compatible old `.dylib`.
Merge a Linux standalone addon into it, retaining that old file while copying
the Linux `.so`, `build.json` and the unchanged all-platform descriptor.
Its descriptor SHA matches the Linux build. Preflight checks both Linux entries
against the new `.so` and verifies its hash, then records that hash as
`loaded_binary_sha256`. On macOS, Godot instead selects the retained `.dylib`
through `macos.debug`/`macos.release`. The descriptor itself was not redirected,
so the new descriptor hash gate cannot catch this case. Neither the builder's
directory creation/copy nor preflight enforces a single-artifact directory.

Required within I4: establish the actual execution platform/architecture and
reject an incompatible build target before labeling a binary as loaded; check
both applicable mode entries against that actual selection. A validated
single-artifact installation may also reject retained alternatives. Otherwise
label the hash as a candidate, not loaded provenance. Parent acceptance should
include a mismatched-platform manifest with a retained compatible native
library, alongside the already planned redirected-descriptor rejection.

No release, full-host, visual, million-scale or performance-comparison approval
follows from this review. The blocker was communicated during the review.

### Reviewed Small-Source SHA-256

```text
RC
444b3303ecb4a8db86bffdfe5168fd0ac13c938f4d45171fb6c95b202f8a65b3 godot/build.py
f6857f3d7a94661b7a642505fbd3df6936facf003f9eeb05c52dc786e372efe3 godot/addons/rust_conveyor/rust_conveyor.gdextension
PF
ad61879c5029e2cd4a6dccc90b774333fa7e310238f2cd0a2af1431d40406255 scripts/native_pressure_provenance.py
ed1f3293b48ebee318e99201d63d2324af9cc4bb83ff2a03e7106c4fe18083d0 scripts/run_native_pressure.sh
```

## 2026-11-23 Independent Narrow Closure: Final I4 Residual

Verdict: **Final I4 residual closed. No Critical or Important finding remains
for the same foreign-platform/retained-native-library counterexample.**
This disposition supersedes only the immediately preceding I4 residual;
all earlier entries remain historical evidence. Previously closed CL-I1
through CL-I4, notices, and other distribution/accounting findings were
excluded, not reopened.

### Scope And Tests-First Evidence

Independent review of the corrective implementation, without implementation
authorship. Read PF `AGENTS.md`, README, quality-review skill, original I4,
its successive residuals and relevant performance acceptance before source.
Read RC [provenance_acceptance.py](../../target/provenance_acceptance.py)
and the supplied RED/GREEN logs before PF
`scripts/native_pressure_provenance.py`. Supporting runner and installed
descriptor/build metadata were read only to trace preflight and selection.

The fixture asserts happy-path success, rejects a redirected macOS debug
entry, then rejects that redirect even after updating the descriptor hash.
It restores the original descriptor, retains the native `.dylib`, and supplies
a Linux-target manifest naming a hash-matching `.so` copied from the native
binary. This is a synthetic target/selection fixture, not a Linux build test.

- `/tmp/native_provenance_platform_red_20261123.log` fails at the final
  assertion: `Foreign target must not identify a stale native library as the
  loaded build`. Earlier happy-path and redirect assertions had passed.
- `/tmp/native_provenance_platform_green_20261123.log` reaches
  `NATIVE_PROVENANCE_REJECTION_PASS Native build target is incompatible with
  the executing host`, after all preceding assertions.

These are actual parent-produced execution logs inspected by this reviewer;
the fixture was not rerun here.

### Why The Same Counterexample Is Guarded

PF `scripts/native_pressure_provenance.py:38-47` derives supported native
targets from `platform.system()` and `platform.machine()`, independently of
the build manifest. Unsupported hosts or incompatible targets fail before
any loaded identity is recorded. A Linux manifest merged into a macOS addon
therefore cannot pass by retaining an older compatible `.dylib`.

Lines 48-64 then verify the descriptor SHA, require both applicable
debug/release entries to name the recorded binary, and verify that binary's
SHA. After target compatibility is established, the platform selector cannot
choose Linux entries on macOS. Only after these gates do lines 65-69 record
loaded binary/descriptor hashes, validated entries and execution host.
The runner's `set -e` and preflight at line 34 prevent a rejected manifest
from reaching the Godot measurement invocation at lines 41-43.

### Limits And Reviewed Identity

Only this dated closure was appended. No code/test edits, builds, tests,
benchmarks, Godot invocation, full-tree/binary hashing, commit or push were
performed. Only small source/fixture/log files were hashed. The installed
Bits workflow references remain absent; no automated Bits workflow is claimed.
Full-workspace checks and final benchmark remain parent-owned; this narrow
closure is not release, visual, cross-platform or performance approval.

```text
PF scripts/native_pressure_provenance.py
25d59bed42c589b694497210d8d95ce7c1db21a90c585a33cf52393eb7a14c13
RC target/provenance_acceptance.py
abfead094c4a370734a4077ee8e4dbdb5546fbfe64e25e23a75ec5e4e968d824
```
