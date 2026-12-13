# 接口核对 · 2026-12-13

- [CPUI 0.3.0](https://docs.rs/cpui/0.3.0/cpui/)：本机 cargo info 下载的发布包 src/app.rs，核对 run_in_background、AppControl::open_window 和 quit。窗口由应用按需打开。
- [cpui-desktop 0.3.0](https://docs.rs/cpui-desktop/0.3.0/cpui_desktop/)：src/single_instance.rs、src/tray.rs 及 src/tray/platform/macos.rs。后端从 NSStatusBar 取得 NSStatusItem，失败会返回错误；黑色模板图标交给系统着色。SDK AppKit.framework/Headers/NSStatusBar.h:27 亦声明 statusItemWithLength:。
- [桌面指南](https://github.com/DEEIX-AI/cpui/blob/dev/docs/desktop.md) 和 [性能方法](https://github.com/DEEIX-AI/cpui/blob/dev/docs/performance.md) 仅作参考，以发布包为准。
- 本机 xcrun --show-sdk-path 下 usr/include/libproc.h:111、sys/resource.h:202–215：proc_pid_rusage(pid, RUSAGE_INFO_V0, buffer)，macOS 10.9 起。libc 0.2.191 提供布局；usr/include/mach/mach_time.h:36–47 与 mach2 0.8.1 的时间基准结构对应。探针独立于应用。

## Phase 1 · SDK usr/include

- mach/mach_host.h:136、284：host_processor_info 与 host_statistics64。mach/machine.h、processor_info.h 定义 user/system/idle/nice 的布局。每次复制后 mach_vm_deallocate，Host 析构时 mach_port_deallocate。
- mach/mach_time.h：mach_continuous_time 包含休眠，mach_absolute_time 不包含。按 mach_timebase_info 换算。
- mach/vm_statistics.h 与 host_info.h：按实际返回长度检查 compressor_page_count。free_count 包含 speculative_count，展示 free 时单独扣除；压缩占用取物理页而非压缩前总页。页大小通过 sysconf(_SC_PAGESIZE) 读取。
- sys/sysctl.h：hw.memsize 以 u64 读取，vm.swapusage 使用 xsw_usage。两项分别判定状态。serde_json 1.0.157 仅用于 CLI。

## 网络与图表

- 本机 SDK ifaddrs.h、net/if_dl.h：getifaddrs 和 freeifaddrs 配对，只使用 AF_LINK 名称、索引与标志。
- sys/socket.h:543、net/route.h:214、net/if.h:204、net/if_var.h:190：NET_RT_IFLIST2 / RTM_IFINFO2 / if_msghdr2 / if_data64。逐条校验长度和版本，按非对齐方式复制头。64 位字段不保证系统提供未经处理的开机累计值。
- CPUI 0.3.0 发布包 src/ui/canvas.rs、painter.rs、select.rs 与 src/window.rs：使用画布、选单和焦点状态。cpui-test 0.3.0 仅为 dev-dependency，离屏测试最小窗口的按钮位置。

本机用 clang 核对 SDK：sizeof(if_msghdr2) = 160、ifm_data 偏移 32、ifi_ibytes 相对偏移 64。相邻读数中，独立 C 程序通过同一 sysctl 对 en0 读到 RX 221514752，而 netstat -ibn 显示 51761122544。Rust 也观察到相同量级差异，原因未确定。因此 CLI 的 rx_bytes/tx_bytes 为系统接口原始值，不保证是完整的开机累计量。回退时丢弃本区间，不猜测计数器位宽。

## Phase 2 · libproc、statfs、IOKit

- SDK usr/include/libproc.h:93、96、111，sys/proc_info.h:145、720，sys/resource.h:236–255。proc_listallpids 的入参为缓冲区字节数，返回 PID 个数。PROC_PIDTASKALLINFO 读取 BSD 短名和线程数，RUSAGE_INFO_V2 提供物理占用、启动标识、CPU 时间与磁盘字节数。CPU ticks 使用 Mach 时间基准换算。
- SDK usr/include/sys/mount.h:108–110。容量用 statfs 的 f_bsize 乘 f_blocks，普通用户可用量取 f_bavail。
- SDK IOKit.framework/Headers/IOKitLib.h:267、392、411、443、1157、1187、1329；storage/IOBlockStorageDriver.h:54、68、82。核对 Statistics 下 Bytes (Read) / Bytes (Write)。通过 Drop 释放迭代器、服务和 Create 结果。直接使用锁文件已有的 core-foundation-sys 0.8.7；io-kit-sys 0.5.0 要求 mach2 0.5，未引入该重复依赖。

## Phase 3 · 内存压力

[Apple XNU 的 sysctl 处理函数](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_memorystatus_notify.c#L1885-L1912) 将系统压力映射为 uint32_t 通知等级；本机 SDK usr/include/dispatch/source.h 的 NORMAL / WARN / CRITICAL 常量是 1 / 2 / 4。kern.memorystatus_vm_pressure_level 是受掩蔽的只读节点，并非保证跨版本可用的公开 SDK 接口。缺失、拒绝访问、未知值分别返回 Unsupported、PermissionDenied、InvalidData。此读数不等价于活动监视器曲线的精确复刻，也不反映采样间的所有短暂变化。

SDK usr/include/mach/vm_statistics.h：swapins 和 swapouts 是累计页数，直接从原有 host_statistics64 记录读取，不增加一次 Mach 采样。

## Phase 4 · GPU / ANE

IOKitLib.h 的服务匹配和属性读取用于 IORegistry。IOAccelerator 的 PerformanceStatistics 下 Device Utilization % 和 In use system memory 分别为驱动报告值与系统内存字节数；未假设驱动的刷新窗口。H11ANEIn 的 IOPowerManagement 仅取 CurrentPowerState 并检查 MaxPowerState，不转换为使用率。本机未取得 ANE Stats 通道。

SDK libIOReport.tbd 仅证明导出符号，不是稳定接口。档位解释参考 [macos-smc 记录](https://github.com/sebhildebrandt/macos-smc/blob/main/docs/smc-keys.md)。本机 Apple M2 两次采样确认 GPU Stats / GPU Performance States 的 GPUPH 为 OFF、P1–P15，P9–P15 均零；pmgr 的 voltage-states9 有九组小端 32 位数对，首组频率为零。仅计算 P1–P8 的频率（Hz）按驻留增量加权后换算 MHz；映射是估算假设，不保证反映降频后的实际时钟。其他芯片、未知布局、多设备或非零尾部档位不作推算。

### 热状态、电池与实验性传感器

- SDK Foundation/NSProcessInfo.h：thermalState 只表示 Nominal / Fair / Serious / Critical，不换算摄氏度。直接复用锁文件已有的 objc2-foundation 0.3.2（std、NSProcessInfo），避免手写 Objective-C 消息 ABI。Cargo.lock 未新增包或升级版本。
- SDK IOKit/ps/IOPowerSources.h、IOPSKeys.h、notify.h：仅选择唯一在位 InternalBattery，不把 UPS 当内置电池。电量按 Current Capacity / Max Capacity 计算；Is Charging 与 Power Source State 独立判断。电池功率为 |mA × mV| / 10⁶；本机 IOPS 有 Current 但缺 Voltage，使用唯一 AppleSmartBattery 的 Voltage 作为实验性回退。混合来源非同步测量，不判断充放电方向。
- AppleSMC 的 IOKit 调用见 IOKitLib.h；键语义参考 [社区记录](https://github.com/sebhildebrandt/macos-smc/blob/main/docs/smc-keys.md)，不是 Apple 的公开契约。仅对 Apple M2 使用指定 Tp、Tg 浮点摄氏度键，对可用键求均值；PSTR 为整机瓦数。FNum 必须是 ui8，数量为正才尝试 F0Ac 浮点 RPM。本机 Tp 有 7 个键、Tg 有 1 个键可读，FNum 不可用。不可将未找到的键解释成设备数量为零。
- IOReport 的 Energy Model 仅接受唯一 CPU Energy (mJ) 和 GPU Energy (nJ)，以计数差转换焦耳除以实测秒数。CLI 独立标识 Baseline、NoTicks、Reset、Stale 和 Unsupported；UI 将部分状态合并为等待采样。短窗口可能受驱动批量更新影响。
