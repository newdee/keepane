# keepane 常见问题

[English](FAQ.md) · [说明文档](../README.zh-CN.md) · [功能一览](https://dfine.tech/keepane/)

每一条都按"看到了什么、为什么、怎么办"来写。

- [Codex（或别的全屏程序）：往上翻不到之前的对话](#codex或别的全屏程序往上翻不到之前的对话)
- [agent 的 pane 一直不接消息，消息一直排队](#agent-的-pane-一直不接消息消息一直排队)
- [pane 一直显示忙，消息投递不进去](#pane-一直显示忙消息投递不进去)
- [怎么切换 pane 的工作模式？](#怎么切换-pane-的工作模式)
- [交换了两个 pane 的位置，消息会发到哪？](#交换了两个-pane-的位置消息会发到哪)
- [别的机器提示 "no pane by that name is shared"](#别的机器提示-no-pane-by-that-name-is-shared)
- [`keepane link allow --shell` 提示权限改成了两档](#keepane-link-allow---shell-提示权限改成了两档)
- [`keepane link share` 提示 "not run from inside a pane"](#keepane-link-share-提示-not-run-from-inside-a-pane)
- [别的机器发来的消息被拒收："may not send messages to panes here"](#别的机器发来的消息被拒收may-not-send-messages-to-panes-here)
- [能看另一台机器的 pane，但打字没反应](#能看另一台机器的-pane但打字没反应)
- [进入另一台机器的窗口里，前缀键在本机不起作用](#进入另一台机器的窗口里前缀键在本机不起作用)
- [手机打不开页面](#手机打不开页面)
- [分享的链接显示 "this link has ended"](#分享的链接显示-this-link-has-ended)
- [任务跑完时通知我的手机，锁屏也要收到](#任务跑完时通知我的手机锁屏也要收到)
- [飞书或钉钉机器人拒收 keepane 的消息](#飞书或钉钉机器人拒收-keepane-的消息)
- [飞书：应用连不上，或者机器人不回话](#飞书应用连不上或者机器人不回话)
- [Windows：hook 里的 keepane 路径加了引号就报错](#windowshook-里的-keepane-路径加了引号就报错)
- [macOS：有些目录提示 "Operation not permitted"](#macos有些目录提示-operation-not-permitted)

## Codex（或别的全屏程序）：往上翻不到之前的对话

**看到了什么。** 跑 Claude Code 的 pane 可以往上翻（`C-b [`、手机上往上划、`C-b /` 看当天的历史），整段对话都在；跑 Codex 的 pane，滚过去的内容就没了。

**为什么。** Codex 画在终端的"交替屏幕"（alternate screen）上，和 vim、htop 一样：它占一块自己的画面，原地整屏重画，内容从来不会滚进终端的历史。keepane 和 tmux、各种终端一样，只保存普通屏幕上滚出去的内容。Claude Code 是在普通屏幕上一行行往下输出的，所以它的内容会进历史。

**怎么办。** 让 Codex 在普通屏幕上运行：

```sh
codex --no-alt-screen
```

或者一劳永逸，在 `~/.codex/config.toml` 里加：

```toml
[tui]
alternate_screen = "never"
```

（Codex 的默认值 `auto` 只在 Zellij 里才自动关掉交替屏幕。）不想改配置的话，在 Codex 里按 `Ctrl+T` 可以打开它自己的完整对话记录。

Codex 的 issue 里有人报告，在普通屏幕上它有时仍会整屏重画，历史里会留下重复的内容（在 Zellij 和 VS Code 终端里出现过）。如果翻到的历史比较乱，那是 Codex 重画造成的，完整、干净的记录还是看它的 `Ctrl+T`。其他全屏程序也一样：程序自己不让内容滚出去，keepane 就没法保存。

## agent 的 pane 一直不接消息，消息一直排队

**看到了什么。** 给 `ai` 模式的 pane 发消息，`send-message` 回复 `queued ... (ai, busy, ...)`，之后一直不投递；dashboard 或手机上看得到它在排队。看起来像是 agent 忘了查收件箱。

**为什么。** agent 并不自己去读收件箱。它每轮结束时，由 hook 运行 `keepane pane-ready`，keepane 再把下一条消息当作提示词打进去。对 Claude Code、Codex 和 pi，keepane 还会读 agent 的会话记录，记录里一轮结束后最多约 3 秒就把 pane 设为空闲；其他 agent 没有这个 hook 就永远不算空闲。keepane 会直接说明：`send-message` 的回复多一行 `%N has not said it is free since its agent started ...`，dashboard 和手机上也会标出来。

**怎么办。**

```sh
keepane setup                    # 每个 agent：本机装没装、hook 配没配、MCP 注册没有
keepane setup codex --install    # 或 claude、gemini、cursor、opencode、pi
```

改每个文件之前都会先备份，只加 keepane 自己的条目。装好后在 pane 里重新启动 agent。Codex 的新 hook 要你信任一次才会运行：在 Codex 里输入 `/hooks`，信任 keepane 的那几条。其他 agent 只要能在每轮结束时运行一条命令，让它运行 `keepane pane-ready -q` 就行。

## pane 一直显示忙，消息投递不进去

**看到了什么。** pane 里的 agent 或 shell 明明在等输入，keepane 却不算它空闲（`#{pane_state}` 是 `typing` 或 `busy`）。

**为什么。** 往 pane 里打字后，消息会先等着，直到下一个信号（shell 的提示符、agent 的 hook，对 Claude Code、Codex 和 pi 还有会话记录里一轮的结束）出现，这样消息不会插进正在输入的一行中间：有按键但还没按回车时显示 `typing`（输入中）。输入了又删掉，或者提示符没有重画，就可能一直等不到那个信号。`ai` 模式的 pane 里 agent 已经退出时显示 `no-agent`（没有 agent），要等有 agent 在里面重新启动。

**怎么办。** 在这个 pane 外面（另一个终端，或者 `C-b :` 提示符）运行：

```sh
keepane pane-ready -t %agent
```

## 怎么切换 pane 的工作模式？

在那个 pane 里运行 `keepane set-work-mode ai`（或 `shell`、`normal`）。在 keepane 外面（普通终端、`C-b :` 提示符、按键绑定）可以指定 pane：`keepane set-work-mode -t %builder shell`。在一个 pane 里运行的命令改不了别的 pane 的模式，所以任何 pane 里的程序都没法把别的 pane 变成"收到什么就执行什么"的 shell。

已经在排队的消息，在 `normal` 和 `ai` 之间跟着 pane 走：agent 退出期间收到的消息，pane 切回 `ai` 后会送进去。给 `shell` 的消息只等 `shell`；pane 切到 `shell` 时，任何消息都不会变成命令。还有几条在等别的模式，状态栏会提示。

## 交换了两个 pane 的位置，消息会发到哪？

pane 的编号（`%7`）和名字（`%builder`）跟着 pane 走，不管它被移动还是交换（`C-b {`、`C-b }`、`swap-pane`）。发给 `%7` 或 `%builder` 的消息，还是到原来那个 pane。位置写法（`work:0.1`）指的是现在在那个位置上的 pane。完整地址（`$1:@2.%7`）还写明了 pane 在哪：pane 被挪到别的窗口后，消息会被拒收，而不是发错地方。

## 别的机器提示 "no pane by that name is shared"

**为什么。** 配对本身不给任何东西。配过对的机器只能看到对方共享给它的部分；没共享的 pane，回答和“没有这个 pane”一样。由被访问的那台机器决定。

**怎么办。** 在 pane 所在的那台电脑上，在 keepane 外面的终端里运行（不能在 pane 里做，否则 agent 就能自己把别的机器放进来）：

```sh
keepane link share 192.168.1.20:7681 %worker   # 也可以是 session（work）、窗口（work:logs）
keepane link allow 192.168.1.20:7681 --full    # 或者整台电脑都给它
```

也可以在 `C-b w` 里选中它按 `s`。共享的 pane 只能看：不收消息，不能打字（见下面几条）。`--full` 还允许那台机器发消息、在 pane 里打字、进入 session、开关 pane、送提交和项目；它只对 Tailscale 地址生效，除非加 `--full --lan`。`keepane link list` 会双向列出每台机器各有对方的什么。

## `keepane link allow --shell` 提示权限改成了两档

**为什么。** 0.55 及以前，`link allow` 有五个开关（`--shell`、`--screen`、`--panes`、`--push`、`--agents`，以及 `--all`）。从 0.56 起只有两档：共享的部分（`keepane link share`），或者整台电脑（`--full`）。到 0.76 为止还读得懂旧表（五个全开算 `--full`）；从 0.77 起不再读这些词，0.56 以前配对、之后没再授权过的机器什么都没有。

**怎么办。** 把它需要的部分共享出去（`keepane link share <主机:端口> <session|窗口|pane>`），或者给 `--full`。

## `keepane link share` 提示 "not run from inside a pane"

**为什么。** 从 0.54 起，keepane 会检查 `keepane link share`、`keepane link allow`（以及 `keepane link trust --full`、`keepane feishu allow`）是在哪里运行的。在 keepane 的 pane 里运行会被拒绝，否则那个 pane 里的 agent 就能把别的机器放进来。0.54 之前，在 pane 里敲 `keepane link allow` 会被误放行。收回（`keepane link unshare`）在哪里都能运行。

**怎么办。** 在下面两个地方之一运行：

- 不是 keepane pane 的终端（Windows Terminal 里单独开的标签页，或者别的终端程序）。
- 任意 keepane 客户端的 `C-b :` 提示符。在这里命令要写 server 端的名字 `link-share` 或 `link-allow`：

```sh
link-share 192.168.1.20:7681 %worker
```

也可以在 `C-b w` 里按 `s`：你按的键不是 pane 里的程序。

## 别的机器发来的消息被拒收："may not send messages to panes here"

**看到了什么。** `send-message --to 主机:端口/%build ...` 提示 `... may not send messages to panes here: that takes all of this machine`，可是 `%build` 已经共享给这台机器，`link watch` 也能看到它。

**为什么。** 从 1.1.0 起，共享只给"能看"。消息是 pane 里程序的输入：shell 会执行它，agent 会照着做。所以发消息和打字一样，要 `--full`；回信、在那边的频道里发言也一样。1.0.5 及以前，共享的 pane 收消息，只有 `shell` 模式的不收；0.56 和 0.57 里，共享的 `shell` pane 会执行消息；0.56 之前要 `--shell` 授权。

**怎么办。** 在 pane 所在的那台电脑上，在 keepane 外面运行：

```sh
keepane link allow 192.168.1.20:7681 --full    # 整台电脑给它；走 Tailscale
```

两台机器的 pane 要互相对话，就互相给 `--full`。
## 能看另一台机器的 pane，但打字没反应

**为什么。** 在 `C-b w` 里对着另一台机器的 pane 按 Enter，会开一个窗口实时看它（`keepane link watch`）。往 pane 里打字就能在那边执行任意命令，所以需要那台机器的全部权限：只是共享的 pane 只能看，你打字时最下面一行会说明。

**怎么办。** 在那个 pane 所在的机器上，在 keepane 之外运行：

```sh
keepane link allow 192.168.1.20:7681 --full    # 走 Tailscale；--full --lan 对任何网络生效
```

0.57 之前，按 Enter 只显示一次那个 pane 的屏幕。两台都要 0.57 才能实时看：对方版本旧时，查看器会说明要升级哪一台。

## 进入另一台机器的窗口里，前缀键在本机不起作用

**为什么。** 在 `C-b w` 里对着另一台机器的 session 按 Enter（或者运行 `keepane link attach`），会开一个窗口进入那边的这个 session。在这个窗口里，所有键都发给那台机器，前缀键也一样，所以 `C-b c` 在那边开窗口，`C-b d` 在那边断开。这边的窗口处于 `passthrough`（状态栏显示 `passthrough`）。

**怎么办。** 按 F12：键又归本机了，前缀键也一样。再按 F12 又交给那台机器。在这个窗口里按 `C-b d` 断开，窗口随之关闭。两台都要 0.58；对方版本旧时，窗口里会说明。

## 手机打不开页面

- 手机和电脑要在同一个网络里，或者都连着 Tailscale。`keepane web status` 能看到正在服务的地址和谁连着。
- Windows 第一次会问是否允许 keepane 访问网络：要勾上专用网络（Tailscale 就是专用网络）。没勾的网络会被阻止；按版本分文件夹安装的 keepane（Scoop 开了 `no_junction`）每次更新后都会再问一次。网页服务运行时 keepane 会读防火墙规则：如果它在这台机器连着的网络上被阻止，状态栏会提示，`keepane web status` 会给出解除的命令（要以管理员身份运行）。
- 每次启动 `keepane web`，二维码都会换新（除非加了 `--keep-key`）：要扫新的。
- 用的是普通 HTTP，在家里的网络没问题；在外面用，中间接一层 Tailscale 之类的私有网络，不要直接把端口开到公网上。

## 分享的链接显示 "this link has ended"

- 时间到了（默认 24 小时，或 `--for` 指定的时长），被取消了，或者是 `--once` 的分享已经完整下载过一次。`keepane share` 列出还在分享的。
- 分享只在 server 运行期间有效：`restart-server` 或重启电脑之后，要重新分享。
- 链接用的是手机页面的端口：`keepane web stop` 之后所有链接都不通；再运行 `keepane web` 就恢复（端口变了的话，用 `keepane share` 看现在的链接）。

## 任务跑完时通知我的手机，锁屏也要收到

手机页开着的时候会直接提醒你（横幅、响一声、安卓震动）。手机锁屏后浏览器会暂停页面，普通 HTTP 的页面也弹不了系统通知，所以锁屏也要收到的话，让 keepane 发到一个有 App 的服务上：

- **ntfy**（免费、开源，iOS 和安卓都有 App，也可以自己搭）：装好 App，订阅一个你自己起名的频道（ntfy.sh 上知道频道名的人都能看到内容：名字起得难猜一点，或者自己搭服务器），然后
  ```sh
  set -g done-webhook https://ntfy.sh/<你的频道>
  set -g done-webhook-format text
  ```
- **你已经在用的聊天工具**：飞书、企业微信、钉钉、Slack、Discord。在群里加一个"自定义机器人"（webhook），然后
  ```sh
  set -g done-webhook <机器人的地址>
  set -g done-webhook-format feishu    # 或 wecom、dingtalk、slack、discord
  ```
- **其他服务**：`pane-done` hook 会运行你指定的命令，这次完成的信息在 `KEEPANE_DONE_*` 环境变量里（见说明文档）。

哪些算"完成"由 `done-events` 决定（默认 `command agent wait`：跑满 `done-after` 秒（默认 30）的命令、agent 这一轮结束，以及 agent 在等你：要权限或提问题，需要先用 `keepane setup <agent> --install` 装好等待 hook），只对有名字或 `ai`/`shell` 模式的 pane 生效（`done-panes all` 是所有 pane）。想长期生效，把这几行写进配置文件。

## 飞书或钉钉机器人拒收 keepane 的消息

`show-messages` 里会看到 `done-webhook: refused (...)`，后面是对方的回复。取决于机器人的安全设置：

- **自定义关键词**：keepane 发到聊天工具的每条消息都以 `keepane` 开头，把 `keepane` 加为机器人的关键词即可。
- **签名校验**（飞书的"签名校验"、钉钉的"加签"）：把机器人显示的密钥填进 `set -g done-webhook-secret <密钥>`，keepane 会给每条消息签名。密钥不对，或者电脑时钟偏差超过一小时，飞书会回 `refused (19021)`。
- **IP 白名单**：电脑访问外网用的那个地址要在白名单里。

## 飞书：应用连不上，或者机器人不回话

运行 `keepane feishu` 看状态：

- **`off`**：`feishu-app-id` 或 `feishu-app-secret` 没设。两个都写进 `keepane.conf`：只用 `set -g` 设的，server 重启后就没了。
- **`Feishu refused (1000040346): app_id is invalid`**，或别的错误码：App ID 或 App Secret 不对，或者应用不是企业自建应用。Lark 的应用要加 `set -g feishu-domain lark`。
- **显示 `connected`，机器人不回话**：应用的事件没选"长连接"、没添加 `im.message.receive_v1`，或者改完没发布版本。飞书只在 keepane 连着的时候才让保存长连接设置。
- **机器人回复你的 open_id**：你还不在白名单里。在 keepane 外面的终端里运行它给的命令（`keepane feishu allow ou_...`）；在 pane 里运行会被拒绝。
- **状态栏提示 `events come encrypted`**：去应用的事件设置里清掉 Encrypt Key。
- **消息跑到另一台电脑上**：同一个应用有多个连接时，飞书把每个事件只发给其中一个。每台电脑用自己的应用。

## Windows：hook 里的 keepane 路径加了引号就报错

Windows 上 agent 可能用 PowerShell 执行 hook，在 PowerShell 里"带引号的路径后面跟参数"是语法错误。程序名不要加引号（`keepane pane-ready -q`，keepane 在 PATH 上），或者用调用运算符：`& "C:\路径\keepane.exe" pane-ready -q`。`keepane setup` 写的就是不带引号的写法。

## macOS：有些目录提示 "Operation not permitted"

**看到了什么。** 在"文稿"、"桌面"、"下载"这类受保护的目录里 `ls`，提示 `Operation not permitted`，有时是断开重连之后才出现。

**为什么。** macOS 的隐私保护（TCC）按终端程序决定它启动的程序能读哪些目录。keepane 的 server 和里面的每个 pane，用的都是启动它们的那个终端的权限。如果在 keepane 外面，iTerm2 或"终端"里同样的 `ls` 也失败，那就和 keepane 无关。

**怎么办。** 系统设置 → 隐私与安全性 → 完全磁盘访问权限（或"文件和文件夹"）：给你用的终端程序打开，然后完全退出再重新打开这个终端。改权限之前就启动的 keepane server 可能还是旧权限：`keepane kill-server`，在终端里重新启动，再用 `keepane resume` 把 session 恢复回来（恢复的是布局和目录，里面的程序会重新启动）。
