# alpha-1.1 执行进度

用户已授权全部核心与 GUI 实施、Git 阶段提交、正式性能实验和报告。
以 [版本计划](plan-alpha-1.1.md) 为验收契约；此处仅记录执行状态。

- [x] GUI 追加到原计划末尾，规划提交 dfe0700。
- [x] bits-unit-test-gen Step1 准备。
- [x] Step2 Rust 和全局上下文。
- [x] Step3 范围与 TARGETS。
- [x] Step4 缺陷分析与 BUG_MAP。
- [x] Step5 生成、验证、修复；RED 提交 beb19ae，校正初态后旧源码再次确认。
- [x] Step6 覆盖率按无门禁规则跳过。
- [x] Step7 报告与 utree flush（exit 0）。
- [x] 连续接缝基本规划、AVL 补偿预测/应用与基础时序汇入。
- [x] 扩展随机整数拆段等价、停止/恢复、时序门控、逐件区间环参考和撤销覆盖。
- [x] 固定 LogicalKey、显式初始化/编辑键、固定邻居编辑、允许环闭合。
- [x] 单内部/微小/分散空隙环、紧密停止、设备满环、确定性和长期顺序。
- [x] W/P、只读树/叶/物品、轨迹创建/释放字节、scratch容量及固定邻居计数，CSV追加。
- [x] alpha11 / alpha11-edits 基准：长链/环、单内部/分散微隙、紧密/空/设备满环、千至百万物品；独立预热重建及120帧编辑跟踪。
- [x] 片段上界独立审查，实际树成本直接求和并保留P的安全对数上界。
- [x] 正式性能矩阵与数据完整性校验：8套、13,210,600行、164分组，所有非预期错误为零。
- [x] egui/eframe 独立观察器、控制/九种预置/编辑/稳定ID跟踪、原生输入与GL截图验证。
- [x] 完整检查、独立审查、性能实验、报告与功能验收说明。
- [x] 最终 Git 文档/证据提交，随该提交创建 alpha-1.1 完成标签。

alpha-1.1全部任务完成；保留 alpha-1.0 历史数据。

环/编辑阶段新增证据：

- 旧按句柄起点排序在正反创建 7 段环中实际失败；现按实际正向运动机会时刻、固定
  LogicalKey 仲裁，正反创建长期一致。默认键仅供兼容，比较世界须显式提供键。
- 两段、8 段、32 段环仅有一个内部 `1/128 < Δ` 空隙，所有初始接缝间距恰为
  d_min；1200 帧检查每件正位移、环间距与守恒，避免接缝处搬迁伪进展。
- `tests/support/reference.rs` 新增逐件、平坦停走区间保守环参考，正反创建各1000帧；
  不使用最大同步旋转或固定小子步。
- 8,192 段环每帧每对象一次定稿，起点预测/通知/队列出入有界，轨迹深度小于32。
- AfterSeed/AfterReservation/AfterPlan 新故障点保存失败工作计数；
  显式编辑键冲突、最后两段合并及非法接缝均原子拒绝。
- 已定稿来源进入汇入节点只改变归属；保留原头轨迹，以初始第二件轨迹作为应用锚点。
  汇入安全时刻并列、帧末到达与生产竞争以及未选近接缝队头的隔离均有测试。

计数与观察接口阶段：

- 新增 Edit::Link / Unlink，保留段边界并参加整帧撤销；1026对象中两端改接
  固定访问2个邻居。初始化 link 仍可用。
- 默认关闭的 capture_diagnostics 开关记录定稿顺序/起点与真实交接时刻；
  CLI不做位置导出，不捕获这些诊断记录。
- 去掉每帧句柄数组按键排序，直接迭代有序逻辑键注册表；保守起点时刻排序保留。
- CSV保持历史40列顺序，追加19列；统计包括预测总数、seed、通知/出入队/定稿、
  预约、轨迹节点/结构访问/深度/释放/请求字节、已知scratch数组容量、
  只读队列节点/叶/物品及拓扑邻居。scratch不包含std集合内部分配。
- cargo fmt/clippy全部目标、metrics/loops/complexity测试及两个新suite smoke已通过。

观察器与审查阶段：

- workspace default-members仅根包；viewer独立依赖eframe/egui0.33.3，
  核心仍仅std。几何以模拟距离为单位，一致缩放；cut/join/J更新布局。
- 九个小场景160帧model smoke通过；原生窗口的Step/Run/Pause/Reset、
  merge/cut/link/unlink/self拒绝/切环重连/J编辑回归通过，截图在
  docs/reports/alpha-1.1-gui。自动回归直接设置场景/对象选择，
  按钮使用本次widget矩形的egui鼠标输入，截图来自GL视口。
- macOS Computer Use缺辅助功能权限；没有声称完成人工桌面点击。
  使用原生egui回归闭合验证，并提供用户人工验收表。
- 原生回归发现并修正主题跟随导致白底白字，以及egui多pass重绘重复副作用；
  现在强制Dark、每native frame单pass。保留失败log及复验log。
- 独立核心审查发现编辑短段绕过前提、producer/upstream同刻比较bool偏离轮流；
  两项真实RED已留档，统一insert长度检查及仅时间+priority仲裁修复后GREEN。
- 上界独立审查：事件W线性；P安全上界O((S+K)log(S+K+2))；
  对物品/对象/轨迹树成本直接求和可归约计划logN目标，避免重复乘log。
- 观察器独立复核后新增Edit::Output，消费器启停也纳入整帧；
  故障覆盖端口更改后的运动/消费恢复。等待按物理路径位置判断，
  初始化未知观察状态不误标等待；失败尝试诊断不伪装成功事件。
  smoke补原ID逐件定位与单段控制世界对照，原生UI补消费器checkbox。
- 第一轮完整工作区检查在追加GUI审查修复时主动终止；
  原log保留。最终源码从头复验输出到alpha-1.1-verification-final.log，
  最终release native/model验证使用独立final日志。
- 最终工作区fmt/clippy/build全部通过；65项测试debug/release各通过一次。
  release model与原生UI回归exit0，包括消费器事务、原ID定位、全部九预置及编辑；
  这轮源码复验先于正式性能，不以阶段检查替代最终矩阵。

最终性能与交付：

- sh docs/reports/run-alpha11.sh八套顺序运行并汇总，exit0；
  普通10,000帧×5，mixed100,000帧×5，两类编辑10,000次×5。
- 13,210,600行、164分组、401,429次预期Injected；非预期失败、
  计时/存储/规划/清理/守恒错误均0，numerical_repairs最大0。
- 统计独立复核修复累计produced/consumed/transferred误作增量；
  修正后使用同一真实CSV逐行差分并验证，topology followup按四类编辑分别汇总。
- 百万物品单段停止frame p99 3.041µs；8,192段微隙环later p99 14.866ms；
  全矩阵最大loop41.145ms，保留完整输出尾部成本。节点最终存活0，最大RSS134.953MiB。
- 源码/二进制身份、9份原始数据SHA、完整摘要和逐项人工验收均已生成。
  [最终报告](../reports/2026-11-18-alpha-1.1-development-report.md)与
  [功能验收](../reports/alpha-1.1-functional-acceptance.md)为交付入口。
