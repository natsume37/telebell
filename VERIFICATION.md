# TeleBell 0.1.0 本地验证记录

2026-12-18 在 Apple Silicon、macOS 26.6 完成。所有测试使用虚构凭据和本机回环服务。构建与测试使用项目内的缓存和临时目录。未启动线上机器人，未变更真实回调，本轮验证未对外推送代码、上传镜像或部署。

## 结果

| 目标 | 构建与检查 | 实际运行 |
| --- | --- | --- |
| macOS ARM64 | 通过，Mach-O arm64，构建最低版本标记 11.0 | ARM64 原生测试 23 项通过，离线命令通过 |
| macOS x86_64 | 通过，Mach-O x86_64，构建最低版本标记 10.12 | Rosetta 转译下 23 项通过，离线命令通过。未用 Intel 实机 |
| Linux x86_64、ARM64 | 通过，两个 ELF 架构及动态依赖已核对。最高 glibc 引用版本为 2.28 | 未在 Linux 系统运行 |
| Windows x86_64、ARM64 | 通过，两个 PE32+ 控制台程序已核对架构及导入表，使用系统 UCRT，无额外 libunwind.dll 依赖 | 未在 Windows 系统运行 |
| Docker linux/amd64、linux/arm64 | 静态 musl ELF 无动态解释器和运行库依赖。两份 Docker 归档、一个双架构 OCI 归档和 Compose 配置通过离线检查 | 未向仓库外的 Docker 虚拟机传递项目，未实测镜像导入、启动、端口和卷持久化 |

最低版本标记及动态符号来自二进制检查，不能据此认定所有旧系统都能运行。原生安装包未做发行签名或 macOS 公证。安装包、镜像归档与配套配置的 SHA-256 见 [dist/SHA256SUMS](dist/SHA256SUMS)。

## 功能测试

`cargo fmt --check`、`cargo clippy --locked --all-targets -- -D warnings` 通过。Clippy 使用宿主机目标。以下命令在两个 macOS 目标分别执行同一套 23 个测试，均为零失败、零跳过。默认 22 个测试，`--include-ignored` 额外启用本机 HTTPS 代理测试。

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

此前的队列与回调优化新增 4 项回归测试，覆盖 Webhook 注册明确拒绝和回执丢失两种结果、限流期间重启、队列满时回收过期任务。重跑审查时的本机模拟场景，确认切回长轮询时保留了其他客户端登记的同名地址，队列可在定期清理前接收新通知。模拟端要求等待 2 秒，修复前约 1.36 秒就收到第二次请求，修复后本次测得约 2.41 秒。持久化的限流截止时间按整秒保守计算，最多额外预留 1 秒。

额外在两个 macOS 发布程序上执行版本、样例配置、状态汇总、按 ID 查询、非交互终端拒绝生成链接以及错误脱敏检查。测试 SQLite 夹具含虚构正文，确认命令输出不包含正文和输入凭据。Rosetta 下的 Rust 测试程序是 x86_64，外部 HTTPS 辅助脚本使用 ARM64 Python。

## 命令行与客户端验证

在两个 macOS 目标上分别运行 `tests/check_clients.py`，以本机 HTTP 服务核对 CLI、Node.js 26.13.0 和 Python 3.9.6 的实际请求。该脚本直接运行 TypeScript，需要支持内置类型擦除的 Node.js 22.18+。客户端在项目内可先编译再运行。TypeScript 6.0.3 配合 Node.js 类型声明通过严格类型检查，分别使用 ES2022 和 ES2022 + DOM 类型库。

```sh
python3 tests/check_clients.py target/aarch64-apple-darwin/release/telebell
python3 tests/check_clients.py target/x86_64-apple-darwin/release/telebell
```

- 在空目录调用 `send`，确认无需服务端配置或 Bot Token。覆盖明文、带标题的 JSON、管道输入、中文和表情、事件 ID、请求头、错误配置、无效回执、认证失败、拒绝重定向和未绑定提示。只在收到 202 和有效 ID 时成功。
- 额外通过本机伪终端输入虚构的有效和无效令牌。两种架构均验证了令牌不回显、随机密钥与配置一致、文件权限为 0600、错误输入不创建配置。`init --env` 和重定向模式只写变量引用，拒绝覆盖原文件。
- Rust 测试中加入两项回归检查，覆盖配置保护以及通过实际 HTTP 接口写入 SQLite 的纯文本、标题、错误凭据、重复请求与冲突。
- 使用本机回环地址上的临时镜像仓库和 crane 0.20.3 推送 OCI 多架构索引。校验仓库摘要后，按 linux/amd64、linux/arm64 分别拉取并验证镜像，逐字节核对程序和容器配置。未连接 GHCR，未启动容器。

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

`scripts/package.py` 使用已有的 8 个发布程序离线生成 6 份原生包、两份可供单架构 Docker 导入的归档和一个 OCI 多架构归档。原生包包含接入指南和两个客户端，发行附件也单独提供客户端。另生成供 Dockerfile 使用的两份构建层。`tests/check_release.py` 按字节比对发布程序及打包内容，检查本机路径、架构、OCI 描述符大小和 SHA-256、解压层摘要、容器入口、UID/GID 65532、数据目录权限和 Docker 归档。上述命令及传入虚构环境变量的 `docker-compose -f compose.yaml config -q` 均通过。

独立下载的标准库组件对照本机 Rust 发行清单核验。LLVM-MinGW 对照对应版本发行附件的 SHA-256 核验。

| 组件 | SHA-256 |
| --- | --- |
| LLVM-MinGW UCRT macOS universal | `b4351e7d29b9b0a706802a29e9006b0c617e06608d8d781d521d463c783bf46c` |
| rust-std aarch64-pc-windows-gnullvm | `1079377ea603055be2430d342f5ac4cc7b4eb60f9144c41c7e414ec465d7d61e` |
| rust-std x86_64-pc-windows-gnullvm | `444f02927714ea5379c05c3d4b070398b9d79e35fb98a58d1466596ca7c4b9d4` |
| rust-std aarch64-unknown-linux-musl | `49ff0879d94e2e8e86d5e85eb15a9215943e8c78b51363d6553443598cab5d31` |
| rust-std x86_64-unknown-linux-musl | `51d83178680556f73a5fa8ad865b76a1ff541867445c00fc65dc67246bc2de66` |

## 发布流程

正式发布由 [Release 工作流](.github/workflows/release.yml) 处理。使用 [GitHub Actions 的推送标签过滤器](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#onpushbranchesbranches-ignoretags-tags-ignore)，只在私有仓库新推送 `v` 加数字开头的标签时运行。普通分支推送、仅在本机打标签、删除标签或移动已有标签均不会执行发布任务。

1. 确定发行版本，更新 `Cargo.toml` 和 `Cargo.lock` 并审阅提交。标签须与包版本完全匹配，例如 `0.1.0` 对应 `v0.1.0`。标签指向的提交须包含工作流。推送版本标签会触发远程构建并在成功后立即发布，操作前一并确认提交、目标标签、CI 和发行范围。
2. 只读构建任务在 macOS ARM64 上运行格式检查、Clippy、Rust 测试和客户端测试，复用本地交叉编译与打包脚本。检查六个原生包、两份 Docker 归档、双架构 OCI、两个配置文件和两个单文件客户端。仅传递校验清单中的文件及清单本身。
3. 发布任务在独立的 Linux 运行器上复核 SHA-256 和标签指向，使用工作流自带的 `GITHUB_TOKEN` 和 `contents: write` 创建 [GitHub Release](https://cli.github.com/manual/gh_release_create)。带预发布后缀的版本（如 `v0.2.0-rc.1`）标记为预发布。已有同名 Release 或草稿时停止，保留原附件。标签流程不推送容器镜像。
4. 如果构建失败，可在排除原因后重跑原工作流。若标签对应的源码需要修改，使用新版本发布。若上传中断，先检查草稿和已有附件，避免重复制品。

**工作流本地验证。** `actionlint 1.7.12` 和各步骤的 Bash 语法检查通过。在 macOS 上复用已有 Rust 目标、LLVM-MinGW 和 Zig 0.14.1 执行测试、交叉编译、打包和附件筛选。23 项 Rust 测试与客户端检查通过，上传目录仅包含 14 个文件。以模拟的 GitHub CLI 检查正式版与预发布参数，并验证版本不符、标签移动、同名发行和校验失败都会中止流程。另用 `0.2.0-rc.1` 模拟后续版本，确认发行附件中的 Compose 和两份 Docker 归档使用同一镜像版本。

未在 GitHub 托管运行器执行工作流，未创建实际标签或 Release。独立下载 Zig 安装包时超时，使用本机已缓存的同版本工具完成验证。全新环境安装、跨任务附件传递与 GitHub 写入权限仍需在授权的首次发布时验证。

### 本地检查与手动补发

从准备发布的提交重新构建并打包，先在仓库根目录执行 `python3 scripts/release.py`。无参数时只在本机检查，不会创建标签、上传或发布。版本取自 Cargo。核对实际 diff、校验清单、原生包签名状态和测试范围后再决定是否发布。

- **手动创建草稿** 仅在标签工作流未完成发布且不存在同名草稿时使用 `python3 scripts/release.py --draft`。需要已登录的 GitHub CLI 和已推送的对应版本标签，例如 `v0.1.0`。脚本核对私有仓库、干净工作区、远端提交与本机 HEAD，按校验清单上传 13 个文件和 `SHA256SUMS`，不包含构建层或本地配置。它会保留[发布草稿](https://cli.github.com/manual/gh_release_create)，核对附件和说明后再发布。脚本不创建标签、不推送代码。
- **容器镜像** 使用 `python3 scripts/release.py --image`。这会将同一份已校验的多架构 OCI 索引直接推送到 `ghcr.io/natsume37/telebell:0.1.0` 并核对远端摘要。需在本机为 crane 配置 [GHCR 写入权限](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry)。执行前单独确认包可见性和版本标签可用，镜像推送立即生效，不经过 Release 草稿。默认不更新 `latest`。
- 发布或上传中断时，先检查版本标签、草稿附件和镜像摘要，避免重复创建或覆盖。标签触发的发布与单独的镜像上传需要各自明确授权。

## 尚需实测

- 在 Linux 普通用户权限和 Windows PowerShell 下运行各架构，检查中文路径、SQLite 目录权限、关停、重启恢复和数据目录锁。macOS 仍需验证真实休眠唤醒和 Intel 硬件。
- 在可用的受保护 Docker 环境中导入两种架构，检查非 root 读写命名卷、重建后恢复和跨主机端口隔离。Compose 配置检查不启动引擎。
- 未在真实内网、公网或生产 Nginx 上测试，未执行物理断电、真实磁盘耗尽或长时间负载测试。写入错误使用 SQLite 触发器注入，超时过期使用可控时间模拟。
- 真实 Telegram 首次绑定、消息和 Webhook 登记涉及外部操作，须另行明确授权对应机器人和范围。线上联调前请先核实原回调归属及数据目录。
