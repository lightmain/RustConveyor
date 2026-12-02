# RustConveyor

当前里程碑：**alpha-1.1 已完成**（2026-11-18），Git 标签为 `alpha-1.1`。
本版提供单线程连续跨段交接、普通段环路和 egui/eframe 桌面观察器；
完整规则见 [alpha-1.1 版本规划](docs/plans/plan-alpha-1.1.md)。
历史里程碑 `alpha-1.0` 的源码、报告与数据保持独立。
多线程仍是 [后续设计建议](docs/reports/2026-11-17-continuous-handoff-design.md#8-多线程结构)，不在 alpha-1.1 范围。

后续 [方格世界与多出口核心设计](docs/plans/plan-grid-logic-extension.md)已完成核心实现和验收：
合并格归下游段首格，分离格归上游段末格，继续使用压缩队列。
支持二/三入口合并、二/三出口选路、联合竞争/落选换路、确认预约、分支环保守调度，
以及稳定格索引、转弯路径、局部设备编辑和整帧撤销。
原核心 89 项双模式测试，二路版本实测覆盖百万格/物品；
见 [本次报告](docs/reports/2026-11-18-grid-core-development-report.md)、
[API 验收](docs/reports/grid-core-functional-acceptance.md)和
[实测汇总](docs/reports/grid-core-measurements.md)。
三路扩展另新增 [7 项回归](tests/three_ports.rs)，
接口为 `Cell::merge3` / `Cell::split3`、`EntryPolicy::Merge3` / `ExitPolicy::Split3`。
GUI 已改为二维方格世界；当前中心线修改仍属于 **alpha-1.1**，
crate 版本保持 `0.1.1`，不移动已有里程碑标签。下列 alpha-1.1 性能证据对应历史单出口版本。
当前界面操作与预设见 [方格世界使用说明](docs/reports/grid-viewer.md)。

alpha-1.2 增加独立 Bevy 前端和共享编辑器层，保留 eframe 入口作为对照。
Bevy 默认使用原生 `Mesh2d` 画布，`--painter` 可运行中间对照模式。
运行、验收证据、配对性能和平台未测范围见
[alpha-1.2 实验报告](docs/reports/alpha-1.2/README.md)。
当前为本地实验实现，完整原生输入与实际 DPR 1 仍需复验，尚未创建新里程碑标签。

中心线是唯一的产品技术路线。几何与物品队列共用 AVL split/join 内核，
交互增删提交局部 TilePatch，稳定 ArmId 通过叶定位及父链查询当前所属段。
[中心线调用 AVL split/join 的具体重构方案](docs/plans/plan-centerline-avl-refactor.md)
规定共享树内核、稳定臂索引、双树切合、局部端口编辑与事务；
[任务与验收清单](docs/plans/centerline-avl-refactor-tasks.md)记录实施顺序。
本次实现、复杂度前提、性能数据和人工验收见
[中心线 AVL 实施报告](docs/reports/2026-11-19-centerline-avl-implementation.md)。
旧 10ms 超限案例按原样本量复跑的 655 万条新数据见
[中心线改造后长尾复测](docs/reports/2026-11-20-tail-performance-retest.md)，
其中生产局部编辑、压缩中心线与历史大量分段夹具分别统计。

帧内停／动轨迹已改为直接区间表示：1／2 区间内联，更多区间使用连续数组，
不再维护轨迹树。4096／8192 个独立段的配对性能及新筛出的 >10ms 帧见
[取消轨迹树后的复测](docs/reports/2026-11-21-direct-trajectory-performance.md)。

中心线初始化调用 `rebuild_centerlines`；实时编辑调用
`apply_centerline_delta`，不推进时间；`step_centerline(Some(delta), fault)`
将编辑和运动一起执行，空闲帧使用 `step_centerline(None, None)`。修改过程中失败会返回原始错误并停止该实例，`failure()` 可读取错误；后续运行返回 `Stopped`，继续游戏需重新创建世界或读取存档。帧和编辑不再保存回滚快照；在修改前拒绝的无效输入仍可纠正后重试。
`CellChange`/`SourceChange` 携带预期旧值；成功返回的变更集提供创建/退休身份。
`line_path` 提供长度、首尾、按秩查询和迭代；数组导出、全量校验与初始化单独计费。
历史 `Edit`/`GridEdit` 的拓扑编辑入口拒绝中心线世界。

固定最小间距、端口度数及来源规模 `U=O(B)` 时，单格编辑为 `O(log B)`，
编辑加一次仿真为 `O(1+m log(B+2))`，其中 m 为段数、B 为带格数。
完整 UI 绘制仍遍历可绘制格/物品，不具有同一上界。复现实测：

```sh
cargo run --release -p conveyor_bench --example centerline_avl_bench > results/centerline-avl.csv
```

核心只依赖标准库、安全 Rust，作为纯库 crate（`0.1.2`）发布，公开接口为
`rust_conveyor::api`（引擎无关的米制运输网络）与 `rust_conveyor::grid_adapter`
（二维四向方格中心线适配层）；CLI 基准套件位于独立 workspace crate `conveyor_bench`，
图形依赖属于独立的前端及共享界面 crate。
将核心演进为可复用包、通用中心线网络与 Godot 接入的
[包化及 ProjectFactory 验证方案](docs/plans/plan-package-integration.md)
首版包接口及 ProjectFactory 功能接入已验证；当前交付、压力结果与限制见
[包化验收](docs/reports/2026-11-23-package-integration-acceptance.md)。
[宿主接口契约](docs/specs/host-api.md)记录当前 metric 网络及 Godot 批量桥接（含加权路径编辑）；
后续 `0.2.0`–`0.4.0` 演进计划（中段插拔、`ItemTag`/分流路由、分段带速、`Send + Sync` 与分岛并行、C ABI / Wasm 与正式发布）见
[0.2.0 – 0.4.0 演进计划](docs/plans/plan-0.2-to-0.4-roadmap.md)；
独立三维消费示例为 `cargo run --example metric_host`。
启动观察器并按
[功能验收步骤](docs/reports/alpha-1.1-functional-acceptance.md)观察接缝、合并、环与汇入：

```sh
cargo run --release -p conveyor_viewer
cargo run --release -p conveyor_viewer_bevy
cargo run --release -p conveyor_viewer_bevy -- --painter
```

界面只有传送带和无限物品源两种建造工具。拖拽建带，从已有带侧面拖出分支，
相邻传送带和物品源自动推导端口、切分和合并段。点击带查看真实压缩队列及 `d_i`，
左侧可开关橙色段头、白色虚线路径、绿色段尾。无限源同时支持供料和无限吸收。
当前 GUI 把格子中心线匹配到真实半格线臂：交汇点没有独立队列，
侧向汇入/分流经过格中心连续运动，采用 **C-1** 的路线间距规则。
点击合并格查看公共输出段，点击分离格查看公共输入段。
**C-2 已因降低运力删除**，界面与核心均只保留 C-1；规则及容量影响见上述使用说明。
点击合并格可调整各方向入口的优先等级：数值越大越优先，同级入口轮流接收，
空入口跳过。三路满带按入口循环接收，默认配置保持每秒 4 件的输出能力。
预设包含长带、简单环、带输入的环、8 字环、满环、少一件的环、2→2、三入一出、
一入三出和空白世界。右键拖拽删除，滚轮缩放，中键或空格拖拽平移。

完整复验与正式实验命令见 [commands.md](docs/reports/commands.md)。
本版 [开发与性能验收报告](docs/reports/2026-11-18-alpha-1.1-development-report.md)
包含65项双模式测试、原生界面验证和1,321万行正式性能证据；
[完整实测表](docs/reports/alpha-1.1-measurements.md)保留所有分位与工作量计数。
alpha-1.0 的 [计划](docs/plans/plan-alpha-1.0.md)、
[开发验收报告](docs/reports/2026-11-17-development-report.md) 和
[尾延迟调查](docs/reports/2026-11-17-tail-latency-investigation.md)保留为历史资料。

Git 保存源码、测试、计划、报告、汇总和尾延迟重测证据。
逐帧原始 CSV 与 `target/` 编译产物保留在本地并由 `.gitignore` 忽略；
新检出环境可按上述复现命令重新生成数据。

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --release
cargo build --workspace --release
mkdir -p results
sh docs/reports/run-alpha11.sh
```

CSV 的父目录须已存在。测速用 release、固定种子 `0x72657374636f6e76`、固定步长 `1/60`。每个 scaling 案例先在独立实例预热 32 帧，再重新建立被测初始状态；瞬态、紧密稳定态和极小空隙分别采样。终端每秒显示帧及分步耗时、I 和 M。

补充验收与诊断入口：

```sh
cargo run --release -- bench --suite alpha11 --frames 10000 --repeats 5 --csv results/alpha11-rings.csv
cargo run --release -- bench --suite alpha11-edits --operations 10000 --followup-frames 120 --repeats 5 --csv results/alpha11-topology.csv
cargo run --release -p conveyor_viewer -- --smoke
```

完整脚本额外输出 `results/alpha11-diagnostics.csv.alloc.csv`：AVL 堆节点的真实创建/析构次数、请求字节数及存活/峰值数，包含提交清理和整实例析构。该统计采用安全 Rust、按线程启用，不是全进程分配器跟踪；标准库集合、叶子数组的内部分配及独立拓扑链接节点不在 AVL 节点字节数范围，进程内存另看 `time -l` 的 RSS。正常测速不开启分配诊断。兼容命令名 `rollback` 现输出 `failure_stop`：每次以独立世界注入预期错误，检查停止状态；不再恢复后重试。[本版汇总脚本](docs/reports/alpha11_summarize.py)给出前120帧/后续窗口的 p50/p95/p99/最大值及完整性检查，跳过文件末尾 `#` 行。

`scaling` 默认每组 10,000 帧、5 次重复，覆盖 N=10³…10⁶、M=1/16/256/4096、装载率、空带长度、短队列及空拓扑。`edits` 默认每次重复执行 10,000 次交替切断/连接，每两组编辑交替立即恢复和延后恢复，延后时跟踪 120 帧，最后另跟踪 120 帧。`mixed` 默认每次重复 100,000 帧，包含持续生产、消费器启停和编辑。两者默认各 5 次重复，`--repeats` 可调整。常规测速各重复使用独立 32 帧预热实例后重建目标状态；分配诊断单独运行，不做双实例预热。

`Simulator::step` 依次完成编辑、规划、预约、运动、提交与统计。拓扑不变时复用依赖结构，队列边界变化时更新首个运动候选。事务不保存恢复快照：修改后发生错误会保留原错误并停止实例，后续运行和编辑返回 `Stopped`，需重新创建世界或读取存档。修改前拒绝的非法输入仍可修正后重试。`last_attempt()` 保留失败尝试的耗时和工作量；成功返回后方可读取新句柄、生产结果和位置。`Fault` 支持在编辑、起点、预约、规划、指定段运动、提交和最终检查后注入错误。普通段和汇入格共享递增 `SegmentId(u32)`，物品使用独立 `ItemId(u64)`；固定大小的 `LogicalKey(u128)` 用于与创建顺序无关的调度，比较世界须显式使用相同键。兼容统计字段 `undo_entries`、`undo_restored` 和 `rollback_ns` 恒为零。

`add_segment` 接收从队头开始的距离数组：首项是到出口距离，其余项是前件间距。`locate(ItemId)` 返回所属对象及从入口测量的位置，出口位置可等于段长。`Edit::Cut` 只接受内部整数边界；`Edit::Connect` 合并两个自由端点；`Edit::Junction` 将合并格与后续下游路径归到同一个段。`link` / `Edit::Link` 保留端口边界并允许闭合；连续交接按实际安全到达时刻执行，只运动剩余帧时间。`Edit::Unlink` 断开出口，`Edit::Output` 在整帧事务中控制消费器；`set_input`/`set_output` 仍可用于初始化或帧外设备控制。

热路径通过固定容量 64 的循环叶子及 AVL 树维护距离、多余空隙和延迟覆盖。连接只重排接缝至多四叶、256 件；不会展开全带。位置导出、全量 `validate` 和初始化属于诊断/初始化接口，不在帧热路径调用。初始化按固定小批次提交，避免保存整个初始世界的撤销日志。

CSV 缓冲预分配 8192 条，当前轮记录须取得完整循环时间才可在后续轮输出。`frame_total_ns` 包含模拟与写入记录缓冲，`loop_total_ns` 另含此前完整批次的 CSV 格式化、I/O 和终端刷新；`finalize_ns` 单列时间回填开销。文件末尾 `# final_drain_ns=...` 记录最终排空成本，读取 CSV 时跳过 `#` 行。最终排空发生在所有循环时间完成后，不回填到某个虚构模拟帧。文件写出错误不撤销已成功的模拟状态。

距离及树的距离总和使用双分量补偿；入口空间、前缀和平移保留低位，最终查询返回 `f64`。真实接缝不足仍严格拒绝，不按位置核对容差放行。数值实验范围为段长≤2³⁰、序号≤2⁵³，默认最小间距 0.25；位置核对容差 `max(1e-7,64*ulp(L))`。配置及所有编辑生成对象均要求 `0 < d_min ≤ 最短段长`、`Δ ≤ d_min`、`Δ < 最短段长`。

简单环以实际空隙发布保守起点，再向上游传播；没有启动机会的紧密环允许停止，
不使用满环同步旋转。汇入按安全到达时刻仲裁，同刻按轮流优先权。
中心线合并对已到等待线的入口按优先等级和轮流游标仲裁，已进入节点前邻域的
预约不可抢占；跨节点当帧交接下一预约，保留剩余位移。
不同带速、多线程、复杂设备环的全局公平仍未承诺。
历史 alpha-1.1 的单出口范围不包含分流；本次扩展已实现上述二/三出口规则。
