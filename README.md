# Lull · Quietly watching. Barely waking.

macOS 13+ 菜单栏工具，Phase 4 进行中 · CPU、内存、网络、进程、磁盘及短期历史。概览、历史和磁盘页的自动模式在 Dashboard 聚焦时约每秒更新，失焦或选择节能时约每 3 秒更新。进程页约每 3 秒更新。分项图标模式下关闭、隐藏或最小化窗口时停采；紧凑单栏为维持活动条会继续低频采样。首个 CPU 和网络样本只建立基线。

## 运行

需要 Xcode 命令行工具和 rustup。使用 Rust stable（本次 1.100.1，Edition 2024；工作区要求 1.100+，未测试旧版 1.89）。从项目根目录执行：

```sh
rustup update stable
cargo build --workspace --release --locked
sh scripts/bundle.sh
open target/Lull.app
```

首次启动在菜单栏显示一个紧凑状态项（不显示 Dock 图标）：电池圆环 + 中心 Lull 波形 + 底部网络活动点 + 右侧 CPU/内存活动条。**鼠标悬停打开概览**（CPU、内存、网络、磁盘、电池的关键值），**悬停概览任一行时详情从侧边弹出，概览保持不动**（内存为已用/构成/点阵历史/压力与交换/Top 进程，与 Pulse 同款的原生 NSPopover；其余为关键数值行）；点面板外关闭。CPU/内存条在高负载时变为橙色、90% 以上为红色；接通电源时电池环为绿色，电量 20% 及以下为红色。**右键（或 Control+单击）**弹出菜单，可打开 Dashboard 或退出。设置页可在「紧凑单栏」与「分项」之间切换；分项模式为五枚独立状态项（CPU / 内存 / 网络 / 磁盘 / 电池），单击任一图标弹出对应面板。紧凑单栏会持续采样以维持活动条（无面板时约每 3 秒）；分项模式选择「仅图标」时，所有面板关闭即停采。面板里也有「打开 Lull」和「退出」。若图标被刘海遮挡，可用下面的命令直接打开或退出：

```sh
target/release/lull-ui --open
target/release/lull-ui --history
target/release/lull-ui --processes
target/release/lull-ui --disk
target/release/lull-ui --hardware
target/release/lull-ui --eco  # 打开并选择节能模式
target/release/lull-ui --popover  # 弹出菜单栏概览（分项布局为内存面板）
target/release/lull-ui --quit
```

直接运行裸二进制没有 .app 的 LSUIElement 设置。应用包仅供本机开发，重建前请先退出。

## 诊断快照

`target/release/lullmon 2` 在间隔 2 秒的两次读数后输出一行 JSON（默认 1 秒，可选 1–60 秒）。CPU 总计和各逻辑核均为百分比；内存和交换空间按字节。continuous_ns 为包含睡眠时间的单调时间戳，不是 Unix 时间。不可用项保留状态，值为 null。interfaces.value 按接口列出系统原始计数、包数、错误数和 bytes_per_second（rx 接收，tx 发送）。CLI 不依赖窗口进程。

## 历史和内存压力

左上角选择「历史」，或运行 `target/release/lull-ui --history`。内存曲线可选活跃、锁定、压缩或已用交换空间。网络下行和上行使用同一纵轴，按接口分别记录。每条曲线只保留最近 60 秒，最多 61 点。关闭、最小化或隐藏窗口会清空历史。

压力色条每个点代表一次采样：绿为正常、黄为警告、红为严重，缺失留空。CLI 的 `memory_pressure.value` 对应 normal / warning / critical；不可用时为 null，查看 status 获取原因。`swap_pages.value.in`、`out` 是系统累计交换页数，不是字节或速率。

## 进程与磁盘

Dashboard 左上角切换 **概览 / 历史 / 进程 / 磁盘**。进程页可按名称子串或 PID 搜索，并按 CPU、物理占用、读取、写入排序。首轮速率显示 —，等第二轮差分；一个满载逻辑核心为 100%，多线程进程可超过 100%。权限受限、已退出和其他失败单独计数，不用 0 替代缺失数据。

```sh
target/release/lullmon processes 3 --sort cpu --limit 10
target/release/lullmon processes 1 --sort memory --search Finder
target/release/lullmon processes --sort read
target/release/lullmon processes --sort write
target/release/lullmon disk 2
```

两种报告间隔默认 1 秒，可设 1–60 秒；进程默认显示前 20，最多 10000。CPU 是百分比，Physical Footprint 是字节，磁盘速率是字节/秒，start_unix_us 为 Unix 微秒。名称来自内核短名，可能截断。默认无子命令的快照不采进程或磁盘。

进程详情会显示 PID、PPID、PGID、进程组成员及各自的 PID，可单击成员切换；「退出 / 强制退出」需要二次确认，分别发送 SIGTERM / SIGKILL。命令路径旁有复制按钮。详情展开后进程表保留读写列，可横向滚动查看。

磁盘容量来自 /System/Volumes/Data。已分配按总块数减空闲块数计算，APFS 共享空间使它不等于该卷独占文件大小。吞吐量是所有可见块存储驱动计数差分，可能包含磁盘映像等虚拟设备；不等于数据卷或内置 SSD 的独立物理吞吐量。缓存、写回和不同统计层会使进程与设备读写量不一致。

## 阅读 Dashboard

- CPU 曲线按真实时间展示最近 60 秒，暂停采集或检测到休眠后重建。没有数据的区间不补零。
- 活跃、非活跃、锁定、压缩各自以物理内存为分母，不合并为“已用”。可清除等分类可能重叠。压力等级独立读取，不按空闲比例推算。
- 网络下拉菜单切换单个接口。默认优先选择已启用、收发包计数较高的 en*，不代表系统默认路由。VPN、回环及物理链路不相加。速率为近似值，系统原始字节数可能有取整或回退，不适合流量计费。
- 节能模式也可用 --eco 打开，切回自动用右上角菜单。选择仅在当前进程内保留。

## 检查

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo deny --locked check advisories  # 需另装 cargo-deny
rustup target add x86_64-apple-darwin
cargo build --locked --workspace --release --target x86_64-apple-darwin
```

## 更新

设置页和窗口底部有「检查更新」。点击后读取 `https://github.com/dhjfgks/Lull/releases/latest` 的跳转，从最终 URL 解析最新 tag；**不访问 `api.github.com`，不发送设备信息，也没有后台自动检查**。发现新版本时打开 GitHub Release 页面手动下载；仓库尚未发布 Release 时会显示对应提示。

## 实验性硬件读数

仅在「硬件」页按约 10–12 秒的间隔刷新，或执行 `target/release/lullmon hardware 10`（间隔 1–60 秒）。IORegistry 报告 GPU 使用率和系统内存占用，并非独立显存。仅在已验证的 Apple M2 档位布局上，第二次采样起由 IOReport 估算活跃时段平均频率，不是瞬时实测时钟。ANE 只有电源状态码，使用率返回 Unsupported / null。其他机型可能只支持部分字段。

硬件页还显示系统热状态、内置电池电量、外接电源与充电状态、电池功率绝对值。Apple M2 额外尝试读取 CPU / GPU 可用传感器均温、整机功耗、首个风扇转速与 CPU / GPU 区间平均功耗。均温不等于芯片热点；整机功耗不是 SoC 功耗。能量计数未变化时返回 NoTicks，不按零瓦处理。没有风扇读数也不代表风扇停转。所有项目均无需 sudo。

[架构](docs/ARCHITECTURE.md) · [性能实测](docs/PERFORMANCE.md) · [接口依据](docs/API_SOURCES.md) · [安全边界](docs/SECURITY.md) · [计划](docs/ROADMAP.md)

## 许可证

Copyright (C) 2026 dhjfgks

本项目以 GNU General Public License v3.0（仅此版本）发布，全文见 [LICENSE](LICENSE)。SPDX 标识：`GPL-3.0-only`。
