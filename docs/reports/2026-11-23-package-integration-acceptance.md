# 2026-11-23：首版包化与宿主接入验收

面向包消费者与维护者。范围为 `feat/package-integration` 工作树，
基线 `14476e0`；ProjectFactory 接入为独立 `feat/rust-conveyor-integration`，
基线 `393c219`。未创建提交、tag 或发布。
公开规则由 [宿主接口契约](../specs/host-api.md)维护，
后续任务见 [方案交付范围](../plans/plan-package-integration.md#2026-11-23-交付范围与后续任务)。

本轮包化、三维宿主接入及百万压力验证已完成。
核心模拟开销在实测长线路下很小，完整游戏仍受 Godot 表现和内存成本限制；
性能汇总由下文链接的宿主记录维护，不宣称同规则加速或 60 FPS。

## 交付与验证

核心提供不依赖引擎的 metric 网络、稳定片段/物品身份、补偿距离导入、
AVL 加权定位与边界编辑、有限设备交换、实际成交来源、只读区间查询、
版本化完整快照及失败停止。Godot 桥接独立于游戏类，使用 packed 批量接口。
ProjectFactory 保留 `LogisticsData` 门面和设备规则，
显式选择 Rust 时按三维中心线弧长运输，组合存档保留后端。

- 最终 `cargo fmt --all --check`、workspace Clippy（警告作为错误）、
  debug/release workspace 测试及 release workspace 构建通过。
  两种测试配置各 233 项通过、零失败、零过滤，含 44 项公开包契约测试。
- 最低 Rust 版本 1.94.1 检查核心与 Godot 桥接通过。
- 从实际 `rust_conveyor-0.1.1.crate` 解包，仅引用该包的独立消费项目，
  在 Rust 1.94.1 离线运行非方格三维示例通过。
- 独立 Godot 项目只复制 bundle 的完整 addon，显式加载扩展后，
  完整原生契约输出 `RustConveyor GDExtension contract passed`。
  此路径不需要接收方持有作者源码或 Rust 编译器。
- 构建器在自定义 target 目录和默认目录有旧库的条件下仍选中
  Cargo JSON 报告的实际原生宿主库，哈希对应。
  宿主 provenance 预检拒绝修改过的库选择条目及错误执行平台清单。

核心本地产物为 `target/package/rust_conveyor-0.1.1.crate`；
Godot 最终 bundle 为 `target/dist/rust-conveyor-godot-macos-arm64-final/`。
bundle 包含构建清单、完整第三方 notices 与未修改的 MPL 依赖源码。
复现构建使用 `cargo package -p rust_conveyor --allow-dirty` 和
`bash godot/package.sh NEW_OUTPUT release`；输出目录必须尚不存在。
此处的 `--allow-dirty` 用于已授权且尚未提交的工作树，不跳过 Cargo 验证。
最终文档更新后重新打包并通过 Cargo 包内构建验证；
bundle 原生库哈希与实测库一致，接口文档与当前权威文件逐字节一致。
第三方清单所列 notices 全部存在，8 份未修改 MPL 依赖源码随包提供。
对应日志为 `/tmp/rust_final_document_package_20261123.log` 与
`/tmp/rust_final_document_bundle_20261123.log`。

## 独立审查与证据

实现、宿主与分发已按验收先于实现的顺序接受独立 subagent 审查。
历史 Request Changes 原文保留，后续条目记录逐项修复及收口：
[核心最终复审](2026-11-23-package-integration-independent-review.md)、
[分发及测量来源复审](2026-11-23-distribution-review.md)。
Critical/Important 阻断项均已关闭；复审不等于其他平台或性能比较批准。

最终原始日志保留于本机临时目录：
`/tmp/rust_verified_{fmt,clippy,debug,release}_20261123.log`、
`/tmp/rust_msrv_1941_20261123.log`、
`/tmp/rust_standalone_acceptance_complete_20261123.log`、
`/tmp/rust_custom_target_acceptance_20261123.log`。
ProjectFactory 完整验证和最终压力结果由
[宿主验收记录](../../../Godot/project-factory/docs/reviews/2026-11-23-rust-conveyor-host.md)维护。
这些路径是当次本地证据，不是包消费者必须具备的目录。

## 限制

仅 macOS arm64 / Godot 4.7.2 具有本次运行证据。
一个最小独立空项目的无头 `--import` 曾在引擎阶段异常退出；
后续独立运行时显式加载通过，ProjectFactory 完整导入也通过，
不将前者记作普适新项目导入通过。
二维观察器迁移、Godot 加权构建接口、任意片段内部编辑、
多线程与其他引擎绑定仍是后续范围。
宿主编辑全量重建，显示仅使用已提交 tick；
不承诺跨平台逐位锁步或与旧 GDScript 后端逐 tick 相同。
