<p align="center">
  <img src="apps/lull-ui/AppIcon.png" width="96" alt="Lull app icon">
</p>

<h1 align="center">Lull</h1>

<p align="center">
  <strong>Quietly watching. Barely waking.</strong><br>
  macOS 13+ 菜单栏系统监视器 · Rust + CPUI · 默认只占一个状态项
</p>

<p align="center">
  <a href="https://github.com/dhjfgks/Lull/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/dhjfgks/Lull/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <img alt="macOS 13+" src="https://img.shields.io/badge/macOS-13%2B-000000?logo=apple&logoColor=white">
  <img alt="Rust 1.100+" src="https://img.shields.io/badge/Rust-1.100%2B-dea584?logo=rust&logoColor=white">
  <img alt="Phase 4" src="https://img.shields.io/badge/status-Phase%204-6e40c9">
  <a href="LICENSE"><img alt="GPL-3.0-only" src="https://img.shields.io/badge/license-GPL--3.0--only-2ea44f"></a>
</p>

> 监控器本身不能成为它所监控的系统的负担。

Lull 把 CPU、内存、网络、进程、磁盘和硬件读数收进一个安静的菜单栏工具。默认只有一个紧凑状态项：电池圆环、Lull 波形、网络活动点和 CPU/内存活动条；悬停查看概览，详情从侧边展开。需要逐项查看时，也可以切回五枚独立状态项。

## 功能

| 模块 | 能力 |
| --- | --- |
| 菜单栏 | 紧凑单栏 / 分项五图标；电池环、网络点、CPU/内存活动条；悬停概览 |
| 概览 | CPU、内存、网络、电池、磁盘、GPU / 能耗卡片 |
| 进程 | 分组、搜索、排序、详情、PID/PPID/PGID、退出/强制退出 |
| 历史 | 最近 60 秒内存、压力等级与网络曲线 |
| 磁盘 | 数据卷容量与块设备读写速率 |
| 硬件 | 温度、功耗、电池、风扇、GPU / ANE（尽力而为） |

## 快速开始

需要 macOS 13+、Xcode 命令行工具和 rustup。使用 Rust stable（当前 1.100.1，Edition 2024），工作区要求 1.100+。

```sh
rustup update stable
cargo build --workspace --release --locked
sh scripts/bundle.sh
open target/Lull.app
```

首次启动不显示 Dock 图标。应用包仅供本机开发；重建前请先退出 `Lull.app`。裸二进制没有 `.app` 的 `LSUIElement` 设置。

## 菜单栏

- **紧凑单栏（默认）**：一个状态项显示电池环、中心波形、底部网络点和右侧 CPU/内存条。CPU/内存 ≥75% 变橙，≥90% 变红；接通电源时电池环为绿色，电量 ≤20% 为红色。
- **悬停打开概览**：概览列出 CPU、内存、网络、磁盘和电池；悬停任一行时，详情从侧边展开，概览保持不动。点击面板外关闭。
- **右键 / Control+单击**：打开 Dashboard 或退出。
- **分项模式**：在设置页切换为五枚独立状态项（CPU / 内存 / 网络 / 磁盘 / 电池），支持仅图标、图标 + 数值、仅数值、文字 + 数值。
- **采样**：紧凑单栏会持续低频更新活动条；分项「仅图标」在所有面板关闭后停止采样。

<details>
<summary>菜单栏被刘海遮挡时的直连命令</summary>

```sh
target/release/lull-ui --open
target/release/lull-ui --history
target/release/lull-ui --processes
target/release/lull-ui --disk
target/release/lull-ui --hardware
target/release/lull-ui --eco        # 打开并选择节能模式
target/release/lull-ui --popover    # 弹出菜单栏概览（分项布局为内存面板）
target/release/lull-ui --quit
```

</details>

## Dashboard

| 页面 | 内容 |
| --- | --- |
| 概览 | CPU 曲线与单核条、内存构成、网络、电池、磁盘、GPU / 能耗 |
| 进程 | 按名称或 PID 搜索；按 CPU、物理占用、读取、写入排序 |
| 磁盘 | 容量、使用条、读取与写入 |
| 历史 | 最近 60 秒内存、压力、网络曲线 |
| 硬件 | 温度、功耗、电池、风扇、GPU / ANE 读数 |
| 设置 | 菜单栏布局、显示项目、显示样式、更新检查 |

进程详情显示 PID、PPID、PGID、运行时长、状态、CPU 时间、驻留/虚拟内存和累计读写；进程构成表格列出成员的 PID/PPID，可单击切换，并可从侧边直接「退出」或「强制退出」——两者都需要二次确认。

详情展开后进程表仍保留读写列，可横向滚动查看。首轮 CPU/读写速率显示 `—`，等第二轮差分；一个满载逻辑核心为 100%，多线程进程可超过 100%。权限受限、已退出和读取失败会单独计数，不用 `0` 或伪造值替代缺失数据。

<details>
<summary>数据口径与采样节奏</summary>

- 概览、历史和磁盘页在 Dashboard 聚焦时约每秒更新，失焦或节能时约每 3 秒；进程页约每 5 秒。
- 首个 CPU 和网络样本只建立基线。休眠唤醒、计数器重置或页面切换会重建基线。
- 历史只保留最近 60 秒，最多 61 点；关闭、最小化或隐藏窗口会清空。
- 内存的活跃、非活跃、锁定、压缩各自以物理内存为分母，不合并为“已用”；分类可能重叠。
- 内存压力来自系统接口，不按空闲比例推算。压力色条绿为正常、黄为警告、红为严重，缺失留空；CLI 的 `memory_pressure.value` 对应 normal / warning / critical。
- `swap_pages.value.in` / `out` 是系统累计交换页数，不是字节或速率。
- 网络下拉菜单切换单个接口；默认优先选择已启用、流量较高的 `en*`，不代表系统默认路由。VPN、回环和物理链路不相加；速率是近似值，不适合流量计费。
- 磁盘容量来自 `/System/Volumes/Data`；APFS 共享空间使“已分配”不等于该卷独占文件大小。吞吐是所有可见块驱动计数差分，可能包含虚拟磁盘。
- CPU P-core / E-core 分类尚未实现，不根据逻辑编号推断核心类型。
- 右上角「节能 / 自动」只在当前进程内保留，不会写入设置文件。

</details>

## CLI 诊断

`lullmon` 不依赖窗口进程，适合脚本、自动化验证和性能测试。

```sh
target/release/lullmon 2                         # 默认快照，间隔 2 秒
target/release/lullmon processes 3 --sort cpu --limit 10
target/release/lullmon processes 1 --sort memory --search Finder
target/release/lullmon processes --sort read
target/release/lullmon processes --sort write
target/release/lullmon disk 2
```

快照输出一行 JSON：CPU 总计和各逻辑核为百分比；内存和交换空间按字节；网络接口保留系统原始计数、包数、错误数和 `bytes_per_second`；不可用项保留状态，值为 `null`。进程报告包含 PID、PPID、PGID、启动时间、CPU、物理占用、磁盘计数和速率；磁盘速率是字节/秒，`start_unix_us` 是 Unix 微秒。

默认无子命令的快照不采进程或磁盘。报告间隔默认 1 秒，可设 1–60 秒；进程默认显示前 20，最多 10000。名称来自内核短名，可能截断。

## 更新与版本通道

| 通道 | 当前版本示例 | 检查来源 | 行为 |
| --- | --- | --- | --- |
| 正式版 | `v0.2.0` | `releases/latest` 的跳转 | 只接受正式版本 |
| 预览版 | `v0.2.0-preview.1` | `releases.atom` 公共订阅 | 接受预览与更新的正式版本 |
| 开发版 | `v0.1.0 · 开发版` | 不联网检查 | 直接查看版本记录 |

设置页的「更新通道」可以随时覆盖构建时的默认通道；侧栏和底栏会显示当前构建版本，底栏在覆盖时额外标出更新通道。检查更新只在用户点击时发起：正式版读取 `releases/latest` 跳转，预览版读取 `releases.atom`，并都使用语义化版本比较；**不访问 `api.github.com`，不上传设备信息，也没有后台自动检查**。开发版不检查更新。

构建不同通道：

```sh
# 正式版（默认）
sh scripts/bundle.sh

# 预览版
LULL_VERSION=0.2.0-preview.1 LULL_CHANNEL=preview LULL_BUILD=2 sh scripts/bundle.sh

# 开发版
LULL_CHANNEL=dev sh scripts/bundle.sh
```

`bundle.sh` 会把版本写入应用的 `Info.plist`，并让二进制在编译期记录相同版本和通道。

## 安全边界

- 不要求 root，不安装特权 helper，不运行后台 daemon。
- 无遥测、云同步、账户系统或统计上传。
- 进程操作只在用户二次确认后发送 `SIGTERM` / `SIGKILL`；拒绝 PID 1 和 Lull 自身，不提供提权。
- 不读取进程 argv 或环境变量；可执行路径只用于图标、显示和用户主动复制。
- 实验性硬件 API 隔离在 `lull-macos`，不可用值保留为 `Unsupported` / `null`，不以 0 代替。

完整说明见 [docs/SECURITY.md](docs/SECURITY.md)。

<details>
<summary>实验性硬件读数</summary>

- 仅在「硬件」页按约 10–12 秒刷新，或执行 `lullmon hardware 10`（间隔 1–60 秒）。
- IORegistry 提供 GPU 使用率和系统内存占用，并非独立显存。
- IOReport 估算的活跃频率仅在已验证的 Apple M2 档位布局上、第二次采样起可用，是估算值而非瞬时时钟。
- ANE 只有电源状态码，使用率标记为 Unsupported / null，不代表实际使用率。
- 温度、功耗、电池和风扇来自系统接口、AppleSMC 与 IOReport；均值不等于芯片热点，整机功耗不是 SoC 功耗。
- 能量计数未变化时返回 NoTicks，不按零瓦处理；没有风扇读数也不代表风扇停转。所有读数都不需要 sudo。

</details>

## 开发

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo deny --locked check advisories        # 需另装 cargo-deny
rustup target add x86_64-apple-darwin
cargo build --locked --workspace --release --target x86_64-apple-darwin
```

本地预览：

```sh
sh scripts/bundle.sh
open target/Lull.app
```

工程约束和 agent 协作规则见 [CLAUDE.md](CLAUDE.md) 与 [AGENTS.md](AGENTS.md)。

## 发布

一条命令完成版本号、tag 和 Release：

```sh
./scripts/release.sh 0.2.0
./scripts/release.sh 0.2.0-preview.1
```

脚本要求当前在 `main` 且工作区干净；它会更新 `Cargo.toml`、`Info.plist` 和 `Cargo.lock`，运行 fmt / clippy / test，然后创建 `v<version>` tag 并推送。GitHub Actions 会在 macOS runner 上重新检查、构建 arm64 + x86_64 Universal app、ad hoc 签名、生成 zip 与 SHA-256，并创建 Release。带 `-preview.N` 的 tag 会自动发布为 prerelease。

发布包未经过 Apple 公证；首次打开可能需要在「系统设置 → 隐私与安全性」选择「仍要打开」。只预览版本号变化可运行 `DRY_RUN=1 ./scripts/release.sh ...`。

## 文档

| 文档 | 内容 |
| --- | --- |
| [架构](docs/ARCHITECTURE.md) | 采样、线程、菜单栏、进程与 UI 生命周期 |
| [接口依据](docs/API_SOURCES.md) | Mach、libproc、IOKit、IOReport、AppleSMC 的真实接口来源 |
| [性能实测](docs/PERFORMANCE.md) | Apple M2 上的启动、内存、唤醒与隔离测量 |
| [安全边界](docs/SECURITY.md) | 本地数据、权限、进程操作和实验性接口 |
| [计划](docs/ROADMAP.md) | Phase 验收项与后续计划 |

## 许可证

Copyright (C) 2026 dhjfgks

本项目以 GNU General Public License v3.0（仅此版本）发布，全文见 [LICENSE](LICENSE)。SPDX 标识：`GPL-3.0-only`。
