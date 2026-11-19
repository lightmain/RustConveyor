# 中心线架构边界与帧更新复杂度分析

分析日期：2026-11-19。源码版本：`0247f02f39f7f662d5eedafd07566b7d8a760b58`。本次只分析代码并复用已完成的性能数据，没有修改生产代码，没有开展新的性能实验。

## 1. 分析口径与主要发现

本文使用以下符号，避免将段数与格数混用：

| 符号 | 含义 |
| --- | --- |
| \(m\) | 当前中心线压缩后的存储段数，包括普通接缝、交汇点和闭环所需的段 |
| \(B\) | 传送带格子数 |
| \(I\) | 物品总数 |
| \(a\) | 中心线半格臂数；当前合法格最多四臂，故 \(a\leq4B\) |
| \(k\) | 一次编辑实际处理的格子数 |
| \(r\) | 一次删除实际移除的物品数 |
| \(U\) | 编辑器内来源建筑数，单独计量，避免将它们悄悄算入 \(B\) |

空世界也有固定调用成本，以下对数均使用规模加二的形式。编辑前后段数可能变化，局部编辑目标中的 \(m\) 应取编辑前后及处理中需要处理的段规模上界，不能只取删除完成后的段数。

当前中心线几何和物品队列采用不同存储形式：几何是 `Rc<[LineArm]>` 连续数组，物品是 `ItemQueue` AVL rope。旧方格路径的几何树仍保留在 `Object.path` 中，当前中心线则使用 `Object.lines`。因此，已实现的旧几何局部编辑能力尚未成为中心线编辑的底层能力。[对象字段与长度计算](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L64-L86)

源码静态推导支持当前合法中心线世界的**无编辑仿真帧**在固定间距、固定端口度数和固定额度下归入 \(O(1+m\log(B+2))\)。新建或拆除仍同步发布整个世界，包括几何、索引和保留物品的重建，不能满足单格编辑也受该上界约束的要求。前端绘制另有逐格、逐物品和选中路径扫描，不属于这个仿真帧上界。[仿真入口](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L1662-L1859) [中心线发布](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L118-L383) [绘制循环](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/main.rs#L659-L708)

这三个判断应分别理解：空闲仿真路径有源码上界依据；中心线编辑明确存在规模扫描；整套前端尚无统一的 \(m\log B\) 成本保证。已测场景的耗时不代替渐近复杂度证明。

## 2. 当前实际架构

### 2.1 编辑调用链

一次成功提交的新建或拆除手势执行以下流程：

1. `commit_gesture` 克隆完整 `World`，生成手势路径，在克隆中修改格子。
2. `Model::apply_world_inner` 扫描完整世界，清理悬空分支，重新推导各格的输入输出方向。
3. `Simulator::rebuild_centerlines` 创建新模拟器，重建半格臂、前驱后继、压缩路径、端口连接和位置索引。
4. 扫描旧物品，按保留半格臂恢复物理位置，排序并重新装载全部保留物品。
5. 恢复交汇点游标、优先级与预约，收集统计，执行全量验证，替换旧模拟器。
6. 编辑器清空并重新建立全部显示路径。

[手势提交](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/main.rs#L492-L543) [世界推导与显示路径](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/model.rs#L245-L334) [中心线重建](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L118-L383) [物品装载](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/grid_world.rs#L196-L241)

这条流程保持成功发布的原子性，以及保留格和物品的身份、物理位置；它通过完整构造替代世界实现这些性质。全量重建是当前接入方式的选择，不是 AVL split/join 的要求。即使仅在长直带旁边添加一个独立空格，既有长带仍被重新处理。

每次重建还会为所有压缩路径重新申请 `SegmentId`；保留 `CellId`、`ItemId` 不等于保留所有段句柄。增量架构应明确哪些受影响段句柄失效，避免将全图身份刷新作为正常编辑的必要条件。[段创建](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L219-L245) [保留物品与交汇状态](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L312-L378)

### 2.2 无编辑仿真调用链

`Model::step` 调用 `Simulator::step(None, None)`。仿真器准备中心预约，进行边界规划，批量推进各段队列，提交交接与生产，再读取各段树根摘要汇总统计。中心线世界通过 `motion_plan::plan` 的分派进入 `branch_plan::plan`。[前端仿真入口](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/model.rs#L336-L346) [规划分派](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/motion_plan.rs#L678-L687)

中心线数组在这个流程中只用于查询是否采用中心线语义及段长度，没有逐臂遍历。物品推进读取出口附近的常数个物品和前缀/根摘要，并用懒标记压缩队列间隙，没有展开全部物品。[段预测与推进](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/segment.rs#L35-L167) [摘要统计](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L800-L835)

编辑发布与仿真推进目前是两个调用。性能分析中的核心 `Frame.frame_total_ns` 覆盖 `step`，不包含先前的 `apply_world`。若验收要求“一次用户操作所在帧的更新总成本”，必须把发布成本加回来，不能只引用 `step` 的数据。[核心计时范围](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L1880-L1983)

## 3. 解耦程度与具体缺口

### 3.1 已经存在的可复用边界

`item_queue.rs` 不读取格子、四邻接、半格方向或交汇点策略。它管理物品身份、距离摘要、平衡结构、父链、根归属和撤销日志，提供 `split_at`、`join`、前缀查询与局部修改。这说明树层与中心线物理语义之间存在可行的解耦边界。[AVL 切合](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L1082-L1147) [身份索引](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L171-L235)

但这不是完全通用的 AVL 库：`ItemQueue` 带有 `ItemId`、`SegmentId`、最小间距、头元素语义和间隙压缩。旧几何路径通过 `ItemId(CellId.0)` 和固定单位距离复用该实现。这种复用减少了树算法重复，也将几何身份和物品身份的类型语义混在一起。[旧几何初始化](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L562-L602)

没有必要先完成庞大的通用容器重构才能实现增量中心线。可以先提供类型明确的几何路径封装，复用经过验证的结构操作；如果进一步抽出公共 rope 内核，应把物品间隙行为留在物品队列封装中。

### 3.2 连续数组与绝对位置索引

`Object.lines` 存成连续数组，`line_path` 对外返回完整切片，`grid_point` 通过绝对序号直接取数组元素。数组切合若需要生成独立连续结果，就可能复制整段几何；共享切片可以减轻切断的复制，但任意后续合段仍需要合适的 rope 或等价结构。[中心线查询接口](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L88-L113)

`Grid.arms` 存 `LineArm → (SegmentId, usize)`，`Grid.selected` 存 `CellId → (SegmentId, usize)`。这两个映射中的段号与序号是实体数据。若几何改用 AVL，而索引继续保存这些绝对值，切分后的后半段仍可能需要为全部半格臂改写段号或序号，留下 \(O(B_{\text{受影响段}})\) 成本。[索引字段](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/grid.rs#L230-L237)

需要让坐标索引指向稳定半格身份，再由叶定位与父链求所属根、段和当前秩。切合只维护变化的父链、根归属和固定大小接缝窗口。物品 `Index` 已展示这种模式：身份映射到叶，从叶上行求根归属，再查前缀，不为全部保留物品重写所属段。[物品定位实现](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L196-L233)

原方格设计已经明确要求避免 `(SegmentId, 绝对段内偏移)` 全量重编号；当前中心线数组方案尚未继承这项要求。[既有索引设计](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/docs/plans/plan-grid-logic-extension.md#L279-L298)

### 3.3 中心线尚无局部编辑组合接口

当前 `execute` 在存在中心线半格臂时拒绝旧 `Edit` 和 `GridEdit`，返回 `UnsupportedObject`。旧 `Cut`/`Connect` 的局部编辑逻辑不能直接通过更换前端调用获得中心线支持。[中心线编辑限制](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L1662-L1672)

旧 `Cut` 只接受整数格切点，使用 `u32` 格长度，其几何对象是 `Object.path`；中心线长度由半格臂数量决定，还需要处理汇入、分流和半格边界。旧接口可以贡献树切合与边界头距离变换，不能直接承担新的几何和端口语义。[旧切断与连接实现](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L986-L1190)

需要中心线领域层将一次格变更组合为常数次路径切合、物品切合、局部端口改接、局部身份失效和状态迁移，并放入同一个编辑事务。当前世界发布用“完整构造后替换”保证原子性；局部事务必须把几何与物品的撤销日志、格索引、端口槽、ID 计数和交汇点状态一起提交或撤销。

### 3.4 物理语义与树语义的边界

以下细节需要跨树协调，但不要求 AVL 认识中心线：

| 细节 | 中心线/领域层职责 | 树层职责 |
| --- | --- | --- |
| 半格切点 | 决定切在哪个臂边界，确定两侧长度 | 按秩或长度切分，保持摘要 |
| 切点上的物品 | 定义边界归属，计算物品分界与头距离变换 | 保留物品 ID、精确距离、局部切合 |
| 队列连接 | 判定物理方向与接缝间距是否合法 | 拼接顺序，维护结构与接缝叶 |
| 交汇点状态 | 按物理中心及方向保留优先级、游标、预约 | 不解释端口或路由 |
| 删除 | 决定消失的格、臂、端口与物品 | 使实际删除身份失效并释放节点 |
| 失败恢复 | 协调多对象、多索引的原子性 | 撤销局部结构修改 |

当前物品距离使用带低阶补偿的 `Distance`。编辑不能先导出显示用 `f64`，再按坐标重建队列，否则可能丢失紧密间距中的低阶进度。局部接口应保留补偿精度；这个数值要求可以封装在距离/队列 API 内，并不要求 AVL 知道格子坐标。[距离类型](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L71-L135) [切队列距离变换](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L986-L1003)

中心线重建当前按半格端点恢复交汇点优先级和 `node_hold`。局部编辑仍需保留这些规则，并明确拆除预约物品或改变端口方向时如何清除预约。[交汇点状态恢复](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L329-L373)

### 3.5 模块边界与表示边界

`centerline.rs` 是 `simulation.rs` 的子模块，以 `impl Simulator` 和 `use super::*` 直接操作模拟器内部集合。文件分离提供阅读上的组织，没有形成独立、可替换的中心线组件接口。[模块组织](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L12-L15) [中心线模块入口](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L1-L8)

`branch_plan` 通过 `o.lines.is_some()` 判断是否采用中心线交汇点语义，几何是否用数组与仿真规则的选择发生了联系。未来改几何表示时，应让规划器依赖段长度、端口策略和中心预约等领域查询，而不是依赖是否存在某一种几何容器。规划器需要认识中心交汇语义是合理的；它无需认识 AVL 的旋转、叶块或几何存储类型。[中心线规划分支](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/branch_plan.rs#L180-L202) [交汇后继规划](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/branch_plan.rs#L510-L627)

闭环重建还会把完整环或某些自回接路径分为两个正长度段。局部编辑需要保持规划器所需的这些接缝，不能因为几何成环就扫描整环或任意重新编号；接缝策略属于中心线/拓扑层，树层只负责执行切合。[闭环路径构造](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L185-L217)

## 4. 无编辑仿真帧的上界推导

### 4.1 队列操作

当前配置要求位移 \(\Delta=v\,dt\leq d\)，其中 \(d\) 是最小物品间距。中心线还要求 \(\Delta<0.5\)，每段至少一条半格臂。因此单帧出口窗口是常数：透明接缝最多两个端点事件，交汇路径最多一个交接。`segment::predict` 最多读取这些离开物品以及第一个不离开的物品，再用根摘要得到尾部轨迹。[配置约束](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L34-L48) [中心线约束](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L118-L123) [出口窗口](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/segment.rs#L35-L122)

`compress_node` 用子树剩余间隙摘要跳过已经紧密的区域，整块覆盖能被预算压紧的子树，只有头所在路径和预算耗尽边界需要向下展开。叶容量固定为 64，边界叶扫描属于固定成本；树操作不是逐件传播堵塞。[懒压缩](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L695-L755)

每段执行常数次前缀查询、头距离修改、压缩和 push/pop；身份索引的有序映射访问还含 \(\log(I+2)\) 成本。对象快照共享根和中心线数组，不复制整段物品；日志只保存触及的节点，叶记录复制仍受容量 64 限制。[对象快照](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L112-L130) [节点日志](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L257-L315)

所以物品运动、交接及相应日志处理可给出安全上界 \(O(m\log(I+2))\)。生产入口额度由 API 限制为 64，中心线编辑器设置为 1，也属于固定常数。该估计是安全上界，不表示空段或短队列实际要遍历全世界物品树。[额度限制](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L544-L560) [中心线入口配置](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L248-L260)

### 4.2 段依赖图与候选重试

每段最多三个输入或输出，段连接边数为 \(O(m)\)。规划器每帧重新建立竞争组及其依赖图，使用并查集、强连通分量划分、去重和调度。强连通分量本身线性遍历图；有序容器、组内排序和边排序合计可用 \(O(m\log(m+2))\) 覆盖。这是段级重建，没有逐格重建，不会单独破坏目标，因为 \(m=O(B)\)。[图构造与调度](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/branch_plan.rs#L668-L878) [强连通分量](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/branch_plan.rs#L37-L98)

联合竞争批次可能包含很多段，不能将整个批次视为常数。但每个来源的候选至多三个，`next[local]` 每次提案只增不减；被替换后继续处理尚未尝试的候选，不重新枚举旧候选。因此全部提案、拒绝、替换与排队次数为 \(O(m)\)。交汇后继的重新预测按目标及其固定度数进行，也为 \(O(m)\)，不存在依靠反复全图迭代直到收敛的循环。[候选构造](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/branch_plan.rs#L157-L245) [候选推进](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/branch_plan.rs#L309-L476) [交汇后继](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/branch_plan.rs#L543-L627)

中心预约检查按汇入段和固定入口数查询少量身份或头物品，可由 \(O(m[\log(I+2)+\log(m+2)])\) 覆盖。[预约维护](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L409-L473)

### 4.3 帧内轨迹树

规划器还有独立的 stop/move 轨迹 AVL，这里的深度来自帧内轨迹区间数，不是几何格数或物品数。`follow` 截掉前缀并替换为一个区间，`cap` 截掉后缀并添加一个停止区间，`gated` 添加常数个区间并共享后续轨迹。每次变换沿用一个已有曲线的部分区间，最多增加常数个区间，不把两条任意完整轨迹展开后相乘。[轨迹变换](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/motion_plan.rs#L285-L365)

整帧预测与轨迹变换数量为 \(O(m)\)，故单条曲线区间数的安全上界为 \(O(m)\)，查询与切合深度为 \(O(\log(m+2))\)。持久化路径复制使总新轨迹节点数和对应释放工作可以用 \(O(m\log(m+2))\) 覆盖。被截掉的旧前缀一次释放可能较多，但整帧清理不能超过本帧生成的节点总量；不能在已经计入树访问的成本上再乘一次对数。[轨迹树切合与查询](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/motion_plan.rs#L69-L265)

### 4.4 统计、验证与归约

`collect_stats` 每段读取物品数、距离、间隙、叶块数和高度的根摘要，成本 \(O(m)\)。完整 `validate` 则遍历全部物品、身份与几何；它由 `rebuild_centerlines` 在编辑发布前调用，没有出现在无编辑 `execute` 的每帧路径中。`check_center_spacing` 本身按段及固定端口查询边界，不是逐物品全量扫描。[统计与完整验证](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L800-L900) [间距检查](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L43-L86)

合计得到当前无编辑仿真帧的安全上界：

\[
T_{\mathrm{step}}=O\!\left(1+m[\log(I+2)+\log(m+2)]\right).
\]

固定合法间距 \(d>0\) 时，总中心线长度为 \(a/2\leq2B\)。每段物品数不超过段长度除以 \(d\) 再加一个端点物品，因此 \(I\leq2B/d+m=O(B)\)。又有 \(m\leq a\leq4B\)，所以：

\[
T_{\mathrm{step}}=O(1+m\log(B+2)).
\]

这是针对当前代码及固定配置的静态上界推导，包含运动、边界规划、常规事务和统计；不证明吞吐量最优、所有闭环无死锁或墙钟耗时永远低于 10ms。若将 \(d\) 也作为随规模缩小的输入参数，应保留 \(\log(I+2)\) 或 \(\log(B/d+2)\)，不能无条件归约成仅含 \(B\) 的公式。

## 5. 编辑与前端的实际成本

### 5.1 新建和拆除

当前编辑几何构造至少扫描全部 \(B+U\)，并执行相应规模有序映射操作。保留物品逐个定位、分组、排序，再逐个重新插入 AVL 和身份索引；完整验证进一步逐物品查询。其安全上界可写成：

\[
T_{\mathrm{publish}}=
O\!\left(
(B+U)\log(B+U+2)
+I\log(I+2)
+m\log(m+2)
\right).
\]

[全图推导](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/model.rs#L245-L318) [几何构造](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L125-L312) [保留物品扫描](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/centerline.rs#L312-L328) [装载及排序](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/grid_world.rs#L196-L239)

通常 \(U=O(B)\)、固定间距下 \(I=O(B)\)，该式可用 \(O(B\log(B+2))\) 覆盖。它在少段、长带情况下明显大于 \(m\log B\)。若全部格都是独立段而使 \(m=\Theta(B)\)，两者可能落入同一数量级；这不能证明对所有布局达标。

例如一条很长的直带，\(m\) 为常数。在旁边新增一个独立空格，编辑前后 \(m\) 仍为常数，目标允许对数成本；当前代码却必须读完旧长带，即使没有任何物品，也已经有 \(\Omega(B)\) 工作。这是单格编辑的直接反例，不需要借助大批量编辑或计时尖峰。

既有实测与该路径一致：16,384 格空地图增/删建筑的 p50 约 20.1ms，同规模、16,384 件物品时约 51.8ms。空和有料两组共 1,280 次编辑全部超过 10ms。它们说明当前同步发布成本已在实测规模中出现，不用于证明渐近上界。[既有超限分析与数据](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/docs/reports/2026-11-19-over-10ms-analysis.md#L13-L24)

### 5.2 操作对照

| 操作范围 | 当前情况 | 对 \(O(m\log B)\) 的判断 |
| --- | --- | --- |
| 无编辑 `Simulator::step` | 段级规划、少量边界物品查询、懒运动、根摘要统计 | 固定配置下，源码推导支持 |
| 单格新建 + 当帧仿真 | 全图发布后再执行普通仿真 | 不满足所有布局的统一上界 |
| 单格拆除 + 当帧仿真 | 同样全图发布；并重装保留物品 | 不满足所有布局的统一上界 |
| 一次处理 \(k\) 格 | 当前全图发布，另有输入和实际移除工作 | 未满足增量目标；任意 \(k\) 也必须计入公式 |
| 完整前端绘制 | 扫描格子、导出物品、查询坐标、选中路径查找 | 不受上述仿真上界覆盖 |
| 全量导出/完整验证 | 有意遍历世界或物品 | 按实际输出或验证规模计费 |

完整前端即使跳过屏幕外格子的绘制，也先遍历全部 `World`。物品循环先执行 `export`，再逐件 `grid_point`，不随段数压缩成常数；可由 \(O(I[\log(I+2)+\log(m+2)])\) 覆盖。[格子与物品绘制](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/main.rs#L659-L708) [物品导出](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/simulation.rs#L783-L799)

选中段时，每个可见格还执行所选路径的 `Vec::contains`。若一个 \(B_s\) 格长段全部可见，该项会产生 \(O(B_s^2)\) 成本；即使固定视口使可见格较少，路径查找仍可能扫描长段。因此前端成本不只包含逐格和逐件显示，也包含选中路径的重复线性查找。[选中路径判断](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/viewer/src/main.rs#L659-L678)

这些前端项目不改变“中心线编辑尚未增量化”的判断；若目标涵盖完整 UI 帧，还需要另立可见范围查询和绘制预算。

## 6. 目标成立的编辑边界

### 6.1 单格或有界次数编辑

固定间距和固定格度数下，单格新建/拆除影响常数个半格臂、邻居和端口。几何树、物品树、坐标索引和对象登记的局部操作目标可以写成：

\[
T_{\mathrm{edit,local}}=
O(\log(B+2)+\log(I+2)+\log(m+2)),
\]

加上实际删除物品的身份失效与释放。单格包含的物品数量在固定间距下也是常数，故该项可归约为 \(O(\log(B+2))\)。再加无编辑仿真工作，就能达到 \(O(1+m\log(B+2))\)。这是可行的设计目标，当前中心线代码尚未实现。

实现需要同时满足：几何切合局部化、稳定位置索引、物品切合而非重新装载、固定邻居改接、交汇状态局部迁移、显示模型增量更新，以及统一事务。单独将数组换成树，或只在前端调用一次 `split_at`，都不足以建立整帧保证。

### 6.2 任意批量编辑

若一帧允许新建很长一条 \(k\) 格直带，最终仍只有一个压缩段，仅处理输入和建立格身份就至少需要 \(\Omega(k)\)。因此“不论一帧处理多少格，只按最终段数 \(m\) 计费”的要求不成立，即使树结构完全局部化。

适合的安全目标是：

\[
T_{\mathrm{frame}}=
O\!\left(1+(m+k+r)\log(B+2)\right),
\]

其中树规模取编辑处理期间的上界。固定间距时 \(r=O(k)\)，可进一步写成 \(O(1+(m+k)\log(B+2))\)。单格或有界 \(k\) 才能直接归约到原目标。批量接口可能通过联合处理获得比逐格编辑更小的成本，但输入遍历与实际释放不能消失。

这个下界不为当前全图重建开脱：当前实现即使 \(k=1,r=0\)，也扫描没有发生变化的全部格子和物品。

## 7. 关于 \(\log(B/32)\) 的精确含义

`ItemQueue::CAPACITY` 是 **64**。完整校验要求除首尾叶外的内部叶至少含 `CAPACITY/2 = 32` 个记录，首尾叶允许不足 32。因而一棵含 \(N\) 条记录的正常队列，其叶数处于约 \(N/64\) 到 \(N/32+2\) 之间，AVL 高度属于 \(O(1+\log(N/32+2))\)。实际高度还取决于装载率与平衡形状，不等于精确的 \(\log_2(N/32)\)。[容量](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L7) [叶装载校验](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L1164-L1184)

对旧几何树，\(N\) 是该段格数。对未来逐半格记录的中心线几何树，\(N\) 是该段半格臂数，普通格通常对应两个记录。对当前物品树，\(N\) 是该段物品数，不能直接用 \(B\) 替代。当前中心线几何仍为数组，所以目前没有“中心线几何 AVL 深度约为 \(\log(B/32)\)”这一实现事实。

此外，物品身份索引和段映射的 `BTreeMap` 查询分别含 \(\log(I+2)\)、\(\log(m+2)\)，帧内轨迹树含 \(\log(m+2)\) 上界。这些成本在固定配置下都可以被 \(\log(B+2)\) 覆盖，但不能声称全部对数成本都来自同一棵几何 AVL。

接缝调剂仍然局部：`join` 从两侧各取最多两个叶，总记录数不超过 \(4\times64=256\)，接缝外树结构保留。叶容量固定时，它不随整段格数或物品数增长。[接缝调剂](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/src/item_queue.rs#L1100-L1147)

## 8. 建议落实的接口契约

中心线层负责操作意图、几何与路由规则，并协调几何路径树和物品队列树。底层应提供以下能力，而不承担四邻接推导、交汇点选择或整个世界重建：

| 能力 | 应承诺的性质 |
| --- | --- |
| 按秩/长度切路径 | 对数结构工作；只处理切点附近固定大小叶 |
| 合并两条路径 | 对数结构工作；接缝调剂有固定上限 |
| 稳定身份定位 | 无历史重定向链；局部切合后仍可查询根归属与秩 |
| 路径长度与端点查询 | 根摘要/边界查询；不要求导出完整切片 |
| 物品边界定位与距离变换 | 单次下降或常数次树查询；保留补偿精度 |
| 局部撤销 | 成本与本次触及节点及身份数量相关 |
| 迭代导出/完整验证 | 明确按遍历或输出规模计费 |

原 `line_path -> &[LineArm]` 可作为显示/诊断导出入口保留，但不得成为编辑热路径必须生成的中间结果。高频调用方应改用长度、端点、按秩查询、稳定身份查询和局部变更集。

验收应以长直带且 \(m\) 固定的单格增删为关键反例，记录几何节点访问、接缝记录搬运、索引写入、物品节点访问、对象改接和日志清理，随 \(B\) 增长验证对数结构工作。还应覆盖汇入/分流增减、预约中的拆除、闭环接缝变化、紧密物品的补偿精度和失败撤销。这些是后续实现的验证要求，本次未宣称已经执行或通过。

## 9. 证据范围与复核信息

结论来自调用方、数据结构及被调用操作的交叉核查，源码是实现事实的一手依据；现有计划用于核对原目标，既有性能数据用于核对实际影响。当前中心线 `branch_plan` 的成本推导按其现有循环重新分析，没有将旧 `motion_plan` 的性能报告直接视为中心线证明。本文没有新增形式化证明、运行时插桩或计时实验。

已完成的性能重测与原始数据索引：

- [性能重测报告](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/docs/reports/2026-11-19-performance-retest.md)
- [10ms 超限分析](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/docs/reports/2026-11-19-over-10ms-analysis.md)
- [测量资产清单](file:///Users/bytedance/home/Develop/PlayGround/RustConveyor/docs/reports/performance-retest-2026-11-19/manifest.json)

本次分析时生产文件 SHA-256：

```text
e74a1ffb3e49baaa094299f9907776dd45c2b6ff9f169151fb6205e00fc7457e  src/centerline.rs
e1561d358b04b33fbd0ff72024a2e6a55c5ba510803feb0490455d8854ddcd94  src/item_queue.rs
6cf8a85e3ee29b649e85adfb93ebc17088737a60269bcea233debc75f5812cef  src/branch_plan.rs
e179de4419e215218f128604a4af4dade3ba69be85e57db0ab665578e739cd14  src/motion_plan.rs
cb17b897255facf188e5558a6ee50b8f295dce104d90b2b8c59b278d8df17137  src/segment.rs
c44dfa9274966a47e00a4c3f7db4606ea9b739e303719b09a5a502f5e7a64541  src/simulation.rs
03f1dc1e917f276e025d31b90a4e598e707022a865375f4c6943591d17ee52da  src/grid.rs
e7f8c5012ef725a2caac1823608c932a5eb1d5686acfe5aa448b16611b751949  src/grid_world.rs
2fb7df3703665a20a9033e520620a02e5c80a28868c3b83b8f1fe780ec4e74da  viewer/src/model.rs
92be308fb59bb4c345cc3626399e50ae850195a77043127702a6f1306ac3021f  viewer/src/main.rs
```
