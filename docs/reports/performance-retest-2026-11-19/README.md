# 2026-11-19 性能重测复现

主报告：[性能重新测试报告](../2026-11-19-performance-retest.md)。

被测核心是 HEAD `0247f02f39f7f662d5eedafd07566b7d8a760b58`。本目录脚本只负责
采样、校验和报告生成，未修改生产代码。七套原矩阵及方格测试使用仓库原 release CLI；
环／链矩阵、新增中心线和尾延迟程序直接链接同一 release rlib，不启动 GUI。
原环／链 CLI 在满环设备夹具传入两个新对象标识时返回 InvalidConfig：
当前 Junction(at=0) 只创建一个对象，余下标识未消费。`rings_fixture.rs` 仅把该夹具
改成传入一个标识，其余17个场景仍用原 Case::build；18组全部按原样本量重跑，
并沿用原 Recorder 跨组缓冲，不把原失败运行的250,000条采样混入正式分位。

在仓库根目录执行下列命令。使用新的原始数据目录；采样程序拒绝覆盖同名数据。
所有计时命令串行运行，不同时启动编译、统计分析或其它性能测试。

```sh
cargo build --release --lib --bin rust_conveyor --bin grid_bench
ls -ld /tmp
mkdir /tmp/rust-conveyor-perf-new
rustc --edition 2024 -C opt-level=3 -C debuginfo=1 \
  docs/reports/performance-retest-2026-11-19/current_core.rs \
  --extern rust_conveyor=target/release/librust_conveyor.rlib \
  -L dependency=target/release/deps \
  -o /tmp/rust-conveyor-perf-new/current-core
rustc --edition 2024 -C opt-level=3 -C debuginfo=1 \
  docs/reports/performance-retest-2026-11-19/rings_fixture.rs \
  --extern rust_conveyor=target/release/librust_conveyor.rlib \
  -L dependency=target/release/deps \
  -o /tmp/rust-conveyor-perf-new/rings-fixture
python3 docs/reports/performance-retest-2026-11-19/run_current.py \
  /tmp/rust-conveyor-perf-new /tmp/rust-conveyor-perf-new/current-core --pilot
python3 docs/reports/performance-retest-2026-11-19/run.py \
  /tmp/rust-conveyor-perf-new --ring-binary /tmp/rust-conveyor-perf-new/rings-fixture
python3 docs/reports/performance-retest-2026-11-19/run_current.py \
  /tmp/rust-conveyor-perf-new /tmp/rust-conveyor-perf-new/current-core
```

`run.py --suites scaling` 可单独执行矩阵子集，后续通过 `--suites` 指定尚未执行的组。
本轮先测 scaling，再测剩余八组（含 grid），最后补测当前中心线和尾延迟。
`run_current.py` 的 CPU 竞争组自动创建20个计算进程，结束或失败后自动终止并等待退出。
除竞争组外不会主动施加负载；背景任务和机器频率未锁定。

全部采样完成后再进行统计分析。分析器复用上一级已验证的两个矩阵校验模块，
不调用它们覆盖历史文件的 `main`（方格模块的输出重定向到新临时目录）。
输出目录须已存在；在新实验中应保留本轮摘要，另建输出目录。

```sh
python3 docs/reports/performance-retest-2026-11-19/analyze.py \
  /tmp/rust-conveyor-perf-new /tmp/rust-conveyor-perf-new
```

`--retry-failed` 可归档失败运行的CSV和日志后重跑指定组；历史失败记录仍保留在 manifest。
本轮中间接续脚本留在原始临时目录，最终交付仅保留必要复现资产。

本轮的正式摘要输出在本目录，`render_report.py` 据本目录已验证 JSON 生成主报告，
并从上一级历史 alpha-1.1 摘要提取少量相同窗口的对照值。重生成主报告会覆盖主报告，
新实验应使用独立报告名或先保留旧版。

尾延迟探针仅支持本轮 `aarch64-apple-darwin` ABI：按照 SDK `sys/resource.h`
声明 `getrusage(RUSAGE_SELF)`。timeval 为64位秒、32位微秒和对齐填充，
rusage 总长144字节，包含两个 timeval 与14个 long。
进程驱动单线程，用户加内核 CPU 时间精度1µs；不在模拟核心插入计时探针。
两次 getrusage 的外围成本落入 CPU 差值，外层墙钟仅包住 step（control 另含一次等待）。
因此它用于区分明显的离CPU等待，不适合精确量化亚微秒开销。

新增 C1 性能轮关闭诊断捕获；行为核验轮开启诊断、检查入口顺序和0.25秒稳态确认间隔。
预检曾发现测试工具把关闭诊断时的即时轨迹释放断言用于开启诊断的帧；
诊断预约记录会保留轨迹引用。已修正此口径，全部 pilot 重跑通过，
失败预检文件单独保留，不计入正式样本；生产核心未修改。
三出口例持续供料，东出口没有消费者，南北有消费者。环使用每格
0.125/0.375/0.625/0.875四个位置，缺件例只删一件。
运行中编辑在主路径继续推进时增删独立空格，核对时间、总件数与首/中/尾三件坐标；
测的是完整中心线重建，不包括前端路径推导和渲染。

正式样本量：原八矩阵13,210,600；方格3,936；C1 700,000；
运行中编辑3,840；尾延迟4,310,000；合计18,228,376。行为核验和 pilot 不混入分位。
所有本轮分位使用 `floor((n−1)×p/100)`，失败撤销不作为成功帧吞吐量。

`manifest.json` 记录原始 CSV 和运行日志路径、命令、退出码、资源、源码及二进制 SHA-256。
原始 CSV 放在本机临时目录，摘要及尾部代表样本放在仓库；需要长期保存全部时间序列时，
应复制整个原始目录并按 manifest 验证哈希。
