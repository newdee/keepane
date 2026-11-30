# 机器之间的权限：只看与全部（1.1.0）

用户 2026-11-29 定（"都按推荐来，改吧"，以及"只读如果允许发消息，实际上给了入口改动了"）。
取代 [link.md](link.md) 第 14–16 条里"共享的机器能发消息"和"只有建 pane 的机器能关它"两处。

## 根源

1.0.5 之前，权限是按命令一条条限制的：

- 共享的机器能给共享的 pane 发消息，但 `shell` 模式的 pane 不收；
- `--full` 的机器能开 pane、打字，但不能关不是它建的 pane，不能改工作模式、`pipe-pane`、`save-session`。

两边的限制都不成立：

1. `--full` 的机器能往任何 pane 里打字。它打 `keepane kill-pane`、`keepane set-work-mode`，命令就以本机的身份执行。按命令限制它，挡不住它，只挡住了正常使用（网页版能删能加 pane，远程 pane 却不能改模式）。
2. 共享的机器能发消息。消息进的是 agent 的输入，agent 照消息做事，等于在这台机器上执行。`shell` 模式的例外只堵了一个口子，`ai` 模式的 agent 同样会照做。

所以只有两档才是真实的边界：能输入，或不能输入。

## 两档

由被访问的机器决定，在那台机器上运行。

| 档 | 怎么给 | 能看 | 能输入 |
|---|---|---|---|
| 只看 | `link allow ADDR`（配对后默认）+ `link share ADDR 目标…` 或 `link share ADDR --all` | 分享的 session / 窗口 / pane / 频道；`--all` 是全部 | 不能 |
| 全部 | `link allow ADDR --full [--lan]` | 全部 | 全部：打字、命令、消息、回信、频道发言、开关 pane、提交 |

只看的机器**不能**做的事（服务端在入口处拒绝，回 403，说明要 `--full`）：

- 给 pane 发消息（`/link/send`），包括回信（`send-message -r` / `--re` 到这台机器）；
- 在频道里发言或删群文件（`/link/chat` 的 `say`、`group-file-rm`）；
- 按键、命令、开 pane、关 pane、送提交（原来就要 `--full`）。

只看的机器**能**做的事：`link panes`、`link capture`、`link watch`（只看）、`link info`、`chat-list` / `chat-read` / `chat-who` / `chat-join` 分享的频道、问消息的状态（`trace-message`，只问它自己发的）。

`link share` 给一台已有 `--full` 的机器：什么都不标记，回一句"它已经有全部了"。

## 全部这一档不再细分

去掉的限制：

- "只有建 pane 的机器和 pane 所在的机器能关它"（`Pane::made_by`、`may_close`）。存档里旧的 `made_by` 字段读时忽略。
- 远程 pane 的 `set-work-mode`、`set-cwd`、`pipe-pane`、`record`、`save-session -t`：改成转到 pane 所在的机器执行（`there_targets`），和 `kill-pane`、`split-window` 一样。管道程序在那台机器上运行。

留下的拒绝，原因不是权限而是语义：一条命令同时涉及两台机器，没有一台能完整执行它。

- `kill-session -a`：本机的"其余所有 session"里混着别的机器的；
- `web-fit`：本机网页的尺寸规则；
- `join-pane` / `move-pane` 跨机器。

## 兼容

破坏兼容：1.0.5 及以前，只是分享给对方的 pane，对方能发消息（`shell` 模式除外）；1.1.0 起不能。
迁移：要互发消息的两台机器，各自给对方 `link allow ADDR --full`（回信也是输入，所以两边都要）。

版本号：[compatibility.md](../compatibility.md) 规定 1.x 内只加不减。这次加了 `--all`，又收紧了只看的机器，所以发 1.1.0 而不是 1.0.6，并在 compatibility.md 写明例外：发现能进入一台机器的口子，下一版就堵上，发版说明先写这一条和怎么有意恢复。

配对表新增一个词 `all`（`link share ADDR --all`）；旧版 keepane 读到不认识的词会忽略，等于什么都没分享。

## 第二步（以后做）

只看的机器在 `C-b w` 里也显示分享给它的 session（现在只显示给了 `--full` 的机器的）。
