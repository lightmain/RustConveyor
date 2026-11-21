# 分流再汇合尾部实验的复现

结论见父目录的2026-11-21-cohort-tail.md。

源码起点是commit 27bc78cc8a119547c7336797d4ef04afe0083fb1加上一份报告目录
query-reuse-2026-11-21/optimization.patch。source-hashes.json记录59个输入文件，
其中5个after源码快照已在上一份归档的sources/after中保存。

生成脚本显式使用/Users/bytedance/home/Develop/PlayGround/RustConveyor作为源码根目录，
使用/tmp/rust-conveyor-cohort-tail作为临时实验目录。其他机器需修改这两个路径。
prepare.py会校验源码哈希，建立clean/probe副本、加入同一缓冲驱动并编译；
run.py串行执行四次1000帧计时和两次1000帧状态检查。
prepare_extra.py、run_extra.py、refine_alloc.py分别构造并细分独立allocator观察。
analyze_old.py、analyze_new.py、analyze_extra.py执行分组和等价性检查。

分析脚本的HTTP POST仅发生在数据计算结束后，用于当次临时证据采集，不在计时区间。
离线复核可删去分析脚本末尾POST部分；统计JSON生成和断言在POST之前完成。

instrumentation.patch针对干净源码；allocation-instrumentation.patch针对probe源码。
query_retest.rs和cohort_phases.rs保留实际使用的公共API驱动。
所有阶段时间属于计时探针；allocator观察CSV的时间不得用来报告干净性能。
public-phases.csv的数据来自35个step开始前的时刻，每类4096队列均按头部bits精确分组。
一次输出的CSV表头因父进程缓冲出现在末尾，归档时移动到第一行；
run_extra.py已加入flush保证复现时表头在前。其余数据未改变。

manifest.json记录每个正式证据文件的SHA-256、压缩前SHA-256和外部旧数据SHA-256。
源码副本、二进制、collector、环境文件和临时调试日志在完成后清理。
