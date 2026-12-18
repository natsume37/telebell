# TeleBell

**用一条命令或一次 HTTP 请求，把脚本、定时任务和 CI 的通知发到你的 Telegram 私聊。**

TeleBell 是用 Rust 编写的自托管服务。多个项目可以共用一个机器人，每个项目持有独立的推送密钥。一个实例只向绑定的主人发送私聊消息，调用方无需知道聊天 ID 或机器人的 Bot Token。

```text
备份脚本 ─┐
构建服务 ─┼─ POST /notify ──▶ TeleBell ──▶ SQLite 队列 ──▶ Telegram 机器人 ──▶ 你的私聊
定时任务 ─┘
```

[快速开始](#快速开始) · [发送通知](#发送通知) · [Docker 部署](#docker-部署) · [配置参考](#配置参考) · [接入 Webhook](#接入-webhook) · [投递状态](#状态与投递) · [常见问题](#常见问题)

- **初次部署**建议保留默认的长轮询和本机监听。只需能主动访问 Telegram，无需公网域名。
- **已有通知地址和推送密钥**的开发者可以直接看[发送通知](#发送通知)。[开发者接入指南](INTEGRATION.md)提供 TypeScript、Python 单文件客户端和 Rust 示例。
- **已入队的通知**保存在本地 SQLite，断网恢复或进程重启后继续投递。默认有效期 24 小时。回执丢失时优先补发，偶尔可能收到重复消息。

## 快速开始

下面用一条「备份已完成」通知验证整个流程。**终端 A** 保持服务运行，**终端 B** 模拟业务项目发请求。使用容器时，用 [Docker 部署](#docker-部署)替代原生程序的安装和启动步骤。

### 1. 下载程序

本项目用版本标签触发自动构建和发布。以下文件名和镜像标签以 `0.1.0` 为例，使用其他版本时请替换版本号。

从 [GitHub Releases](https://github.com/natsume37/telebell/releases) 选择已发布的版本，下载对应平台的原生包和 `SHA256SUMS`。私有仓库需要读取权限。只有 `Source code` 时可从源码构建。本地打包产物在 `dist/`。

- macOS 和 Linux 用 `uname -m` 查看架构。`x86_64` 选 `amd64`，`arm64` 或 `aarch64` 选 `arm64`。Windows 按系统架构选择 ZIP。
- 校验后解压到自己的私有目录，进入该目录操作。原生包不需要另装 Rust、Python 或 SQLite。下面以 `./telebell` 为例，Windows PowerShell 请用 `.\telebell.exe`。

<details>
<summary>查看 0.1.0 的包名、系统要求与校验方式</summary>

将文件名里的 `<arch>` 换成 `amd64` 或 `arm64`。

| 平台 | 文件名 | 说明 |
| --- | --- | --- |
| macOS | `telebell-0.1.0-macos-<arch>.tar.gz` | Apple Silicon 选 arm64，Intel 选 amd64。未做 Developer ID 签名和公证 |
| Linux | `telebell-0.1.0-linux-<arch>.tar.gz` | GNU/Linux，目标 glibc 2.28 |
| Windows | `telebell-0.1.0-windows-<arch>.zip` | 64 位系统，使用系统 UCRT，未做代码签名 |
| Docker | `telebell-0.1.0-docker-<arch>.tar` | 供 `docker load` 导入的单架构镜像 |
| OCI | `telebell-0.1.0.oci.tar` | 包含 linux/amd64 和 linux/arm64，供支持 OCI Image Layout 的工具使用 |

解压前对照随包提供的 `SHA256SUMS`。macOS 用 `shasum -a 256 文件名`，Linux 用 `sha256sum 文件名`，PowerShell 用 `Get-FileHash 文件名 -Algorithm SHA256`。

</details>

<details>
<summary>从源码构建</summary>

准备 rustup、系统 C 编译器和链接器，在源码根目录执行 `cargo build --release --locked`。rustup 根据 `rust-toolchain.toml` 选择 Rust 1.97.1。将后文的命令路径换成 `./target/release/telebell`，Windows 对应 `.\target\release\telebell.exe`。

</details>

### 2. 初始化

先私聊 [BotFather](https://t.me/BotFather)，用 `/newbot` 创建专用机器人。然后在**终端 A** 执行一次。

```sh
./telebell init
```

在提示符后输入 Bot Token，输入时不会回显。保存终端显示的随机推送密钥，稍后交给调用方。不要把 Bot Token 或整个配置文件交给调用方。

**交互初始化会将两份凭据明文写入 `telebell.toml`。** Unix 下仅当前用户可读写，Windows 继承目录权限。请使用私有目录，避免录屏、提交配置或将密钥写入命令历史。已有文件不会被覆盖。已有配置可以直接进入第 3 步。

#### 环境变量方式

服务器、CI 或不希望将凭据写入文件时，用 `./telebell init --env` 替代交互初始化。标准输入、输出或错误流任一不是终端时也会自动采用该方式。生成的配置只引用环境变量，运行前需要设置两份凭据。Docker 已有配置模板，跳过 `init`，同样需要设置这两个变量。

| 环境变量 | 如何取得 | 谁需要它 |
| --- | --- | --- |
| `TELEBELL_BOT_TOKEN` | BotFather 返回的机器人令牌 | 仅 TeleBell 服务端 |
| `TELEBELL_PUSH_KEY` | 使用密码管理器或在私密终端执行 `openssl rand -hex 32` 生成并保存 | TeleBell 和对应的调用方 |

<details>
<summary>在当前终端设置环境变量</summary>

Bash 或 Zsh 中执行以下命令。长期运行时请通过进程管理器注入变量。

```sh
{
  printf 'Bot Token > '
  read -rs TELEBELL_BOT_TOKEN
  printf '\nPush key > '
  read -rs TELEBELL_PUSH_KEY
  printf '\n'
  export TELEBELL_BOT_TOKEN TELEBELL_PUSH_KEY
}
```

PowerShell 7.1 及以上版本可用以下命令。

```powershell
$env:TELEBELL_BOT_TOKEN = Read-Host 'Bot Token' -MaskInput
$env:TELEBELL_PUSH_KEY = Read-Host 'Push key' -MaskInput
```

</details>

### 3. 终端 A 启动服务

默认读取当前目录的 `telebell.toml`。若要限定绑定账号，启动前在 `[sources]` 之前取消 `owner_id` 的注释并填入自己的 Telegram 数字用户 ID。

```sh
./telebell run
```

`check` 只检查本地配置和环境变量，无法验证 Bot Token 是否有效。`run` 会连接 Telegram、按配置管理回调并投递已有任务。保持此终端运行。默认模式下，请等到日志出现 **`Telegram ready (polling)`** 再绑定。只看到 `TeleBell listening` 说明 HTTP 端口已打开，机器人可能还在连接中。

### 4. 绑定机器人

| 配置 | 首次绑定方式 |
| --- | --- |
| 未设置 `owner_id`，前台运行 | 用自己的 Telegram 打开终端显示的链接，5 分钟内点击「开始」。普通 `/start` 无法代替链接 |
| 未设置 `owner_id`，后台运行 | 在有相同配置和环境变量的私密交互终端执行 `./telebell link`。容器命令见 [Docker 部署](#docker-部署) |
| 已设置 `owner_id` | 用该数字 ID 对应的账号私聊机器人，发送 `/start`。此时不会生成链接 |

一次性链接的持有人可以发起绑定，请勿转发或截图分享。生成新链接会立即使旧链接失效。绑定会随数据目录保存，重启后无需重新绑定。

收到绑定成功提示后，在私聊中发送 `/test`。看到「🔔 TeleBell 测试通知」说明机器人可以向你发消息。接下来用命令行或 HTTP 验证业务项目也能提交通知。

## 发送通知

### 命令行发送

在**终端 B** 进入程序所在目录，设置分配给调用方的推送密钥。同机默认向 `http://127.0.0.1:8787/notify` 提交。远程调用时把 `TELEBELL_URL` 换成完整 HTTPS 地址，保留 `/notify`。`send` 不读取服务端配置、Bot Token 或 SQLite。

```sh
export TELEBELL_URL='http://127.0.0.1:8787/notify'
{
  printf 'Push key > '
  read -rs TELEBELL_PUSH_KEY
  printf '\n'
  export TELEBELL_PUSH_KEY
}
./telebell send "备份已完成"
```

支持标题、稳定的事件 ID 和 UTF-8 管道输入。省略正文时读取标准输入，保留原换行。敏感内容优先从标准输入传入。

```sh
./telebell send --title "备份失败" --idempotency-key backup-run-42-failed "磁盘空间不足"
printf '文件数 120\n耗时 15 秒' | ./telebell send --title "备份报告"
./telebell send -- "- 以短横线开头的正文"
```

Windows PowerShell 7.1 及以上可用以下命令。

```powershell
$env:TELEBELL_PUSH_KEY = Read-Host 'Push key' -MaskInput
.\telebell.exe send "备份已完成"
```

**成功时标准输出只有通知 ID**，退出码为 0，表示服务已接收或命中原记录。请求失败、超时或回执无效时，错误写入标准错误，退出码为 1。客户端只提交一次，超时时间 5 秒。重试同一事件时沿用相同的事件 ID 和文本。用服务端的 `./telebell status --id 3` 查询实际状态，将 `3` 换成返回的 ID。

在后端项目中可直接复制 [TypeScript](clients/telebell.ts) 或 [Python](clients/telebell.py) 单文件客户端，使用 `notify("备份已完成")`。具体示例见[接入指南](INTEGRATION.md)。

### 用 HTTP 发送纯文本

只用 HTTP 的调用方无需安装 TeleBell。设置上面的地址和推送密钥后，用 Bash 或 Zsh 执行以下命令。`curl` 从标准输入读取认证头。

```sh
printf 'Authorization: Bearer %s\n' "$TELEBELL_PUSH_KEY" |
  curl -q -sS -i --max-time 5 -H @- \
    -H 'Content-Type: text/plain; charset=utf-8' \
    --data-binary '备份已完成' "$TELEBELL_URL"
```

<details>
<summary>Windows · PowerShell 7.1 及以上</summary>

```powershell
$env:TELEBELL_URL = 'http://127.0.0.1:8787/notify'
$env:TELEBELL_PUSH_KEY = Read-Host 'Push key' -MaskInput
$headers = @{ Authorization = "Bearer $env:TELEBELL_PUSH_KEY" }
Invoke-RestMethod -Method Post -Uri $env:TELEBELL_URL -Headers $headers -ContentType 'text/plain; charset=utf-8' -Body '备份已完成' -TimeoutSec 5
```

</details>

**预期结果**是 `202 Accepted` 和类似 `{"id":3}` 的响应体，随后在私聊中看到「备份已完成」。202 只确认服务已接收请求。记下实际返回的 ID，可在服务端用 `./telebell status --id 3` [查询投递状态](#状态与投递)。

### 带标题的 JSON

下面的 Bash / Zsh 示例沿用终端 B 的环境变量，用备份任务的运行 ID 标识这次失败。

```sh
printf 'Authorization: Bearer %s\n' "$TELEBELL_PUSH_KEY" |
  curl -q -sS -i --max-time 5 -H @- \
    -H 'Content-Type: application/json' \
    -H 'Idempotency-Key: backup-run-42-failed' \
    --data-binary '{"title":"备份失败","content":"磁盘空间不足"}' "$TELEBELL_URL"
```

私聊中将显示两行文本。

> 备份失败<br>
> 磁盘空间不足

同一来源在记录保留期内重复运行这个例子会得到原通知 ID。新事件请换一个 `Idempotency-Key`。请求超时后重试原事件时，保持该键和最终文本不变。

### 接口约定

业务项目始终调用 `POST /notify`。监控平台若支持自定义请求方法、认证头和正文，可直接按下表配置。若平台只会转发原始事件，先在自己的后端把事件转换为纯文本或约定的 JSON。

| 项目 | 约定 |
| --- | --- |
| `Authorization` | 必填，`Bearer <推送密钥>`。每个请求只传一个认证头 |
| `Content-Type` | `text/plain` 或 `application/json`，正文使用 UTF-8 |
| JSON 字段 | `content` 为非空字符串，`title` 可选。标题去除首尾空白后与正文用换行拼接。额外字段（包括 `chat_id`）会被拒绝 |
| `Idempotency-Key` | 可选，1～128 个可见 ASCII 字符，不含空格。不同来源分别去重，未传时每次请求都独立入队 |
| 长度和格式 | 请求体最多 32 KiB，最终文本最多 4096 个 UTF-16 代码单元。拒绝纯空白正文和 NUL 字符。按纯文本发送，关闭链接预览 |

| HTTP 状态 | 调用方如何处理 |
| --- | --- |
| `202` | 保存返回的 `id`，结束本次提交。即使命中已结束的旧记录，也会返回原 ID |
| `400` / `413` / `415` | 检查字段、事件 ID、长度和媒体类型。超长消息由调用方拆分 |
| `401` | 检查推送密钥及代理是否保留 `Authorization` |
| `409` | 同一来源复用了事件 ID，但最终文本不同。核对原事件 |
| `429` | 该来源请求过多，等下一分钟窗口后重试 |
| `503` | 根据响应中的 `error` 处理。`unbound` 需先绑定，`queue_full` 等待队列腾出位置，`storage_unavailable` 检查磁盘与权限 |

## Docker 部署

准备 `compose.yaml` 和 `telebell.docker.toml`，放到同一运行目录。在终端 A 按[环境变量方式](#环境变量方式)设置 Bot Token 和推送密钥。以下两种方式任选其一，Compose 会使用准备好的本地镜像。

**从容器仓库拉取。** 版本发布到 [GitHub Container Registry](https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry) 后即可用同一标签拉取 linux/amd64 或 linux/arm64。私有镜像需要先用具备读取权限的账号登录 `ghcr.io`。在同一终端保留 `TELEBELL_IMAGE`，以便后续 Compose 命令使用相同镜像。

```sh
export TELEBELL_IMAGE=ghcr.io/natsume37/telebell:0.1.0
docker pull "$TELEBELL_IMAGE"
```

**离线导入。** 下载同一个 Release 的 `compose.yaml`、`telebell.docker.toml` 和对应架构的 Docker 归档。ARM64 主机把文件名里的 `amd64` 换成 `arm64`。源码构建见[验证记录](https://github.com/natsume37/telebell/blob/main/VERIFICATION.md)，Dockerfile 依赖打包生成的 `dist/layers/`。

```sh
unset TELEBELL_IMAGE
docker load -i telebell-0.1.0-docker-amd64.tar
```

**启动。** 启动前可编辑 `telebell.container.toml`。Compose 默认只将端口发布到宿主机回环地址。

```sh
if [ ! -e telebell.container.toml ]; then cp telebell.docker.toml telebell.container.toml; fi
docker compose config --quiet
docker compose run --rm --no-deps telebell check
docker compose up -d
docker compose logs --tail=30 telebell
```

如果日志中还没有 `Telegram ready`，稍后再次执行 `docker compose logs --tail=30 telebell`。连接成功后完成以下两步。

1. 在交互终端执行 `docker compose exec telebell /telebell link`，用 Telegram 打开链接。已配置 `owner_id` 时跳过 `link`，直接私聊发送 `/start`。
2. 执行 `docker compose exec telebell /telebell status`，看到 `Bound: true` 后，从宿主机按[发送通知](#发送通知)测试。

镜像没有 shell。容器用户 `65532:65532` 需要能读取宿主机的 `telebell.container.toml`，并能写入挂载到 `/data` 的命名卷。修改配置后执行 `docker compose up -d --force-recreate telebell`。升级时保留 Compose 项目名和数据卷，避免创建空卷或删除绑定和队列。

容器内监听 `0.0.0.0:8787`，Compose 只向宿主机 `127.0.0.1:8787` 发布端口。同一个受控 Compose 网络中的其他服务可以访问 `http://telebell:8787/notify`，仍须认证。请核验实际访问范围，尤其注意 [Docker Engine 28 以前的回环端口限制](https://docs.docker.com/engine/network/port-publishing/)。

## 配置参考

原生程序默认读取 `telebell.toml`。Docker 将宿主机的 `telebell.container.toml` 挂载为 `/telebell.toml`。修改配置后需要重启。顶层字段放在 `[sources]` 之前，未知字段会导致校验失败。示例中的 `TELEBELL_URL` 只供客户端使用，服务端监听地址由 `listen` 控制。

| 字段 | 原生默认值 | 用途 |
| --- | --- | --- |
| `bot_token` | 必填 | 机器人令牌，样例从 `TELEBELL_BOT_TOKEN` 读取 |
| `owner_id` | 未设置 | 限定可以绑定的 Telegram 数字用户 ID，须为正整数 |
| `listen` | `127.0.0.1:8787` | 数字 IP 和非零端口，IPv6 示例为 `[::1]:8787` |
| `data_dir` | `data` | 相对路径基于配置文件所在目录解析 |
| `mode` | `polling` | 接收机器人更新的方式，另可选 `webhook` |
| `webhook_url` / `webhook_secret` | 未设置 | Webhook 模式下均为必填项 |
| `ttl_seconds` | `86400` | 待发有效期，1～31536000 秒 |
| `max_attempts` | `32` | 包括首次发送在内的尝试上限，1～1000 |
| `queue_capacity` | `1000` | 1～1000000，另为主人指令预留 16 个位置 |
| `requests_per_minute` | `60` | 每个来源的请求上限。窗口按进程启动时间每 60 秒重置，已认证的错误请求和重复请求也计入 |
| `[sources]` | 至少一项 | 每个来源各用一个推送密钥 |

### 增加第二个通知来源

例如备份脚本和构建系统分别使用下面两个变量。编辑已有的 `[sources]` 段，给服务进程设置新变量后重启。使用 Compose 时也要将新变量加入 `environment`。

```toml
[sources]
backup = "env:TELEBELL_PUSH_KEY"
builds = "env:TELEBELL_BUILD_KEY"
```

`env:NAME` 从进程环境读取值。原生程序不会自动加载 `.env` 文件。来源名限 1～48 个英文字母、数字、下划线或短横线。每个来源密钥为 24～256 个可见 ASCII 字符，不含空格。来源密钥、Bot Token 和 Webhook 密钥分别使用独立的值。所有来源都发给同一位主人。若需不同收件人，请使用各自的机器人、数据目录和监听端口。

## 接入 Webhook

**长轮询和 Webhook 只影响接收机器人指令的方式。** 长轮询由 TeleBell 主动请求更新，Webhook 由 Telegram 主动回调。两种方式只能选一种，发通知时都调用 `sendMessage`。只想让外部项目提交通知时，可继续使用长轮询。

| 场景 | 需要开放的入口 |
| --- | --- |
| 本机脚本发通知，长轮询接收指令 | 无需公网入口 |
| 远程服务发通知，长轮询接收指令 | 只代理 `POST /notify` |
| 本机脚本发通知，Telegram 主动回调 | 只代理 `POST /telegram` |
| 两者都需要公网访问 | 分别代理两个路径，使用各自的凭据 |

TeleBell 自身提供 HTTP。内网部署可指定内网监听地址并限制来源。跨主机传输请使用 HTTPS 反向代理或加密隧道。公网部署建议继续监听回环，由代理处理 TLS、超时、请求大小和日志脱敏。

要使用 Webhook，先准备 Telegram 可以访问的 HTTPS 地址，修改顶层 `mode` 并设置以下两项。为 `TELEBELL_WEBHOOK_SECRET` 生成独立密钥，限 24～256 个英文字母、数字、下划线或短横线。

```toml
mode = "webhook"
webhook_url = "https://notify.example.org/telegram"
webhook_secret = "env:TELEBELL_WEBHOOK_SECRET"
```

URL 路径必须为 `/telegram`，不能含用户名、密码、查询参数或片段。默认端口为 443，也支持 80、88、8443。只开放 Telegram 回调时，可在专用域名的 Nginx HTTPS `server` 中使用以下规则。

```nginx
location = /telegram {
    proxy_pass http://127.0.0.1:8787;
    proxy_read_timeout 20s;
    client_max_body_size 1m;
}
location / { return 404; }
```

保留 Telegram 发来的 `X-Telegram-Bot-Api-Secret-Token`，不要让代理为所有请求自动填入密钥。若开放 `/notify`，另外添加精确路径规则，保留 `Authorization` 和 `Idempotency-Key`，请求体上限设为 `32k`。

切换模式时先停旧进程，再修改配置，用原数据目录重启。切回长轮询时会撤销本实例登记的回调，保留待处理更新。遇到陌生回调时会停止切换并重试。长轮询模式不提供 `/telegram` 路由。

## 状态与投递

| 本机命令 | 用途 |
| --- | --- |
| `./telebell init` | 首次初始化，使用 `--env` 时生成引用环境变量的配置 |
| `./telebell send "消息"` | 从环境读取推送密钥，通过 HTTP 提交一次通知 |
| `./telebell check` | 校验配置和环境变量，不连接 Telegram |
| `./telebell run` | 启动服务，省略 `run` 效果相同 |
| `./telebell link` | 在私密交互终端重新生成一次性绑定链接，旧链接立即失效 |
| `./telebell status` | 离线查看绑定状态、队列汇总和最近完成的通知 |
| `./telebell status --id 3` | 按接口返回的通知 ID 查看状态和尝试次数，不显示正文 |

命令以解压目录为例。源码构建时请用 `./target/release/telebell`。另开管理终端时需要提供相同的配置和服务端环境变量。除 `send` 外，所有子命令都支持 `-c 路径` 或 `--config 路径`。

在 Telegram 中，主人可以私聊发送 `/start` 确认绑定、`/status` 查看运行状态、`/test` 测试推送、`/help` 查看帮助。群聊和其他账号无法管理已绑定的机器人。

| 状态 | 含义 |
| --- | --- |
| `queued` / `sending` | 等待发送或重试 / 正在等待 Telegram 回执 |
| `sent` | Telegram 已确认接收，不能据此判断主人是否已读 |
| `failed` / `expired` | 明确失败或次数耗尽 / 已过有效期，停止新尝试 |
| `unknown` | 已停止重试，仍无法确认是否送达。手动补发前先检查私聊 |

- 消息**串行发送**，两次请求间至少等待 1 秒。连接失败从 2 秒开始指数退避，最长 1 小时。Telegram 限流时，整个发送队列按 `retry_after` 等待，截止时间按整秒向上取整，重启保留进度。其他通知可能先于重试中的通知到达。
- **有效期和尝试上限**在入队时固定，停机时间也计入有效期。队列满时会先回收过期的排队任务。已发出的请求仍可记录成功。回执丢失或发送中停服会触发有限补发，调用方的事件 ID 只能防止重复入队。
- 绑定和待发正文保存在 `data_dir/telebell.sqlite`，**没有应用层加密**。任务结束后清空正文，保留来源、收件人 ID、时间、摘要和尝试次数等记录约 7 天，指令去重记录也保留约 7 天。请限制数据目录和备份的访问权限。

## 常见问题

| 现象 | 优先检查 |
| --- | --- |
| 一直没有出现 `Telegram ready` | 检查 Bot Token 和服务进程能否直连 `api.telegram.org`。当前 Telegram 客户端不使用系统代理或 `HTTPS_PROXY` |
| 启动后没有绑定链接 | 等待 `Telegram ready`。确认是否已经绑定或设置了 `owner_id`。后台运行请用 `link` |
| 返回 503 和 `{"error":"unbound"}` | 用预设账号发送 `/start` 或打开最新一次性链接。仅填写用户 ID 还没有完成绑定 |
| `/test` 正常，HTTP 调用失败 | 检查调用方所在机器或容器、完整的 `/notify` 路径、推送密钥和 Content-Type |
| 收到 202，私聊中没有新消息 | 按 ID 查状态，检查是否复用了旧事件 ID、是否正在限流或断网。日志出现 `Dispatch paused` 时，修复同一机器人的 Token 后重启 |
| 日志提示 `foreign webhook detected` | 核实是否还有其他程序使用该机器人，确认回调归属后再切换 |
| 数据目录被占用或身份冲突 | 确认原进程已停止，并核对配置文件、机器人和主人。不要通过删除数据库处理鉴权问题 |

### 升级与恢复

先用 Ctrl+C 或 Unix SIGTERM 停止服务，备份配置和整个数据目录，替换程序后先运行 `check` 再启动。一个数据目录只供一个实例使用。恢复旧备份可能再次投递已发送的任务。

## 开发与验证

在源码根目录运行以下命令。测试使用本机模拟 Telegram，无需真实令牌。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

额外的本机 HTTPS 反向代理测试需要 Python 3 和支持 `-addext` 的 OpenSSL，执行 `cargo test --locked -- --include-ignored` 即可一并运行。跨平台构建、离线打包和各平台实际验证范围见源码仓库的[验证记录](https://github.com/natsume37/telebell/blob/main/VERIFICATION.md)。
