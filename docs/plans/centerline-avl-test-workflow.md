# 中心线 AVL 测试执行记录

基线：`b114288`。语言：Rust。范围：获准实施方案涉及的树、中心线编辑、前端发布与诊断。

- [x] Step1 测试准备
- [x] Step2 加载语言知识与全局上下文
- [x] Step3 确定生成范围（S1；后续阶段按实际 diff 扩展记录）
- [x] Step4 分析缺陷（S1；后续阶段生成前再次分析）
- [x] Step5 生成、验证、修复
- [x] Step6 覆盖率统计与补充（按前提跳过）
- [x] Step7 输出报告

实施按 S0–S7 推进；测试新增前完成 Step1–Step4，并记录 TARGETS 和 BUG_MAP。最终附命令、验证结果和覆盖率口径。

Step1：`prepare_test.sh` 成功，`BITS_TMP_ROOT=/var/folders/vl/ndmhv1d53f3fwz1g2j4mdgyc0000gn/T/tmp.pJClr95MSl`，`EXEC_SOURCE` 为空；日志 `/tmp/centerline-avl-test-prepare.log`。

Step2：workspace 包 `rust_conveyor`（根目录）、`conveyor_viewer`（viewer）；无项目级单测约定文件，无不可控外部依赖，无 mock。已有测试采用 `#[test]` 和直接断言，队列内部接缝测试读取补偿位。业务依据为获准的中心线重构方案，尤其第 4、6、11、15 节；不扩展到无关模块。

S1 TARGETS（scope_type=diff）：

| file_path | target_type | symbol | locator/source | reason |
| --- | --- | --- | --- | --- |
| src/avl_rope.rs | function | join, split, remove_first | 函数签名；untracked | 提取原 AVL 结构算法 |
| src/item_queue.rs | method | ItemStructure::children/replace/split_leaf | impl Structure；diff_hunk | 策略下推和叶搬运保持 |
| src/item_queue.rs | function | seam_tests::exact_four_leaf_window_preserves_outside_nodes_and_compensation 对应 ItemQueue::join | 既有接缝回归；test_entry | 共享节点字段迁移导致既有测试须更新 |
| src/distance.rs | file | Distance 运算 | impl Distance；untracked | 完全迁移原补偿运算 |

diff_context：`src/item_queue.rs` 和 `src/lib.rs` 的 unstaged diff；`src/avl_rope.rs`、`src/distance.rs` 为 untracked，无伪造 hunk。完整映射依据实际读取的函数与调用方。

S1 BUG_MAP：`[]`。候选过滤：split 未清父链疑点由 `make_head` 在返回前处理；remove_first 对非空叶删除疑点由唯一调用方 pop 的空首叶前提排除；补偿运算迁移与旧实现逐式一致。没有以覆盖缺口或性能目标反向宣称功能缺陷。

Step5 S1 第 1 轮：只迁移既有内部接缝测试的节点字段名，保留位级补偿、外侧节点身份与窗口上限断言；生成后以核心 crate 验证。

S1 验证：

- `cargo test -p rust_conveyor --lib --test queue --test edits --test centerline`：退出 0，33 项通过；首次编译报告一个未使用导入，已在实现提取中移除。
- 共享索引、撤销及固定接缝窗口提取完成后，`cargo test -p rust_conveyor`：退出 0，119 项通过，无警告；日志 `/tmp/centerline-avl-s1-core-tests.log`。
- `cargo test -p conveyor_viewer`：退出 0，16 项通过；日志 `/tmp/centerline-avl-s1-viewer-tests.log`。
- `cargo clippy -p rust_conveyor --all-targets -- -D warnings`：退出 0；日志 `/tmp/centerline-avl-s1-clippy.log`。
- `cargo fmt --all --check`、`git diff --check`：退出 0。

Loop-B/Loop-C/Loop-D：all-pass，无测试失败，无断言弱化。S1 没有新增测试入口，更新一项既有接缝回归的私有字段名；原队列、百万物品 lazy/rollback、反复切合及物理补偿用例继续有效。Step5 对完整重构仍进行中，Step6/Step7 在最终测试完成后执行。Rust 版本 `1.98.1`；无单独工具链文件、异步 runtime、测试依赖或 feature flags。

S2 Step3：scope_type=diff；diff_context.files=[{file_path:src/line_path.rs,status:untracked,mode:untracked,hunks:[]}]。仅新增几何封装进入本轮测试范围；lib 导出和计量入口不单独生成用例。

S2 TARGETS（所有 source=untracked、hunks=[]，locator 为实际方法签名）：

| file_path | target_type | symbol | reason |
| --- | --- | --- | --- |
| src/line_path.rs | method | LinePath::build/arm_at/iter | 初始化、摘要、秩查询和线性遍历 |
| src/line_path.rs | method | LinePath::split_at/join | 共享内核接入、半格顺序与四叶窗口 |
| src/line_path.rs | method | ArmIndex::locate | 稳定身份在旋转和重新归属后仍有效 |
| src/line_path.rs | method | LinePath::retire、GeometryJournal::rollback/commit | 删除索引与事务恢复 |

S2 Step4 BUG_MAP=[]。已读新增实现与共享内核：split 未绑定归属由返回根清 parent/owner、调用方 bind_owner 契约排除；短叶可能成为内部叶由 split 仅产生边界短叶、join 固定四叶重排排除；失败输入提前检查身份、长度与连续性，未写树。此轮用数组 oracle 检查可观察顺序和身份，以规模计数检查共享窗口上界。

S2 Step5 Loop-A：生成几何树随机切合、回滚/删除、非法输入与规模用例；验证命令 `cargo test -p rust_conveyor --test line_path`。

S2 Loop-B/C/D：`cargo test -p rust_conveyor --lib --test line_path` 退出0，核心内部4项及几何集成4项通过；日志 `/tmp/centerline-avl-s2-tests.log`。新增测试5项，包含400次随机切合与1024/16384/262144臂规模。唯一编译 warning 为尚未接入对象的内部 snapshot，随S3接入消除。

S3 Step3：diff范围，TARGETS={src/simulation.rs:SegmentGeometry、Object::metric_length/snapshot/legacy_path/locate_cell/grid_location，src/centerline.rs:Simulator::rebuild_centerlines/line_path/grid_point/validate_centerlines，src/grid.rs:Grid稳定索引字段，src/branch_plan.rs与src/motion_plan.rs:中心线领域模式调用}；source=diff_hunk，locator=对应impl/方法签名，真实变更为本工作区unstaged。既有 tests/centerline、edits、grid、junction、three_ports 与 viewer/ui_verify 用例只迁移已删除的切片索引/length字段语法，不改变断言。

S3 Step4 BUG_MAP=[]。旧双几何字段被枚举替换，抽象/旧格 API 与中心线不能交叉持有；初始化每棵几何树绑定根owner；selected只存ArmId并实时求秩。规划器涉及整数长度的历史分支改用metric_length，既有中心线C-1分支仍保持原算法。S3 Step5 Loop-A：迁移回归入口；命令 `cargo test -p rust_conveyor` 及 `cargo test -p conveyor_viewer`。

S3 Loop-B 第1轮为编译失败（业务字段迁移漏掉 `src/scenarios.rs:down.length`）；补齐调用 `length()`，保留原断言。第2轮 `cargo test -p rust_conveyor` 全通过；`cargo test -p conveyor_viewer` 16项全通过；`cargo clippy -p rust_conveyor --all-targets -- -D warnings` 退出0。S2 snapshot warning已由对象事务快照接入消除。Loop-C/D all-pass，未删测试或弱化断言。原测试语法迁移只涉及 `length -> length()` 和切片首元素到 `first()`；保留既有行为断言。日志 `/tmp/centerline-avl-s3-core-tests.log`、`/tmp/centerline-avl-s3-viewer-tests.log`、`/tmp/centerline-avl-s3-clippy.log`。

S4 Step3 TARGETS（实际新增文件/unstaged diff，locator=方法签名）：`centerline_edit.rs:cut_line/join_line/edit_centerlines/update_edit_stats/project_junction`、`simulation.rs:run_transaction/apply_centerline_delta/step_centerline`、`item_queue.rs:boundary_ordinal`。Step4 BUG_MAP=[]；新算法先隔离全部旧臂再删除，原出口不切分；补偿下降核对常数边界；闭环合并前检查固定双向槽；旧根由事务保活，树与映射都未提前提交。Step5 Loop-A：新增物理位置、旧出口删除、稳定身份、独立/组合回滚、暂停统计、闭环和工作量回归。编译准备发现 E0502（junction 状态同步持有整个 self 借用）；改为独立 objects 字段借用，不改变行为。

S4 Loop-B 第1轮：6项中5项通过，旧出口用例的第二件物品放在前一格 progress=1.0，依据既有内部边界归属也进入被删格，实际 removed=2。该第二件原意为保留参考，修正输入为 progress=0.75；保持 removed=1 及失效断言。其余位置、事务、身份和 26 万格计数测试通过。日志 `/tmp/centerline-avl-s4-tests.log`。

S4 Loop-B 第2轮：`cargo test -p rust_conveyor` 退出 0，新增6项及全部旧核心回归通过；日志 `/tmp/centerline-avl-s4-core-tests.log`。Loop-C/D 本轮 all-pass，无业务断言弱化。阶段仍进行中：完整故障覆盖、交汇/环、批量和最终计数待补。

S5 Step3：scope_type=diff；diff_context.files 为 `viewer/src/model.rs` 和 `viewer/src/diagnostics.rs`（M、unstaged），定位以实际方法签名和对应 diff 为准。

| file_path | target_type | symbol / locator | source | reason |
| --- | --- | --- | --- | --- |
| viewer/src/model.rs | function | draw_patch、derive_cell | diff_hunk | 手势只读取路径格，两阶段邻域推导 |
| viewer/src/model.rs | method | Model::apply_patch_inner、capture_failure | diff_hunk | 原子发布、邻域计数、失败只冻结日志位置 |
| viewer/src/diagnostics.rs | method | Recorder::step | diff_hunk | 固定节点追加与连续空闲帧压缩 |
| viewer/src/diagnostics.rs | method | Snapshot::failure、replay、replay_operations、resume | diff_hunk | 显式故障重建、schema3严格回放与schema2操作回放 |

S5 Step4 BUG_MAP=[]。候选过滤：清理导致二阶邻居输入改变的疑点由先扩大 patch 再推导邻域处理；失败状态漂移由冻结 operation_count 且失败操作独占日志尾节点处理；导出故障时仍读取当前状态由仅重放冻结 prefix 再 State::capture 处理。核心和前端成功前分别只改事务/临时 patch，错误时不发布 world/cells。旧 schema2 严格布局比较被显式拒绝，操作重放保留。

S5 Step5 Loop-A：迁移现有前端回归与失败快照断言，新增二阶 branch 清理、远端稳定身份、局部规模计数、长日志和schema2兼容验证。验证命令 `cargo test -p conveyor_viewer`，保留完整日志。

S5 Loop-B 第1轮编译失败 E0061：遗漏核心 `fault` 参数；补 `None`。第2轮前端20项全部通过（新增4项）；日志 `/tmp/centerline-avl-s5-viewer-tests-round2.log`。Loop-C/D all-pass，无断言弱化。补上模型 prepare/core/publish/total 和 UI 手势/运动/绘制/update 计时，完整快照显式导出结构化稳定臂、方向化J状态和保护接缝。

S4 强化 Step3：补充 TARGETS={src/centerline_edit.rs:write_guard/guard_neighbors/validate_compression、src/centerline.rs:initialize_guards接入、src/simulation.rs:run_transaction地图日志计数}，source=diff_hunk/untracked，定位为上述方法签名。Step4 BUG_MAP=[]；保护接缝用双向端点ArmId索引，消失臂在删除前移除guard，透明候选合并时同步撤销guard；完整validate独立检查压缩不变量与guard必要性。S4/S5下一轮验证核心与前端，并补环保护创建/清理/回滚断言。

S4 强化 Loop-B：核心完整测试和前端20项均通过guard压缩校验（`/tmp/centerline-avl-s4-guards-core-tests.log`、`/tmp/centerline-avl-s5-guards-viewer-tests.log`）。新增strict矩阵第1轮8/9通过；AfterSeed只对循环组件生效，直线没有该阶段。修正fixture增加独立小环，第2轮该矩阵完全通过。随后新竞争用例9/10通过；C-1在规划前锁定J内物品，正确行为不会触发AfterReplacement，因此改为验证AfterReservation及“无替换、一次预约”的明确断言，保留旧抽象分支的AfterReplacement回归。精确及邻接ULP半格归属、800次含亚ULP运动的局部切合、100次开闭环guard创建/释放全部通过。没有把不适用的故障点统计为已触发，没有弱化物理/回滚断言。

S4 强化 Loop-B 第3轮：`cargo test -p rust_conveyor --test centerline_delta` 10项全通过，日志 `/tmp/centerline-avl-s4-strengthened-round3.log`；Loop-C/D all-pass。各故障成功重试与无故障控制实例的统计、物品位置和段ID完全一致。

S7 提前接入：新增不含几何字段的 `segment_view::SegmentView`，两个规划器只从 `Simulator::segment_view` 读取领域数据；中心线与历史抽象/旧格对象的新建入口互相拒绝混用。Model空闲帧也调用 `step_centerline`。后续目标 TARGETS={src/simulation.rs:segment_view/add_generated_with_key、src/centerline_edit.rs:edit_centerlines模式校验}，为新门面增加模式隔离回归；完整规模验收后再完成S7文档及最终验证。

S5/S7门面里程碑：`cargo clippy --workspace --all-targets -- -D warnings` 第1轮发现4处 `&&ItemQueue` 多余引用，移除后第2轮退出0（`/tmp/centerline-avl-s5-facade-clippy-round2.log`）。`cargo test --workspace` 退出0，共154项通过（核心134、viewer20），无warning；日志 `/tmp/centerline-avl-s5-workspace-tests.log`。`cargo fmt --all`、`git diff --check`通过。剩余Step5任务为S6验收矩阵；Step6/7保持未完成。

S6 Step3 TARGETS（diff范围，新增文件按untracked、既有方法按diff_hunk）：`centerline_edit.rs:edit_centerlines/wire_lines/project_junction`、`simulation.rs:add_generated_with_key/step_centerline`、`line_path.rs:split_at/join`。本轮测试以独立Cell→半格图及全量初始化构造为双参考；改变B/I/m/k，核对稳定身份、实际AVL节点释放、J状态和固定切合次数。

S6 Step4 BUG_MAP=[]。独立图不调用生产successor或切合逻辑；实际图由段内部相邻臂和显式对象端口重建，去除存储ID。J状态在切合完成后依据方向和现有物品所有者投影，专项核验有效hold、失效hold和端口重排。Step1–4已完成，Step5 Loop-A生成，Step6/7尚待最终工作区验证。

S6 Loop-B 第1轮编译失败E0614（测试中的值多解引用），修正。第2轮独立图600轮批量差分通过；模式隔离发现真实遗漏：`add_grid_path` 未检查已有中心线，补齐入口拒绝（用户已授权实现修复）。J fixture初始物品在相邻格，离J出口0.6，旧hold是远端候选而不是C-1占用，编辑应失效；改为在J输入半臂progress=0.4的真实有效hold，删除该臂时物品也必须失效。不弱化hold及方向重排断言。

S6 Loop-B 第3轮：`cargo test -p rust_conveyor --test centerline_oracle --test centerline_scale` 6项全通过（`/tmp/centerline-avl-s6-tests-round3.log`），含全部百万格规模，debug规模组70.30s。补充审视旧拓扑入口发现旧Edit::Cut会将中心线转换成抽象对象，统一拒绝中心线世界的历史拓扑编辑，并让step_centerline拒绝抽象/旧格实例。第4轮oracle3项全通过（`/tmp/centerline-avl-s6-oracle-round4.log`）。

S6/S7最终Loop-B/C/D：工作区debug/release均160项通过（核心140、viewer20），无忽略用例；严格clippy第1轮只报测试中的取模写法，第2轮退出0，fmt/diff检查通过。显式模块导入第1轮发现遗漏Transaction与多余导入，补齐并删除多余项，最终检查通过。benchmark编译问题限于计数字段名/format及usize转u64，修正后核心364行、前端70行全部执行成功。完整日志：

- `/tmp/centerline-avl-final-debug-tests.log`
- `/tmp/centerline-avl-final-release-tests.log`
- `/tmp/centerline-avl-final-clippy-round2.log`
- `/tmp/centerline-avl-final-release-build.log`
- `/tmp/centerline-avl-final-viewer-smoke.log`
- `/tmp/centerline-avl-final-native-ui.log`

Step5结论：全部通过，已完成all-pass复核。新增25项（核心21、viewer4），迁移既有用例的访问语法；不删除旧回归，不弱化间距/补偿/物理/身份/撤销断言。测试范围为共享树、几何、中心线delta、模式隔离、前端patch与诊断；缺陷分析在Step4没有认定条目，随后验证发现并修复旧格初始化和历史拓扑编辑两处模式隔离遗漏。

Step6：项目无单测CI覆盖率约定，用户未指定覆盖率卡口，EXEC_SOURCE为空；cov_config=null，CHECK_COV_MODE=skip。按技能前置条件跳过增量覆盖率统计，不用160项通过或规模矩阵伪称覆盖率百分比。

Step7：`utree flush --repo-path <repo>` 已执行退出0，保留原TMP_ROOT/空EXEC_SOURCE，输出 `generation_duration_min=53.2`；日志 `/tmp/centerline-avl-test-flush.log`。正常来源不生成flux/PIPELINE报告，详细测试产物与真实状态记录在本文件。

审查修复补轮Step3：TARGETS={simulation.rs:set_policies、centerline_edit.rs:sync_junction/edit_centerlines状态迁移}，diff_hunk且locator为方法签名。Step4补充BUG_MAP={R2:普通中心线可被策略接口设为Merge，随后sync缺方向unwrap；R3:merge转split后旧hold留在JunctionState}。来源为独立子代理审查并读取当前代码确认；新增测试先在修复前执行证明失败。R1仅为分项计时停止点，已由2/2独立验证，移动停止点后viewer20项和重采样通过，不为计时写镜像测试。Step5补轮进行中，完成后再次记录最终验证与flush。

审查补轮Step5已完成：修复前oracle3/5通过，两个新用例分别证明不符几何的策略实际被允许、已删除预约实际仍保留（`/tmp/centerline-avl-review-core-before.log`）。修复后oracle5/5通过（`/tmp/centerline-avl-review-core-after.log`），包括失败恢复、状态迁移及后续帧。两项缺陷已实锤并修复，2/2独立验证及修补后二次子代理审查完成，无可证未解决新问题。

最终工作区debug/release各162项通过（核心142、viewer20），新增27项（核心23、viewer4），全部新增用例通过。日志 `/tmp/centerline-avl-review-final-debug-tests.log`、`/tmp/centerline-avl-review-final-release-tests.log`。严格clippy、格式/diff、release构建、10预设smoke和原生UI均再次通过，相关日志前缀 `/tmp/centerline-avl-review-final-`。Loop-B/C/D最终all-pass，无断言弱化；失败前证据保留。前端70行CSV已在发布计时修正后重新采样。

Step6仍按相同前提skip，不宣称增量覆盖率。Step7在审查修复补轮后再次执行utree flush，退出0，日志 `/tmp/centerline-avl-test-final-flush.log`，输出generation_duration_min=965.5；这是准备到flush的工具会话历时，包含暂停时间，不作为测试或性能耗时。所有7步已完成，完整测试与审查产物链接见实施报告。
