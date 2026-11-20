# Debug Session: long-ring-planning

- Status: [DIAGNOSED]
- progress_status: analysis_complete
- Scope: 分析直接区间表示后的长环剩余超限帧，定位规划耗时瓶颈；当前用户请求为分析，优化对照若需要则在隔离副本中实验。
- PROJECT_ROOT: /Users/bytedance/home/Develop/PlayGround/RustConveyor
- DEBUG_EVIDENCE_DIR: /tmp/rust-conveyor-long-ring-planning
- Planned HTTP log: /tmp/rust-conveyor-long-ring-planning/trae-debug-log-long-ring-planning.ndjson
- Planned env: /tmp/rust-conveyor-long-ring-planning/long-ring-planning.env
- Existing local structured sink: src/metrics.rs Recorder CSV.
- Evidence transport: 一次有界检查成功，HTTP health=ok、bootstrap POST=ok；PID 84535。后续汇总 POST 遇到 ConnectionRefused，服务未持续存活；不再启动尝试，降级到已有 Recorder 缓冲 CSV，sessionId/runId/hypothesisId/location/msg/data 保存在证据上下文元数据。实际计时数据均已完整保存在 CSV，不依赖 HTTP。

## Problem and reproduction

直接表示复测的 `results/trajectory-direct-2026-11-21/long_ring-direct.csv` 共 10000 帧。
筛选 `frame_total_ns > 10000000` 得到 1192 帧，其中 1188 帧规划阶段是六个核心阶段中耗时最大的阶段，792 帧 K=0。
全部帧预测计数固定为 16383、初始预测固定为 8192、保守起点固定为 1；不能把计数固定直接当作耗时固定。

夹具为 8192 个独立普通段、每段长 1、32768 件、微间隙环。
`examples/trajectory_leaf_retest.rs` 的 `long_ring` 参数可回放相同的 10000 个输入，独立预热 32 帧后重建。
保持旧原始数据与原超限帧选择，新增回放的超限帧单独筛选，不能用探针耗时替代旧计时。

## Hypotheses

| ID | Hypothesis | Likelihood | Effort | Falsifiable signal | Status |
| --- | --- | --- | --- | --- | --- |
| A | 两轮段预测与最终前沿传播占用规划主体时间 | High | Low | 初始预测扫描和最终 drain 的累计时间占比最高；16383 次预测分别约为 8192 与 8191 | CONFIRMED |
| B | 段 ID 的有序表定位、segment_view 与队列边界读取是预测和传播内的重要成本 | High | Medium | 缓存视图降低规划均值28.33%、CPU29.96%，保持全部非计时字段与导出状态一致 | CONFIRMED for view reuse；纯BTreeMap/复制/队列子项未独立分解 |
| C | 每帧规划数组创建／复制／释放是主要瓶颈 | Medium | Low | 初始化5.91%、结果构造1.20%、清理0.48%，明显不是主体 | REJECTED |
| D | 最高孤立峰值主要来自调度／机器负载波动，而非增加了确定性规划工作 | Medium | Medium | 原6峰不稳定；新12个规划超10ms帧CPU均<10ms，墙钟-CPU差1.394–6.243ms | CONFIRMED for replay；原峰具体系统原因INCONCLUSIVE |

## Execution plan

1. 对原 10000 帧和原 1192 个超限帧分别分析规划时间分位、直方区间、K 分类、时间序列与阶段占比。
2. 保存当前干净计时二进制和源码身份。
3. 首次修改仅加入可关闭的探针，沿用现有 Recorder；先粗分初始化、初始 drain、初始预测、排序、种子传播、兜底、结果构造／剩余析构。
4. 使用 release 串行回放同一夹具；检查所有未改变含义的工作量字段与原数据相等。
5. 根据粗分证据再针对主要阶段做少量细分或采样；区分确定性成本与偶发峰值，量化探针扰动。
6. 如需验证优化方向，使用隔离副本和相同输入做对照；当前诊断不自动把实验优化提交到生产实现。
7. 交付报告、原始／汇总数据、源码／二进制 SHA、假设证据状态与限制；退出时移除临时探针／停止服务器，保留用户要求的分析证据。

## Evidence gate

- Evidence sources: 原长环CSV；coarse/control1/cpu/detail/control2/cached共6次10000帧回放；analysis.json；cpu-evidence.json；cache-experiment.json；state-comparison.json；源码/二进制SHA与variant source snapshots。
- progress_status: analysis_complete
- A: CONFIRMED（coarse 10000 帧：初始预测 42.95%、前沿传播 40.62%；固定原1192集合为42.42%与41.66%）
- B: CONFIRMED（缓存规划均值5.123→3.672ms，净减少1.451ms／28.33%；新增1.5MiB数组及0.313ms初始化成本已计入。纯查表/复制/局部性子比例未单独测量）
- C: REJECTED（初始化5.91%，结果构造1.20%、清理0.48%，不是主体；排序近零）
- D: CONFIRMED for replay（cpu回放12个规划超10ms帧均线程CPU<10ms；规划器墙钟-CPU差1.394–6.243ms，均值3.385ms。原6峰CPU未同步测量，具体调度/等待根因保持INCONCLUSIVE）

原6个规划超10ms attempt 在 coarse/control1 两次回放均回到5.27–6.13ms，非固定输入位置的必然峰值。原生 sample 因 macOS 不能检查进程（exit255，提示sudo）失败；不提升权限，改用函数级探针与线程CPU时间。coarse / control1 与原输入全部10000行、全部非计时CSV列一致，sim.validate通过。

detail 10000帧：permit均值1.490ms，源视图+segment预测2.502ms，finalize0.522ms；细探针比cpu粗分增加0.903ms（16.35%），不能使用7068个探针整帧超限数评价生产性能。cpu/detail每帧seed_candidates均为1。针对B进行只读段视图缓存隔离对照；保持所有8192独立段与两轮预测，增加11个f64位模式/归属导出检查点。

## Completion and cleanup

- 六次回放各10000行、全部52个原非计时列逐行一致；sim.validate全部通过。
- 缓存和对照11个检查点360448条记录逐行一致，归属/位置f64位模式一致，SHA256均为fba4aaf1a3ec2f1377455a85ae080429513d5dd7259aaae6c6e61696aea51b1f。
- 临时phase/detail/CPU探针、视图缓存和导出检查点全部撤回；三个改动源码文件SHA与诊断前完全一致，详见cleanup.json。没有存活的匹配debug server。
- 用户授权范围为诊断；已完成分析与隔离验证，没有实施生产算法优化。
- Durable report: docs/reports/2026-11-21-long-ring-planning.md；证据目录docs/reports/long-ring-planning-2026-11-21。
- progress_status: analysis_complete
