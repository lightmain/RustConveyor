# 网络与段拓扑管理

本页覆盖 `rust_conveyor::api::Network` 的实例创建、元信息查询、身份上限管理、段创建/删除、端口连接/断开以及段切分/合并接口。所有拓扑变更均在帧边界执行，不推进仿真时钟。


## 实例创建与元信息查询

### `Network::new`

```rust
pub fn new(config: Config) -> Result<Self, Error>
```

创建一个空的公制传输网络实例。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `config` | `Config` | 定点缩放、默认每帧步进与最小间距配置。 |

- **返回值**：成功返回 `Ok(Network)`；配置非法返回 `Err(Error::InvalidConfig)`。

### `Network::capabilities`

```rust
pub fn capabilities() -> Capabilities
```

返回当前内核支持的能力摘要（当前值：`inputs = 3`、`outputs = 3`、`uniform_speed = false`、`uniform_spacing = true`、`snapshot_version = 3`）。

- **返回值**：`Capabilities`。

### `Network::config` / `stats` / `failure` / `last_identity`

```rust
pub fn config(&self) -> Config
pub fn stats(&self) -> Stats
pub fn failure(&self) -> Option<&Error>
pub fn last_identity(&self) -> u64
```

- `config`：返回不可变的 `Config`。
- `stats`：返回当前帧号、物品总数、段数、AVL 树高与产消转移累计统计。
- `failure`：若实例已因内部错误进入 `Stopped` 态，返回触发停机的错误引用；否则返回 `None`。
- `last_identity`：返回已分配或导入过的最大 `ItemId` 数值。

### `Network::initialize_clock`

```rust
pub fn initialize_clock(&mut self, frame: u64, last_identity: u64) -> Result<(), Error>
```

在空网络（尚未执行 `tick` 且无物品）上初始化起始帧号与已用最大物品 ID，用于外部存档迁移或同步外部时钟。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `frame` | `u64` | 初始帧号。 |
| `last_identity` | `u64` | 初始最大 `ItemId` 数值，不可超过 `identity_limit`。 |

- **返回值**：`Ok(())`；若网络非空、已步进或 `last_identity` 越界返回 `Err(Error::InvalidConfig)`，停机态返回 `Err(Error::Stopped)`。

### `Network::identity_limit` / `set_identity_limit`

```rust
pub fn identity_limit(&self) -> u64
pub fn set_identity_limit(&mut self, maximum: u64) -> Result<(), Error>
```

读取或收紧合法身份（`ItemId` / `SegmentKey` / `PieceId`）的数值上界（默认上限为 `u64::MAX` 或测试收紧值）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `maximum` | `u64` | 新的最大允许身份值，不可小于当前已存在的任意标识值。 |

- **返回值**：`set_identity_limit` 成功返回 `Ok(())`，若低于已有身份返回 `Err(Error::InvalidConfig)`。

### `Network::segments` / `segment_specs` / `segment_spec` / `segment_length_units`

```rust
pub fn segments(&self) -> Vec<(SegmentKey, f64)>
pub fn segment_specs(&self) -> Vec<SegmentSpec>
pub fn segment_spec(&self, key: SegmentKey) -> Result<SegmentSpec, Error>
pub fn segment_length_units(&self, key: SegmentKey) -> Result<u64, Error>
```

查询当前活动段的列表、完整规格（含 `EntryPolicy` 与 `ExitPolicy`）或精确整数刻度长度。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 目标段标识。 |

- **返回值**：列表函数返回按 `SegmentKey` 升序排列的 `Vec`；单段查询在段不存在时返回 `Err(Error::InvalidSegment)`。

### `Network::active_devices` / `links` / `validate`

```rust
pub fn active_devices(&self) -> Vec<DeviceCommand>
pub fn links(&self) -> Vec<(SegmentKey, usize, SegmentKey, usize)>
pub fn validate(&self) -> Result<(), Error>
```

- `active_devices`：列出所有已配置的生产者与消费者设备命令。
- `links`：列出所有段间有向连接 `(source_key, output_slot, target_key, input_slot)`。
- `validate`：执行全量不变量自检（队列间距、AVL 汇总、索引一致性、加权路径长度对齐、路由表有效性与物品守恒）。校验失败返回 `Err(Error::Invariant)` 或对应底层错误。


## 段创建与删除

所有建段接口均执行完整前置校验；任一参数或间距不合法都会原子拒绝，不修改网络状态。初始导入物品均须按**下游到上游**顺序排列。

### `Network::add_segment`

```rust
pub fn add_segment(&mut self, spec: SegmentSpec, seeds: &[Seed]) -> Result<(), Error>
```

按公制米创建新段并可选导入初始物品（标签默认 `ItemTag::DEFAULT`）。长度与物品位置经 `config.meters_to_units` 量化。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `spec` | `SegmentSpec` | 段标识、公制长度、出入口策略。 |
| `seeds` | `&[Seed]` | 下游优先排列的初始物品及其距入口位置（米）。 |

- **返回值**：`Ok(())`；可能返回 `DuplicateKey`、`InvalidConfig`（如 `length < minimum` 或 `step >= length`）、`InvalidItem`、`InsufficientSpace`、`IdExhausted`、`Stopped`。

### `Network::add_segment_units` / `add_segment_units_tagged`

```rust
pub fn add_segment_units(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64)],
) -> Result<(), Error>

pub fn add_segment_units_tagged(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64, ItemTag)],
) -> Result<(), Error>
```

使用精确整数刻度创建段并导入物品（无浮点量化误差）。`seeds` 按下游优先（`position_units` 递减）提供距入口的刻度位置。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 唯一非零段标识。 |
| `length_units` | `u64` | 精确段长刻度，须满足 `config.minimum <= length_units <= MAX_UNITS` 且 `config.step < length_units`；若同时为合流与分流段则须 `>= 2 * units_per_meter`。 |
| `entry` / `exit` | `EntryPolicy` / `ExitPolicy` | 入口与出口策略。 |
| `seeds` | `&[(ItemId, u64)]` 或 `&[(ItemId, u64, ItemTag)]` | 下游优先的初始物品位置（刻度）及可选标签。 |

- **返回值**：`Result<(), Error>`。

### `Network::add_segment_gaps` / `add_segment_gap_units` / `add_segment_gap_units_tagged`

```rust
pub fn add_segment_gaps(&mut self, spec: SegmentSpec, seeds: &[SeedGap]) -> Result<(), Error>

pub fn add_segment_gap_units(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64)],
) -> Result<(), Error>

pub fn add_segment_gap_units_tagged(
    &mut self,
    key: SegmentKey,
    length_units: u64,
    entry: EntryPolicy,
    exit: ExitPolicy,
    seeds: &[(ItemId, u64, ItemTag)],
) -> Result<(), Error>
```

按**差分间距（gap）**直接导入物品队列：首项间距相对段出口计量，后续每项相对前一个下游物品计量（后续项间距必须 `>= config.minimum`）。适合超长路径或跨会话无损导入。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `seeds` | `&[SeedGap]` / `&[(ItemId, u64)]` / `&[(ItemId, u64, ItemTag)]` | 下游优先的差分间距序列；总和不可超过段长。 |

- **返回值**：`Result<(), Error>`；间距不足或总和超界返回 `Err(Error::InsufficientSpace)`。

### `Network::remove_segment`

```rust
pub fn remove_segment(&mut self, key: SegmentKey) -> Result<Vec<ItemId>, Error>
```

删除指定段，自动断开其所有上下游端口连接（并清理关联的合流预留锁与加权路径记录），移除段内全部物品并累加 `stats.removed`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 待删除段标识。 |

- **返回值**：`Ok(Vec<ItemId>)`，返回随该段一并移除的全部物品 ID；段不存在返回 `Err(Error::InvalidSegment)`。


## 连接、切分与合并

### `Network::connect`

```rust
pub fn connect(
    &mut self,
    source: SegmentKey,
    output: usize,
    target: SegmentKey,
    input: usize,
) -> Result<(), Error>
```

将 `source` 的 `output` 出口槽位连接到 `target` 的 `input` 入口槽位。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `source` / `output` | `SegmentKey` / `usize` | 上游段及出口槽位索引（`0..exit.port_count()`）。 |
| `target` / `input` | `SegmentKey` / `usize` | 下游段及入口槽位索引（`0..entry.port_count()`）。 |

- **返回值**：`Ok(())`；槽位越界返回 `UnsupportedObject`，端口已有连接或设备返回 `OccupiedEndpoint`，存在非法自环或间距冲突返回 `Cycle` / `InsufficientSpace`。

### `Network::disconnect`

```rust
pub fn disconnect(&mut self, source: SegmentKey, slot: usize) -> Result<(), Error>
```

断开 `source` 指定出口槽位的下游连接（或清除该出口槽位上的消费者配置），同时将下游对应入口恢复为空闲并释放关联的 `node_hold` 预留锁。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `source` | `SegmentKey` | 上游段标识。 |
| `slot` | `usize` | 出口槽位索引。 |

- **返回值**：`Ok(())`；段不存在返回 `InvalidSegment`，槽位越界返回 `UnsupportedObject`。

### `Network::split` / `split_units`

```rust
pub fn split(
    &mut self,
    key: SegmentKey,
    at: f64,
    upstream: SegmentKey,
    downstream: SegmentKey,
) -> Result<(), Error>

pub fn split_units(
    &mut self,
    key: SegmentKey,
    at_units: u64,
    upstream: SegmentKey,
    downstream: SegmentKey,
) -> Result<(), Error>
```

在距离入口 `at`（米）或 `at_units`（刻度）处将 `key` 切分为两个**未连接**的子段 `upstream` 和 `downstream`，并退役原 `key`。正好位于切点处的物品归属于 `downstream`（入口 `0` 处）。若 `key` 为加权路径段，切点必须精准落在某片边界上。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 待切分原段。 |
| `at` / `at_units` | `f64` / `u64` | 切点距入口的距离。 |
| `upstream` / `downstream` | `SegmentKey` | 新创建的上下游段标识（须互异且未占用）。 |

- **返回值**：`Ok(())`；切点非法、子段短于最小长度或步进约束返回 `Err(Error::InvalidCut)`，新键重复返回 `Err(Error::DuplicateKey)`。

### `Network::join`

```rust
pub fn join(
    &mut self,
    upstream: SegmentKey,
    downstream: SegmentKey,
    joined: SegmentKey,
) -> Result<(), Error>
```

将两段**端口已断开**、策略兼容且同为普通段或同为加权路径段、且同速的传送带首尾合并为单段 `joined`，并退役 `upstream` 与 `downstream`。两段接缝处的头尾物品间距必须满足 `>= config.minimum`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `upstream` | `SegmentKey` | 上游段标识（其出口须为 `Single` 且空闲）。 |
| `downstream` | `SegmentKey` | 下游段标识（其入口须为 `Single` 且空闲）。 |
| `joined` | `SegmentKey` | 合并后的新段标识。 |

- **返回值**：`Ok(())`；端口占用返回 `OccupiedEndpoint`，带速不同返回 `SpeedMismatch`，一侧加权一侧非加权返回 `UnsupportedObject`，接缝间距不足返回 `InsufficientSpace`。
