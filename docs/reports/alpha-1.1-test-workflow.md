# alpha-1.1 测试执行记录

来源：用户授权实施 `docs/plans/plan-alpha-1.1.md` 全部任务。
技能：bits-unit-test-gen 七步流程；实现修改另按用户明确授权进行。

## 上下文与范围

Step1 已运行 prepare_test.sh，exit 0；TMP_ROOT 为
`/private/tmp/rustconveyor-alpha-1.1`，EXEC_SOURCE 为空。
Step2：LANG=rust；无项目级 AGENTS/CLAUDE 测试约定；标准库测试、
集成文件、英文场景命名、独立 Simulator、无 mock 或第三方测试依赖。
单 crate `rust_conveyor`，edition 2024，rustc 1.98.1。
biz_spec：本地 `docs/plans/plan-alpha-1.1.md` 第 2～8 节。

Step3：scope_type=non_diff，diff_context=null，所有 hunks=[]。
TARGETS（source=explicit，target_type=method，crate=rust_conveyor）：

| file_path | symbol / locator | reason / 对应测试 |
| --- | --- | --- |
| src/simulation.rs | Simulator::step，原 L937 | 整帧事务；flow/edits/loops |
| src/simulation.rs | Simulator::execute，原 L769 | 连续交接与设备；flow/junction |
| src/simulation.rs | Simulator::link，原 L354 | 接缝初态和闭合；flow/edits |
| src/simulation.rs | Simulator::apply_edit，原 L563 | 局部端口和新键；edits |
| src/simulation.rs | Simulator::create_junction，原 L654 | 隔离汇入及事务；junction |
| src/item_queue.rs | ItemQueue::compress，原 L917 | 补偿空隙与批量覆盖；motion/complexity |
| src/item_queue.rs | ItemQueue::prefix_distance，原 L743 | 只读轨迹预测；motion |
| src/item_queue.rs | ItemQueue::subtract_head，原 L780 | 批量应用和补偿；motion |
| src/segment.rs | advance，L6，target_type=function | 固定队头区间与出段；motion |

## Step4 BUG_MAP

以下是相对新版本契约的差距，非追溯否定 alpha-1.0 验收。

| ID | 分类 / 级别 | 责任位置与证据 | 正确结果与验证 |
| --- | --- | --- | --- |
| B1 | Business Gaps / P0 | execute 原 L813～839 帧初二值额度、L877～887 帧末入口 push；合法 -0.01/0.24 初态本帧不能转移 | `[defect-probing]` 本帧新腾空间可用，到达目标后只移动剩余 dt；两个 flow 数值测试 |
| B2 | Business Gaps / P1 | execute 原 L817～825 按 priority 的 or_else 先选来源，不比较时刻；0.012/0.005 正常输入选错来源 | `[defect-probing]` 较早安全到达优先，同时才轮流；junction 时序测试 |
| B3 | Boundary Errors / P1 | link 原 L354～379 仅校验占用/查环，没有路径最小间距；0/0.24 被接受 | `[defect-probing]` 非法连续初态明确拒绝且不修改端口；flow 原子拒绝测试 |

候选过滤：check_cycle 与 replace_links 的纯成本问题在本 BUG_MAP 不列为
功能缺陷，仍按实施任务 5 和工作量验收改造；无证据的资源/并发/安全疑点未引入。

## Step5 第 1 轮

Loop-A：新增三项 flow、一个 junction 场景和独立绝对坐标 reference；
常规 motion、撤销、初始化和编辑分支沿用现有测试，后续按任务扩展。
Loop-B：`cargo test -p rust_conveyor --test flow` exit 101，12 个历史测试通过，
3 个新增测试按预期失败；错误分别为仍在来源段、目标位置为零、非法链接返回 Ok。
`cargo test -p rust_conveyor --test junction earlier_safe_arrival_wins_before_round_robin_priority`
exit 101，新增测试按预期失败，较早来源仍在来源段。
失败类型均为 new-test-failed，无编译或基础设施失败。
Loop-C：四个失败稳定对应 B1～B3；保留正确行为断言。
Loop-D：本轮收敛为“部分失败，但这些失败已实锤契约差距”，
B1、B2、B3 status=confirmed。新增 4 个用例，RED 通过率 0/4；
不把历史通过用例混入新增通过率。下一实施阶段修正业务实现后复验。

Step6：cov_config=null，CHECK_TARGETS=TARGETS，CHECK_COV_MODE=skip。
用户未要求覆盖率阈值，无项目/flux 门禁；按技能跳过覆盖率，
不提供虚构百分比，不返回修改 BUG_MAP。
Step7：`utree flush --repo-path <workspace>` exit 0，generation_duration_min=4.1。
范围、缺陷分析、生成用例、
验证结果分别见上文；整个 alpha-1.1 最终回归结果将在正式报告补充。

## 连续规划实施复验

已经加入补偿空隙摘要、只读边界预测、持久化停走 AVL 轨迹、
下游定稿通知上游、原有队列批量应用和剩余时间交接。
拓扑闭合尚未对外启用；逻辑键和环验收是下一阶段。

测试初态复核发现两处需要校正：

- 十进制数值例的 `0.01 + (1−0.76)` 在二进制补偿下略小于 0.25；
  用 `0.25−(1−0.76)` 构造合法源距离。预期值容差仍为 1e-12，
  没有用容差放行真实接缝不足。
- 汇入来源原本在节点编辑帧前创建，编辑帧已经把两件压到各自出口，
  因此那次失败不能证明“先到优先”。改为编辑帧后创建来源。

以 `git archive beb19ae` 提取不变的旧源码到被忽略的
`target/alpha-1.1-red-proof`，仅校正这两处测试 fixture：
`cargo test -p rust_conveyor --test junction earlier_safe_arrival_wins_before_round_robin_priority`
exit 101，较早来源未接收；`cargo test -p rust_conveyor --test flow
continuous_handoff_uses_space_released_during_frame` exit 101，物品仍在来源。
这两次是正确初态下的 RED 证据，不依赖此前有误的 fixture。

新源码 `cargo test -p rust_conveyor` 在扩展边界测试前 41 项全通过；
扩展后 `cargo test -p rust_conveyor --test flow --test junction --test complexity`
28 项全通过（19+6+3）。边界覆盖帧中停止、空目标的再下游、
Δ=d_min 双端点、段长配置和低位入口距离。
长链规模 10/100/1,000/10,000 段，验证每段定稿一次、无保守起点预测、
每关系一次通知、轨迹节点/查询计数均低于 40 倍段数、查询深度小于 32。
`cargo fmt -p rust_conveyor` 与 `cargo clippy -p rust_conveyor --all-targets -- -D warnings`
均 exit 0。

这些是阶段证据，未代替最终 release 矩阵、环测试和 GUI 验收。

## 最终源码复验

最新源码已经从头运行工作区fmt、所有目标clippy、debug/release测试及release构建，
记录见 [alpha-1.1-verification-final.log](alpha-1.1-verification-final.log)。
65项测试分别在debug和release通过，共130次，没有失败或忽略。
新增环、时序汇入、逻辑键、拓扑/消费器事务、深AVL访问和轨迹清理均在其中。
完整测试目标数量与解释见 [开发验收报告](2026-11-18-alpha-1.1-development-report.md)。
报告另汇总原生图形回归与正式性能证据，阶段通过率不再作为版本最终通过率。
