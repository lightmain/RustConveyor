# 2D 网格适配层 (`grid_adapter`)

`rust_conveyor::grid_adapter` 提供四连通 2D 网格的半格中心线模型、玩家拖拽建造与区域删除解析器，以及面向实时编辑器和演示器的 `Simulator` 增量中心线接口。

调用方有两种集成方式：
1. **映射至 `api::Network`**：使用 `arm_pieces` 将半格 `LineArm` 序列转为 `Vec<PieceSpec>`，接入 `Network::add_path*`。
2. **直接驱动 `Simulator`**：使用 `build` / `delete` 生成 `CenterlineDelta`，通过 `apply_centerline_delta` / `step_centerline` 在局部拓扑上执行 `O(log N)` 增量编辑与步进。


## 常量与辅助映射

```rust
pub const HALF_CELL_LENGTH: f64 = 0.5;

pub fn arm_pieces(arms: &[(PieceId, LineArm)]) -> Vec<PieceSpec>
```

- `HALF_CELL_LENGTH`：单条半格中心线臂（`LineArm`）的物理长度（`0.5 m`）。
- `arm_pieces`：将半格臂列表转换为等长 `0.5 m` 的 `Vec<PieceSpec>`，供 `api::Network::add_path` 直接使用。


## 网格与中心线基础类型

### `CellId`、`Coord`、`Direction`、`PortState`

```rust
pub struct CellId(pub u64);

pub struct Coord {
    pub x: i32,
    pub y: i32,
}

pub enum Direction {
    North, // (0, -1)
    East,  // (1, 0)
    South, // (0, 1)
    West,  // (-1, 0)
}

pub enum PortState {
    Closed,
    Input,
    Output,
}
```

| 方法 / 常量 | 签名 | 说明 |
| --- | --- | --- |
| `Coord::neighbor` | `pub fn neighbor(self, side: Direction) -> Result<Self, Error>` | 返回指定方向的四邻坐标；`i32` 溢出返回 `Err(Error::InvalidCell)`。 |
| `Direction::ALL` | `pub const ALL: [Direction; 4]` | 固定顺序 `[North, East, South, West]`。 |
| `Direction::opposite` | `pub fn opposite(self) -> Self` | 返回相反方向。 |
| `PortState::opposite` | `pub fn opposite(self) -> Self` | `Input <-> Output`，`Closed -> Closed`。 |

### `Cell`

```rust
pub struct Cell {
    pub position: Coord,
    pub inputs: [Option<Direction>; 3],
    pub outputs: [Option<Direction>; 3],
}
```

表示网格坐标 `position` 处的一个合法传送带格（每个格必须至少 1 入 1 出，不可同时为合流与分流，且四个方向不得重复）。

| 构造函数 / 方法 | 签名 | 说明 |
| --- | --- | --- |
| `ordinary` | `pub fn ordinary(position: Coord, input: Direction, output: Direction) -> Self` | 1 入 1 出普通直行/弯道格。 |
| `merge` / `merge3` | `pub fn merge(position: Coord, inputs: [Direction; 2], output: Direction) -> Self`<br>`pub fn merge3(position: Coord, inputs: [Direction; 3], output: Direction) -> Self` | 2 路或 3 路合流格。 |
| `split` / `split3` | `pub fn split(position: Coord, input: Direction, outputs: [Direction; 2]) -> Self`<br>`pub fn split3(position: Coord, input: Direction, outputs: [Direction; 3]) -> Self` | 2 路或 3 路分流格。 |
| `from_ports` | `pub fn from_ports(position: Coord, ports: [PortState; 4]) -> Result<Self, Error>` | 从 `[North, East, South, West]` 端口状态数组构造并校验 `Cell`；不合法返回 `InvalidCell`。 |
| `ports` | `pub fn ports(self) -> [PortState; 4]` | 导出四向端口状态数组。 |
| `same_ports` | `pub fn same_ports(self, other: Self) -> bool` | 判断两格坐标与四向端口集合是否一致（忽略槽位内部排列顺序）。 |
| `is_merge` / `is_split` | `pub fn is_merge(self) -> bool` / `pub fn is_split(self) -> bool` | 判断是否为合流格（`inputs[1].is_some()`）或分流格（`outputs[1].is_some()`）。 |

### `LineArm`、`GridLocation`、`JunctionState`

```rust
pub struct LineArm {
    pub position: Coord,
    pub side: Direction,
    pub incoming: bool,
}

pub struct GridLocation {
    pub cell: CellId,
    pub position: Coord,
    pub progress: f64,
}

pub struct JunctionState {
    pub input_cursor: Direction,
    pub output_cursor: Direction,
    pub levels: [u32; 4],
    pub hold: Option<(ItemId, Direction)>,
}
```

- `LineArm`：有向半格臂。普通格由 1 条入臂（`incoming = true`，从边中点指向格心）和 1 条出臂（`incoming = false`，从格心指向边中点）组成；交汇格中心本身零长度，由多条入臂或出臂直接汇于格心。
  - `LineArm::point(self, progress: f64) -> [f64; 2]`：将半格局部进度 `progress ∈ [0.0, 0.5]` 映射为网格浮点坐标 `[x, y]`（格心位于 `(coord.x + 0.5, coord.y + 0.5)`）。
- `GridLocation`：旧网格路径定位结果（`progress ∈ [0.0, 1.0]`）。
- `JunctionState`：以物理 `Direction` 记录交汇格的轮询游标、优先级与预留锁状态，不受路径压缩/切分影响。

### 增量变更集类型

```rust
pub struct CellChange {
    pub position: Coord,
    pub before: Option<Cell>,
    pub after: Option<Cell>,
}

pub struct SourceChange {
    pub position: Coord,
    pub before: bool,
    pub after: bool,
}

pub struct CenterlineDelta {
    pub cells: Vec<CellChange>,
    pub sources: Vec<SourceChange>,
}

pub struct CenterlineChangeSet {
    pub changed_cells: Vec<CellId>,
    pub created_arms: Vec<ArmId>,
    pub removed_arms: Vec<ArmId>,
    pub retired_segments: Vec<SegmentId>,
    pub created_segments: Vec<SegmentId>,
    pub removed_items: usize,
}

pub struct EditWork {
    pub commands: usize,
    pub arms: usize,
    pub splits: usize,
    pub joins: usize,
    pub boundaries: usize,
    pub port_writes: usize,
    pub self_edge_checks: usize,
    pub guards_created: usize,
    pub guards_removed: usize,
    pub map_writes: usize,
    pub map_restored: usize,
    pub map_released: usize,
}
```

- `CellChange` / `SourceChange`：`before` 字段作为乐观前置条件，与当前世界不一致时增量应用会原子拒绝。
- `CenterlineDelta`：一次增量网格编辑的输入差量（包含传送带格与无限箱/源格变更）。
- `CenterlineChangeSet` / `EditWork`：由 `Simulator::apply_centerline_delta` / `step_centerline` 在 `Frame` 中返回的结构变更明细与局部工作量统计。


## 建造与删除差量解析器

这两个纯函数针对只读世界快照解析玩家交互，不改写触发集合以外的任何邻居格。

### `build`

```rust
pub fn build(
    path: &[Coord],
    facing: Direction,
    cell_at: impl Fn(Coord) -> Option<Cell>,
    source_at: impl Fn(Coord) -> bool,
) -> Result<CenterlineDelta, Error>
```

将玩家拖出的四连通折线 `path`（支持首尾重合的闭合环）解析为 `CenterlineDelta`：自动推导每个经过格的新出入口，并在途经已有传送带格时仅根据邻居端口与源格自适应补全合法的 2/3 路合流或分流端口（不会产生非法的 2 入 2 出）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `path` | `&[Coord]` | 四连通连续坐标序列（相邻元素必须四邻接；单格点击已有带格时返回空差量）。 |
| `facing` | `Direction` | 当 `path` 仅含单个新格时使用的默认朝向。 |
| `cell_at` | `impl Fn(Coord) -> Option<Cell>` | 只读查询某坐标当前传送带格。 |
| `source_at` | `impl Fn(Coord) -> bool` | 只读查询某坐标是否为无限箱/源格。 |

- **返回值**：`Ok(CenterlineDelta)`；路径覆盖源格返回 `Err(Error::OccupiedCell)`，非相邻、原地折返或同格重复冲突方向返回 `Err(Error::InvalidCell)`。

### `delete`

```rust
pub fn delete(
    region: &[Coord],
    cell_at: impl Fn(Coord) -> Option<Cell>,
    source_at: impl Fn(Coord) -> bool,
) -> Result<CenterlineDelta, Error>
```

删除 `region` 内的全部传送带格与源格，并自动收敛紧邻被删区域的幸存邻居格端口（关闭指向被删格的悬空端口；若合流/分流格因删除导致端口失衡，则回退为保留主方向的 `ordinary` 格）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `region` | `&[Coord]` | 待删除坐标集合（允许重复与包含空格）。 |
| `cell_at` | `impl Fn(Coord) -> Option<Cell>` | 只读网格查询回调。 |
| `source_at` | `impl Fn(Coord) -> bool` | 只读源格查询回调。 |

- **返回值**：`Ok(CenterlineDelta)`；坐标计算溢出返回 `Err(Error::InvalidCell)`。


## `Simulator` 中心线与网格接口

`Simulator` 由 `grid_adapter` 重导出，配合 `SegmentId`、`Frame`、`Fault`、`Input`、`Output` 为 2D 实时编辑器提供局部增量拓扑维护与仿真步进。

### 构造、全量重建与状态查询

```rust
pub fn new(config: Config) -> Result<Self, Error>
pub fn config(&self) -> Config
pub fn failure(&self) -> Option<&Error>
pub fn stats(&self) -> Stats
pub fn time(&self) -> f64
pub fn active_ids(&self) -> impl Iterator<Item = SegmentId> + '_
pub fn validate(&self) -> Result<(), Error>
pub fn rebuild_centerlines(&mut self, cells: &[Cell], sources: &[Coord]) -> Result<(), Error>
```

| 方法 | 说明 |
| --- | --- |
| `new(config)` | 创建空模拟器实例；`config` 非法返回 `InvalidConfig`。 |
| `rebuild_centerlines(cells, sources)` | 从完整网格格列表与源格坐标集合全量重建中心线网络（适用于初始场景加载或存档导入）；自动将相邻透明接缝压缩为连续长段，并保留源格对接的产消端口。网格冲突返回 `InvalidCell` / `OccupiedCell`。 |
| `config` / `stats` / `time` / `failure` / `active_ids` | 读取配置、帧统计、累计物理时间、停机错误与当前所有活跃 `SegmentId`。 |
| `validate` | 执行中心线臂索引、压缩条件、节点间距与队列不变量的全量自检。 |

### 增量编辑与仿真步进

```rust
pub fn apply_centerline_delta(
    &mut self,
    delta: CenterlineDelta,
    fault: Option<Fault>,
) -> Result<Frame, Error>

pub fn step_centerline(
    &mut self,
    delta: Option<CenterlineDelta>,
    fault: Option<Fault>,
) -> Result<Frame, Error>
```

| 方法 | 参数 | 说明与返回值 |
| --- | --- | --- |
| `apply_centerline_delta` | `delta: CenterlineDelta`, `fault: Option<Fault>` | 仅在当前帧边界原子应用局部中心线差量，**不推进仿真时钟**。自动处理局部臂切分/拼接、自环保护（self-edge guard）、节点半臂变速同步（路线 1）与透明接缝重压缩。`fault` 为测试故障注入（常规使用传 `None`）。返回 `Ok(Frame)`（含 `centerline_edit` 与 `edit_work`）。 |
| `step_centerline` | `delta: Option<CenterlineDelta>`, `fault: Option<Fault>` | 在同一事务内可选应用 `delta` 并向前推进一帧仿真。失败时完整回滚或进入 `Stopped`。返回 `Ok(Frame)`。 |

### 网格物品导入、中段插拔与定位

```rust
pub fn seed_grid_items(&mut self, items: &[(Coord, f64)]) -> Result<(), Error>
pub fn seed_arm_items(&mut self, items: &[(LineArm, f64)]) -> Result<(), Error>

pub fn insert_grid_item_at(&mut self, coord: Coord, progress: f64) -> Result<ItemId, Error>
pub fn can_insert_arm_item_at(&self, arm: LineArm, local_progress: f64) -> bool
pub fn insert_arm_item_at(&mut self, arm: LineArm, local_progress: f64) -> Result<ItemId, Error>
pub fn insert_arm_item_at_with_tag(
    &mut self,
    arm: LineArm,
    local_progress: f64,
    tag: ItemTag,
) -> Result<ItemId, Error>

pub fn extract_item_units(&mut self, item: ItemId) -> Result<(SegmentId, u64, ItemTag), Error>
pub fn extract_range_units(
    &mut self,
    seg_id: SegmentId,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64)>, Work), Error>
pub fn extract_range_units_tagged(
    &mut self,
    seg_id: SegmentId,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<(Vec<(ItemId, u64, ItemTag)>, Work), Error>
```

| 方法 | 说明 |
| --- | --- |
| `seed_grid_items` / `seed_arm_items` | 仅限第 0 帧空世界初始批量铺物；`seed_grid_items` 接受格内进度 `[0.0, 1.0]`，`seed_arm_items` 接受显式半格臂进度 `[0.0, 0.5]`（避免交汇格歧义）。 |
| `insert_grid_item_at` | 帧边界按格坐标与进度 `[0.0, 1.0]` 插入新物品并自动分配 `ItemId`。 |
| `can_insert_arm_item_at` | 只读预览校验：判断在 `(arm, local_progress)` 处插入是否满足段内及跨接缝 `minimum` 间距。 |
| `insert_arm_item_at` / `insert_arm_item_at_with_tag` | 帧边界在指定半格臂 `local_progress ∈ [0.0, 0.5]` 处插入物品（可选指定 `ItemTag`），自动分配并返回新 `ItemId`。 |
| `extract_item_units` / `extract_range_units*` | 按 ID 或段内刻度区间 `[start_units, end_units)` 摘取物品并释放关联预留锁。 |

### 路由、带速与几何查询

```rust
pub fn set_merge_priorities(&mut self, id: SegmentId, levels: &[u32]) -> Result<(), Error>
pub fn set_split_routing(&mut self, id: SegmentId, routing: SplitRouting) -> Result<(), Error>
pub fn split_routing(&self, id: SegmentId) -> Result<SplitRouting, Error>
pub fn set_producer_tag(&mut self, id: SegmentId, slot: usize, tag: ItemTag) -> Result<(), Error>
pub fn producer_tag(&self, id: SegmentId, slot: usize) -> Result<ItemTag, Error>
pub fn set_segment_step_units(&mut self, id: SegmentId, step_units: u64) -> Result<(), Error>
pub fn segment_step_units(&self, id: SegmentId) -> Result<u64, Error>

pub fn line_path(&self, segment: SegmentId) -> Result<&LinePath, Error>
pub fn export_line_path(&self, segment: SegmentId) -> Result<Vec<ArmRecord>, Error>
pub fn arm_id(&self, arm: LineArm) -> Option<ArmId>
pub fn locate_arm(&self, arm: ArmId) -> Result<ArmLocation, Error>
pub fn cell_at(&self, position: Coord) -> Option<(CellId, &Cell)>
pub fn junction_state(&self, cell: CellId) -> Option<JunctionState>
pub fn grid_point(&self, item: ItemId) -> Result<[f64; 2], Error>
pub fn locate(&self, item: ItemId) -> Result<(SegmentId, f64), Error>
pub fn locate_units(&self, item: ItemId) -> Result<(SegmentId, u64), Error>
pub fn item_tag(&self, item: ItemId) -> Result<ItemTag, Error>
```

| 方法分组 | 说明 |
| --- | --- |
| `set_segment_step_units` | 在中心线模式下修改某段带速时，会自动执行**路线 1 节点半臂变速同步**（分离并同步相邻合流格入臂或分流格出臂至目标带速），随后重压缩透明接缝。 |
| `set_merge_priorities` / `set_split_routing` / `set_producer_tag` | 与 `api::Network` 同语义，直接作用于 `SegmentId`（用于 2D 编辑器实时切换节点规则）。 |
| `line_path` / `export_line_path` / `arm_id` / `locate_arm` | 查询段的半格臂序列或在 `O(log A)` 内反查某 `LineArm` 所属段与排名。 |
| `grid_point` / `locate` / `locate_units` / `item_tag` | 将活动 `ItemId` 直接映射为 2D 网格渲染坐标 `[x, y]`、段内位置或分类标签。 |
| `cell_at` / `junction_state` | 按坐标查询当前网格单元，或按 `CellId` 读取与路径压缩无关的交汇节点状态。 |
