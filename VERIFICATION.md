# TeleBell 0.1.0 本地验证记录

2026-12-18 在 Apple Silicon、macOS 26.6 完成。所有测试使用虚构凭据和本机回环服务。构建与测试使用项目内的缓存和临时目录。未启动线上机器人，未变更真实回调，未推送代码、上传镜像或部署。

## 结果

| 目标 | 构建与检查 | 实际运行 |
| --- | --- | --- |
| macOS ARM64 | 通过，Mach-O arm64，构建最低版本标记 11.0 | ARM64 原生测试 21 项通过，离线命令通过 |
| macOS x86_64 | 通过，Mach-O x86_64，构建最低版本标记 10.12 | Rosetta 转译下 21 项通过，离线命令通过。未用 Intel 实机 |
| Linux x86_64、ARM64 | 通过，两个 ELF 架构及动态依赖已核对。最高 glibc 引用版本为 2.28 | 未在 Linux 系统运行 |
| Windows x86_64、ARM64 | 通过，两个 PE32+ 控制台程序已核对架构及导入表，使用系统 UCRT，无额外 libunwind.dll 依赖 | 未在 Windows 系统运行 |
| Docker linux/amd64、linux/arm64 | 静态 musl ELF 无动态解释器和运行库依赖。两份 Docker 归档、一个双架构 OCI 归档和 Compose 配置通过离线检查 | 未向仓库外的 Docker 虚拟机传递项目，未实测镜像导入、启动、端口和卷持久化 |

最低版本标记及动态符号来自二进制检查，不能据此认定所有旧系统都能运行。原生安装包未做发行签名或 macOS 公证。安装包、镜像归档与配套配置的 SHA-256 见 [dist/SHA256SUMS](dist/SHA256SUMS)。

## 功能测试

`cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings` 通过。Clippy 使用宿主机目标。以下命令在两个 macOS 目标分别执行同一套 21 个测试，均为零失败、零跳过。默认 20 个测试，`--include-ignored` 额外启用本机 HTTPS 代理测试。

```sh
cargo test --locked --target aarch64-apple-darwin --target x86_64-apple-darwin -- --include-ignored
```

| 范围 | 已验证内容 |
| --- | --- |
| 配置与存储 | 含中文和空格的路径、回环默认值、互斥锁、无效配置和错误脱敏、拒绝新版本及已有其他表的无版本数据库、写入中断回滚 |
| 身份与指令 | 预设 ID、群聊和非主人拒绝、配置冲突、一次性链接轮换及过期、并发兑换只成功一次、四条指令及重复更新去重 |
| HTTP 与 Telegram | 两种接收方式共用真实 HTTP 监听和模拟 Bot API。验证文本、JSON、鉴权分离、收件人、并发去重和冲突、不支持的类型、超长内容、限流、容量保护、回调归属及模式切换 |
| 重试与恢复 | 真实 TCP 对端读完请求后不发回执，验证未确认状态和重试。模拟发送中退出、迟到回执、明确拒绝、限流、次数耗尽、冷却重启、期限边界、领取后跨越期限、正文清理及历史回收 |
| 服务重启 | 在回环服务中先绑定并投递，暂停投递后写入两条通知，停止服务任务，修改测试时钟条件并重新打开同一数据库，核实只补发仍有效的一条 |
| HTTPS 入口 | 临时自签证书和 Python 本机反向代理。只放行回调路径时通知入口返回 404，显式放行后有正确凭据的通知返回 202，两类凭据不能交换使用 |

本轮新增 4 项回归测试，覆盖 Webhook 注册明确拒绝和回执丢失两种结果、限流期间重启、队列满时回收过期任务。重跑审查时的本机模拟场景，确认切回长轮询时保留了其他客户端登记的同名地址，队列可在定期清理前接收新通知。模拟端要求等待 2 秒，修复前约 1.36 秒就收到第二次请求，修复后本次测得约 2.41 秒。持久化的限流截止时间按整秒保守计算，最多额外预留 1 秒。

额外在两个 macOS 发布程序上执行版本、样例配置、状态汇总、按 ID 查询、非交互终端拒绝生成链接以及错误脱敏检查。测试 SQLite 夹具含虚构正文，确认命令输出不包含正文和输入凭据。Rosetta 下的 Rust 测试程序是 x86_64，外部 HTTPS 辅助脚本使用 ARM64 Python。

## 复现交付构建

宿主工具包括 rustc / Cargo 1.97.1、Apple Command Line Tools、Zig 0.14.1、cargo-zigbuild 0.25.0、LLVM-MinGW 20261215 UCRT、Python 3.9.6、OpenSSL 和 Docker Compose 5.7.0。工具链已包含 Rust 标准库版权文档。打包脚本读取这些文档和本机缓存中的依赖许可文件。

Linux 原生包使用 GNU 目标，容器程序使用 musl 目标。Windows 在 macOS 上使用 gnullvm 和 LLVM-MinGW 交叉链接，静态链接 libunwind。链接器提示忽略 `-no-pie`，两个 PE 文件仍有 DYNAMIC_BASE 和 NX_COMPAT 标志。

预先准备两种 CPU 的 `apple-darwin`、`unknown-linux-gnu`、`unknown-linux-musl`、`pc-windows-gnullvm` Rust 目标及锁定依赖。将 `LLVM_MINGW` 设置为已解压的 LLVM-MinGW 工具链目录。若 Windows 和 musl 标准库使用独立目录，将 `EXTRA_SYSROOT` 指向包含 `lib/rustlib` 的目录。所有命令在仓库内的本地构建环境执行，缓存、日志和临时目录也应在保护目录内。交叉编译参数中的工具链路径需不含空格。

```sh
zsh scripts/build-release.zsh
python3 scripts/package.py
python3 tests/check_release.py
(cd dist && shasum -a 256 -c SHA256SUMS)
```

`scripts/package.py` 使用已有的 8 个发布程序离线生成 6 份原生包、两份可供单架构 Docker 导入的归档和一个 OCI 多架构归档。另生成供 Dockerfile 使用的两份构建层。`tests/check_release.py` 按字节比对发布程序及打包内容，检查本机路径、架构、OCI 描述符大小和 SHA-256、解压层摘要、容器入口、UID/GID 65532、数据目录权限和 Docker 归档。上述命令及传入虚构环境变量的 `docker-compose -f compose.yaml config -q` 均通过。

独立下载的标准库组件对照本机 Rust 发行清单核验。LLVM-MinGW 对照对应版本发行附件的 SHA-256 核验。

| 组件 | SHA-256 |
| --- | --- |
| LLVM-MinGW UCRT macOS universal | `b4351e7d29b9b0a706802a29e9006b0c617e06608d8d781d521d463c783bf46c` |
| rust-std aarch64-pc-windows-gnullvm | `1079377ea603055be2430d342f5ac4cc7b4eb60f9144c41c7e414ec465d7d61e` |
| rust-std x86_64-pc-windows-gnullvm | `444f02927714ea5379c05c3d4b070398b9d79e35fb98a58d1466596ca7c4b9d4` |
| rust-std aarch64-unknown-linux-musl | `49ff0879d94e2e8e86d5e85eb15a9215943e8c78b51363d6553443598cab5d31` |
| rust-std x86_64-unknown-linux-musl | `51d83178680556f73a5fa8ad865b76a1ff541867445c00fc65dc67246bc2de66` |

## 尚需实测

- 在 Linux 普通用户权限和 Windows PowerShell 下运行各架构，检查中文路径、SQLite 目录权限、关停、重启恢复和数据目录锁。macOS 仍需验证真实休眠唤醒和 Intel 硬件。
- 在可用的受保护 Docker 环境中导入两种架构，检查非 root 读写命名卷、重建后恢复和跨主机端口隔离。Compose 配置检查不启动引擎。
- 未在真实内网、公网或生产 Nginx 上测试，未执行物理断电、真实磁盘耗尽或长时间负载测试。写入错误使用 SQLite 触发器注入，超时过期使用可控时间模拟。
- 真实 Telegram 首次绑定、消息和 Webhook 登记涉及外部操作，须另行明确授权对应机器人和范围。线上联调前请先核实原回调归属及数据目录。
