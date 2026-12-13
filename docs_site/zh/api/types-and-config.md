# 基础类型、配置与错误

本页列出 `rust_conveyor::api`（及核心层重导出）中所有常量、配置结构体、标识类型、端口与路由策略、统计与事件类型，以及统一错误枚举 `Error`。


## 常量

```rust
pub const DEFAULT_UNITS_PER_METER: u64 = 3_840_000;
pub const MAX_UNITS: u64 = 1 << 52;
pub const MAX_FILTER_TAGS: usize = 8;
```

| 常量 | 值 | 说明 |
| --- | --- | --- |
| `DEFAULT_UNITS_PER_METER` | `3_840_000` | 默认每逻辑米对应的整数刻度数。可被 `60`、`120`、`100`、`4`、`3`、`5` 等常用帧率与分母整除，使 `1.0 m/s @ 60 Hz`（`64_000`）与 `0.25 m`（`960_000`）零误差表示。 |
| `MAX_UNITS` | `1 << 52` | 单段长度、单次步进与最小间距的合法刻度上界，避免 `i64` 累加或转回 `f64` 时丢失精确整数表示。 |
| `MAX_FILTER_TAGS` | `8` | 单个出口槽位 `SmallTagSet` 最多允许显式匹配的标签数量。 |


## 定点配置 `Config`

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Config {
    pub units_per_meter: u64,
    pub step: u64,
    pub minimum: u64,
}
```

- `units_per_meter`：每逻辑米的整数刻度数，在 `Network` / `Simulator` 实例生命周期内不可变。
- `step`：新建段的默认每帧位移刻度（允许 `0`，表示默认暂停带）。
- `minimum`：全局统一的物品中心最小间距刻度（必须 `> 0`，且满足 `step <= minimum`）。
- `Config::default()`：`units_per_meter = 3_840_000`、`step = 64_000`（`1/60 m`）、`minimum = 960_000`（`0.25 m`）。

### `Config::fixed`

```rust
pub const fn fixed(units_per_meter: u64, step: u64, minimum: u64) -> Self
```

直接使用调用方给定的整数刻度构造 `Config`，不执行校验（构建 `Network` / `Simulator` 时会调用 `validate`）。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `units_per_meter` | `u64` | 每逻辑米刻度数。 |
| `step` | `u64` | 默认每帧位移刻度。 |
| `minimum` | `u64` | 全局物品最小间距刻度。 |

- **返回值**：`Config`。

### `Config::from_metric`

```rust
pub fn from_metric(speed: f64, dt: f64, minimum: f64) -> Result<Self, Error>
```

使用默认刻度 `DEFAULT_UNITS_PER_METER`，将公制参数量化（`round()`）为定点 `Config`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `speed` | `f64` | 线速度（`m/s`，须有限且 `>= 0.0`）。 |
| `dt` | `f64` | 固定帧时长（`s`，须有限且 `> 0.0`）。 |
| `minimum` | `f64` | 最小间距（`m`，须有限且 `> 0.0`，且 `speed * dt <= minimum`）。 |

- **返回值**：成功返回 `Ok(Config)`；参数非法、量化下溢为 0（当 `speed > 0.0`）、超出 `MAX_UNITS` 或违背 `step <= minimum` 时返回 `Err(Error::InvalidConfig)`。

### `Config::from_metric_scaled`

```rust
pub fn from_metric_scaled(
    units_per_meter: u64,
    speed: f64,
    dt: f64,
    minimum: f64,
) -> Result<Self, Error>
```

与 `from_metric` 相同，但允许自定义 `units_per_meter`。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `units_per_meter` | `u64` | 自定义每米刻度数，须在 `1..=MAX_UNITS`。 |
| `speed` | `f64` | 线速度（`m/s`）。 |
| `dt` | `f64` | 固定帧时长（`s`）。 |
| `minimum` | `f64` | 最小间距（`m`）。 |

- **返回值**：`Result<Config, Error>`；参数不满足范围或约束时返回 `Err(Error::InvalidConfig)`。

### `Config::validate`

```rust
pub fn validate(self) -> Result<(), Error>
```

校验配置是否满足核心前置条件：`1 <= units_per_meter <= MAX_UNITS`、`1 <= minimum <= MAX_UNITS` 且 `step <= minimum`。

- **返回值**：`Ok(())` 或 `Err(Error::InvalidConfig)`。

### `Config::step_meters` / `Config::minimum_meters`

```rust
pub fn step_meters(self) -> f64
pub fn minimum_meters(self) -> f64
```

将 `step` 或 `minimum` 转换为逻辑米（`units as f64 / units_per_meter as f64`），仅用于显示或公制换算。

- **返回值**：`f64`。

### `Config::meters_to_units` / `Config::units_to_meters`

```rust
pub fn meters_to_units(self, meters: f64) -> Result<u64, Error>
pub fn units_to_meters(self, units: u64) -> f64
```

在公制米与整数刻度之间进行换算。`meters_to_units` 采用 `(meters * units_per_meter as f64).round()` 舍入契约。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `meters` | `f64` | 非负有限米数。 |
| `units` | `u64` | 整数刻度值。 |

- **返回值**：`meters_to_units` 返回 `Ok(u64)`，若 `meters` 为负、非有限或超出 `MAX_UNITS` 返回 `Err(Error::InvalidConfig)`；`units_to_meters` 返回 `f64`。

### `Config::half_cell_units`

```rust
pub fn half_cell_units(self) -> Result<u64, Error>
```

计算 2D 网格半格（`0.5 m`）的精确整数刻度 `units_per_meter / 2`。

- **返回值**：成功返回 `Ok(u64)`；若 `units_per_meter < 2` 或非偶数返回 `Err(Error::InvalidConfig)`。


## 标识与基础值类型

```rust
pub struct ItemId(pub u64);
pub struct ItemTag(pub u32);
pub struct SegmentKey(pub u64);
pub struct SegmentSpec {
    pub key: SegmentKey,
    pub length: f64,
    pub entry: EntryPolicy,
    pub exit: ExitPolicy,
}
```

- `ItemId(u64)`：全局唯一物品标识，`0` 保留为无效值。
- `ItemTag(u32)`：轻量不透明物品分类标签，用于声明式分流过滤；默认常量 `ItemTag::DEFAULT = ItemTag(0)`。
- `SegmentKey(u64)`：`api::Network` 对外稳定的段标识，`0` 无效；内部存储句柄不会泄露到 `api` 层。

### `SegmentSpec::new`

```rust
pub fn new(key: SegmentKey, length: f64) -> Self
```

构造入口与出口均为 `Single` 的普通段规格。

| 参数 | 类型 | 说明 |
| --- | --- | --- |
| `key` | `SegmentKey` | 新段的稳定标识（须 `> 0` 且不重复）。 |
| `length` | `f64` | 段物理长度（米）。在 `add_path*` 中会被各 `PieceSpec` 长度之和覆盖。 |

- **返回值**：`SegmentSpec`。

### 导入种子与定位结果

```rust
pub struct Seed {
    pub id: ItemId,
    pub position: f64,
}

pub struct SeedGap {
    pub id: ItemId,
    pub distance: f64,
    pub correction: f64,
}

pub struct Location {
    pub segment: SegmentKey,
    pub position: f64,
}

pub struct EntryRoute {
    pub segment: SegmentKey,
    pub input: usize,
}
```

- `Seed`：按**下游到上游**排序的导入物品，`position` 为距入口的距离（米）。
- `SeedGap`：下游优先的差分间距导入项；首项 `distance` 相对段出口计量，后续项相对前一项计量，`correction` 保留低阶补偿量。
- `Location`：物品所在段与距入口的公制位置。
- `EntryRoute`：物品进入当前段时的入口槽位记录（仅当物品经由当前段的生产或转移进入时存在）。


## 端口策略与声明式分流路由

### `EntryPolicy` / `ExitPolicy`

```rust
pub enum EntryPolicy {
    Single,
    Merge,
    Merge3,
}

pub enum ExitPolicy {
    Single,
    Split,
    Split3,
}
```

| 方法 | 签名 | 说明 |
| --- | --- | --- |
| `EntryPolicy::port_count` | `pub fn port_count(self) -> usize` | 返回入口槽位数：`Single => 1`、`Merge => 2`、`Merge3 => 3`。 |
| `EntryPolicy::is_merge` | `pub fn is_merge(self) -> bool` | `Merge` 或 `Merge3` 时返回 `true`。 |
| `ExitPolicy::port_count` | `pub fn port_count(self) -> usize` | 返回出口槽位数：`Single => 1`、`Split => 2`、`Split3 => 3`。 |
| `ExitPolicy::is_split` | `pub fn is_split(self) -> bool` | `Split` 或 `Split3` 时返回 `true`。 |

### `SmallTagSet`

```rust
pub struct SmallTagSet { /* 固定容量内联数组，最多 MAX_FILTER_TAGS = 8 项 */ }
```

| 方法 | 签名 | 说明 |
| --- | --- | --- |
| `from_slice` | `pub fn from_slice(input: &[ItemTag]) -> Result<Self, Error>` | 去重排序构造标签集合；若为空或去重后超过 `MAX_FILTER_TAGS`（8）返回 `Err(Error::InvalidConfig)`。 |
| `as_slice` | `pub fn as_slice(&self) -> &[ItemTag]` | 返回升序无重复的标签切片。 |
| `contains` | `pub fn contains(&self, tag: ItemTag) -> bool` | 检查是否包含指定 `tag`。 |
| `len` / `is_empty` | `pub fn len(&self) -> usize` / `pub fn is_empty(&self) -> bool` | 返回集合元素数或判空。 |

### `SlotFilter`

```rust
pub enum SlotFilter {
    Any,
    Only(ItemTag),
    Set(SmallTagSet),
}
```

| 变体 / 方法 | 说明 |
| --- | --- |
| `Any` | 通配/兜底出口：当无显式过滤槽位匹配时承接溢出或未分类物品。 |
| `Only(ItemTag)` | 仅显式匹配单一标签。 |
| `Set(SmallTagSet)` | 显式匹配标签集合中的任意标签。 |
| `matches_explicit(self, tag: ItemTag) -> bool` | 仅对 `Only` / `Set` 返回显式匹配结果；`Any` 始终返回 `false`。 |
| `is_any(self) -> bool` | 判定是否为 `SlotFilter::Any`。 |

### `RatioMode` 与 `SplitRouting`

```rust
pub enum RatioMode {
    WorkConserving,
    Strict,
}

pub enum SplitRouting {
    RoundRobin,
    Priority { levels: [u32; 3] },
    Filter { filters: [SlotFilter; 3], strict: bool },
    Ratio { weights: [u32; 3], mode: RatioMode },
}
```

- `RoundRobin`：默认轮询分流；某出口阻塞时自动尝试下一个可接收出口（工作守恒）。
- `Priority { levels }`：数值越大优先级越高；优先尝试高优先级出口，同级轮询，高优阻塞时溢流至低优。仅前 `exit.port_count()` 个元素生效。
- `Filter { filters, strict }`：优先匹配 `Only`/`Set` 槽位；若某标签匹配多个显式槽位则在其间轮询。`strict = false` 时，显式出口全满可溢流至 `Any` 出口；`strict = true` 时显式匹配标签不可溢流至 `Any`，未匹配任何显式规则的物品才走 `Any`。
- `Ratio { weights, mode }`：按平滑加权轮询（Smooth Weighted Round-Robin）分配各出口权重（未激活槽位权重须为 `0`，激活槽位须至少有一个权重 `> 0`）。`WorkConserving` 在首选出口阻塞时回退到其他权重 `> 0` 的可用出口；`Strict` 严格等待当前配额出口释放，不跳槽。

#### `SplitRouting::validate`

```rust
pub fn validate(self, exit: ExitPolicy) -> Result<(), Error>
```

校验路由规则与目标 `ExitPolicy` 的兼容性（例如 `Single` 仅允许 `RoundRobin`、`Ratio` 激活槽位权重不全为 0 且不溢出）。

- **返回值**：`Ok(())` 或 `Err(Error::InvalidConfig)`。


## 统计、帧结果、事件与能力描述

```rust
pub struct Stats {
    pub frame: u64,
    pub blocks: u64,
    pub items: usize,
    pub segments: usize,
    pub junctions: usize,
    pub objects: usize,
    pub storage_blocks: usize,
    pub height: usize,
    pub initial: u64,
    pub produced: u64,
    pub consumed: u64,
    pub transferred: u64,
    pub removed: u64,
}
```

守恒恒等式：`items as u64 == initial + produced - consumed - removed`。

```rust
pub enum Event {
    Produced { segment: SegmentKey, slot: usize, item: ItemId },
    Consumed { segment: SegmentKey, slot: usize, item: ItemId },
    Transferred { source: SegmentKey, output: usize, target: SegmentKey, input: usize, item: ItemId },
}

pub struct Tick {
    pub stats: Stats,
    pub events: Vec<Event>,
    pub total_ns: u64,
    pub plan_ns: u64,
    pub motion_ns: u64,
    pub commit_ns: u64,
    pub visited_nodes: u64,
}
pub type Frame = Tick;
```

```rust
pub struct Sample {
    pub id: ItemId,
    pub position: f64,
    pub tag: ItemTag,
}

pub struct SamplePage {
    pub items: Vec<Sample>,
    pub required: usize,
}

pub struct ExchangeResult {
    pub ids: Vec<ItemId>,
    pub count: usize,
}

pub struct ExtractedItem {
    pub id: ItemId,
    pub position: f64,
    pub position_units: u64,
    pub tag: ItemTag,
}

pub struct ExtractResult {
    pub items: Vec<ExtractedItem>,
    pub count: usize,
}

pub struct DeviceCommand {
    pub segment: SegmentKey,
    pub slot: usize,
    pub enabled: bool,
    pub quota: usize,
    pub producer: bool,
}

pub struct Capabilities {
    pub inputs: usize,
    pub outputs: usize,
    pub uniform_speed: bool,
    pub uniform_spacing: bool,
    pub snapshot_version: u32,
}
```


## 错误枚举 `Error`

```rust
pub enum Error {
    InvalidConfig,
    InvalidSegment,
    InvalidItem,
    DuplicateKey,
    InvalidCut,
    OccupiedEndpoint,
    SpeedMismatch,
    UnsupportedObject,
    Cycle,
    InsufficientSpace,
    IdExhausted,
    Numerical,
    Invariant,
    Injected,
    Stopped,
    InvalidCell,
    OccupiedCell,
}
```

| 变体 | 触发语义 |
| --- | --- |
| `InvalidConfig` | 参数越界、非有限浮点、刻度配置非法、配额超出 `1..=64`、步进超过 `minimum` 或段长、快照格式损坏或版本不兼容。 |
| `InvalidSegment` | 找不到对应的 `SegmentKey` / `SegmentId`，或对非加权路径段调用路径操作。 |
| `InvalidItem` | `ItemId(0)`、重复/已存在/不存在的物品 ID、超出 `identity_limit` 或不存在的 `PieceId`。 |
| `DuplicateKey` | 新建/切分/合并指定的 `SegmentKey` 或 `PieceId` 与现存标识冲突。 |
| `InvalidCut` | 切分位置超出 `(0, length)`、未落在合法片边界上，或切分后任一子段不满足最小长度与步进约束。 |
| `OccupiedEndpoint` | 目标输入或输出槽位已绑定连接或启用中的设备（不会静默覆盖连接）。 |
| `SpeedMismatch` | 尝试连接或合并的两端不满足带速约束（如合流/普通合并对同速有要求时）。 |
| `UnsupportedObject` | 槽位索引超限，或该对象策略/几何类型不支持所请求的操作（如在非 `Single` 端口执行批量收发、在非 `Merge` 段设置合流优先级）。 |
| `Cycle` | 拓扑连接形成不允许的零长度或直接自环约束违背。 |
| `InsufficientSpace` | 物品导入或中段插入违背段内或跨接缝最小间距 `minimum`，或超出段边界。 |
| `IdExhausted` | `ItemId`、`SegmentId`、帧号或 `CellId` 达到上限（如 `identity_limit` 或 `u64::MAX`）。 |
| `Numerical` | 距离累积或时间推进发生数值溢出或非有限值。 |
| `Invariant` | 内部结构不变量校验失败（通常伴随停机保护）。 |
| `Injected` | 测试故障注入触发的错误（对应 `Fault`）。 |
| `Stopped` | 先前一次内部变更失败导致实例进入停机态；调用方须重建或从快照恢复。 |
| `InvalidCell` | 2D 网格坐标溢出、无效端口组合、不存在的网格/半格臂或非连续建造路径。 |
| `OccupiedCell` | 建造路径覆盖了无限箱/源格，或源格与传送带格重叠。 |
