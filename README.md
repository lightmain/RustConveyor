# RustConveyor

当前里程碑：**alpha-1.0 已完成**（2026-11-18），Git 标签为 `alpha-1.0`。
本版本完成单线程、无环的传送带技术验证及尾延迟调查。
下一版本的单线程连续跨段交接与普通段环路见
[alpha-1.1 版本规划](docs/plans/plan-alpha-1.1.md)（实施中，含追加的 egui/eframe 观察器）。
多线程仍是 [后续设计建议](docs/reports/2026-11-17-continuous-handoff-design.md#8-多线程结构)，不在 alpha-1.1 范围。

无图形、单线程、标准库 Rust 传送带实验。当前算法与帧规则见 [alpha-1.0 计划](docs/plans/plan-alpha-1.0.md)，
完整交付与实验结论见 [开发验收报告](docs/reports/2026-11-17-development-report.md)，
复现命令见 [commands.md](docs/reports/commands.md)。
CSV 输出轮的口径修正及 CPU 竞争下的尖峰重测见
[尾延迟调查](docs/reports/2026-11-17-tail-latency-investigation.md)。

Git 保存源码、测试、计划、报告、汇总和尾延迟重测证据。
逐帧原始 CSV 与 `target/` 编译产物保留在本地并由 `.gitignore` 忽略；
新检出环境可按上述复现命令重新生成数据。

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run --release -- simulate --blocks 1000000 --items 1000000 --segments 1 --frames 10000 --csv results/simulate.csv
cargo run --release -- bench --suite scaling --repeats 5 --csv results/scaling.csv
cargo run --release -- bench --suite edits --operations 10000 --followup-frames 120 --csv results/edits.csv
cargo run --release -- bench --suite mixed --frames 100000 --csv results/mixed.csv
```

CSV 的父目录须已存在。测速用 release、固定种子 `0x72657374636f6e76`、固定步长 `1/60`。每个 scaling 案例先在独立实例预热 32 帧，再重新建立被测初始状态；瞬态、紧密稳定态和极小空隙分别采样。终端每秒显示帧及分步耗时、I 和 M。

补充验收与诊断入口：

```sh
cargo run --release -- bench --suite junction --frames 10000 --repeats 5 --csv results/junction.csv
cargo run --release -- bench --suite rollback --frames 10000 --repeats 5 --csv results/rollback.csv
/usr/bin/time -l target/release/rust_conveyor bench --suite diagnostics --operations 10000 --csv results/diagnostics.csv
python3 results/summarize.py
python3 docs/reports/render_measurements.py
```

诊断运行额外输出 `results/diagnostics.csv.alloc.csv`：AVL 堆节点的真实创建/析构次数、请求字节数及存活/峰值数，包含成功日志释放、错误撤销和整实例析构。该统计采用安全 Rust、按线程启用，不是全进程分配器跟踪；标准库集合、叶子/日志数组的内部分配及独立拓扑链接节点不在 AVL 节点字节数范围，进程内存另看 `time -l` 的 RSS。正常测速不开启分配诊断。`rollback` 中 `Injected` 是预期失败，不增加成功帧号。汇总脚本给出每组 p50/p95/p99/最大值及计时一致性检查，跳过文件末尾 `#` 行。

`scaling` 默认每组 10,000 帧、5 次重复，覆盖 N=10³…10⁶、M=1/16/256/4096、装载率、空带长度、短队列及空拓扑。`edits` 默认每次重复执行 10,000 次交替切断/连接，每两组编辑交替立即恢复和延后恢复，延后时跟踪 120 帧，最后另跟踪 120 帧。`mixed` 默认每次重复 100,000 帧，包含生产、消费启停和编辑。两者默认各 5 次重复，`--repeats` 可调整。常规测速各重复使用独立 32 帧预热实例后重建目标状态；分配诊断单独运行，不做双实例预热。

`Simulator::step` 把编辑、预留、运动、提交与统计放在一个局部撤销事务中。返回错误时，`last_attempt()` 保留失败尝试的耗时和工作量；成功返回后方可读取新句柄、生产结果和位置。`Fault` 支持在编辑后、指定段运动后、提交后和最终检查时注入错误。普通段和汇入格共享递增 `SegmentId(u32)`，物品使用独立 `ItemId(u64)`。

`add_segment` 接收从队头开始的距离数组：首项是到出口距离，其余项是前件间距。`locate(ItemId)` 返回所属对象及从入口测量的位置，出口位置可等于段长。`Edit::Cut` 只接受内部整数边界；`Edit::Connect` 合并两个自由端点；`Edit::Junction` 把一格替换为有两入口的独立节点。`link` 表示保留明确的端口边界，交接遵循预留与延后提交规则。`set_input`/`set_output` 管理生产和消费状态。

热路径通过固定容量 64 的循环叶子及 AVL 树维护距离、多余空隙和延迟覆盖。连接只重排接缝至多四叶、256 件；不会展开全带。位置导出、全量 `validate` 和初始化属于诊断/初始化接口，不在帧热路径调用。初始化按固定小批次提交，避免保存整个初始世界的撤销日志。

CSV 缓冲预分配 8192 条，当前轮记录须取得完整循环时间才可在后续轮输出。`frame_total_ns` 包含模拟与写入记录缓冲，`loop_total_ns` 另含此前完整批次的 CSV 格式化、I/O 和终端刷新；`finalize_ns` 单列时间回填开销。文件末尾 `# final_drain_ns=...` 记录最终排空成本，读取 CSV 时跳过 `#` 行。最终排空发生在所有循环时间完成后，不回填到某个虚构模拟帧。文件写出错误不撤销已成功的模拟状态。

距离及树的距离总和使用双分量补偿；入口空间、前缀和平移保留低位，最终查询返回 `f64`。真实接缝不足仍严格拒绝，不按位置核对容差放行。数值实验范围为段长≤2³⁰、序号≤2⁵³，默认最小间距 0.25；位置核对容差 `max(1e-7,64*ulp(L))`。分流、环路及移除汇入后的简化不在当前范围。`Config` 拒绝非有限参数和超过最小间距的单帧位移。
