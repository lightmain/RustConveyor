# 验证与实验命令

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
