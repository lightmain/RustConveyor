# 验证与实验命令

**本节以下的原命令与结果属于 alpha-1.0 历史验收。**
alpha-1.1 使用独立文件名前缀，入口如下，不覆盖历史CSV：

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo test --workspace --release
cargo build --workspace --release
sh docs/reports/run-alpha11.sh
cargo run --release -p conveyor_viewer
```

[run-alpha11.sh](run-alpha11.sh)顺序执行原scaling/edits/mixed/junction/rollback/diagnostics
和新增环/拓扑矩阵。普通组10,000帧、5次独立重复；mixed每重复100,000帧；
两种编辑组10,000次操作、5次重复及至少120帧跟踪；分配诊断单独10,000次操作。
每个普通重复在独立实例预热32帧后重建被测初态，诊断不开双实例预热。
新增alpha11 suite使用显式LogicalKey和固定的二进制微隙；
继承随机编辑种子 `0x72657374636f6e76`。

原始数据为 `results/alpha11-*.csv`，独立汇总脚本为
[alpha11_summarize.py](alpha11_summarize.py)，结果进入本目录的
`alpha-1.1-summary.csv/json`、`alpha-1.1-measurements.md`、数据SHA256及校验log。
脚本区分各组前120帧与后续窗口，后续窗口不一律假定稳态；
核对时间分项、守恒存储界、固定定稿/预测次数与轨迹创建/析构。
GUI与位置导出不计入此无界面性能矩阵。
脚本最后运行 [alpha11_evidence.py](alpha11_evidence.py)，记录源码/发布二进制身份、
八个进程的时间及RSS；结果见 [资源表](alpha-1.1-runtime-summary.md)。
当前正式结果为13,210,600行、164分组，校验通过；完整解释见
[本版报告](2026-11-18-alpha-1.1-development-report.md)。

只重做数据分析与身份记录，不重新测速：

```sh
python3 docs/reports/alpha11_summarize.py
python3 docs/reports/alpha11_evidence.py
```

图形功能与自动回归命令见
[alpha-1.1-functional-acceptance.md](alpha-1.1-functional-acceptance.md)。

工作目录：`/Users/bytedance/home/Develop/PlayGround/RustConveyor`。
全部操作使用单线程模拟、release 测速；性能命令顺序运行。
测试时可使用 Rust 测试框架的默认并行，测试进程结束后才开始正式测速。

## 最终验证

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test --release
cargo build --release
```

完整测试输出保存为 `verification-final.log`。
开发中早期验证及已修复失败保存在 `verification.log`；
第二次审查的修复前/后回归分别为 `review-regression-before.log`、
`review-regression-after.log`。历史失败没有删除或改为成功记录。

## 正式测量

```sh
target/release/rust_conveyor simulate --blocks 1000000 --items 1000000 --segments 1 --frames 10000 --csv results/simulate.csv
target/release/rust_conveyor bench --suite scaling --repeats 5 --frames 10000 --csv results/scaling.csv
target/release/rust_conveyor bench --suite edits --repeats 5 --operations 10000 --followup-frames 120 --csv results/edits.csv
target/release/rust_conveyor bench --suite mixed --repeats 5 --frames 100000 --csv results/mixed.csv
target/release/rust_conveyor bench --suite junction --frames 10000 --repeats 5 --csv results/junction.csv
target/release/rust_conveyor bench --suite rollback --frames 10000 --repeats 5 --csv results/rollback.csv
/usr/bin/time -l target/release/rust_conveyor bench --suite diagnostics --operations 10000 --csv results/diagnostics.csv
python3 results/summarize.py
python3 docs/reports/render_measurements.py
```

正式测量的运行时间/终端输出在 `benchmark-runtime.log`；
单独分配诊断的进程 RSS 与时间在 `allocation-runtime.log`；
汇总与完整性校验输出在 `measurement-summary.log`，完整分位与计数表在 `measurements.md`。
最终各命令退出状态与覆盖数量以交付报告为准。
源码校验和保存为 `source-sha256.txt`，数据校验和保存为 `data-sha256.txt`。

## 保留的失败复现

```sh
# 单分量树总距离使合法接缝误判；该运行发生在修复前。
target/release/rust_conveyor bench --suite edits --operations 10000 --followup-frames 120 --csv results/edits-failed-rounded-summary.csv
# 旧紧密、无消费诊断导致真实接缝关闭，并漏写最后错误。
target/release/rust_conveyor bench --suite diagnostics --operations 100 --csv results/diagnostics-failed-seam.csv
# 两项空间问题的失败单元测试，运行于修复前。
cargo test --release --test flow
```

这些命令对应旧源码状态，当前源码不应复现同一缺陷。
旧失败 CSV 和回归输出仅作为修复证据，不参与正式性能汇总。
