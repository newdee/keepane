# 进程插件：用一个协议接入消息通道和 agent 适配（设计稿）

状态：提议（2026-12-04），没有实现，也没有排期（用户只说了"先写设计文档"）。UnifyTerm 的插件是另一回事，见 [ut-plugins-web.md](ut-plugins-web.md)。用户先问"我们有没有什么东西可以开放成插件协议，然后通过插件来实现"；讨论后说："改吧，先写设计文档"。

## 1. 目标与非目标

目标：
- 一个外部程序按本协议和 keepane 对话，就能接入一种新的消息通道（Telegram、Slack 双向、企业微信双向……）。不改 keepane 的代码，也不用等发版。
- 插件出错、卡住、崩溃，server 和所有 pane 照常运行。
- 插件能做什么，由人授权；agent 的 pane 不能给插件开权限。规则和 `link`、飞书一致（第 7 节）。
- 协议以后也能承载 agent 适配（第 10 节），不为它另造第二个协议。

非目标：
- 不在 server 进程里运行插件代码（动态库、WASM、脚本解释器）。理由同 [agent-defs.md](agent-defs.md) 第 9 节第 1 条：server 里的代码出错会拖垮所有 pane。
- 插件不画界面：不加 board 页、不加状态栏段、不改主题。这些已经有办法（第 2 节）。
- 插件不能改 link、权限、分享、密钥、人的选项（`config::PERSONS`）。
- keepane 不下载、不安装、不更新插件。插件由人自己放进 `plugin-path`。下载并运行别人的代码，是人的决定。
- 1.x 里不拿掉 `done-webhook` 的 7 种格式，也不把飞书挪出去（第 11 节）。

## 2. 现状（查过代码）

### 2.1 已有的扩展办法

| 办法 | 位置 | 能做 | 做不到 |
|---|---|---|---|
| `@plugin` / `load-plugin` | `server/mod.rs:2721` | 运行插件目录里的 `名字.keepane`、`plugin.keepane` 或 `plugin.conf`，里面是 keepane 命令 | 不能长期运行，不能保持状态 |
| `set-hook` + `run-shell` | `server/mod.rs:2759`、`:11850` | 事件发生时运行一条命令；`pane-done` 把内容放进 `KEEPANE_DONE_*` 环境变量（`done.rs:414`） | 每次启动一个新进程；没有回传通道，只能再调 `keepane` 命令行，server 分不出是谁调的 |
| `done-webhook` | `done.rs:235`、`:445` | 把"完成"发到一个 HTTP 地址，格式写死 7 种 | 只能往外发，不能收 |
| 飞书 | `feishu.rs` + `server/feishu.rs`，约 1800 行 | 双向：通知、回复进 pane、`/panes` `/to` `/key` `/screen`、agent 用 `-r` 回答 | 只有飞书一家，写死在 server 里 |
| MCP | `mcp.rs` | pane 里的 agent 调 keepane | 是给 agent 的，不是给外部通道的 |
| 事件日志 | `server/observe.rs` | 每天一个 JSON Lines 文件；`list-events`、`query_events` 能查 | 没有订阅推送 |
| `#()`、`display-popup` | `format.rs`、server | 状态栏段、在弹窗里运行任意程序 | （够用，不在本稿范围） |

### 2.2 问题

逆向看"加一个双向消息通道"必须有什么：

1. 一个长期运行、能保持连接的进程（飞书靠 WebSocket 长连接）。
2. 结构化的事件推给它，不是环境变量。
3. 它能回传命令，而且 server 知道命令是谁发的，才能按权限检查。
4. agent 用 `send-message -r` 回答时，回答能回到这个通道。

现有的办法只满足第 2 条的一半。所以现在每加一种通道，都要像飞书一样在 server 里写一千多行。

## 3. 方案总览

用了香农六法里的四种：
- **推广**：消息通道和 agent 适配都是"事件进、命令出"。所以只做一个协议。
- **相似问题**：LSP、tmux 控制模式都是一个子进程，在标准输入输出上逐行交换消息。本仓库暂不做的控制模式设计稿（git 历史 `e2b5feb:docs/design/control-mode.md` 4.1 节）也选了子进程管道：不开端口，只有同一个用户能起这个进程。
- **逆向**：从 2.2 的 4 条倒推出协议必须有的 4 样东西：握手、事件、调用、回答。
- **简化**：第 1 步只做消息通道需要的最小一组事件和调用。

方案：
1. 插件是一个目录，放在 `plugin-path` 里（默认 `~/.keepane/plugins`），目录里有 `plugin.toml`（第 4 节）。
2. 人在 pane 外运行 `keepane plugin allow NAME`，keepane 才启动它（第 7 节）。
3. server 启动插件进程，在它的标准输入输出上逐行交换 JSON（第 5 节）。
4. 事件沿用已有格式：完成用 `Done::json`（和 `KEEPANE_DONE_JSON` 相同），其他用事件日志的行（第 6 节）。
5. 调用沿用命令行的命令，复用 `command.rs` 的解析器。server 按"插件 NAME"这个身份检查权限（第 7 节）。
6. 从插件来的消息，发送者是 `plugin:NAME`；agent 用 `-r` 回答时，回答作为事件送回插件（第 6.3 节）。这和飞书现在的 `feishu_answer_message` 是同一件事，收敛成一个通用的实现。

## 4. 插件目录与 `plugin.toml`

```toml
# ~/.keepane/plugins/telegram/plugin.toml
name = "telegram"          # the word in `keepane plugin allow telegram`
version = "0.1.0"
protocol = 1               # the protocol version it speaks
description = "Tell me on Telegram, answer panes from there"
command = ["python", "-I", "bridge.py"]   # run in this directory
events = ["done", "message", "answer"]    # what it wants to hear (section 6)
```

- `command` 是参数数组，不经过 shell。相对路径按插件目录解析，工作目录也是插件目录。
- 同一个目录里可以同时有 `plugin.keepane`（现有的命令文件）和 `plugin.toml`，两者互不影响。
- 插件自己的配置和密钥（例如 Telegram 的 bot token）放在它自己的文件里，keepane 不保存，也不传。理由：keepane 的选项能被 pane 里的程序 `show-options`，密钥只能靠 `SECRETS` 表一个个遮住；放在插件自己的文件里，keepane 不经手。
- 名字只能是 `[a-z0-9-]`，最长 32 个字符。目录名和 `name` 不同时报错，不启动。

## 5. 协议

### 5.1 传输

- 插件的标准输入：server 写给插件。标准输出：插件写给 server。每行一个 JSON 对象，UTF-8，以 `\n` 结尾。一行最长 1 MiB，超过的行丢掉并记日志。
- 标准错误：server 读下来写进自己的日志，每个插件最多留最后 200 行，`plugin log NAME` 能看。
- 插件的环境：从 server 的环境里去掉 `KEEPANE*`、`CLAUDE*`、`CLAUDECODE`、`AI_AGENT`、`NO_COLOR`，加上 `KEEPANE_PLUGIN=NAME`。理由：插件不在任何 pane 里，不能被认成某个 pane 或某个 agent；它要调 keepane，只走 5.4 节的调用。
- Windows：用 `CREATE_NO_WINDOW` 启动；放进一个 job object，停止时整棵进程树一起结束（`run_shell_blocking` 已经这样做）。

### 5.2 握手

server 先发：

```json
{"t":"hello","protocol":1,"keepane":"1.9.0","host":"my-pc","granted":{"level":"see","shell":false,"screen":false,"remote":false}}
```

插件 5 秒内回：

```json
{"t":"hello","protocol":1,"name":"telegram","events":["done","message","answer"]}
```

- 插件的 `protocol` 比 server 支持的高：server 回 `{"t":"bye","why":"protocol 2 is newer than this keepane (1)"}`，结束进程，状态栏说一次。
- `events` 以握手里的为准，`plugin.toml` 里的只是给人看、给 `plugin list` 列的。不在 6 节表里的名字报错并说明。
- 5 秒内没回：按崩溃处理（5.6 节）。

### 5.3 事件（server 到插件）

```json
{"t":"event","ev":"done","at":"2026-12-04T10:00:00+08:00", "...": "..."}
```

事件内容见第 6 节。插件不回事件。

### 5.4 调用（插件到 server）

```json
{"t":"call","id":7,"argv":["send-message","-t","%3","run the tests"],"as":"u_123"}
```

server 回：

```json
{"t":"result","id":7,"ok":true,"out":"queued as 42","exit":0}
```

- `argv` 和命令行的参数一样，用 `command::parse`（`command.rs:3845`）解析成 `Cmd`，不另写解析器。
- `as` 可选：插件那边的哪个人发的（Telegram 的用户编号）。它写进消息的发送者（`plugin:telegram/u_123`）和事件日志，用于审计。keepane 不认这个人，授权只看插件（第 7 节）。
- `id` 由插件选，同一个插件里不重复即可。server 按收到的顺序一条一条执行。
- 不允许的命令：`ok:false`，`out` 里写为什么被拒，和 agent 被拒时的说法一样具体。

### 5.5 流量

- server 写事件不等插件：每个插件一个写线程，前面一个队列。队列最多 1000 行或 4 MiB。满了丢掉最老的事件，之后补发一行 `{"t":"lost","n":37}`，说明丢了几条。
- 调用的结果在同一个队列里，不丢；队列满到只剩结果时，暂停读这个插件的调用，直到队列空出来。

### 5.6 生命周期

- 启动：server 启动时启动所有已授权的插件；`plugin allow` 之后立即启动。
- 退出或崩溃：按 1、5、30、60 秒退避后重启。10 分钟内崩溃 5 次，停止重启，状态栏说一次（和 1.8.0 防火墙提示一样，只在状态变化时说），`plugin list` 显示 `stopped: crashed 5 times`。`plugin restart NAME` 重新开始计数。
- 停止：server 发 `{"t":"bye","why":"server stopping"}`，关掉插件的标准输入，等 2 秒，再结束整棵进程树。
- 每次启动、退出、被拒绝的调用都写进事件日志，类型 `plugin`，`what` 是 `started`、`exited`、`crashed`、`stopped`、`refused`、`call`。

## 6. 事件

| `ev` | 内容 | 来源 | 需要的授权 |
|---|---|---|---|
| `done` | `Done::json` 的全部字段（`kind`、`pane`、`name`、`place`、`text`、`ok`、`exit`、`seconds`、`output`、`git`） | `done.rs:392` 之后，和 `pane-done` hook、`done-webhook` 同一处 | `see` |
| `pane` | 事件日志里 `pane` 类的行（创建、退出、忙、空闲……） | `observe.rs:369` | `see` |
| `message` | 事件日志里消息的各个阶段（`sent`、`queued`、`delivered`、`done`、`failed`、`dropped`……） | `observe.rs` | `see`；带消息原文要 `screen` |
| `answer` | agent 对插件送来的消息 `send-message -r` 的回答：`{"to":42,"as":"u_123","text":"..."}` | `mail.rs:357` 现在转给 `feishu_answer_message` 的地方 | `full` |

- `done` 带 `output`（pane 最后几行，`done-lines`，默认 5 行），和 `done-webhook` 现在发出去的一样。所以 `see` 级别看到的不比 `done-webhook` 多。
- `message` 事件默认去掉 `text` 字段。原文是别人交给 agent 的任务，要 `--screen` 才给。
- 以后加新事件：只加，不改已有事件的字段意思；插件不认识的字段要忽略。

## 7. 权限

和 [permissions.md](permissions.md)、飞书（[feishu.md](feishu.md) 第 5 节）同一套说法：放进来只能由人在 pane 外做，pane 里的程序只能收紧。

### 7.1 授权

```
keepane plugin allow NAME [--full] [--shell] [--screen] [--remote]
keepane plugin remove NAME
```

| 授权 | 能收的事件 | 能做的调用 |
|---|---|---|
| `see`（只写 `allow`） | `done`、`pane`、`message`（不带原文） | 只读：`list-panes`、`list-messages`、`list-done`、`list-agents`、`trace-message`（不带原文） |
| `--full` | 再加 `answer` | 再加：给 `ai`、`normal` 模式的 pane `send-message`；pane 里有 agent 时 `send-keys`（判断和飞书的 `/key` 相同） |
| `--shell` | | 给 `shell` 模式的 pane 发消息、往没有 agent 的 pane 按键：这些会运行命令 |
| `--screen` | `message` 带原文 | `capture-pane`：会把屏幕内容交给插件，插件再交给外面 |
| `--remote` | | 指到别的机器上的 pane。那台机器信任的是本机的主人，不是插件和插件背后的人 |

- 不在上表里的命令一律拒绝。插件不能开 pane、关 pane、改选项、改 link、改授权、`run-shell`。第 1 步宁可少给，之后按真实需要再加，每加一条写进这张表。
- `plugin allow` 只能在 pane 外运行，和 `link allow`、`feishu-allow` 用同一个检查。`plugin remove` 哪里都能运行，立即结束插件进程。
- 授权记在 `link` 目录下的 `plugins-allowed` 文件里，一行一个 `NAME level=full shell=no screen=no remote=no`，文件只有当前用户能读，和 `feishu-users` 一样。
- 授权只看名字，不看插件文件的内容。换了插件目录里的程序，授权照旧有效。这一点写进 man 和 `plugin allow` 的输出。

### 7.2 这是护栏，不是墙

插件进程以人的身份运行，能读写人的文件，也能直接运行 `keepane` 命令行（命令行不经过上表的检查）。7.1 节挡的是守规矩的插件越权，和 [principles.md](principles.md) "信任边界"最后一条一样。真正的边界是"人决定运行这个程序"。`plugin allow` 的输出要把这句话说清楚。

## 8. 命令

| 命令 | 作用 |
|---|---|
| `plugin list`（`-J` 出 JSON） | 列出 `plugin-path` 里的进程插件：名字、版本、授权、状态（运行中、停止及原因、未授权）、订阅的事件。`list-plugins` 照旧列已加载的命令文件插件 |
| `plugin allow NAME [...]` | 授权并启动（只能在 pane 外） |
| `plugin remove NAME` | 收回授权并停止 |
| `plugin restart NAME` | 重启，崩溃计数清零 |
| `plugin log NAME` | 插件标准错误的最后 200 行 |

## 9. 代码结构

- 新模块 `server/plugin_host.rs`：启动、握手、读写线程、退避、停止。读到的调用作为 `Event::PluginCall(name, call)` 交给 server 主循环，和 `Event::Feishu` 一样。
- 新模块 `plugin_proto.rs`：协议的 JSON 类型（`serde`），server 和测试共用。
- 调用者身份：现在命令的来源有"客户端"和"pane"两种，加一种 `Plugin(name)`。权限检查集中在一个函数里（7.1 节的表），不分散到各命令。
- 发送者：`Sender::Remote{addr:"plugin:NAME", address: as}`。`mail.rs` 里 `-r` 的转发从"是 `feishu` 就交给飞书"改成"是 `feishu` 交给飞书，是 `plugin:*` 交给那个插件"。以后飞书可以走同一条路（第 11 节）。
- 事件：`done.rs:439` 旁边加一处 `plugin_tell`；`observe.rs` 的 `write` 在写文件的同时交给订阅了的插件。

## 10. 以后：agent 适配

[agent-defs.md](agent-defs.md) 第 8 节定的是"Trace 和用量由 agent 的 hook 上报"，不描述会话记录的格式。这一条不变。

进程插件给的是另一条路，只给没有 hook、或 hook 不报用量的 agent：
- 新事件 `transcript`：keepane 把某类 agent 的会话记录新增的行交给插件（插件在握手里声明它管哪个 agent 名）。
- 新调用 `pane-usage`、`pane-step`：插件把解析结果报回来，和 hook 上报用同一组命令。

这样 keepane 里仍然没有某一家的解析代码，[principles.md](principles.md) 的"换一个 agent，工作空间、消息和记录都不用动"照旧成立。这一步等第 1、2 步稳定后再定，本稿只保证协议留得下它：事件和调用都按名字扩展，不改握手。

## 11. 兼容

- `done-webhook` 和它的 7 种格式、飞书，在 1.x 里都保留，行为不变。[compatibility.md](compatibility.md) 承诺"能用的不会停用"。之前讨论时说的"7 种格式改由插件提供"，在 1.x 里只能是新增一种做法，不能拿掉旧的。
- 协议有版本号 `protocol`。同一个版本里只加字段、加事件、加调用，不改已有的意思。要改意思就升版本，server 同时支持新旧两个版本至少一个大版本。
- 协议写进 man 的新一节，也写进 `compatibility.md` 承诺的范围。
- 不装插件、不运行 `plugin allow` 的人：什么都不变。没有新的选项默认打开，没有新的进程。

## 12. 分步

1. **第 1 步：协议和宿主。** `plugin.toml`、握手、`done`/`pane`/`message`/`answer` 四种事件、7.1 节表里的调用、授权文件、`plugin list/allow/remove/restart/log`、退避、事件日志、man。测试用仓库里的一个示例插件 `examples/plugin_echo.rs`（`cargo test` 会编译 examples）：e2e 里授权它、让一个 pane 完成、检查插件收到的 `done`；插件发 `send-message`、agent 用 `-r` 回答、检查插件收到的 `answer`；未授权的调用被拒；插件崩溃后按退避重启；`see` 收不到原文。
2. **第 2 步：一个真的通道插件**，放在单独的仓库，验证协议够不够用（哪个通道见第 13 节）。在这一步发现的协议缺口，回到第 1 步补。
3. **第 3 步：飞书改走通用的发送者和 `-r` 转发**（9 节），飞书本身仍在 server 里。只有内部收敛，用户看不到变化。
4. **第 4 步：agent 适配**（第 10 节），另写设计稿。

## 13. 待定的问题

1. 第 2 步的真通道选哪个：Telegram（个人用户多，Bot API 简单）、Slack（团队用）、企业微信（国内团队）。推荐 Telegram：不用企业认证，长轮询就能收消息，不需要公网地址。
2. 示例插件和第 2 步插件用什么语言：推荐 Python 标准库写（不装依赖，`python -I` 运行），读起来最容易照抄；Rust 示例只留在仓库里给测试用。
3. `--full` 是否默认给 `send-keys`：推荐给，判断沿用飞书 `/key` 的规则（pane 里有 agent 才能按）。
4. 插件能不能订阅群聊（`chat`）：第 1 步不做。群聊是人和 agent 说话的地方，转到外部通道之前要先定谁能看到哪个频道。
