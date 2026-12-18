# 将已有项目接入 TeleBell

假设一个备份脚本每晚执行一次，失败时你希望在 Telegram 私聊里收到告警。先启动一个 TeleBell 服务，再让脚本在失败分支发一条 HTTP 请求。多个项目可以共用这个服务，每个项目用自己的来源密钥。业务项目不需要安装 Rust，也不需要处理 Telegram 回调。

```text
备份脚本 ── 来源密钥 A ──┐
                         ├── HTTP POST ── TeleBell ── SQLite 队列 ── 机器人 ── 主人私聊
构建服务 ── 来源密钥 B ──┘
```

已经有服务地址和推送密钥的开发者可以跳到[第 2 步](#2-配置调用方)。在 CLI、单文件客户端和原生 HTTP 中任选一种。

## 1. 服务维护者只需配置一次

1. 在 [BotFather](https://t.me/BotFather) 创建机器人。下载对应平台的压缩包，校验后解压到自己的私有目录。详细步骤见 [README](README.md#快速开始)。
2. 在私密终端运行 `./telebell init`，隐藏输入 Bot Token，保存生成的推送密钥。此模式会将凭据明文保存在 `telebell.toml`。希望通过环境变量注入凭据时改用 `./telebell init --env`。
3. 运行 `./telebell run`，等待 `Telegram ready`，用 Telegram 打开一次性绑定链接。已配置 `owner_id` 时用该账号私聊机器人发送 `/start`。私聊发送 `/test` 检查投递。
4. 只将完整通知地址和对应的来源密钥交给调用方。**Bot Token、绑定链接和配置文件留在服务端。**

第二个项目接入时，在已有 `[sources]` 下增加来源，例如 `builds = "env:TELEBELL_BUILD_KEY"`。保留原有密钥，给服务进程注入新增变量并重启。各项目都可以用同名的 `TELEBELL_PUSH_KEY` 环境变量保存各自的密钥。一个实例只投递给一位主人。

## 2. 配置调用方

在业务项目或定时任务中设置以下环境变量。示例供 Bash 或 Zsh 临时测试，实际凭据由运行环境注入。

```sh
export TELEBELL_URL='http://127.0.0.1:8787/notify'
{
  printf 'Push key > '
  read -rs TELEBELL_PUSH_KEY
  printf '\n'
  export TELEBELL_PUSH_KEY
}
```

CLI 和单文件客户端都默认使用上面的本机地址。远程服务请设置完整的 HTTPS 地址，路径以 `/notify` 结尾。不要在 URL 内放密钥或查询参数。不同主机或容器的 `127.0.0.1` 指向各自的运行环境。

### 脚本和 CI

只需要能访问服务的同平台原生程序。调用方不需要服务器配置文件。

```sh
./telebell send "备份完成"
printf '磁盘空间不足' | ./telebell send --title "备份失败" --idempotency-key backup-run-42-failed
```

成功时只输出通知 ID，失败时返回非零退出码。读取管道会保留末尾换行，同一事件请保持文本一致。

### 直接调用 HTTP

仅使用 HTTP 时无需下载 TeleBell。下列示例从标准输入传递认证头。

```sh
printf 'Authorization: Bearer %s\n' "$TELEBELL_PUSH_KEY" |
  curl -q -sS -i --max-time 5 -H @- \
    -H 'Content-Type: application/json' \
    -H 'Idempotency-Key: backup-run-42-failed' \
    --data-binary '{"title":"备份失败","content":"磁盘空间不足"}' "$TELEBELL_URL"
```

`202 Accepted` 和 `{"id":42}` 表示成功接收或命中同一事件的原记录。只有服务端能用 `./telebell status --id 42` 查询后续投递状态，请换成实际返回的 ID。

## 3. 在业务代码的失败分支调用

复制所需的单个文件到后端项目，也可下载发行附件中的同名文件。它们只依赖运行时自带的 HTTP 功能，默认超时 5 秒，禁止跟随重定向。每次调用仅提交一次。成功返回通知 ID，失败抛出异常。简单通知可以只传正文。

下面各示例使用相同的事件 ID 和文本，同一来源在去重保留期内只会创建一条通知。把 `42` 替换成业务系统生成的运行 ID。

### TypeScript · Node.js 20+

将 [telebell.ts](clients/telebell.ts) 放在当前模块旁，按项目的 TypeScript 配置编译。在异步函数中调用。采用 NodeNext ESM 时导入路径写作 `./telebell.js`。

```ts
import { notify } from "./telebell.js";

const runId = 42;
const id = await notify("磁盘空间不足", {
  title: "备份失败",
  idempotencyKey: `backup-run-${runId}-failed`,
});
console.log(id);
```

### Python 3.9+

将 [telebell.py](clients/telebell.py) 放在业务脚本旁。只使用标准库。

```python
from telebell import notify

run_id = 42
notification_id = notify("磁盘空间不足", title="备份失败",
                         idempotency_key=f"backup-run-{run_id}-failed")
print(notification_id)
```

### Rust 异步后端

使用已有的 HTTP 客户端即可。下例使用 `reqwest` 0.12 的 `json`、`rustls-tls` 功能，`serde_json` 1 和 `tokio` 1 的 `macros`、`rt-multi-thread` 功能。已有这些依赖时，复用项目中的版本。新项目可在自己的 `Cargo.toml` 声明以下依赖，将示例放入 `src/main.rs` 后运行 `cargo run`。业务服务中可在启动时创建并复用 Client，示例的 `main` 只用于演示。

```toml
[dependencies]
reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls"] }
serde_json = "1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
use reqwest::{redirect::Policy, Client, StatusCode};
use serde_json::{json, Value};
use std::{env, error::Error, time::Duration};

async fn notify(client: &Client, event_id: &str, title: &str, content: &str)
    -> Result<i64, Box<dyn Error>>
{
    let response = client.post(env::var("TELEBELL_URL")?)
        .bearer_auth(env::var("TELEBELL_PUSH_KEY")?)
        .header("Idempotency-Key", event_id)
        .json(&json!({"title": title, "content": content}))
        .send().await?;
    if response.status() != StatusCode::ACCEPTED {
        return Err(format!("TeleBell HTTP {}", response.status()).into());
    }
    let data = response.json::<Value>().await?;
    Ok(data["id"].as_i64().ok_or("缺少通知 ID")?)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let client = Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(Policy::none())
        .build()?;
    let run_id = 42;
    let event = format!("backup-run-{run_id}-failed");
    println!("{}", notify(&client, &event, "备份失败", "磁盘空间不足").await?);
    Ok(())
}
```

## 4. 上线前检查

- **从哪里调用。** 同机原生进程可直接用回环地址。其他机器的 `127.0.0.1` 指向它自己，容器内也一样。跨机器建议通过 HTTPS 反向代理只开放 `/notify`。两个容器在同一个受控 Docker 网络时可通过服务名访问，例如 `http://telebell:8787/notify`。本项目默认 Compose 只向宿主机回环地址发布端口。
- **谁能拿到密钥。** 仅放在后端、定时任务、CI 的保密变量或密钥管理器中。前端网页和分发给用户的 App 应通过自己的后端调用，不要内置密钥。只把地址设为维护者控制的固定地址，不从终端用户请求中读取。避免将令牌、认证头、原始异常堆栈或敏感数据发到日志或 Telegram。
- **现成系统如何配置。** 如告警平台支持自定义 HTTP 方法、地址、认证头和请求体，填入第 2 步的 POST、完整地址、Bearer 认证和纯文本或 JSON 即可。平台只能发送固定格式的事件时，先用业务后端把事件转换成 `content` 和可选的 `title`。Telegram 的 Webhook 和长轮询只负责收取机器人指令。请勿将业务事件发往 `/telegram`。
- **怎样重试。** 使用稳定且不含敏感信息的 `Idempotency-Key`，同一来源内 1 到 128 个可见 ASCII 字符，不含空格。请求超时后继续使用原来的事件 ID 和文本，不把当前时间拼到重试正文。已结束记录保留约 7 天。返回 202 后交由服务重试。Telegram 回执丢失时仍可能重复送达。
- **如何处理业务失败。** 通知调用失败时保留原来的业务异常。对关键告警可将待提交事件先持久化在调用方，收到 202 后标为已接收。服务端队列只能保护已经入队的通知。

| 调用结果 | 处理办法 |
| --- | --- |
| 202 | 保存通知 ID，结束本次提交 |
| 400 / 413 / 415 | 检查非空正文、类型和大小。不要传收件人或多余字段。请求体上限 32 KiB，最终文本上限 4096 个 UTF-16 代码单元 |
| 401 | 核对来源密钥和 Bearer 头，确保反向代理保留该头 |
| 409 | 相同来源的事件 ID 被用于不同文本。先核对原事件 |
| 429 | 延迟重试，默认每个来源每分钟 60 次 |
| 503 | `unbound` 先绑定，`queue_full` 等待积压消退，`storage_unavailable` 检查存储 |
| 连接失败、超时或暂时的网关故障 | 使用同一事件 ID，等 2、4、8 秒后做有限次重试，仍失败时记录并告警 |
