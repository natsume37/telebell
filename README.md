# TeleBell

把第三方服务的 HTTP 通知存进本地队列，再由自己的 Telegram 机器人发到固定主人的私聊。一个原生程序，一个配置文件，一个数据目录。当前发送渠道只有 Telegram。

**第一次使用建议选长轮询。** 主人和机器人互动时，长轮询让程序主动获取指令，Webhook 让 Telegram 主动回调。两种方式都用 `sendMessage` 发通知。第三方始终调用 `POST /notify`，无需了解机器人令牌或收件人。

## 从安装到第一条通知

### 1. 选一个安装包

原生包可直接运行，无需安装 Rust、Cargo、Python 或 SQLite。`amd64` 表示 x86_64，`arm64` 表示 ARM64。可以用 `uname -m` 查看 Linux 和 macOS 的架构。

| 系统 | 0.1.0 的安装包 | 运行环境 |
| --- | --- | --- |
| macOS | `telebell-0.1.0-macos-{arm64,amd64}.tar.gz` | Apple Silicon 选 arm64，Intel 选 amd64。未做 Developer ID 签名和公证 |
| Linux | `telebell-0.1.0-linux-{arm64,amd64}.tar.gz` | GNU/Linux，构建目标为 glibc 2.28，需相应系统动态库 |
| Windows | `telebell-0.1.0-windows-{arm64,amd64}.zip` | 64 位系统，使用系统 UCRT，未做代码签名 |
| Docker | `telebell-0.1.0-docker-{arm64,amd64}.tar` 或 `telebell-0.1.0.oci.tar` | 见下文容器安装。前者供单架构导入，后者含两种 Linux 架构 |

先核对随附的 `SHA256SUMS`。例如在 macOS 上用 `shasum -a 256 文件名`，Linux 用 `sha256sum 文件名`，Windows 用 `Get-FileHash 文件名 -Algorithm SHA256`。解压到独立、只有当前用户可写的目录，进入该目录。

### 2. 配置凭据

准备一个专用 Telegram 机器人。通过 [BotFather](https://t.me/BotFather) 取得机器人的 Bot Token。为每个通知来源单独生成随机密钥，建议用密码管理器生成 32 字节随机数的十六进制表示，或在私密终端运行 `openssl rand -hex 32`。只把对应的来源密钥交给调用方。

将 Bot Token 和第一个来源密钥分别以环境变量 `TELEBELL_BOT_TOKEN` 和 `TELEBELL_PUSH_KEY` 提供给进程。可使用服务管理器的密钥注入功能，或在本机私密终端临时输入。不要把凭据写在命令参数、版本库或可公开读取的日志中。

macOS 或 Linux 的 Bash / Zsh 终端可执行以下步骤。两次输入依次是 Bot Token 和来源密钥。首次才复制样例，已有配置应保留。

```sh
cp -n telebell.example.toml telebell.toml
chmod 600 telebell.toml
read -rs TELEBELL_BOT_TOKEN
echo
read -rs TELEBELL_PUSH_KEY
echo
export TELEBELL_BOT_TOKEN TELEBELL_PUSH_KEY
./telebell check
```

Windows PowerShell 7 可使用以下命令。

```powershell
if (!(Test-Path .\telebell.toml)) { Copy-Item .\telebell.example.toml .\telebell.toml }
$env:TELEBELL_BOT_TOKEN = Read-Host "Bot Token" -MaskInput
$env:TELEBELL_PUSH_KEY = Read-Host "Push key" -MaskInput
.\telebell.exe check
```

`check` 只检查本地配置格式、字段、环境变量和取值，无法判断凭据在 Telegram 是否可用。需要指定配置文件时，所有子命令均支持 `--config 路径` 或 `-c 路径`。环境变量要保留到命令运行结束，其他终端也需配置相应变量。

### 3. 启动和绑定

在 `telebell.toml` 的 `[sources]` 之前选择绑定方式。

- **已知自己的数字用户 ID** 时，取消 `owner_id` 这一行的注释并填入自己的正整数 ID。启动后用该账号私聊机器人，发送 `/start`。配置后仍需完成这一步。
- **没有配置 ID** 时，交互终端在连接成功后显示一个 5 分钟有效的一次性链接。用自己的 Telegram 打开并点击「开始」。链接在使用前相当于绑定凭证，任何拿到链接的人均可能抢先绑定。仅发送普通 `/start` 无法完成这种绑定。

运行 `./telebell run`，Windows 使用 `.\telebell.exe run`。此操作会连接真实 Telegram、按配置管理回调并投递已有任务。首次操作请使用专用机器人。保持进程运行。后台启动时，在另一个私密交互终端用相同配置执行 `./telebell link`。每次新建链接都会使旧链接失效。输出重定向不能获取链接。

收到绑定成功提示后，在私聊中发送 `/test`。还可用 `/status` 查看接收模式、运行时间和最近的通知状态，用 `/help` 查看指令。重复发送 `/start` 只会确认已有绑定。群聊、其他账号和机器人发出的指令均被忽略。

### 4. 从第三方发送

以下两个例子使用 Bash / Zsh。调用方只需要来源密钥。`curl` 从标准输入读取认证头，避免把密钥写进进程参数。

```sh
printf 'Authorization: Bearer %s\n' "$TELEBELL_PUSH_KEY" |
  curl -sS -i -H @- -H 'Content-Type: text/plain; charset=utf-8' \
    --data-binary '备份已完成' http://127.0.0.1:8787/notify

printf 'Authorization: Bearer %s\n' "$TELEBELL_PUSH_KEY" |
  curl -sS -i -H @- -H 'Content-Type: application/json' \
    -H 'Idempotency-Key: backup-2026-12-18-01' \
    --data-binary '{"title":"备份失败","content":"磁盘已满"}' \
    http://127.0.0.1:8787/notify
```

PowerShell 7 示例。

```powershell
$headers = @{ Authorization = "Bearer $env:TELEBELL_PUSH_KEY" }
Invoke-RestMethod -Method Post -Uri http://127.0.0.1:8787/notify -Headers $headers -ContentType 'text/plain; charset=utf-8' -Body '备份已完成'
```

收到 `202 Accepted` 和例如 `{"id":2}` 表示该通知已写入本机队列。使用 `./telebell status --id 2` 在本机查询这一条，`./telebell status` 查看绑定和队列汇总。这些命令不访问 Telegram，也不会打印正文。

## HTTP 接口

- `POST /notify` 只接受 UTF-8 文本和 JSON，每次需带一个 `Authorization: Bearer <来源密钥>`。JSON 只识别必填字符串 `content` 和可选标题 `title`。标题去除首尾空白后与正文以换行连接。空白正文、NUL 字符和额外字段（如 `chat_id`）均会被拒绝。
- HTTP 正文最多 32 KiB，最终发送文本最多 4096 个 UTF-16 代码单元。超长消息由调用方拆分。按纯文本发送，关闭链接预览。
- 可选 `Idempotency-Key` 为 1 到 128 个可见 ASCII 字符，不含空格。每次新事件换一个 ID，重试同一事件则保持 ID 和最终文本不变。同一来源在记录保留期内重复提交返回原通知 ID，即使该通知已经结束。不同来源独立去重。不带此头时相同内容也会分别排队。
- 如果网络中断导致调用方没有收到 HTTP 响应，使用原事件 ID 重试。调用方的去重键无法消除 Telegram 回执丢失产生的重复投递。

| HTTP 状态 | 含义和处理 |
| --- | --- |
| 202 | 已入队或命中已有记录，可按返回 ID 查询 |
| 400 / 413 / 415 | 修正输入格式、长度、事件 ID 或 Content-Type |
| 401 | 核对来源密钥，不能使用 Bot Token 或 Webhook 密钥 |
| 409 | 同一来源的事件 ID 已对应其他文本，检查事件来源 |
| 429 | 当前来源在本分钟内请求过多，延迟重试 |
| 503 | `unbound` 需先绑定，`queue_full` 等待积压消退，`storage_unavailable` 检查磁盘及数据库权限 |

## 配置和访问范围

进程启动时读取 TOML。凭据字段支持 `env:变量名`，也接受直接填写的值。建议使用环境变量。更改后重启，配置中未知字段会导致启动失败。

| 字段 | 默认值和限制 |
| --- | --- |
| `listen` | `127.0.0.1:8787`，须为数字 IP 和非零端口。IPv6 示例为 `[::1]:8787` |
| `data_dir` | `data`，相对路径以配置文件所在目录为基准。请使用本机可写目录并限制访问 |
| `bot_token` / `owner_id` | 必需的 Bot Token 和可选的数字用户 ID。一个数据目录只绑定一个机器人和一个主人 |
| `mode` | 默认 `polling`。选择 `webhook` 时需同时配置地址与独立密钥 |
| `ttl_seconds` | 86400，即 24 小时，可设 1 到 31536000 秒 |
| `max_attempts` | 默认 32，包含首次尝试，可设 1 到 1000 |
| `queue_capacity` | 默认 1000，可设 1 到 1000000。额外为主人指令预留 16 个位置 |
| `requests_per_minute` | 每来源每分钟 60 次，须为正整数。按进程启动后的固定分钟计数，重启重置。已认证的错误请求和重复请求也计入 |
| `[sources]` | 至少一个来源。名称为 1 到 48 个英文字母、数字、下划线或短横线。每个密钥为 24 到 256 个可见 ASCII 字符，不含空格，且不能复用 |

**本机** 保持默认地址。**内网** 可以显式指定本机的内网地址，例如 `192.168.1.10:8787`，并限制防火墙来源。程序直接提供 HTTP，跨主机传送密钥和正文时请使用 HTTPS 反向代理或可信加密隧道。**公网** 建议保持程序监听回环，在反向代理上逐个开放所需路径，设置 TLS、超时、请求限制和日志脱敏。

### 接收 Telegram Webhook

先准备 Telegram 可访问的 HTTPS 地址。在 `[sources]` 之前修改现有 `mode` 并增加以下字段，避免重复键。

```toml
mode = "webhook"
webhook_url = "https://notify.example.org/telegram"
webhook_secret = "env:TELEBELL_WEBHOOK_SECRET"
```

独立的密钥由 24 到 256 个英文字母、数字、下划线或短横线组成，可以用另一个随机十六进制值。外部 URL 的路径固定为 `/telegram`，不能包含用户名、密码、查询或片段。默认 HTTPS 端口为 443，还允许 80、88、8443。回调请求最多 1 MiB。

如果只有 Telegram 需要公网入口，可在该域名已有的 Nginx HTTPS `server` 中加入以下规则。保留 Telegram 提供的 `X-Telegram-Bot-Api-Secret-Token`，不要由代理替任意来访者填入密钥。

```nginx
location = /telegram {
    proxy_pass http://127.0.0.1:8787;
    proxy_read_timeout 20s;
    client_max_body_size 1m;
}
location / { return 404; }
```

仅需要外部服务提交通知时，单独开放 `location = /notify`，转发到同一监听地址，保留 Authorization 和 Idempotency-Key，限制请求为 32 KiB。无需开放其他路径。长轮询模式下程序不注册 `/telegram` 路由。

切换模式时先停止旧进程，再修改配置，用原数据目录启动。启动时检查机器人和已有回调，Webhook 模式会登记回调并重设密钥，长轮询模式会撤销本实例登记的回调。两种模式均保留待处理更新。遇到陌生回调时程序拒绝改动并重试，需核对是否有其他程序正在使用该机器人。确认日志出现 `Telegram ready` 才表示模式检查完成。此过程与已绑定通知的后台投递相互独立。

## 重试、隐私和故障处理

- 服务先把通知及事件 ID 摘要提交给 SQLite，再返回 202。投递前写入尝试次数。发送任务串行执行，两次请求间至少等待一秒。连接失败从 2 秒开始指数退避，最长 1 小时。Telegram 限流时本机队列按 `retry_after` 等待，重启保留等待时间。其他任务有可能先于正在重试的任务到达。
- 入队时固定有效期和尝试上限。停机计入有效期。进程重启、重复提交或修改默认值都不会延长已有任务的期限。过期后停止发起新请求，已经发出的请求仍可记录成功。
- `queued` 为等待，`sending` 为发送中，`sent` 表示 Telegram 确认接收，不能证明对方已读。`failed` 表示明确失败或重试耗尽，`expired` 表示到期。响应丢失或进程在发送中退出时会继续有限重试，可能重复送达。最终仍无法判断的记为 `unknown`。
- 结束时清空本地消息正文。完成记录含来源、收件人 ID、时间、内容摘要、可选事件 ID 摘要等，保留约 7 天。指令去重记录同样保留约 7 天。待发正文和绑定信息保存在 `data_dir/telebell.sqlite`，没有应用层加密。请保护整目录、终端历史和备份。删除正文无法清除已有备份或 Telegram 中的消息。
- 无法发送时先运行 `status`，检查网络、系统时间、可用磁盘空间和权限。发送时收到未授权响应会暂停投递，修复同一机器人的 Token 后重启。不要删除数据库来解决鉴权错误。主人或机器人身份与存档冲突时服务拒绝启动，若确实要换账号，使用新的空数据目录并单独处理旧队列。
- 升级时用 Ctrl+C 或 Unix SIGTERM 停止服务，备份配置和整个数据目录，替换程序后先 `check` 再启动。每个目录同时只允许一个服务实例。恢复旧备份可能再次投递已发送的任务。不要在多个节点共享一个 SQLite 文件。

## Docker

在单独的运行目录中准备 `compose.yaml`、`telebell.docker.toml` 以及匹配 CPU 的 Docker 归档。保留该目录名或固定 Compose 项目名，以便复用命名卷。设置前文两个环境变量后，在有权运行该镜像的主机上执行以下命令。ARM64 主机将文件名中的 `amd64` 改为 `arm64`。

```sh
cp -n telebell.docker.toml telebell.container.toml
docker load -i telebell-0.1.0-docker-amd64.tar
docker compose config --quiet
docker compose run --rm --no-deps telebell check
docker compose up -d
docker compose exec telebell /telebell link
docker compose exec telebell /telebell status
```

- 镜像使用静态 Linux 程序和空白基础镜像，没有 shell。容器的配置路径为 `/telebell.toml`，默认长轮询。若配置了 `owner_id`，直接使用 `/start`，跳过 `link`。宿主机的 `telebell.docker.toml` 仅作样例。修改运行配置时编辑 `telebell.container.toml` 并重建容器，确保容器用户能读取该文件。新增密钥变量还要在 Compose 中传入。
- Compose 只向宿主机 `127.0.0.1:8787` 发布端口，容器内部监听 `0.0.0.0:8787`。同网络的容器仍能直连，保留认证并避免加入不受信任的网络。请核验实际端口可达范围，尤其是 [Docker Engine 28 以前的回环端口限制](https://docs.docker.com/engine/network/port-publishing/)。
- 持久化命名卷挂载到 `/data`，运行用户为 `65532:65532`。如果改用宿主机目录，需事先保证该 UID 可写整个目录。更新镜像时保留命名卷，禁止把卷当成临时文件一并清除。`telebell-0.1.0.oci.tar` 供支持 OCI Image Layout 的工具导入，包含 amd64 和 arm64 两个清单。

## 从源码构建

开发时使用 `rustup` 管理编译器工具链，`rust-toolchain.toml` 指定 Rust 1.97.1。`Cargo` 是 Rust 的包管理和构建工具，读取 `Cargo.toml` 中的项目声明和 `Cargo.lock` 中锁定的依赖版本。构建机需要系统 C 编译器与链接器，用于编译随程序打包的 SQLite 等依赖。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

本机可执行文件在 `target/release/`。默认测试使用本机模拟服务，额外的 HTTPS 代理测试需要 Python 3 与支持 `-addext` 的 OpenSSL，可运行 `cargo test --locked -- --include-ignored`。测试无需真实机器人。完整交付构建和验证说明见源码目录中的 `VERIFICATION.md`。
