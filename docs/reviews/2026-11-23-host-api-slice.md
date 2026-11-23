# 2026-11-23 宿主接口首批切片审查

范围：`src/api.rs`、Metric 几何和帧成交记录、公开接口测试。
属于 [包化接入实施](../plans/plan-package-integration.md)的一部分；
不覆盖尚未实现的 ProjectFactory 适配或百万测试。

独立审查先读取测试和方案，再审查实现。发现：

- **Important**：小数位置 `[0.45,0.0]` 导入长度 1 的段，
  普通减法使入口坐标补偿后为负，完整范围查询漏一件物品。
  已先复现失败测试，改用补偿减法构建队列距离。
- **Important**：设备设置相同值的快捷返回绕过停止态。
  已先复现失败测试，将停止检查置于方法入口。
- **Optional**：逐段导入每次重新收集全网统计，总代价为二次方。
  已改为新增段增量统计，快照重建过程也不逐段扫描全网。

验证证据：

- 改动前 `cargo test --workspace` 通过。
- 公共接口初始 RED 因缺少 `api` 失败；首五项 GREEN 通过。
- 独立审查两项 Important 均补测试，实测正确失败后修复；
  当前七项接口测试通过。
- Godot 加载 RED 因类未注册失败；godot-rust 0.5.5/API 4.7
  桥接在 macOS / Godot 4.7.2 中通过三十 tick、批量采样、
  快照往返及非法恢复保留旧状态测试。没有加载/退出错误。
- 编辑器导入曾因沙箱阻止写用户设置目录失败，并在早期绑定名称
  `connect` / `disconnect` 与 Godot 方法冲突时出现告警。
  已改为 `link_segments` / `unlink_segment`，运行测试无上述告警。

限制：快照和 Godot 桥接的完整独立审查、变更后全部回归、
ProjectFactory 完整验证和真实视觉验收待后续切片完成。
原始日志位于 `/tmp/rust_conveyor_*_20261123.log` 及对应 probe 日志。

后续切片补充：加入设备批量预检、可配置身份上限与快照保存，
三入口/三出口调度恢复、metric 局部切分和合并。切分/合并先确认缺失接口
导致 RED，再实现复用内核事务与 AVL 操作；当前十二项公共接口测试通过。
这些新增内容尚待独立复审；Godot 库需按更新源码重建再验收。

环境隔离尝试：自包含 Godot 副本可将编辑器设置置于工作区，但应用数据目录
仍受沙箱限制；自定义目录中的 `..` 被引擎转为 `-`，不能用于工作区路径。
相关导入进程已停止，未修改用户授权配置，也没有将这项验证记录为通过。

## 后续独立审查与回归

独立审查定位四项 Important：非整数切分提前舍入、合并绕过双路口长度
限制、快照容忍入口越界、metric 合流缺少物理等待线预约。
四个公开接口回归测试分别实际 RED 后修正：
切分保留补偿减法，合并先校验继承策略，恢复严格检查补偿入口边界，
metric 规划启用已有中心线预约与等待线。
17 个包接口测试 GREEN，原始日志由工具保存为
`rust_conveyor_review_boundary_red_20261123.log` 和
`rust_conveyor_review_boundary_green_20261123.log`。
此处为新增切片证据，完整 workspace 回归及后续宿主验证仍需另外执行。
改动后的 debug workspace 回归通过多个规则套件，但在原有百万格规模测试
运行较久时为更新代码/测量而主动中止；中止不是全量通过。

实际宿主 10k 压力拓扑暴露长坡道路径全局坐标舍入，原始物品间距变为
略小于 0.25 米。`SeedGap` 批量补偿距离导入先 RED（缺少接口），再实现
完整预检和隔离队列发布；十九项接口测试 GREEN。Godot release 库已重建；
扩大规模复验、宿主独立审查阻断项以及后续全量验证仍在执行。
身份耗尽测试确认失败 tick 不发布事件且停止实例；恢复须使用失败前的
组合检查点，不承诺对停止实例内部的部分修改回滚。

## 2026-11-23 Transfer Provenance And Manifest Slice

Scope: `src/api*.rs`, the committed-transfer hook in `src/simulation.rs`,
`tests/package_api.rs`, `godot/src/lib.rs`, `godot/tests/smoke.gd` and the
[current host contract](../specs/host-api.md). Work remained on
`feat/package-integration`; no commit, push, PF edit or PF plugin installation.

Implemented:

- Network-owned weighted piece AVL trees and stable identity index using the
  shared `avl_rope` kernel; boundary split/join and snapshot restoration.
- Bounded specified-ID inlet insertion/outlet extraction with actual IDs/count,
  whole-input rejection and explicit Single/detached endpoint restrictions.
- Successful `api::Frame` transfer events and Godot packed
  `[source,output,target,input,item]` rows, taken from committed departures.
- Incremental entry provenance, version 2 persistence, and complete sorted
  endpoint/device manifests including disabled configured devices.
- `item_entry_route` and sampled `entry_slots`, with `-1` for unknown provenance.

Review performed tests first, then static checks of correctness, input
validation, shared AVL ownership, failure publication and hot-path cost.
This was **author self-review**, not independent review: no subagent/delegation
tool was available. Independent review remains an unfulfilled delivery gate.

- **Important, addressed:** retired logical key reuse could revive old entry
  provenance. A reproducing RED test led to runtime-owner-scoped provenance;
  snapshot exports only currently applicable routes.
- **Optional / explicit boundary:** general interior identity editing and
  weighted-path Godot construction are not part of this slice. No implied
  junction exchange or arbitrary piece replacement.
- **Unreproduced report:** config `(1,1/60,0.25)`, detached 0.5 m segments with
  source item at 0.5 and target item at 0, followed by 16 ticks and reconnect,
  passed live and restored continuations. Coverage includes Single/three-port
  policy combinations, reversed creation order and an unrelated split branch.
  No speculative reconnect scheduler fix was made. A 15-tick connection can
  fail spacing preflight because compensated travel remains just below 0.25.

Scoped evidence:

- Earlier weighted/exchange public API additions ran RED/GREEN; the
  retired-owner regression also ran RED/GREEN.
- Godot bridge RED exited 1 for the missing `item_entry_route` method.
- `cargo test -p rust_conveyor --test package_api`: 31 passed, including
  corrupt piece/route checkpoints, exact transfer slots, partial internal
  transfer followed by ID exhaustion, endpoint rejection and slope motion.
- `cargo build -p rust_conveyor_godot --release`: passed.
- The rebuilt library was installed only in `RustConveyor/godot/tests`;
  Godot 4.7.2 headless smoke exited 0 without runtime errors, covering packed
  manifests, transfer/entry data, snapshot round-trip, failed restore retaining
  state and slope motion. RED/GREEN logs:
  `/tmp/rust_conveyor_bridge_{red,green}_20261123.log`.
- Scoped `rustfmt --check`, local documentation link checks and
  `git diff --check`: passed. No workspace-wide tests, benchmark or PF
  validation was run for this slice.

## 2026-11-23 Final Independent Findings: Corrective Slice

Acceptance was read first: [host contract](../specs/host-api.md),
[independent findings](../reports/2026-11-23-package-integration-independent-review.md),
the package tests and legacy compact-production test. Scope is RustConveyor
on `feat/package-integration` only. Existing edits, the parent's Cargo metadata,
CI, bundle scripts and weighted example were preserved. No PF edit,
PF installation, benchmark, commit or push was performed.

Addressed findings:

- **I1 / Important:** contraction checks `Input::source()` and every downstream
  output before mutation. Slots 1 and 2, weighted/unweighted wrappers, unchanged
  snapshots, health, links and subsequent ticks are covered on `Cycle` rejection.
- **I2 / Important:** removal and explicit disconnection retire the affected
  input reservation immediately. Remove-then-snapshot/restore tests cover all
  three merge inputs without an intervening tick. A focused internal fixture
  seeds a real indexed outlet identity's reservation, then calls public
  disconnect/extract and immediate restore; no fake queue or weakened restore
  validation is used.
- **I3 / Important:** metric automatic production appends the compensated
  remaining inlet distance, placing the accepted item at zero after movement.
  Tests cover nonempty queues, speeds zero/one, quotas 1/4/64, exact event IDs
  and positions, identity high-water marks and restore. Legacy compact-placement
  coverage remains green. Two old package exhaustion fixtures were adjusted to
  exhaust on the next accepted identity, rather than relying on compact
  multiple-production in one tick.
- **I4 / Important:** `split_before` retains resolved rank and compensated
  prefix, including item partitioning. Rounded binary64 lengths remain the
  stored metric representation after partitioning. Tests cover both cuts in
  `[1,2^-54,1]`, stable ownership/rank, lookup, exact-boundary item ownership,
  an inlet item, snapshots and continued join/tick behavior. Coordinate lookup
  compares compensated boundaries; coordinate cuts reject nonrepresentable or
  ambiguous rounded prefixes. Rounded `PieceLocation.start` is explicitly not
  an identity cut token.
- **O1 / Optional:** removal now subtracts the removed queue/object summary
  and updates the height histogram locally; it no longer calls `collect_stats`
  over surviving objects. This is a static cost correction, not a latency
  measurement. Item/piece retirement remains output-sized.
- **Parent follow-up:** Godot exposes `set_identity_limit(maximum)` with
  zero/negative rejection and native whole-state preflight. Native
  `identity_limit()` allows bridge restore to apply `min(saved,i64::MAX)`,
  preserving lower saved limits while rejecting content outside the bridge
  range before adoption. Smoke checks cover unconfigured/stopped instances,
  atomic invalid limits, IDs beyond a submitted limit, lower-limit snapshot
  equality, last-valid `MAX-1` production, restore, and exhausted ticks without
  published production. The host still owns reserving `MAX` as its next-ID
  sentinel and applying its bound before adoption.

### Reproduction And Verification

Full raw logs are retained locally in `results/package-review-fixes-20261123/`:

| Log | Observed result |
| --- | --- |
| `core-red.log` | Exit 101; six public regressions fail for the reported state/event/ownership errors |
| `extraction-red.log` | Exit 101; immediate restore rejects the deleted held identity |
| `identity-cut-red.log` | Exit 101; rounded cut assigns the boundary item to the wrong segment |
| `bridge-red.log` | Exit 1; new setter missing |
| `core-green.log` | Intermediate attempt: 36 pass, two old compact-exhaustion fixtures fail; not a complete pass |
| `scoped-green.log`, `scoped-release-green.log` | Exit 0; 148 selected tests pass in each profile |
| `bridge-green-local-log.log` | Exit 0; contract marker, no engine/script errors; predates saved-limit correction |
| `bridge-limit-restore-red.log` | Exit 1; restore widens the limit, violating snapshot equality |
| `final-limit-core-green.log`, `final-limit-core-release-green.log` | Exit 0; final limit follow-up: 11 library and 38 package tests pass in each profile |
| `godot-final-release-build.log` | Exit 0; final `cargo build -p rust_conveyor_godot --release` |
| `bridge-final-green.log`, `godot-final-runtime.log` | Exit 0; final saved-limit smoke, contract success marker, no engine/script errors |
| `clippy.log` | Exit 101; no core errors, three existing Godot binding lints listed below |

The 148-test command selects `--lib` and integration suites `package_api`,
`flow`, `edits`, `centerline`, `centerline_delta`, `centerline_oracle`, `grid`,
`grid_world`, `branches`, `three_ports`, `queue`, using
`--skip repeated_edits_preserve_sub_ulp_head_progress` and
`--skip long_delayed_reconnections_preserve_legal_seams`.
Both debug and release runs use exactly this scope; two long edit cases are
filtered, not disabled in source. The final limit follow-up command is
`cargo test -p rust_conveyor --lib --test package_api`, also run with `--release`.

Scoped Clippy is `cargo clippy -p rust_conveyor -p rust_conveyor_godot --lib -- -D warnings`.
The existing bridge lints are `manual_is_multiple_of` and
`chunks_exact_to_as_chunks` in `commands`, and `too_many_arguments` on the
established `add_segment_gaps` signature. No lint suppression or unrelated
parser/API change was made; the parent owns final workspace fmt/Clippy.

An initial successful smoke assertion run reported sandbox denial rotating the
default `user://` log. Re-running with an explicit workspace-local `--log-file`
removed those engine errors. Smoke failure checks now exit 1 rather than
continuing to print the contract marker after a failed identity assertion.

The final library is `target/release/librust_conveyor_godot.dylib`. It was copied
only into this repository's existing `godot/tests/addons/rust_conveyor/bin/`
for smoke validation, never into ProjectFactory. The final Godot invocation is
`Godot --headless --path godot/tests --log-file <workspace-local-log> --script smoke.gd`,
using Godot 4.7.2/API 4.7. Final source formatting, local Markdown references
and tracked/untracked whitespace checks are recorded in the accompanying
check logs. Package/platform distribution and PF runtime checks remain with
the parent.

### Review Limits

Author checks covered tests first, then port completeness, atomic preflight,
reservation lifecycle, metric/legacy separation, compensated item partitioning,
snapshot limit adoption and removal cost. This is not independent re-review:
no subagent/delegation tool is available in this session. The supplied independent
report remains historical evidence, not approval of these fixes. Parent-side
independent re-review, full workspace validation, distributable consumer tests,
PF activation and million-scale measurements remain separate gates.
