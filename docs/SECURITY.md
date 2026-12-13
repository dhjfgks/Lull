# 本地开发边界

不要求 root，不配置登录项，无遥测或后台联网采集。更新检查仅在用户点击「检查更新」时联网：正式版读取 `github.com/dhjfgks/Lull/releases/latest` 的重定向，预览版读取 `releases.atom`，开发版不检查。两者都不调用 GitHub API，不上传设备标识，只发送常规 HTTPS 请求和 Lull 版本号 User-Agent。SingleInstance 依赖用户目录下的锁和 Unix socket；二次启动会传输当前目录和参数，不要传入敏感信息。基准工具仅按显式 PID 读取资源计数。应用的 unsafe 限于 lull-macos，外部基准另有独立的 FFI 边界。读取系统级 CPU、内存、swap 及网络接口统计，不读进程命令行或网络包内容。仅在内存中保留短期历史，应用不写入磁盘。进程页或显式 processes 子命令额外读取 PID、PPID、进程组、短名、启动时间、状态、线程数、CPU、物理占用和磁盘计数。磁盘页或 disk 子命令只读卷统计和块驱动计数。进程详情提供「退出 / 强制退出」，必须经过面板内二次确认；仅向所选进程或所选聚合组成员发送 SIGTERM / SIGKILL，拒绝 PID 1 与 Lull 自身，不提供提权或 sudo。命令路径仅在用户点击复制时写入剪贴板。分享 JSON 前请检查进程名、设备标识与网络接口信息。

rustup update stable 后复查 rustc -Vv。以 Cargo.lock 固定依赖；升级在独立改动中执行 cargo update，审阅差异、cargo tree --locked 和 cargo deny --locked check advisories，再重跑测试和性能基线。公告扫描不能证明无漏洞。

本地 ad hoc 签名不等于 Developer ID 或公证。GitHub Actions 发布的资产同样是 ad hoc 签名，用户首次打开可能需要在「隐私与安全性」选择「仍要打开」。local.dev.lull 仍为开发标识；正式分发前应更换注册的 bundle ID、Developer ID 签名并完成公证。

历史只在内存中保留 CPU、内存、压力等级及按接口区分的速率，不记录进程历史或流量内容。压力节点只读，不触发模拟内存紧张或清理操作。

实验性硬件读取不提权，不运行外部命令。IOReport 是私有 ABI，仅按需从固定系统路径动态解析，缺符号时频率不可用。系统升级仍可能改变 ABI 或字段语义，动态加载不能防止所有兼容性问题；分发前需重新评估私有接口风险。

AppleSMC 仅用只读的键元数据和数值请求，校验返回长度、结果码和数据类型，不写键、不控制风扇。未使用 sudo 或附加后台服务。私有 ABI 仅在实验性页面及显式诊断命令使用。电池输出不含序列号或设备标识。
