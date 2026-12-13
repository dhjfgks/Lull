# Quiet 实测归档 · 2026-12-13

2026-12-13 02:23–04:33（+08:00）在 Apple M2、macOS 27.2.1 (26B131)、arm64、Rust 1.100.1 release 上采集的原始记录。汇总与结论见 [`../PERFORMANCE.md`](../PERFORMANCE.md)「四项关键测试」；本目录只存原始数据与格式说明，不写结论。共 46 个文件、约 524 KB，全部跟踪入库（`.gitignore` 已注明不要用 `*.csv` / `*.log` / `*.xml` 全局规则误伤本目录）。

## 目录

| 子目录 | 文件 | 内容 |
|---|---|---|
| `cold/` | `cold1.csv` … `cold10.csv`（10） | 测试 1：直接 `--hardware` 冷启动 ×10，每例启动 5 秒 + 稳定 25 秒（rusage 段） |
| `long/` | `hardware30.csv`、`hardware60.csv` 及各自 `-state.csv`（4） | 测试 2：硬件页长跑 30 / 60 分钟，每分钟一行；state 为同期窗口状态核对 |
| `isolate/` | `b{1,2}-{full,cpu,gpu,report,smc,battery,none}.csv/.log`（28） | 测试 4：`bench-isolation` 诊断构建逐组关闭（leave-one-out），b1 正序、b2 逆序，每例启动 5 秒 + 稳定 32 秒 |
| `traces/` | `tray-cpuusage.xml`、`hardware-cpuusage.xml`、`templates.txt`、`instruments.txt`（4） | 测试 3：Instruments 附着录制 15 秒的 toc 导出表及模板/仪器列表原文 |

## 格式

测量 CSV（`scripts/quiet.py` 的 `measure` 输出，`quiet-isolate.py` 复用同一格式）：

| 列 | 含义 |
|---|---|
| `end_local` | 采样段结束的本地时间（ISO 8601，含时区） |
| `pid` / `phase` | 目标 PID；段名（`launch` / `stable` / `hardware` / `tray`） |
| `seconds` | 本段 rusage 采样区间实测时长（秒） |
| `wall_s` | 含 sleep 的墙钟进度（秒），仅作进度参考 |
| `cpu_ms` | 区间内 user+system 线程 CPU 时间（毫秒，`proc_pid_rusage`） |
| `cpu_pct` | `cpu_ms / seconds / 10`，即单核百分比 |
| `start_bytes` / `end_bytes` | 段起止的 Physical Footprint（字节）；首行 `start_bytes` 为空 |
| `package_idle` | 区间内 package idle 计数增量 |
| `interrupt` / `interrupt_per_s` | 区间中断增量及每秒值。注意：这不是 Instruments 的 Idle Wakeups（见 PERFORMANCE.md） |

状态 CSV（`scripts/quiet-state.py`，长跑期间每分钟一行）：`epoch,pid,onscreen,front,sampler`，均为实测值。hardware30 为 30/30、hardware60 为 60/60 三项满格（与 CSV 的 PID 一致）。

隔离日志（`isolate/*.log`，应用 stderr）：每行 `bench <组名> <数值>`，数值为该组本次读取的线程 CPU 时间（纳秒，`CLOCK_THREAD_CPUTIME_ID`，见 `crates/lull-macos/src/hardware/isolation.rs`）；被关闭的组打印 `bench <组名> off`。每组首行含初始化（动态加载/订阅），汇总时须跳过。

trace XML（`traces/*.xml`，`xctrace export --toc` 产物）：`ProcessCPUUsage` 表，10 ms 一行。相邻行相同值用 `ref=` 引用首行保存，解析时必须展开引用，直接抓数值会漏读。

## 重算与复现

汇总脚本按单个子目录运行（其入参目录须直接包含 CSV）：

```sh
python3 scripts/quiet-summary.py docs/quiet-2026-12-13/cold
python3 scripts/quiet-summary.py docs/quiet-2026-12-13/long
python3 scripts/quiet-summary.py docs/quiet-2026-12-13/isolate   # 附带 bench 线程耗时
```

注意：`quiet-summary.py` 输出隔离线程耗时的标签写着 ms，但除数为 1000，在日志单位为纳秒时实际得到的是 µs 数值，引用时需再除以 1000 得毫秒（PERFORMANCE.md 测试 4 已按正确单位换算）。

重新采集需要已构建的 `target/Lull.app` 且 Lull 未运行，输出目录必须不存在（脚本以独占模式建文件）：

```sh
python3 scripts/quiet.py <输出目录> cold|long|tray [轮数]
python3 scripts/quiet-isolate.py <输出目录>   # 诊断构建写入 target/quiet-build
python3 scripts/quiet-trace.py <输出目录>     # 每模板附着录制 15 秒
```

## 已知缺失

- 测试 3（tray 段）的 `tray.csv` / `tray-state.csv` 未归档：目录中只有 `traces/tray-cpuusage.xml`（PID 10048），其 3 分钟量无法重算，只能引用该短窗导出表。详见 PERFORMANCE.md 测试 3。
- Instruments 原始 `.trace` 包未归档（体积大、含本机路径，`scripts/quiet-trace.py` 注明 Do not share raw traces），已由 `.gitignore` 的 `*.trace/` 排除；仓库内只保留导出的 XML/txt。
- `traces/` 下每模板录制时的应用日志（`quiet-trace.py` 的 `*-*.log`）未归档，仅保留 XML 与列表原文。
