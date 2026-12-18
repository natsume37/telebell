# 将已有项目接入 TeleBell

假设一个备份脚本每晚执行一次，失败时你希望在 Telegram 私聊里收到告警。先启动一个 TeleBell 服务，再让脚本在失败分支发一条 HTTP 请求。多个项目可以共用这个服务，每个项目用自己的来源密钥。业务项目不需要安装 Rust，也不需要处理 Telegram 回调。

```text
备份脚本 ── 来源密钥 A ──┐
                         ├── HTTP POST ── TeleBell ── SQLite 队列 ── 机器人 ── 主人私聊
构建服务 ── 来源密钥 B ──┘
```

**已经有管理员提供的通知地址和密钥？** 直接到第 2 步。先在本机用 curl 验证接口，再选一种语言接入。

## 1. 服务维护者只需配置一次

1. 通过 Telegram 的 [BotFather](https://t.me/BotFather) 创建专用机器人，保存 Bot Token。准备一串独立随机字符串作为第一个来源的推送密钥，例如在私密终端用 `openssl rand -hex 32` 生成并保存到密码管理器。
2. 原生安装包解压后进入对应目录。当前源码工作区已编译的 Apple Silicon 版本也可直接使用，在项目根目录设置 `BELL=./target/aarch64-apple-darwin/release/telebell`。其他系统和 Docker 的安装方式见 [README](README.md)。
3. 以下 Bash / Zsh 命令默认在解压目录运行。两次输入依次为 Bot Token 和推送密钥，终端不会回显。保留原有配置，首次才需要复制样例。默认使用长轮询，无需公网回调。

```sh
BELL=${BELL:-./telebell}
cp -n telebell.example.toml telebell.toml
chmod 600 telebell.toml
printf 'Bot Token > '
read -rs TELEBELL_BOT_TOKEN
printf '\nPush key > '
read -rs TELEBELL_PUSH_KEY
printf '\n'
export TELEBELL_BOT_TOKEN TELEBELL_PUSH_KEY
"$BELL" check && "$BELL" run
```

4. `check` 只做本地检查。`run` 会连接真实 Telegram，检查并按配置管理回调。保持此终端运行。未设置 `owner_id` 时，在私密终端打开显示的一次性链接，5 分钟内点击「开始」。后台运行时用相同配置在交互终端执行 `"$BELL" link` 获取链接。若已在配置文件顶层填了数字 `owner_id`，请用指定账号直接私聊机器人发送 `/start`。
5. 在机器人私聊发送 `/test`。收到测试消息后，将通知地址和来源密钥交给对应后端。**Bot Token 和绑定链接都不要交给业务项目。**

第二个项目接入时，在已有 `[sources]` 下增加一个不同的来源名称，例如新增 `builds` 这一行。给 TeleBell 进程注入新的环境变量并重启。把该密钥单独交给构建服务。每个调用方都可用自己的 `TELEBELL_PUSH_KEY` 来读取分给它的值。

```toml
[sources]
backup = "env:TELEBELL_PUSH_KEY"
builds = "env:TELEBELL_BUILD_KEY"
```

同一个实例的全部来源都投递到同一位主人。需要不同收件人时，应使用独立的机器人、端口和数据目录。

## 2. 调用方用 curl 发第一条通知

在业务进程所在的终端设置两个环境变量。`TELEBELL_URL` 是下面这些客户端示例约定的完整地址，包含 `/notify`。它不改变服务端的监听配置。`TELEBELL_PUSH_KEY` 填运维提供的来源密钥。

```sh
export TELEBELL_URL='http://127.0.0.1:8787/notify'
printf 'Push key > '
read -rs TELEBELL_PUSH_KEY
printf '\n'
export TELEBELL_PUSH_KEY
```

只发一行文本时，使用以下命令。它通过标准输入传递认证头，避免将密钥放进 curl 参数。

```sh
printf 'Authorization: Bearer %s\n' "$TELEBELL_PUSH_KEY" |
  curl -q -sS -i --max-time 5 -H @- \
    -H 'Content-Type: text/plain; charset=utf-8' \
    --data-binary '来自备份服务的第一条通知' "$TELEBELL_URL"
```

带标题和事件 ID 的 JSON 写法如下。接下来的三个代码示例提交同一事件，连续执行只会创建一条告警。想触发新告警就换一个事件 ID。

```sh
printf 'Authorization: Bearer %s\n' "$TELEBELL_PUSH_KEY" |
  curl -q -sS -i --max-time 5 -H @- \
    -H 'Content-Type: application/json' \
    -H 'Idempotency-Key: backup-run-42-failed' \
    --data-binary '{"title":"备份失败","content":"磁盘空间不足"}' "$TELEBELL_URL"
```

看到 `HTTP/1.1 202 Accepted` 和类似 `{"id":42}` 的响应，说明该事件已入队，或已找到同一条事件的原记录。请记下实际返回的通知 ID。主人在 Telegram 里会看到标题和正文分两行显示。**202 只能确认接收，不能证明 Telegram 已送达。** 本机可用 `./telebell status --id 42` 查看处理结果，替换为实际的程序路径和通知 ID。

## 3. 在业务代码的失败分支调用

下面三种语言任选一种。把 `42` 换成任务系统已经生成的运行 ID，同一次失败重试时保留这个 ID。每个示例都在收到 202 时返回通知 ID，其他响应会报错。生产中把返回的通知 ID 与业务任务 ID 一起记录，按第 4 节处理失败。

### Node.js 20+ 或 TypeScript 后端

保存为 `notify.mjs` 并运行 `node notify.mjs`。使用运行时内置的 fetch。可在 TypeScript 的服务端模块里给三个参数加上 `string` 类型。

```js
async function notify(eventId, title, content) {
  const { TELEBELL_URL: url, TELEBELL_PUSH_KEY: key } = process.env;
  if (!url || !key) throw new Error("缺少通知地址或密钥");
  const response = await fetch(url, {
    method: "POST",
    redirect: "error",
    signal: AbortSignal.timeout(5000),
    headers: {
      "Authorization": "Bearer " + key,
      "Content-Type": "application/json",
      "Idempotency-Key": eventId,
    },
    body: JSON.stringify({ title, content }),
  });
  if (response.status !== 202) {
    throw new Error("TeleBell HTTP " + response.status);
  }
  return (await response.json()).id;
}

const runId = 42;
console.log(await notify("backup-run-" + runId + "-failed", "备份失败", "磁盘空间不足"));
```

### Python 3

保存为 `notify.py` 并运行 `python3 notify.py`。只用标准库，拒绝自动跟随重定向。

```python
import json
import os
from urllib.request import HTTPRedirectHandler, Request, build_opener


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def notify(event_id, title, content):
    request = Request(
        os.environ["TELEBELL_URL"],
        data=json.dumps({"title": title, "content": content}).encode("utf-8"),
        headers={
            "Authorization": "Bearer " + os.environ["TELEBELL_PUSH_KEY"],
            "Content-Type": "application/json",
            "Idempotency-Key": event_id,
        },
        method="POST",
    )
    with build_opener(NoRedirect).open(request, timeout=5) as response:
        if response.status != 202:
            raise RuntimeError(f"TeleBell HTTP {response.status}")
        return json.load(response)["id"]


if __name__ == "__main__":
    run_id = 42
    print(notify(f"backup-run-{run_id}-failed", "备份失败", "磁盘空间不足"))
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
