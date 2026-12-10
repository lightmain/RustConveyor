# RustConveyor 0.2.0 – 0.4.0 演进计划（阶段 2、3、4）

状态：**已规划，待分切片实施**。编写日期：2026-12-02。
面向核心维护者、引擎绑定开发者、宿主游戏接入方与验收人员。

本文档承接 [包化与 ProjectFactory 接入方案](plan-package-integration.md) 与已完成的阶段 1（`0.1.2`），将后续 **阶段 2（`0.2.0`）**、**阶段 3（`0.3.0`）**、**阶段 4（`0.4.0`）** 固化为可执行的版本计划、接口契约草案、数据结构改造方案与验收门槛。

> 遵循仓库既有约定：本文档中的拟新增 API 名称、结构字段与模块路径在实施完成后须与 [宿主运输接口](../specs/host-api.md) 核对；不能仅凭本计划认定接口已落地或平台已验收。

---

## 0. 基线状态与演进总览

### 0.1 当前基线（阶段 1 / `0.1.2` 已完成）

| 维度 | 当前状态 | 说明 |
| --- | --- | --- |
| 核心库 `rust_conveyor` | `0.1.2` | 纯库 crate，默认零第三方依赖、安全 Rust、MSRV `1.94`；公开入口收敛为 `rust_conveyor::api`（引擎无关米制网络）与 `rust_conveyor::grid_adapter`（二维四向方格中心线适配层），内部模块标注 `#[doc(hidden)]` |
| Godot 桥接 `rust_conveyor_godot` | `0.1.1` | Godot 4.7+ GDExtension，已暴露批量导入/采样、三维显示辅助及加权路径局部编辑（`add_path`、`split_before`、`join_paths` 等）；已在 macOS arm64 与 Windows x86_64 实测 |
| 基准与观察器 | `conveyor_bench` / `conveyor_viewer` / `conveyor_viewer_bevy` | 压测与 CLI 基准已拆出至独立 workspace crate `conveyor_bench`；双观察器通过 `grid_adapter` 消费核心 |
| 逻辑快照格式 | `RCNV v2` | 兼容读取 `v1`、`v2`；保存配置、时钟、段/连接、补偿距离、预约与加权片段 |
| 当前能力边界 | 单线程、全局统一带速、统一最小间距、无物品标签、端点插拔 | `Network` 因底层 `Rc<RefCell<_>>` 与 `thread_local!` 非 `Send + Sync`；仅支持 `Single` 端点槽位 0 的显式插入/提取；分流仅支持均匀轮询 |

### 0.2 版本路线总览

| 版本 | 对应阶段 | 主题 | 核心交付切片 | 快照版本 | 兼容策略 |
| --- | --- | --- | --- | --- | --- |
| **`0.2.0`** | 阶段 2 | 核心玩法能力泛化 | **2A** 带中段插拔 → **2B** `ItemTag` 与声明式分流 → **2C** 分段带速 | 升级至 **`RCNV v3`**（兼容读 v1/v2） | Minor 升级；保持现有 0.1.x 同速无标签语义默认兼容，新增字段/枚举显式扩展 |
| **`0.3.0`** | 阶段 3 | 底层并发架构与高刷渲染 | **3A** `avl_rope` Arena 化与 `Send + Sync` → **3B** 可选分岛多线程 → **3C** Sub-tick 渲染插值提示 | 保持 **`RCNV v3`**（不因内部存储重构破坏快照） | Minor 升级；核心无状态兼容变化，线程安全性提升，多线程通过 feature 开启 |
| **`0.4.0`** | 阶段 4 | 多引擎绑定与正式发布 | **4A** C ABI (`conveyor-capi`) → **4B** Wasm (`conveyor-wasm`) → **4C** 全平台 CI、实测补齐与正式发版 | 保持 **`RCNV v3`**（如需新增特性再升 v4） | Minor 升级；新增下游绑定 crate 与正式 Release 产物，发布 `rust_conveyor` 至 crates.io |

### 0.3 跨阶段通用工程纪律

1. **契约先行，测试先行**：每个切片先冻结数据结构与边界错误语义，再补齐失败测试与独立参考模型（oracle），确认测试正确失败后再实现。
2. **默认零依赖与安全 Rust**：`rust_conveyor` 核心 crate 默认构建不得引入第三方依赖或 `unsafe`；多线程执行器适配、遥测统计、外部引擎绑定分别通过可选 Cargo feature 或独立 workspace crate 隔离。
3. **小批次可审查提交**：每次实施控制在聚焦的模块与测试范围内，避免把多个切片混在一起一次性大重构。
4. **严格证据口径**：不把未运行的平台配置写成“已支持”，不拿不同业务语义的场景直接对比性能倍数，每次重要改造单独留存回归与长尾延迟证据。

---

## 1. 0.2.0 计划（阶段 2）：核心玩法能力泛化

**目标**：让 `rust_conveyor` 从“固定单一规则运输包”升级为能直接支撑主流自动化游戏（类 Factorio / 戴森球计划 / 幸福工厂）核心物流机制的通用引擎，同时坚持**宿主掌管配方、库存、碰撞与渲染，引擎只管有序物流**的架构边界。

阶段 2 分为三个顺序依赖清晰、各自独立可验收的切片：**2A → 2B → 2C**。

---

### 1.1 切片 2A：带中段随机插入与提取（Mid-belt Insert / Extract）

#### 解决痛点
目前 [src/api_exchange.rs](../../src/api_exchange.rs) 中的 `insert_items` / `extract_items` 仅允许操作未连接的 `Single` 端点槽位 `0`，无法表达：
- 机械臂 / 分拣器在传送带中段任意位置放下或抓取物品；
- 跨越传送带的加工设备从带面指定窗口抽料/放料；
- 玩家交互点击传送带中段手动拾取指定物品。

#### 公开 API 草案（`rust_conveyor::api`）

| 接口 | 签名草案 | 语义说明 |
| --- | --- | --- |
| `insert_item_at` | `(&mut self, key: SegmentKey, position: f64, id: ItemId) -> Result<(), Error>` | 在指定逻辑段的 `position ∈ [0.0, length]` 处插入单件物品 |
| `insert_item_on_piece` | `(&mut self, piece: PieceId, local_position: f64, id: ItemId) -> Result<(), Error>` | 在加权路径的指定片段局部位置插入单件物品，内部用补偿前缀换算，避免大坐标浮点舍入误差 |
| `extract_item` | `(&mut self, id: ItemId) -> Result<Location, Error>` | 按稳定 `ItemId` 精确摘除网络中任意在带物品，返回其摘除前位置 |
| `extract_items_in_range` | `(&mut self, key: SegmentKey, start: f64, end: f64, limit: usize) -> Result<ExtractResult, Error>` | 在 `[start, end)`（`end == length` 时含终端出口）内按下游到上游顺序摘除至多 `limit` 件物品 |
| `extract_items_on_piece` | `(&mut self, piece: PieceId, start: f64, end: f64, limit: usize) -> Result<ExtractResult, Error>` | 按稳定片段局部区间摘除物品，语义同上 |

> 注：`ExtractResult` 返回实际摘除的有序列表（至少含 `id: ItemId` 与 `position: f64`），`limit` 沿用合理上限（如 `0..=64`）；若切片 2B 合并设计，可同步在插入入参预留 `tag: ItemTag` 或提供 `_with_tag` 变体。

#### 语义与边界约束
1. **帧间执行，不推进时钟**：所有中段插拔在 `tick` 之外调用，不推进 `stats.frame`，不产生后续重复的 `Tick.events`；成功调用按件更新 `stats.produced` / `stats.consumed` 与 `last_identity`。
2. **原子预检（不触发 `Stopped`）**：
   - 修改任何树节点前必须完成全部校验：实例未停止、`id` 非零且全网唯一且满足 `identity_limit`、段/片段存在、`position` 有限且在合法区间内。
   - **空间与间距预检**：利用压缩 AVL 定位插入点紧邻的下游前件与上游后件，严格校验：
     - 与出口距离 $\ge 0$ 且与入口距离 $\le L$；
     - 若存在下游前件，插入位置与前件的补偿距离 $\ge d_{\min}$；
     - 若存在上游后件，后件与插入位置的补偿距离 $\ge d_{\min}$。
   - 空间不足返回结构化错误（如 `Error::InsufficientSpace`），保持网络状态完全不变且不进入 `Stopped`。
3. **来源路由与预约一致性**：
   - 中段插入物品的 `entry_route` 记为未知（`None`），不伪造入口槽位；提取时清理被摘除物品的 `routes` 记录。
   - **关键不变量**：若被摘除的物品恰好是当前某合流段 `hold`（独占预约）持有的队头物品，必须同步释放该合流预约，保证摘除后立即 `snapshot` / `restore` / `validate` 与下一帧调度完全一致。
4. **禁止放松精确间距**：不得通过“就近吸附/自动微移周围物品”来强行塞入；吸附策略若某游戏需要，应由宿主先用 `sample` 探测空隙后自行决策目标坐标。

#### 内部实现要点
- 涉及文件：[src/item_queue.rs](../../src/item_queue.rs)、[src/distance.rs](../../src/distance.rs)、[src/api_exchange.rs](../../src/api_exchange.rs)、[src/api_path.rs](../../src/api_path.rs)、[src/planning_cache.rs](../../src/planning_cache.rs)。
- 在 `ItemQueue` 新增 $O(\log B)$ 的 `insert_at(distance_from_outlet, id)`、`remove_by_id(id)` 与 `remove_range(start, end, limit)`：
  - 插入时将原后件的补偿间距 $d_{\text{old}}$ 精确拆分为 $(d_{\text{front}}, d_{\text{back}})$，使 $d_{\text{front}} + d_{\text{back}} = d_{\text{old}}$（保留补偿低位，保证所有上游未动件坐标零漂移）；
  - 删除中间元素时，将被删件距离加回紧邻上游件距离；删除队头时，将距离加回新队头（距出口距离）；
  - 仅对触及的叶块按既有 `push_down` 懒压缩规则局部展开，并在叶块超容/过空时复用 AVL split/rebalance。
- 若操作改变了队列首件或末尾入口空闲状态，通知 `PlanningCache` 更新对应段的动态候选状态（不触发整网拓扑重建）。
- Godot 桥接（[godot/src/lib.rs](../../godot/src/lib.rs)）同步暴露 `insert_item_at`、`insert_item_on_piece`、`extract_item`、`extract_items_in_range`，并在成功变更时失效 `display_geometry` 或保持缓存一致性契约明确。

#### 切片 2A 验收清单
- [ ] 参考模型对拍：随机序列的“推进 + 中段插入 + 区间提取 + 按 ID 提取”与朴素数组模型在守恒、间距、未动邻件位置零漂移上完全一致。
- [ ] 复杂度验证：大队列（如 $N \ge 10^5$）单次中段插入/单件提取的 AVL 节点访问量满足 $O(\log B)$ 上界断言。
- [ ] 预约安全验证：在合流段已持有 `hold` 时摘除预约物品，随后立刻 `validate`、`snapshot` / `restore` 与继续 `tick` 均通过。
- [ ] Godot `smoke.gd` 新增中段插拔回归用例并通过真机/无头运行。

---

### 1.2 切片 2B：轻量 `ItemTag` 与声明式分流路由

#### 解决痛点
目前引擎对物品类型完全透明，分流器只能均匀轮询；若在每次分流决策时回调宿主脚本查询物品类型，会击穿热路径性能并破坏确定性。自动化游戏普遍需要：
- 过滤分流器（如左口只出铁板、右口出其余物品）；
- 优先出口与溢出回退（优先给主产线供料，堵满后溢出到副产线/缓冲箱）；
- 整数比例分流（如 `2:1` 或 `3:1:1` 精准配比）。

#### 数据模型与公开 API 草案
1. **轻量不透明标签 `ItemTag`**：
   - 新增 `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)] pub struct ItemTag(pub u32);`，`ItemTag::DEFAULT = ItemTag(0)`。
   - 宿主继续持有物品完整元数据（名称、堆叠、品质、配方），仅把需要核心做路由决策的分类编码映射为 `u32` 标签；未启用分拣的游戏全程保持默认 `0`。
   - `ItemQueue` 内部 `Item` 记录扩展 `tag: ItemTag`（`ItemId(u64)` + `Distance(f64, f64)` + `ItemTag(u32)`）；同步检查叶块结构体对齐与内存占用变化。
   - 导入/插入/生产扩展：
     - `Seed` / `SeedGap` 提供带 `tag` 的构造或新增字段（保持 `Seed::new(id, pos)` 默认 `tag = 0`）；
     - 生产者配置支持指定当前产出 `tag: ItemTag`（默认 `0`）；
     - `Sample` 与查询结果可读取物品 `tag`（新增 `item_tag(id)` 或 `Sample.tag`）。
2. **声明式分流路由规则 `SplitPolicy` / `ExitRouting`**：
   挂载在 `ExitPolicy::Split` / `ExitPolicy::Split3` 段上（`Single` 段拒绝非默认规则），提供四类正交规则：
   - **`RoundRobin`**（默认）：与 0.1.x 行为完全一致。
   - **`Priority { levels: [u32; 3] }`**（优先 + 溢出）：数值越大越优先；高优先级出口可接受时优先走高优先口，被下游堵住或未连接时自动溢出至次高优先级出口；同优先级出口间按轮询游标均分。
   - **`Filter { filters: [SlotFilter; 3], strict: bool }`**（标签过滤分流）：
     - `SlotFilter::Any`（通配/溢出出口）、`SlotFilter::Only(ItemTag)`（精确匹配单一 tag）、`SlotFilter::Set(SmallTagSet)`（小型定长或有序标签集合，例如每槽至多 8 或 16 个 tag，超限在配置期拒绝，保证热路径 $O(1)$ 查表且不分配）；
     - 命中精确过滤口的物品优先分配到匹配口（多口同匹配时按轮询游标）；
     - 若匹配口堵塞或无匹配口：存在 `SlotFilter::Any` 溢出口时流向溢出口；若 `strict = true` 或无溢出口，该物品在分流出口**严格等待**，绝不错料串线到不匹配出口。
   - **`Ratio { weights: [u32; 3], mode: RatioMode }`**（整数权重比例）：
     - 权重须不全为 0 且单口非负（权重为 0 的槽位不接收，除非另有溢出语义）；
     - 采用确定性平滑加权轮询（Smooth Weighted Round-Robin，维护每槽带符号整数当前权重 `current_weight: [i64; 3]`），避免 `3:1` 出现连续大量成串突发；
     - `RatioMode::WorkConserving`（单口堵塞时跳过并流向其他可用口）与 `RatioMode::Strict`（严格按配比等待目标口，保证精确比例不漂移，单口堵满则上游反压停止）。
3. **运行期配置接口**：
   - 新增 `set_split_routing(key: SegmentKey, routing: SplitRouting) -> Result<(), Error>` 与 `split_routing(key: SegmentKey) -> Result<SplitRouting, Error>`。
   - 配置修改在帧间生效，重置或合法化对应游标/权重状态；若修改不合法（如 `Single` 段设比例、`weights` 全 0、引用越界槽位）原子拒绝，不触发 `Stopped`。

#### 调度器改造要点（[src/branch_plan.rs](../../src/branch_plan.rs)）
- 候选项生成（`candidates`）阶段读取当前段队头物品的 `ItemTag` 与 `SplitRouting`：
  - 按规则生成**有序的允许出口候选列表**（例如 `Filter` 下过滤掉不允许的出口，`Priority` 下按等级分组排序，`Ratio::Strict` 下仅暴露当前应得配额的出口）。
  - 仅在真正提交跨段交接或消费成功时推进轮询游标或更新 SWRR 权重，落选重试或阻塞帧不污染配比状态。
  - 若分流段后接 `Output::Consumer`（直连消费端口），与普通下游段一视同仁纳入过滤/优先级/比例判断（沿用 0.1.2 修复的 `center_fallback` 语义）。

#### 快照升级规划（`RCNV v3`）
- 详见 [第 4.1 节 快照格式演进](#41-快照格式演进)。
- `0.2.0` 一次性将快照格式从 `RCNV v2` 升级为 **`RCNV v3`**（统一承载 2B 的 `ItemTag`、分流路由规则/游标，以及 2C 的分段带速），避免在单个 minor 版本周期内产生多个过渡快照版本。
- `restore` 完整兼容读取 `RCNV v1`、`v2`、`v3`：旧快照加载后所有物品 `tag = ItemTag(0)`，所有分流段为 `RoundRobin`，段速为全局 `Config.speed`。

#### 切片 2B 验收清单
- [ ] 过滤分拣正确性：多 tag 混合输入下，严格过滤绝不串线；堵塞时单口阻塞行为与溢出回退行为均符合参考模型。
- [ ] 优先出口正确性：高优先口满载自动无缝切到溢出口，高优先口恢复空闲后立刻切回优先供料。
- [ ] 比例分流精度：在 `1:1`、`2:1`、`3:2:1` 等配置下运行 $10^4$ 件物品，统计误差不超过平滑加权轮询理论界（$\le 1$ 件），且 `Strict` 与 `WorkConserving` 语义分离清晰。
- [ ] 快照迁移与损坏测试：`v1`/`v2` 历史快照无损恢复、`v3` 含复杂路由和权重游标的快照恢复后继续演化与原实例逐帧一致、非法路由字节被原子拒收。
- [ ] 内存与性能回归：记录 `Item` 增加 `ItemTag(u32)` 后的单叶字节数与百万物品 RSS 变化。

---

### 1.3 切片 2C：分段带速（Tiered Belts）

#### 解决痛点
目前 [src/simulation.rs](../../src/simulation.rs) 中的 `Config.speed` 是全网唯一常量，无法表达自动工厂最经典的“黄带（15/s）→ 红带（30/s）→ 蓝带（45/s）”多级混接与升级改造。

#### 物理与数学模型设计
这是 `0.2.0` 最核心的算法升级，核心原则是**把规划与轨迹从“距离等同于时间”解耦为“统一帧时间域 $t \in [0, \Delta t]$ + 段局部速度 $v_s$”**：

1. **逐段合法性不变量**：
   - `Config.speed` 保留为网络默认带速；每个段持有正有限速度 $v_s > 0$（`SegmentSpec.speed: Option<f64>`，`None` 继承 `Config.speed`）。
   - 单段步长约束推广为对任意段 $s$：
     $$0 < v_s \cdot \Delta t \le d_{\min} \quad \text{且} \quad v_s \cdot \Delta t < L_s$$
     这确保单帧内任何物品至多跨越一个端口边界（不会在一个 tick 内穿透整个下游段），保持现有局部边界规划与 $O(1 + m \log(B+2))$ 复杂度基础。
   - **能力声明更新**：`Capabilities.uniform_speed` 改为 `false`（同时保留对全网同速场景的快速判断或零额外分支成本）。
2. **跨速连续交接（Continuous Cross-Speed Handoff）**：
   - 设上游段速为 $v_u$，下游段速为 $v_d$，队头物品在时刻 $t^* \in [0, \Delta t]$ 安全抵达上游出口并获准进入下游，剩余帧时间为 $\Delta t_{\text{rem}} = \Delta t - t^*$。
   - 该物品在本帧内进入下游后的最终位置为：
     $$x_{\text{down}} = v_d \cdot \Delta t_{\text{rem}}$$
   - **快接慢（$v_u > v_d$）**：下游接收速率低于上游供料速率。一旦下游末件离入口距离小于 $d_{\min}$，上游后续件的允许到达时刻受下游末件以 $v_d$ 离开入口的时间约束，上游出口自动形成平滑反压队列，绝不压缩至 $< d_{\min}$。
   - **慢接快（$v_u < v_d$）**：物品越过接缝瞬间按 $v_d$ 加速前移，自动在下游拉开间距；只要下游前件已在距离 $\ge d_{\min}$ 处，交接无需额外停顿，吞吐由慢带上限决定。
3. **异速合流与 C-1 节点前邻域推广**：
   - 在 [src/ports.rs](../../src/ports.rs) `select_merge_input` 中，各入口 $i$ 到等待线的“本帧可达判定”改用各入口自身步长 $\text{travel}_i = v_i \cdot \Delta t$，即判定 $d_i \le d_{\min} + v_i \cdot \Delta t$。
   - 已进入节点前 $d_{\min}$ 邻域的独占预约仍不可被抢占；当该物品越过节点后，下一获选入口按其自身速度 $v_j$ 利用剩余帧时间逼近节点。
   - 当快带与慢带汇入同一条下游带时，下游末件解锁入口的时间严格按 $v_{\text{down}}$ 推进，保障跨段间距不变量恒成立。
4. **轨迹曲线表示改造（[src/trajectory.rs](../../src/trajectory.rs) & [src/motion_plan.rs](../../src/motion_plan.rs)）**：
   - 现有 `Curve` 假设单位斜率（移动区间位移直接等于时间长度），改造为：轨迹区间显式记录该段对应的速度（或在 `Position::at(time)` / 反求到达时刻 `time_at_distance(dist)` 时带入段速 $v_s$）。
   - 跨段预测依赖传播时，只传递**时间域的解锁时刻序列**与**下游距入口空间轨迹**，上游按自身 $v_u$ 反算自身停/动区间，彻底消除速度混算。
5. **编辑与升级契约**：
   - **异速禁止直接合并**：`join` / `join_paths` 若上游段与下游段速度不同（bitwise 不相等），原子拒绝并返回明确错误（如 `Error::SpeedMismatch`），防止静默丢弃某段速度；不同速段应保持端口连接（`connect`）。
   - **在线升级带速**：新增 `set_segment_speed(key: SegmentKey, speed: f64) -> Result<(), Error>`（以及按片段拆段升级的宿主组合指引）。预检新速度满足 $0 < v_{\text{new}} \Delta t \le d_{\min}$ 与 $v_{\text{new}} \Delta t < L_s$，成功后标记规划缓存失效，不破坏在带物品位置与 ID。
   - **异速环路**：沿用保守前沿策略——满环允许停止，有空隙的异速环按各自段速推进且绝不越界穿模。

#### Godot 桥接扩展
- `add_segment` / `add_path` 等新增可选速度重载或新增 `add_segment_with_speed` / `set_segment_speed`；`layout()` 返回结果中补充每段速度表 `segment_speeds`。

#### 切片 2C 验收清单
- [ ] **独立异速参考模型对拍**：构建基于事件驱动/小步长精确积分的异速参考模型，逐帧对拍以下拓扑：
  - 快 → 慢直连（验证反压堆积、零穿模、稳态吞吐等于慢带）；
  - 慢 → 快直连（验证间距自然拉大、无丢位移、稳态吞吐等于慢带）；
  - 慢 → 快 → 慢三段夹心与多级阶梯；
  - 快 + 慢合流进中速/快/慢带（含同级轮询与优先级）；
  - 慢/快带分流至异速双出口（含结合 2B 过滤与比例）；
  - 异速简单环（稀疏、半满、满环）与异速 8 字环；
  - 运行中在线调用 `set_segment_speed` 提速/降速后的演化与快照往返。
- [ ] **性能与数值精度复测**：
  - 全网同速场景与 0.1.2 基线做配对性能对比，确认无显著性能回退；
  - 大规模异速混接场景（10k / 100k / 1M）记录 p50/p95/p99、最大帧耗时与 `numerical_repairs` 计数。

#### 切片 2C 验收结论、架构决策记录与已知限制

1. **引发架构调整的实测现象**：
   - **现象 A（异速合并吞吐腰斩，`1x + 1x → 2x` 跑不满）**：在 `conveyor_viewer` 人工验收中发现，当两条 `1x` 输入带汇入一条 `2x` 输出带时，`2x` 输出带的稳态间距被锁死在 `0.50 m`（仅 50% 容量 = `1x` 吞吐）；将两条输入带也改为 `2x` 后，`2x` 输出带立刻恢复精确 `0.25 m` 满载。
     - **根因**：中心线合并格采用 C-1 等待线协议——汇入同一中心 `J` 的输入臂中，任何时刻至多 1 件物品可进入 `d < 0.25 m` 的独占邻域，其余输入臂被 `Permit::StopAt(0.25)` 挡在等待线外，直至前车完全跨过 `J` 才放行。由于中心线拓扑层此前将合并格内部的 `0.5 m` 入格半臂直接并入上游段，这段 `0.25 m` 串行互斥区按 `v_in = 1x` 推进（耗时 `15` 帧），而下游 `2x` 带腾出 `0.25 m` 仅需 `7.5` 帧，从而形成无法绕过的几何上限（`0.25 / v_in`）。
   - **现象 B（快拆慢整除分流损失半帧，`2x → 1x + 1x` 间距 `0.2667 m`）**：在 `2x` 主干对称分叉为两条 `1x` 出口时，稳态间距为 `0.2667 m`（16 帧/件）而非理论满载 `0.2500 m`（15 帧/件）。
     - **根因**：[src/segment.rs](../../src/segment.rs) 中当分流队头物品在同一帧内跨入慢速出口 A 后，输入带上下一件（准备去往出口 B 的）物品在该帧剩余时间内错误跟随了已离队前车减速后的 `down_step` 曲线，每次跨口额外拖慢约 `0.5` 帧。
   - **现象 C（非整除异速分流相位阻塞，`3x → 2x + 1x` 无法跑满）**：`3x` 满带每 `5` 帧到达 1 件，`2x` 出口需间隔 `7.5` 帧，`1x` 出口需间隔 `15` 帧。在 `{0, 5, 10}`（模 15）中任选两件送往 `2x` 出口，最短循环距离永远为 `5 < 7.5`，导致零缓存单车道点式分流格在数学上存在 `15 / 17.5 ≈ 85.7%` 的理论上限（修复现象 B 前因叠加半帧拖累实测为 `15 / 18 = 83.3%`）。

2. **架构决策（统一“格边缘变速”路线 1 + 核心分流释放修复，而非“路线 2 盒体缓冲”）**：
   - **候选方案对比**：
     - *路线 1（已采纳，并扩展为合并/分流对称统一规则）*：保持核心一维物理模型与“裸带连续不穿模、无隐藏库存”的产品定位不变，从两处精准收敛：
       1. **核心调度修复**：在 [src/trajectory.rs](../../src/trajectory.rs)、[src/segment.rs](../../src/segment.rs)、[src/branch_plan.rs](../../src/branch_plan.rs) 中新增 `Curve::release_after` 与 `Permit::Transparent { split_release }`——当分流口（且下游非合并口）队头跨出后，输入带后续件仅在 `[0, t*]` 跟随前车，过 `t*` 后立刻按输入带自身速度 `step` 自由推进至分流中心，彻底消除现象 B（`2x → 1x + 1x`、`3x → 1x + 1x + 1x` 恢复 100% 精确 `0.2500 m` 满载）。
       2. **中心线拓扑层统一“按格定速”（交汇格半臂对称切分）**：在 [src/centerline_edit.rs](../../src/centerline_edit.rs) 新增 `sync_junction_cell_speeds` 与 `compress_transparent_seams`，并在 `set_segment_step_units` / `edit_centerlines` 中维护统一不变量——**2D 网格上每个格子内部永远只有单一带速，所有带速切换严格发生在格子边缘**：
          - **合并格**：以出口段速为整格带速，若上游异速则自动将格内 `0.5 m` 入格半臂在格边缘切出并赋予合并格带速，使 `0.25 m` 等待区按合并格自身带速推进，彻底消除现象 A（`1x + 1x → 2x`、`1x + 1x + 1x → 3x`、`2x + 1x → 3x` 全部 100% 满载）；
          - **分流格**：对称地以入口段速为整格带速，若下游异速则自动将格内 `0.5 m` 出格半臂在格边缘切出并赋予分流格带速——每条 `0.5 m`（$= 2 \times d_{\min}$）的高速出格半臂天然充当 **1 件容量的无黑盒相位吸收轨道**，让去往 `2x` 口的连续两件提前离开 `3x` 主干道、在出格半臂后半段平滑减速至 `2x`，从而在默认 `RoundRobin` 下无需任何异速特判即可将现象 C（`3x → 2x + 1x`、`5x → 3x + 2x`）同样跑满 100%；
          - **交汇（合并+分流）格**：同样以锚点臂（`selected[cell]`）所在段速统一全格半臂；两侧调回同速时自动合回整段，不留碎片，物理带速与画布整格着色完全一致。
     - *路线 2（暂缓）*：将合并格/分流格升级为带独立内部缓冲槽的设备型盒体节点（取消 `0.25 m` 跨臂等待线，视觉上用建筑外壳遮挡交汇中心）。路线 1 对称扩展后已覆盖全部常见异速合并与异速分流满载需求，因此暂不需要改变“纯裸带几何交汇”的模型定位。
   - **分层契约说明**：
     - `grid_adapter` / 2D 中心线宿主：由中心线拓扑层自动维护所有交汇格半臂切分与同速合并，无需上层手动处理；
     - 纯抽象 `api::Network` 宿主（如 3D 引擎）：保持零隐藏段原则；若宿主需用低速带汇入高速合并段或用高速带分流至非整除低速出口并跑满 100% 吞吐，可在合并入口前配置 $\ge d_{\min}$ 的同速引道段、在分流出口后配置 $\ge 2 d_{\min}$ 的同速分道过渡段。

3. **物理边界与已知限制**：
   - 在裸带模型下，分流格 `0.5 m` 出格半臂最多容纳 2 件物品（提供 1 件相位吸收余量），对 `3x → 2x + 1x`、`5x → 3x + 2x` 等连续配平分流可 100% 跑满；但在极端人为突发配比（例如 `Ratio` 连续向一条极慢出口连发 3 件以上）超出半臂物理容量时，仍会自然向上游反压，这符合无黑盒库存的裸带物理契约。

---

## 2. 0.3.0 计划（阶段 3）：底层并发架构与高帧率渲染支持

**目标**：彻底解决当前 `Network` 的单线程锁定问题，消除 `Rc<RefCell<_>>` 指针追逐与 `thread_local!` 隐式全局状态，使核心既能无缝嵌入 Bevy ECS / 后台模拟线程，又能在多产线场景启用确定性多线程并行，同时为高刷渲染层提供精确的 sub-tick 插值能力。

---

### 2.1 切片 3A：`avl_rope` Arena / SlotMap 化与 `Network: Send + Sync`

#### 现状瓶颈分析
当前阻碍 `Network` 实现 `Send + Sync` 并带来缓存不友好的主要来源：
1. [src/avl_rope.rs](../../src/avl_rope.rs)：`Link<P> = Rc<RefCell<Node<P>>>`、`parent: Weak<NodeCell<P>>`，每个树节点独立堆分配，既无法跨线程传递，又在百万节点下产生大量小对象堆碎片与指针追逐。
2. [src/motion_plan.rs](../../src/motion_plan.rs) 与 [src/branch_plan.rs](../../src/branch_plan.rs)：轨迹曲线共享使用 `std::rc::Rc`。
3. [src/item_queue.rs](../../src/item_queue.rs) 与 [src/allocation.rs](../../src/allocation.rs)：使用 `thread_local!` 记录读工作量与节点分配计数，多线程环境下会产生跨实例串扰或丢失统计。

#### 核心重构方案
1. **连续索引池 `NodeArena<P>`（零第三方依赖、纯安全 Rust）**：
   - 在 [src/avl_rope.rs](../../src/avl_rope.rs) 实现紧凑的 `NodeArena<P>`：
     - 底层为 `Vec<Slot<P>>` + `free_head: Option<NodeIdx>` 自由链表；
     - `NodeIdx(NonZeroU32)`（或 `u32` + 哨兵），`Option<NodeIdx>` 仅占 4 字节（相比 `Option<Rc<_>>` 节省 50% 指针空间）；
     - 调试构建（`#[cfg(debug_assertions)]`）可选附带 `generation: u32` 检查悬空索引，发布构建零额外开销。
   - 原本通过 `Rc` 共享叶节点句柄的稳定索引（`ItemId -> LeafHandle`、`PieceId -> LeafHandle`、`ArmId -> LeafHandle`）统一改为存储 `NodeIdx`；通过 `&Arena` / `&mut Arena` 沿 `parent: Option<NodeIdx>` 向上回溯前缀和与所属段。
   - `ItemQueue` 与 `WeightedPath` 可在 `Simulator` / `Network` 内共享各自的 `NodeArena`，`split` / `join` 仅交换 `NodeIdx` 根节点与父索引，**零堆重分配、零引用计数增减**。
2. **消除其余非 `Send` 成员**：
   - 将 [src/motion_plan.rs](../../src/motion_plan.rs) / [src/branch_plan.rs](../../src/branch_plan.rs) 中的 `Rc<Curve>` 替换为帧内轨迹池索引（`CurveId(u32)` + 帧级 `Vec<Curve>`），顺带复用每帧轨迹缓冲内存，进一步减少帧内堆分配。
   - 将 `READ_WORK` / `GEOMETRY_WORK` 改为显式 `&mut ReadWork` 或实例内部字段，只在开启诊断或可选 `telemetry` feature 时启用全局/节点级分配计数，消除热路径 `thread_local!` 读写。
3. **编译期静态契约**：
   - 在集成测试加入强制编译期断言：
     ```rust
     fn assert_send_sync<T: Send + Sync>() {}
     assert_send_sync::<rust_conveyor::api::Network>();
     ```
   - 同步更新 [docs/specs/host-api.md](../specs/host-api.md) 线程模型说明：允许将 `Network` 移入后台工作线程或 Bevy `Resource`，多只读线程可并发调用只读查询（`locate` / `count` / `sample` / `snapshot`），写入/推进仍由 Rust 借用检查通过 `&mut self` 静态保证独占。

#### 切片 3A 验收清单
- [ ] 全量既有单元测试、集成测试、参考模型测试与 `grid_adapter` 回归 100% 通过。
- [ ] `Network: Send + Sync` 静态断言与多线程并发只读查询测试（多线程同时 `sample` / `locate`）通过。
- [ ] 快照完全无感兼容：Arena 内部索引绝不泄漏进 `RCNV` 字节流，与 0.2.0 快照逐字节等价。
- [ ] 性能与内存配对实测（10k / 100k / 1M）：对比重构前后的 p50/p95/p99 帧耗时与进程 RSS 峰值，验证缓存局部性与内存占用改善且无退化。
- [ ] `viewer_bevy` 验证可将核心状态直接作为原生 `Resource` 管理，移除单线程绑定限制。

---

### 2.2 切片 3B：可选分岛多线程调度（`parallel` feature）

#### 设计定位与边界
- **默认仍是零依赖单线程**：只有显式启用 Cargo feature（如 `parallel`）或宿主传入自定义并行执行器 trait 时才使用多线程。
- **不承诺加速单条巨型连通网**：连通分量并行依赖拓扑天然可拆分（典型工厂包含数十至数百个经由矿机/仓库/配方建筑隔开的独立传送带子网）；单条百万格整连通长蛇仍走单岛路径。

#### 架构设计
1. **基于 `PlanningCache` 的连通分量（Island）维护**：
   - 在 [src/planning_cache.rs](../../src/planning_cache.rs) 扩展岛屿视图：利用无向连通分量将 `SegmentId` 划分为若干互不相交的 `IslandId`。
   - 仅当拓扑变化（建/删段、连/断口、切/合段）时重算受影响连通分量；纯运动帧直接复用岛屿划分缓存。
   - **独立 Arena 分区（或岛级只读/可写切分）**：为避免多线程对同一 `NodeArena` 产生写竞争，方案二选一并在设计评审期拍板：
     - *方案 A（推荐）*：每岛（或每工作批次）拥有独立子 Arena，跨岛连接合并时迁移节点（或按段持有局部 `Vec<Node>`，小段零额外开销）；
     - *方案 B*：保留全局 Arena 但在 `parallel` 模式下按岛拆分可变切片 / 规划阶段并行、提交阶段按岛合并。
     优先评估方案 A 与方案 B 在“百万单岛”与“256 独立岛”两种场景下的内存与合并成本。
2. **完全确定性归并**：
   - 规划与运动在各岛内部并发执行，产出岛局部 `events`、`stats_delta` 与 `failure: Option<Error>`。
   - 帧尾按岛内最小 `SegmentKey` 升序合并事件流与统计量；若任意岛失败，整帧原子失败并置 `Stopped`，不向外发布任何岛的部分事件。
3. **执行器抽象**：
   - 提供轻量内部抽象（例如 `trait IslandExecutor`），默认单线程顺序执行；开启 `parallel` feature 时可选内置基于 `std::thread::scope` 的无第三方依赖线程池（或可选 `rayon` 适配 feature），继续维持极简依赖轮廓。

#### 切片 3B 验收清单
- [ ] **单/多线程逐位一致性对拍**：在随机多岛拓扑（含合流、分流、环路、中段插拔、随机编辑与故障注入）上，单线程与 2/4/8 线程模式运行数千帧后，`Tick.events`、`stats` 与最终 `snapshot()` 逐字节完全一致。
- [ ] **多岛加速基准**：在 `conveyor_bench` 新增多岛工厂基准（如 64 岛 × 4k 物品、256 岛 × 4k 物品），记录 1/2/4/8 线程吞吐与尾延迟曲线，同时确认单岛场景无显著并行调度开销（单岛自动短路走串行快路径）。

---

### 2.3 切片 3C：Sub-tick 渲染插值提示

#### 解决痛点
逻辑固定在 30Hz / 60Hz，而桌面/主机渲染普遍为 120Hz / 144Hz / 240Hz。当前只读查询仅返回上一已提交 tick 的静态坐标；如果渲染层自己用“上次位置 + 帧差”做插值，容易在**刚撞上堵塞队列、刚跨段交接或刚被摘除**时出现物品穿模或视觉回弹。

#### 接口与语义设计
1. **新增只读插值采样结构**：
   ```rust
   #[derive(Clone, Copy, Debug, PartialEq)]
   pub struct SampleWithMotion {
       pub id: ItemId,
       pub tag: ItemTag,
       pub position: f64,
       /// 上一已提交 tick 中该物品沿当前段实际前进的距离（>= 0.0）。
       /// 静止堵塞件精确为 0.0；刚生成/刚中段插入件为 0.0。
       pub last_delta: f64,
       /// 当前所在段速（m/s），供宿主按 alpha ∈ [0, 1] 决定向后插值或保守前推。
       pub segment_speed: f64,
   }
   ```
   - 推荐宿主优先采用**一帧延迟的内插（Backward Interpolation）**：用 `[position - last_delta, position]` 沿渲染进度 $\alpha \in [0, 1]$ 做插值，天然**永不穿模、永不回弹**；若某游戏需要零延迟前推，也可结合 `last_delta > 0` 与下游邻件间距作为保守钳位上限。
2. **低开销实现**：
   - 利用压缩队列按块懒推进的特性，只需在每段记录本 tick 的实际推进前沿（或停滞分界位置/块级推进量），无需为每件物品维护完整上一帧坐标表，保持不调用插值接口时近乎零额外内存开销。
   - 严格只读：不改变时钟、不改变权威队列状态；在 `tick` 之间进行编辑或恢复快照后，受影响段的 `last_delta` 安全归零，避免错误插值跨编辑残影。
3. **跨层接入**：
   - `rust_conveyor::api` 新增 `sample_with_motion` 与 `sample_adjacent_ranges_with_motion`；
   - `rust_conveyor_godot` 扩展 `sample_display_cells`（或新增 `sample_display_cells_motion`）返回平铺 `last_deltas: PackedFloat64Array`；
   - `conveyor_viewer_bevy` 可选开关演示 30Hz 逻辑 + 120Hz+ 高刷平滑插值效果。

#### 切片 3C 验收清单
- [ ] 堵塞态/自由态/跨段刚交接/中段刚插入/编辑后首帧五类场景的 `last_delta` 精确性单元测试。
- [ ] 零权威副作用校验：调用插值查询前后 `snapshot()` 逐字节一致。
- [ ] 观察器/Godot 视觉人工验收：低逻辑帧率（如 15/30Hz）下高刷渲染平滑无穿模、无回弹。

---

## 3. 0.4.0 计划（阶段 4）：多引擎绑定与正式发布

**目标**：基于 `0.2.0` 的完整玩法能力与 `0.3.0` 的并发底座，向 Rust/Godot 之外的生态输出稳定二进制与语言绑定，并建立可复现的全平台自动化发版流水线。

---

### 3.1 切片 4A：通用 C ABI 绑定（`conveyor-capi`）

#### 目标宿主
Unity（C# P/Invoke / NativeAOT）、Unreal Engine（C++）、自研 C/C++ 引擎、Zig / Go / Python ctypes。

#### 架构与 ABI 契约
- 新增独立 workspace crate：`capi/`（crate 名 `rust_conveyor_capi`，产物类型 `cdylib` + `staticlib`），**只依赖 `rust_conveyor::api` 公开门面**。
- 使用 `cbindgen` 生成标准 C11 头文件 `capi/include/rust_conveyor.h`，并在 CI 中检查生成文件与提交文件一致。
- **ABI 稳定设计**：
  - 全部导出符号以 `rcnv_` 前缀命名，提供 `rcnv_abi_version()`（返回 `(major, minor)`）供宿主运行期校验；
  - 不透明句柄：`typedef struct RcnvNetwork RcnvNetwork;`；
  - 错误模型：所有可失败函数返回 `RcnvStatus` 整数错误码，并支持线程局部或显式 `RcnvErrorBuf` 读取可读错误详情；Rust panic 绝不跨越 FFI 边界（统一 `catch_unwind` 转为 `RCNV_ERR_PANIC` 并置停止态）；
  - 内存所有权：批量查询优先采用“调用方传入缓冲区 + 返回所需容量（Two-call / Buffer-reuse）”模式，零隐式跨分配器释放问题；快照等变长字节输出配套提供 `rcnv_bytes_free(RcnvBytes)`；
  - 覆盖完整核心能力：生命周期、加权路径建/切/合、连接/断开、中段/端点插拔、设备批量 tick、过滤/比例/优先路由、分段带速、区间采样与插值提示、快照导出/恢复。

#### 切片 4A 验收清单
- [ ] C11 集成测试程序在 Linux / macOS / Windows 均编译链接通过，跑通完整生命周期与错误路径。
- [ ] 在 Linux/macOS 开启 ASan / UBSan 运行 C 测试套，确认零内存泄漏、零越界、零未定义行为。
- [ ] 提供最小 C++ 与 Unity C# P/Invoke 封装示例文档（`capi/README.md`）。

---

### 3.2 切片 4B：WebAssembly 绑定（`conveyor-wasm`）

#### 目标宿主
浏览器端自动化游戏（Three.js / PixiJS / Babylon.js / Bevy Web）、在线可视化沙盒与交互式文档演示。

#### 架构设计
- 新增独立 crate：`wasm/`（crate 名 `rust_conveyor_wasm`），使用 `wasm-bindgen`（仅限该 crate，不影响核心零依赖），目标 `wasm32-unknown-unknown`。
- **低开销边界协议**：
  - 沿用 Godot 桥接已验证的平铺数值数组模式，使用 `Float64Array`、`BigInt64Array`、`Uint32Array`、`Uint8Array` 批量交互，避免为每件物品创建 JS Object；
  - `ItemId` / `SegmentKey` / `PieceId` 默认约束在 JS `Number.MAX_SAFE_INTEGER`（$2^{53}-1$）或以 `BigInt64Array` 传递，复用核心 `set_identity_limit` 严格保护；
  - 得益于 0.3.0 的 `Network: Send`，支持直接在 Web Worker 中独立运行模拟并以 `Transferable` `ArrayBuffer` 传回渲染缓冲。

#### 切片 4B 验收清单
- [ ] `cargo check --target wasm32-unknown-unknown -p rust_conveyor_wasm` 纳入 CI。
- [ ] Node.js / `wasm-bindgen-test` 跑通建网、tick、中段插拔、路由、异速、批量采样与快照往返契约测试。
- [ ] 记录 `.wasm` 产物 `wasm-opt -Oz` 后体积（目标 gzip 后保持紧凑，并公布实测字节数）。

---

### 3.3 切片 4C：全平台 CI、Linux 实测与正式发版体系

#### 平台实测与 CI 闭环
1. **GitHub Actions 完整矩阵**：
   - `ubuntu-latest` / `macos-latest` / `windows-latest` 全部覆盖：
     - `cargo fmt --all --check`
     - `cargo clippy --workspace --all-targets -- -D warnings`
     - `cargo test --workspace`（含 `--features parallel`）与 `--release`
     - `cargo package -p rust_conveyor`
     - `rust_conveyor_godot`、`rust_conveyor_capi` 编译与 C 测试、`rust_conveyor_wasm` 靶向检查
   - 新增 MSRV 检查 job（固定 Rust `1.94` 工具链验证核心库编译与测试通过）。
2. **补齐 Linux x86_64 Godot 实测**：
   - 在 Linux x86_64 环境运行 Godot 4.7+ 加载 `rust_conveyor_godot` 并执行 `smoke.gd` 完整契约测试，将 Linux 正式移入 [宿主运输接口](../specs/host-api.md) 的已验证支持表。

#### 发布工程化与 crates.io 上线
1. **文档与元数据完善**：
   - 根目录新增 `CHANGELOG.md`（按 Keep a Changelog 维护 `0.1.2`、`0.2.0`、`0.3.0`、`0.4.0` 变更及迁移指南）；
   - 为 `rust_conveyor::api` 与 `rust_conveyor::grid_adapter` 全部公开类型/方法补齐高质量 `rustdoc` 文档示例（可作为 doctest 自动运行）；
   - 核查 `Cargo.toml` 的 `description`、`readme`、`repository`、`documentation`、`keywords`、`categories`、`exclude` 及 `LICENSE`。
2. **自动化 Release Workflow（`.github/workflows/release.yml`）**：
   - 推送 `vX.Y.Z` tag 时自动产出并附带 SHA-256 校验和：
     - `rust_conveyor-godot-vX.Y.Z.zip`（含 Linux/macOS/Windows 预编译库、`rust_conveyor.gdextension`、`THIRD_PARTY.json`、`notices/`、`sources/`）；
     - `rust_conveyor-capi-vX.Y.Z-{os}-{arch}.tar.gz|.zip`（含 `rust_conveyor.h` 与动/静态库）；
     - `rust_conveyor-wasm-vX.Y.Z.tgz`（npm/ESM 友好包）。
3. **crates.io 发布前置门禁**：
   - `cargo publish --dry-run -p rust_conveyor` 通过；
   - 三平台 CI 全绿且 MSRV 绿灯；
   - 至少完成两个独立宿主（如 `examples/metric_host` + Godot 宿主 / C 或 Bevy 宿主）对新版本包的完整消费验收。

---

## 4. 跨版本架构契约与兼容策略

### 4.1 快照格式演进

| 版本 | 引入版本 | 新增持久化内容 | 向下兼容读取 | 拒收规则 |
| --- | --- | --- | --- | --- |
| `RCNV v1` | `0.1.1` | 基础配置、身份上限、时钟、统计、段长/连接、补偿队列、合流游标/优先级/预约 | — | 未知魔数/截断/尾随字节/非法配置或拓扑 |
| `RCNV v2` | `0.1.1` | `entry_route` 已知来源、加权 `PieceId` 片段树 | 读 `v1`、`v2` | 额外校验来源归属、片段 ID 唯一性与补偿总和匹配段长 |
| `RCNV v3` | **`0.2.0`** | 物品 `ItemTag`、分流路由规则（`RoundRobin`/`Priority`/`Filter`/`Ratio`）与权重游标、每段独立 `speed` | 读 `v1`、`v2`、`v3` | 额外校验每段速度满足步长/长度约束、路由槽位与 `ExitPolicy` 匹配、过滤/权重合法性；`0.2.0` 旧版本读取器显式拒绝未知 `v4+` |

> **原则**：`0.3.0` 的 Arena 化与多线程改造属于纯内存布局与执行引擎优化，**不得引入任何与指针/槽位索引/线程数相关的持久化字段**，确保 `0.2.0` 与 `0.3.0` 生成的 `RCNV v3` 快照完全互认。

### 4.2 SemVer 与 API 稳定性边界

| 模块 / Crate | 稳定承诺 |
| --- | --- |
| `rust_conveyor::api` | 严格遵循 SemVer（0.x 阶段：patch 仅做兼容修复，minor 允许受控扩展或记录在案的破坏性演进） |
| `rust_conveyor::grid_adapter` | 二维四向方格中心线官方适配层；与观察器及 2D 宿主同步演进，变更在 `CHANGELOG.md` 显式记录 |
| `#[doc(hidden)]` 内部模块 | 仅保留供内部测试与 `conveyor_bench` 使用，**不提供任何外部兼容承诺**，可在任意版本重命名或移除 |
| `rust_conveyor_godot` / `capi` / `wasm` | 与核心主次版本对齐发布，遵循各自语言的稳定边界（Godot 方法字典契约、C ABI 版本号、Wasm TypedArray 契约） |

### 4.3 每版不可退让的核心不变量

每次合并任何切片前，以下不变量必须全部由自动化测试与参考模型验证：
1. **物品守恒**：非显式生产/插入/消费/提取/拆除操作绝不凭空增减物品。
2. **严格间距与边界**：任意在带相邻件补偿距离 $\ge d_{\min}$，位置严格落在 $[0, L_s]$，绝不靠放大容差掩盖穿模。
3. **原子预检 vs 修改后停止**：非法输入在修改状态前原子拒绝，实例保持健康可继续运行；修改中途遭遇内部故障则置 `Stopped`，不发布部分成交事件。
4. **完全确定性**：相同配置、输入与编辑序列在同一平台（含 0.3.0 单/多线程模式间）产生完全相同的事件序列与逻辑快照。
5. **只读查询纯净**：`locate`、`count`、`sample`、`sample_with_motion`、`snapshot`、`validate` 绝不修改权威状态。

### 4.4 性能基准门禁

- 沿用 `conveyor_bench` 的 `1k` / `10k` / `100k` / `1M` 尺度矩阵与配对测量方法，固定种子与预热帧数，记录 `p50` / `p95` / `p99` / `max` 与 RSS 峰值。
- **不跨规则对比**：例如 `Ratio::Strict` 堵塞停住的场景不得与 `RoundRobin` 满流场景直接宣称加速；同规则对照必须先确认行为与吞吐一致。
- 每个版本完成后在 `docs/reports/` 下留存一份独立验收与性能对比报告。

### 4.5 明确暂缓 / 非目标范围（0.4.0 之前不纳入）

以下需求属于不同物理/架构模型，在 `0.4.0` 之前继续明确排除，避免核心膨胀：
- 流体管网、电力/热量网络、刚体物理/碰撞传送带；
- 双车道传送带（Factorio 左右双轨：宿主可通过两条平行单轨逻辑段 + 宿主适配层组合模拟）；
- 同一网络内可变尺寸物品（不同物品占据不同 $d_{\min}$）；
- 内置设备配方系统、库存背包系统、实体世界空间索引；
- 跨 CPU 架构 / 跨编译器版本的逐位确定性浮点锁步（需独立的定点数内核评估，不混入当前 `f64` 补偿内核）。

---

## 5. 执行任务清单与里程碑检查点

| 任务 ID | 版本 | 交付切片 | 关键涉及文件 / Crate | 依赖 | 核心验收检查点 |
| --- | --- | --- | --- | --- | --- |
| **T2A** | `0.2.0` | 带中段插入与提取 | `src/item_queue.rs`, `src/api_exchange.rs`, `src/api_path.rs`, `godot/src/lib.rs` | `0.1.2` | 参考模型对拍、$O(\log B)$ 访问断言、摘除 `hold` 预约恢复测试、Godot `smoke.gd` |
| **T2B** | `0.2.0` | `ItemTag` 与声明式分流路由 + `RCNV v3` 框架 | `src/item_queue.rs`, `src/ports.rs`, `src/branch_plan.rs`, `src/api_snapshot.rs`, `godot/src/lib.rs` | T2A | 过滤/优先/比例参考模型对拍、`v1/v2 → v3` 迁移、损坏快照拒收、内存增幅报告 |
| **T2C** | `0.2.0` | 分段带速（Tiered Belts）与 `0.2.0` 收尾 | `src/trajectory.rs`, `src/motion_plan.rs`, `src/branch_plan.rs`, `src/api.rs`, `src/api_snapshot.rs` | T2B | 异速独立参考模型全拓扑对拍、同速无退化配对压测、异速百万级报告、契约文档更新 |
| **T3A** | `0.3.0` | `avl_rope` Arena 化与 `Network: Send + Sync` | `src/avl_rope.rs`, `src/item_queue.rs`, `src/allocation.rs`, `src/motion_plan.rs`, `viewer_bevy/` | `0.2.0` | `Send + Sync` 编译期断言、多线程只读测试、快照零变更、RSS 与延迟配对对比 |
| **T3B** | `0.3.0` | 可选分岛多线程调度（`parallel` feature） | `src/planning_cache.rs`, `src/simulation.rs`, `bench/` | T3A | 单/多线程逐字节确定性对拍、多岛（64/256 岛）扩展性基准、默认零依赖检查 |
| **T3C** | `0.3.0` | Sub-tick 渲染插值提示与 `0.3.0` 收尾 | `src/api.rs`, `src/item_queue.rs`, `godot/src/lib.rs`, `viewer_bevy/` | T3A | 5 类状态 `last_delta` 精度测试、只读纯净性、低逻辑帧高刷视觉验收 |
| **T4A** | `0.4.0` | C ABI 绑定（`conveyor-capi`） | `capi/` (新增 crate + `rust_conveyor.h`) | `0.3.0` | C11 三平台编译测试、ASan/UBSan 零泄漏、头文件生成一致性 CI |
| **T4B** | `0.4.0` | WebAssembly 绑定（`conveyor-wasm`） | `wasm/` (新增 crate) | `0.3.0` | `wasm32` 编译与 Node/wasm 契约测试、包体大小实测 |
| **T4C** | `0.4.0` | 全平台 CI、Linux Godot 实测与正式发布 | `.github/workflows/`, `CHANGELOG.md`, `Cargo.toml`, `docs/specs/host-api.md` | T4A, T4B | 三平台全绿 + MSRV 绿灯、Linux Godot 实测、Release 产物包校验、`cargo publish --dry-run` |

### 里程碑收口标准
1. **迈入 `0.2.0`**：T2A–T2C 全部通过核心/参考模型/Godot 验收，发布 `0.2.0` 验收与性能报告并更新 [宿主运输接口](../specs/host-api.md)。
2. **迈入 `0.3.0`**：T3A–T3C 全部通过，`Network: Send + Sync` 生效，单/多线程逐位一致且无性能或内存退化。
3. **迈入 `0.4.0`**：T4A–T4C 全部通过，多引擎绑定可用，三平台与 Linux Godot 实测补齐，具备 crates.io 与 GitHub Release 正式发布条件。
