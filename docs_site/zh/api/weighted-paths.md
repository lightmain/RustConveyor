# 加权路径操作

“加权路径”是对 `src/api/path.rs` 中英文术语 **weighted path / weighted pieces** 的译称——这里的“权（weight）”指的是**每小段几何片段各自的物理长度**（相对于每格长度固定为 `1` 的无权网格而言）。

具体来说，它是 `rust_conveyor::api` 用来**把逻辑传送带和宿主的 2D/3D 几何图形桥接起来**的一套可选功能：

- **普通段（`add_segment`）**：引擎只知道“这条带总长 `10.0 m`，物品在 `6.35 m` 处”，不知道这段带是由哪些格子或曲线拼成的。
- **加权路径（`add_path`）**：宿主可以把同一条 `10.0 m` 的带子拆成一串带独立 ID 和**各自长度**的片段（`PieceSpec { id: PieceId, length }`），例如：
  - 3D 样条传送带：一段 `1.2 m` 直线 + 一段 `1.57 m` 弯道 + 一段 `2.0 m` 爬坡（每片长度不同，即“带权”）；
  - 2D 网格适配（[`arm_pieces`](/zh/api/grid-adapter#常量与辅助映射)）：每片是一个固定 `0.5 m` 的半格 `LineArm`。

引擎内部用一棵独立于物品队列、按长度汇总的 AVL 树维护这些 `PieceId`，从而提供三项能力：

1. **渲染反查**：调用 `locate_on_path(item_id)` 直接以 `O(log P)` 得到“物品在第几号片段、距该片段起点多少米”，不用宿主自己遍历累加长度。
2. **切分/合并保身份**：`split_before(piece_id, ...)` / `join_paths(...)` 会同步切分或拼接物品队列与片段树，未删片段的 `PieceId` 保持不变。
3. **局部坐标插拔**：`insert_item_on_piece` / `extract_items_on_piece` 允许直接按片段局部坐标（而非整条超长带的总坐标）插拔物品。

## 数据结构

```rust
pub struct PieceId(pub u64);

pub struct PieceSpec {
    pub id: PieceId,
    pub length: f64,
}

pub struct PieceLocation {
    pub segment: SegmentKey,
    pub rank: usize,
    pub start: f64,
    pub length: f64,
}

pub struct PathChange {
    pub retired: Vec<SegmentKey>,
    pub created: Vec<SegmentKey>,
    pub visited_nodes: u64,
}
```

- `PieceId(u64)`：全局唯一的路径片段标识（`0` 无效）。在 `split_before` 与 `join_paths` 后保持不变。
- `PieceSpec`：导入路径时的单片段规格（公制长度须量化后 `>= 1` 刻度）。
- `PieceLocation`：某片段当前所属段、零基序号 `rank`、段内起始偏移 `start` 与自身长度 `length`（米）。
- `PathChange`：路径切分或合并的结构变更摘要，其中 `visited_nodes` 记录几何 AVL 树本次访问的节点数。


## 路径创建

### `Network::add_path`

```rust
pub fn add_path(
    &mut self,
    spec: SegmentSpec,
    pieces: &[PieceSpec],
    seeds: &[Seed],
) -> Result<(), Error>
```

导入一条由 `pieces` 依次拼接而成的加权路径段，并可选导入初始物品。段的实际物理长度取所有 `pieces` 量化后的刻度总和（忽略 `spec.length` 字段）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `spec` | `SegmentSpec` | 段标识与出入口策略。 |
| `pieces` | `&[PieceSpec]` | 非空片段序列，每个 `PieceId` 全局唯一且非零。 |
| `seeds` | `&[Seed]` | 下游优先的初始物品及距路径入口位置（米）。 |

- **返回值**：`Ok(())`；片段为空或长度无效返回 `InvalidConfig`，`PieceId` 重复或为 `0` 返回 `DuplicateKey` / `InvalidItem`，物品越界或间距不足返回 `InsufficientSpace`。

### `Network::add_path_gaps`

```rust
pub fn add_path_gaps(
    &mut self,
    spec: SegmentSpec,
    pieces: &[PieceSpec],
    seeds: &[SeedGap],
) -> Result<(), Error>
```

与 `add_path` 相同，但使用下游优先差分间距 `SeedGap` 导入物品，适合超长路径无精度损失导入。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `spec` | `SegmentSpec` | 段标识与出入口策略。 |
| `pieces` | `&[PieceSpec]` | 片段序列。 |
| `seeds` | `&[SeedGap]` | 下游优先差分间距序列。 |

- **返回值**：`Result<(), Error>`。

### `Network::add_path_units`

```rust
pub fn add_path_units(
    &mut self,
    key: SegmentKey,
    entry: EntryPolicy,
    exit: ExitPolicy,
    pieces: &[(PieceId, u64)],
    seeds: &[(ItemId, u64)],
) -> Result<(), Error>
```

纯整数刻度加权路径导入，零浮点量化。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 段标识。 |
| `entry` / `exit` | `EntryPolicy` / `ExitPolicy` | 出入口策略。 |
| `pieces` | `&[(PieceId, u64)]` | `(片段ID, 精确刻度长度)` 列表，每片长度须 `>= 1`。 |
| `seeds` | `&[(ItemId, u64)]` | 下游优先的 `(ItemId, 距入口刻度位置)` 列表。 |

- **返回值**：`Result<(), Error>`。


## 片段与物品定位

### `Network::piece_location` / `piece_location_units`

```rust
pub fn piece_location(&self, id: PieceId) -> Result<PieceLocation, Error>

pub fn piece_location_units(
    &self,
    id: PieceId,
) -> Result<(SegmentKey, usize, u64, u64), Error>
```

在 `O(log P)` 时间内查询片段当前所在的段、序号、起始偏移与长度。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `PieceId` | 目标片段标识。 |

- **返回值**：`piece_location` 返回 `Ok(PieceLocation)`；`piece_location_units` 返回 `Ok((segment, rank, start_units, length_units))`。片段不存在返回 `Err(Error::InvalidItem)`。

### `Network::piece_at`

```rust
pub fn piece_at(&self, key: SegmentKey, position: f64) -> Result<PieceSpec, Error>
```

根据段内公制偏移 `position` 反查所属片段。边界等值归属下游片段（末端出口归属最后一片）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 加权路径段标识。 |
| `position` | `f64` | 距段入口的距离（米，须在 `[0.0, length]`）。 |

- **返回值**：`Ok(PieceSpec)`；段非加权路径返回 `InvalidSegment`，位置越界返回 `InvalidConfig`。

### `Network::locate_on_path` / `locate_on_path_units`

```rust
pub fn locate_on_path(&self, id: ItemId) -> Result<(PieceId, f64), Error>
pub fn locate_on_path_units(&self, id: ItemId) -> Result<(PieceId, u64), Error>
```

定位物品当前所处的片段及相对该片段起点的局部偏移（米或整数刻度），供渲染器直接映射到 2D/3D 几何曲线上。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `ItemId` | 活动物品标识。 |

- **返回值**：`Ok((PieceId, local_offset))`；物品不存在返回 `InvalidItem`，所在段不是加权路径段返回 `InvalidSegment`。


## 路径切分与合并

### `Network::split_before`

```rust
pub fn split_before(
    &mut self,
    piece: PieceId,
    up: SegmentKey,
    down: SegmentKey,
) -> Result<PathChange, Error>
```

在 `piece` 起点处将其所属路径切分为两个未连接子段：`up` 包含 `piece` 之前的全部片段，`down` 包含 `piece` 及之后的全部片段。原有 `PieceId` 全部保留。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `piece` | `PieceId` | 作为下游段首片的片段标识（不可为原段第 `0` 片）。 |
| `up` / `down` | `SegmentKey` | 新创建的上下游段标识。 |

- **返回值**：`Ok(PathChange)`；`piece` 不存在返回 `InvalidItem`，为首片或切分后子段不满足长度/步进约束返回 `InvalidCut`，键重复返回 `DuplicateKey`。

### `Network::join_paths`

```rust
pub fn join_paths(
    &mut self,
    up: SegmentKey,
    down: SegmentKey,
    joined: SegmentKey,
) -> Result<PathChange, Error>
```

将两条已断开端口、策略与带速兼容的加权路径段首尾拼接为 `joined`，保持双方全部 `PieceId` 与物品间距不变。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `up` / `down` | `SegmentKey` | 上下游加权路径段标识。 |
| `joined` | `SegmentKey` | 新合并段标识。 |

- **返回值**：`Ok(PathChange)`；任一段非加权路径返回 `InvalidSegment`，端口占用返回 `OccupiedEndpoint`，带速不同返回 `SpeedMismatch`，接缝间距不足返回 `InsufficientSpace`。


## 片段局部中段插拔

在长路径上以片段局部坐标执行中段插拔时，引擎在定点整数域直接叠加片段前缀偏移，避免大坐标浮点舍入漂移。

### `Network::insert_item_on_piece*`

```rust
pub fn insert_item_on_piece(
    &mut self,
    piece: PieceId,
    local_position: f64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_on_piece_with_tag(
    &mut self,
    piece: PieceId,
    local_position: f64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>

pub fn insert_item_on_piece_units(
    &mut self,
    piece: PieceId,
    local_position_units: u64,
    id: ItemId,
) -> Result<(), Error>

pub fn insert_item_on_piece_units_with_tag(
    &mut self,
    piece: PieceId,
    local_position_units: u64,
    id: ItemId,
    tag: ItemTag,
) -> Result<(), Error>
```

在指定 `piece` 的局部位置 `[0, piece_length]` 处插入单个物品，不推进时钟且不写入 `entry_route`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `piece` | `PieceId` | 目标片段。 |
| `local_position` / `local_position_units` | `f64` / `u64` | 片段局部偏移（须在片段长度范围内）。 |
| `id` | `ItemId` | 新物品唯一非零 ID。 |
| `tag` | `ItemTag` | 可选物品标签（无 `_with_tag` 版本默认 `ItemTag::DEFAULT`）。 |

- **返回值**：`Ok(())`；片段不存在返回 `InvalidItem`，位置越界返回 `InvalidConfig`，物品 ID 冲突返回 `InvalidItem`，违背段内或跨接缝最小间距返回 `InsufficientSpace`。

### `Network::extract_items_on_piece` / `extract_items_on_piece_units`

```rust
pub fn extract_items_on_piece(
    &mut self,
    piece: PieceId,
    start: f64,
    end: f64,
    limit: usize,
) -> Result<ExtractResult, Error>

pub fn extract_items_on_piece_units(
    &mut self,
    piece: PieceId,
    start_units: u64,
    end_units: u64,
    limit: usize,
) -> Result<Vec<(ItemId, u64)>, Error>
```

按**下游到上游**顺序，提取落在 `piece` 局部半开区间 `[start, end)` 内的最多 `limit`（`<= 64`）个物品（若 `piece` 为段的最后一片且 `end == piece.length`，则包含末端出口点）。返回的位置均为**片段局部偏移**。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `piece` | `PieceId` | 目标片段。 |
| `start` / `end`（或 `_units`） | `f64` / `u64` | 片段局部区间起止，须满足 `0 <= start <= end <= piece_length`。 |
| `limit` | `usize` | 单次最大提取数量（`<= 64`）。 |

- **返回值**：`extract_items_on_piece` 返回 `Ok(ExtractResult)`（含局部米、局部刻度与 `ItemTag`）；`extract_items_on_piece_units` 返回 `Ok(Vec<(ItemId, u64)>)`。区间非法或 `limit > 64` 返回 `InvalidConfig`。
