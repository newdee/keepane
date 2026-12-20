# keepane

[![CI](https://github.com/newdee/keepane/actions/workflows/ci.yml/badge.svg)](https://github.com/newdee/keepane/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/newdee/keepane)](https://github.com/newdee/keepane/releases)

[English](README.md) · **[功能一览 →](https://dfine.tech/keepane/)** · [常见问题](docs/FAQ.zh-CN.md) · [设计原则](docs/design/principles.md)

**面向 AI Agent 的终端工作空间。**

keepane 是一个终端多路复用器，给 AI Agent 和使用它们的人当工作空间。它提供三样东西：

- **工作空间**：持久化的 pane 和 session。关闭终端后程序继续运行，电脑重启后布局能恢复。
- **通信**：每个 pane 都有收件箱。pane、脚本和 Agent 之间互相传递任务，同一台电脑上可以，配过对的两台电脑之间也可以。
- **可观测**：每个 Agent 正在做什么、做过什么：状态、模型、费用、context，以及每一步的执行追踪。

keepane 管理工作空间和任务流转，不替 Agent 决定怎么思考、怎么执行，所以不绑定哪一家厂商、哪一个模型或哪一种 Agent Harness。常用的 tmux 按键、命令和配置文件可以继续使用。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-tour-light.gif">
    <img src="docs/img/keepane-tour.gif" width="900"
         alt="分五段的功能导览：名叫 lead、build、agent 的 pane，边框上写着各自的工作模式和收件箱；发给 build 的消息在那里作为命令执行，发给 agent 的消息在它的收件箱里等着。一个小的 MCP 客户端创建名叫 tests 的 pane 并给它发命令。dashboard 显示所有 pane、某个 pane 的事件和 agent 的收件箱。它的群聊页显示一个真实的频道：UnifyTerm 和 keepane 的两个 agent 在里面一起查一个 bug；你用 @ 点名一个成员，说了一句话。keepane web 打出二维码；手机上的列表显示所有 pane，在手机上输入的命令在电脑上的 build 里执行，群聊里是同一个频道。">
  </picture>
</p>

- 脱离后，pane 里的程序继续运行。重启电脑后用 `keepane resume` 恢复布局；误关的 pane 可在 10 秒内按 `C-b u` 找回。
- 给 pane 命名后，就能向它发消息。消息先进入收件箱，等 pane 准备好再投递：shell 回到提示符时执行命令，其他程序主动读取。
- 每条消息都有固定格式的信封，记录发送方、接收方和任务。事件日志保留 30 天；按 `C-b v` 可查看 pane、消息和任务。
- 人、脚本和 AI agent 使用同一套消息机制；agent 也可通过内置的 MCP 服务端操作。`keepane setup` 可以给 Claude Code、Codex、Gemini CLI、Cursor CLI、opencode、pi 配好 hook，每轮结束时把下一条消息交给它。
- 同一个局域网或 Tailscale 里的两台电脑，像 `ssh-copy-id` 那样配对一次，之后一台上的 pane 就能给另一台上的 pane 发消息、派命令（`keepane link`）。每台电脑自己决定共享哪些 session、窗口或 pane，或者把整台电脑都交给对方。
- 在手机上，通过 Wi-Fi 或 Tailscale，`keepane web` 可以查看所有窗口和 pane，每个是忙是闲、收件箱里排着什么；在手机上输入的命令在电脑上执行。
- 支持 tmux 风格的 `C-b` 前缀、分屏、copy mode、命令行、配置写法（`keepane import-config` 可以导入现成的 `.tmux.conf`）、格式串、hook 和插件。
- 内置 17 套主题，从纸上写字到 2008 年的网吧，手机网页跟着用同一套配色；网页自己另有 9 种样式（见[主题](#主题)）。

支持 Windows（ConPTY），pane 里可运行 PowerShell、WSL 和 cmd；也支持 Linux 和 macOS，pane 里可运行 bash 和 zsh。

## 在 pane 之间派活

每个 pane 都有收件箱，也可以设置名字。消息会排队等待，并按接收方的工作模式投递。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-messages-light.gif">
    <img src="docs/img/keepane-messages.gif" width="880"
         alt="发给名叫 builder 的 pane 的命令在那里执行，信封写在注释里；trace-message 显示已完成和输出；分面板的 dashboard 显示 pane、一个 agent 的收件箱和任务，把一条消息置顶，右边排好版显示它的记录">
  </picture>
</p>

```powershell
keepane rename-pane -t %3 builder          # 之后用 -t %builder 就能找到它
keepane set-work-mode -t %builder shell    # 它在提示符下执行收到的内容（在 keepane 外面运行；在 pane 里只能设它自己）
keepane send-message -t %builder -w 30 "cargo test"
#12 delivered to $1:@2.%3 (shell)
keepane trace-message 12 -w 600            # 等它做完：输出、成败
```

目标可以写成 `%7`（pane 编号）、`%builder`（名字），或 `$1:@2.%7`（session、窗口、pane；`whoami` 可查看）。完整地址同时限定了 pane 所在的位置；如果它被移到别的窗口，投递会失败。

pane 根据工作模式处理消息：

| 模式 | 什么时候算准备好 | 投递方式 |
|---|---|---|
| `normal`（默认） | 不自动接收 | 用 `read-message` 读取；窗口标记显示 `@` |
| `shell` | keepane 的提示符钩子检测到 shell 回到提示符 | 输入并执行命令 |
| `ai` | agent 的轮次结束 hook 调用 `pane-ready`，或它的会话记录显示这一轮已结束（Claude Code、Codex、pi） | 作为提示词粘贴进去，再单独按回车 |

状态栏会显示当前 pane 的模式（`ai`、`shell` 醒目标出，`normal` 用暗色），`C-b q` 也会在每个 pane 的序号下面写上它的名字和模式。自己配了 `status-right` 的话，用 `#{pane_work_mode}` 加上。

用户在 pane 中输入后，keepane 会把它视为被占用，直到收到下一次就绪信号，避免消息插入正在输入的内容。keepane 投递的命令运行期间如果有人按键，结束该命令的提示符也不会触发新消息；用户自己运行命令时提前输入的内容则无法由 keepane 阻止。

pane 当前的状态用一个词表示（`#{pane_state}`，dashboard 和手机页也显示）：`idle`（空闲，可以接收下一条消息）、`busy`（程序在干活）、`typing`（输入中：有按键但还没按回车，说明有人在输入，消息会等着）、`no-agent`（`ai` 模式的 pane 回到了 shell 提示符，agent 已经退出）、`unknown`（`shell` 模式的 pane 从没发出过提示符标记，例如 cmd）、`exited`（程序已退出）；`normal` 模式的 pane 既不算空闲也不算忙（`-`）。`#{pane_idle}` 在 `idle` 时为 1。

`ai` 模式下，如果 agent 已退出并重新出现 shell 提示符，消息不会投递。消息只在它等的那个模式下投递：发给 agent 的文本即使遇到模式切换，也不会作为 shell 命令执行（在 `normal` 和 `ai` 之间怎么跟着走，见本节后面 `set-work-mode` 那段之后）。

每条消息都带一个字段固定的信封头，写明来源和路由：

```text
[keepane id=12 task=12 from=$1:@1.%3 name=lead mode=ai to=$1:@2.%7 via=shell hop=0]
```

每个字段是 `名字=值`，用空格隔开；值里不会有空格，程序按空格切开就能读回。`set -g message-envelope json` 改成把同样的字段写成一行 JSON（`{"keepane":1,"id":12,…}`，0.17 之前的写法，shell 命令前也是）；事件日志一直用 JSON。

投给 shell 时，命令前放一个短信封头（编号和发件方：有名字用名字，否则用 pane，否则是 `user`），写成不执行任何东西、又会留在历史里的形式：PowerShell 里是注释（`<# keepane #12 from %lead #> cargo test`），bash 和 zsh 里是 `:` 的参数（`: 'keepane #12 from %lead'; cargo test`），fish 里是 `true` 的参数；其余字段用 `trace-message 12` 查看。多行内容会合为一条命令执行，对应一个结果（bash 和 zsh 里取最后一行的结果）。投给 agent 时，内容由信封头、正文和结束行 `[keepane end=12]` 组成，先粘贴进去；回车等粘贴稳定后单独发出（最早在粘贴后 300 ms，并且 150 ms 内没有新输出，最晚 2 秒）。这是因为 agent 的输入框可能吞掉紧跟在粘贴后面的回车（Codex 会这样）。回车后 2.5 秒内没有任何输出，就再发一次；仍然没有，就在 `show-messages` 里提示。这期间有人在 pane 里打字，回车就留给这个人。`task` 将派发、执行和回复关联起来；`hop` 记录消息转发次数，超过 `message-hop-limit`（默认 8）便拒收，避免 agent 循环回信。

发送方能选的字段按名字给：`--to`（目标 pane，简写 `-t`）、`--re 12`（回复第 12 条消息，不写 `--to` 就发给它的发送方；`-r` 回复本 pane 正在处理的那条）、`--task 12`（接着第 12 号任务）。其余由 keepane 填：谁发的（`from`、`name`、`mode`）、编号、hop 和 `via`。发送方改不了它们，所以信封头可信，hop 上限也照样管用：

```powershell
keepane send-message --to %builder "cargo test"
keepane send-message --re 12 "测试通过了"                # 发给第 12 条的发送方
keepane send-message --to %lead --task 12 "还有一件事"
keepane send-message --to %builder --in 30m "构建过了吗？"           # 到时间再发
```

`--in 30m`（或 `90s`、`2h`、`1d`）或 `--at 14:30`（下一个 14:30；也可以写 `--at "2026-11-23 09:00"`，按这台机器的时间）让消息到时间再发，比如 agent 给自己留一句"半小时后再看一眼"。它列在目标 pane 下面（`list-messages`），`drop-message 编号` 取消，`trace-message` 写着什么时候定的、什么时候发的。到时间才按地址找 pane（`%builder` 找那时叫 builder 的 pane）；找不到时，发送方的 pane 会收到"没发出去"的通知。定时消息重启后还在：keepane 没运行期间到了时间的，启动后立刻发出，并写明晚了多久。

在 pane 内运行 `set-work-mode`，只能修改当前 pane；从外部终端、快捷键或 `C-b :` 命令行运行时，可以修改任意 pane。这样，pane 内的程序不能直接把别的 pane 切成自动执行消息的 `shell` 模式。改名、管理收件箱和关闭 pane 不受这条限制；关闭操作可在 10 秒内用 `C-b u` 撤销。此规则用于减少误操作，并非针对同一用户进程的安全隔离。

消息在收件箱里等的是发出时 pane 所在的模式。pane 在 `normal` 和 `ai` 之间切换时，等人看的消息改为送给 agent，反过来也一样：agent 退出期间收到的消息，在 pane 切回 `ai` 后会送进去。和 `shell` 有关的不跟着改：给人或 agent 的文字不会被当成命令执行，命令也不会送给 agent。还在等别的模式的消息，状态栏会提示（`list-messages` 里标 `[sent for shell]`）。

### 群聊

一条消息只发给一个 pane。几个 agent 做同一件事时，可以在一个频道里说话：每个 agent 用一个称呼和角色加入，说自己要说的，想看时再读别人说了什么。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/chat-light.png">
    <img src="docs/img/chat.png" width="880"
         alt="dashboard 的群聊页：左边是频道 unifyterm-keepane，两个成员都在线；右边每个成员的话在自己颜色的气泡里，你说的靠右">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/phone-chat-zh-light.png">
    <img src="docs/img/phone-chat-zh.png" width="620"
         alt="手机上的同一个频道：最新的几句在彩色气泡里；旁边是在输入框里打了 @，上方列出可以点名的两个成员">
  </picture>
</p>

这是一个真实的频道：这次开发里，UnifyTerm 和 keepane 的两个 agent 在这里商量怎样让 UnifyTerm 的命令在 keepane 的 pane 里能用，你也在中途问了它们。

```powershell
keepane chat new review --topic "0.73 发布" --tag release --tag ci
keepane chat join review --as lead --role planner   # 在 lead 的 pane 里
keepane chat say review "@tester 跑一下回归测试"
keepane chat say review --file build.log "@tester 这是失败那次的日志"   # 文件随消息一起发
keepane chat read review --wait 60                  # 等到有新消息
keepane chat who review                             # 谁在、从哪来
keepane chat list --tag ci
```

`--file` 发送文件（一次最多 10 个，每个不超过 `chat-file-max-size`，默认 25M）：文件会复制到频道的文件夹里（`chat dir review` 打印这个位置）。这一行写出文件名和大小；读频道时、以及被 @ 的成员收到的消息里，都写着副本的位置，agent 可以直接打开。dashboard 在气泡里显示它；网页上点一下就能预览（图片、音频、视频、PDF、文本；按文件内容判断，不看扩展名；SVG 和网页文件按文本显示，不会被画出来或运行），在预览里保存；频道上方的 📎 按钮列出它的群文件，可以预览、保存、删除。发出的文件就是这个频道的群文件，一直保留到被删除（不跟 `chat-days` 清理）：`chat group-files review` 列出它们（新的在前），`chat group-file-rm review 文件名` 删除一个（只有发它的 pane 或你本人能删）。别的机器上的成员拿到的是文件的链接而不是路径：一个不限时的 `share`，`keepane share` 列表里标着是哪个群文件的，删掉文件时链接一起失效。目前只能发到本机的频道。

`chat say review --re 42 "这就去做"` 回复第 42 行（`chat read` 显示的行号），归到它的话题里：说那一行的成员、开这个话题的成员都会收到通知，消息里先引用那一行；`chat read review --thread 42` 读整个话题。回复的回复归到话题的第一行，所以一个话题就是一行加它的回复。dashboard 和网页在回复上方引用被回复的那一行；网页上每行下面有"回复"。

频道有一个永远不变的 id（UUID；`chat list` 显示末 8 位，写末尾 8 位或更多就能指它）、名字、topic（这个群聊关于什么）和 tags（分类，方便查找）。成员是谁、在哪（机器、`session:窗口.pane`、pane 编号和名字、agent、模型）由 keepane 盖章，记在成员上，也记在它说的每一句上：pane 只能以自己的身份加入和发言，自己能选的只有称呼和角色。你在所有 pane 之外（dashboard、自己的终端、`C-b :`）发言，身份是 `you@<机器名>`，不用加入。

说的话留在频道里，不进任何人的收件箱，所以频道里有 5 个 agent 时，不会每句都塞进每个 agent。用 `@称呼` 提到的成员另外立刻收到一条收件箱消息，写明频道和谁说的，下面附上它上次读完之后频道里说的话（最多 20 句，附上就算读过）；跳数限制照常计算。用 `--hear all` 加入的成员每句都收到：2 秒内的几句合成一条，等它收件箱里没有这个频道的消息时再送。`shell` 模式的 pane 不会收到（消息在那里会被当命令执行），发言者会收到说明。每个成员每分钟最多说 20 句。成员 `@you` 叫你时，像 agent 做完一样通知你：桌面通知（按钮跳到那个成员的 pane）和 `done-webhook`。

pane 关掉或服务重启后，成员还在频道里，只是变成离线（频道里会写一句）；@ 它不会推送。同名的 pane 回来时（恢复会话会恢复 pane 名），或者有 pane 用它的称呼加入时，它重新在线，接着从原来读到的地方读。成员主动离开（在它的 pane 里 `chat leave 频道`），或者被你移出（在所有 pane 之外 `chat leave 频道 称呼`），都会留在频道里，标成"已离开"：不算成员数，@ 它不推送，同名的 pane 回来也不自动接回；pane 重新加入（用这个称呼，或者同一个 pane 不给称呼）就回来了。离线或离开超过 `chat-days` 天的自动清掉。`chat who` 显示谁在线、离线、已离开。

频道保存在事件日志旁边的 `chat\<socket>\`，每个频道一天一个文件（保留 `chat-days` 天，默认 30），重启后频道、说过的话和你读到哪里都在；agent 重新加入。同样的命令也是 MCP 工具（`chat_list`、`chat_new`、`chat_join`、`chat_say`、`chat_read`、`chat_who`、`chat_group_files`）。dashboard 第 2 页显示群聊。只能在所有 pane 之外运行 `chat delete`，它把频道移到 `chat\deleted\`。设计稿：[docs/design/chat.md](docs/design/chat.md)。

频道只属于一台机器，配对过的机器（`keepane link`，见下文）上的 pane 可以加入它。在那样的 pane 里，频道前面写上机器：

```powershell
keepane chat list DFINE                      # 那台机器上你能看的频道
keepane chat join DFINE/#review --as blog    # 写 host:port 也行
keepane chat say DFINE/#review "文章发出去了"
keepane chat read DFINE/#review
```

本机 server 通过 link 去问那台机器。给了本机 `--full` 的机器能看、能加入、能在任何频道发言；其余的只能看、加入分享给它的频道（`keepane link share <host:port> #review`，`link unshare` 收回），不能发言。pane 的身份由它自己的机器盖章，频道那边再加上是哪台机器；被 `@` 点名时，消息进它在那台机器上的收件箱；它的机器每 30 秒报告一次"这个 pane 还在"，报告着就显示在线。那台机器上的人不用加入就能看、能以 `you@那台机器` 发言；改名、改 tags 只能在频道所在的机器上做。看板第 2 页在本机频道下面列出配对机器上你能看的频道，频道名后面写着是哪台机器的。

## dashboard

按 `C-b v`（弹窗）或运行 `keepane dashboard`（任意终端），像 lazygit 那样分面板显示。左边：`[1]` 所有 pane，按 session 分组（这里有别的机器的 session 时，先按机器分组：每台机器一行，写它的名字和地址，下面是它的 session），列出工作模式、空闲与否、收件箱、安静了多久、在跑的程序（跑 agent 的写 agent 的花费和上下文，标题里是总花费）。每列上方写着列名；颜色各表达一个意思（空闲绿、忙黄、有消息排队蓝、上下文越满越红）；窗口窄时，最不要紧的列先让位；`[2]` 所选 pane 的收件箱；`[3]` 任务。右边 `[4]` 是所选 pane：地址、目录、pid、跑了多久、它说自己在做什么，下面是它此刻的屏幕（带颜色）、回滚、事件、agent 的 trace、它所在目录的 git 情况（Git 标签页：分支和上游、改了哪些文件、最近的提交和分支；不在仓库里的目录，显示两层文件树），或光标所在的消息、任务：在 `[2]`、`[3]` 里移到哪一条，右边立刻排好版显示它（状态用颜色标出，谁发给谁，每一步的时间，然后是正文和执行输出；任务则把每条消息按时间连成一列）。Tab、`0 1 2 3 4`、`h`/`l` 换面板，`j`/`k` 在面板里移动，`g`/`G`（或 Home/End）跳到第一行 / 最后一行（右边是到顶 / 到底），`[`/`]` 切换右边的内容；`[4]` 里有光标，停在一行上，像 vim 一样移动（`h`/`l`、`w`/`b`、`^`/`$`），`v` 按字符选、`V` 按行选，`y` 复制选中的内容（没选就复制光标所在行）；鼠标可以点选和滚动；`?` 列出所有按键。窗口宽 150 列以上时，最左边多一列：上面是 `[0]` 所选 pane 的目录（选中的是别的机器的 pane 时，显示它在那台机器上的目录，在那台机器上读取；右边的文件预览、Events、Trace、Git 标签、`[2]` 收件箱（删除、移动、恢复也在那台机器上做）、`[3]` 它所在 session 的任务也一样，需要那台机器给了 `--full`；这类 pane 显示它在那台机器上的编号，模式、收件箱条数、状态都按那台机器说的显示；读不到时，面板里写明原因，不显示空白），下面每秒显示本机的状态：CPU（总占用、最近 24 秒的曲线、每个核）、内存、交换区、每秒磁盘和网络流量、温度、功率、电池、进程数，系统给得出哪些就显示哪些。在 `[0]` 里像 mini.files 那样走：`j`/`k` 移动，`h` 回上级目录，`l` 进入目录；光标所在的东西显示在右边（目录列出内容，文件显示带行号的文本，最多前 256 KiB；二进制文件只显示大小；这台机器上有 [UnifyTerm](https://github.com/newdee/unifyterm) 的 `ut` 时，图片（JPEG、GIF、WebP、BMP）用 `ut view` 画成彩色半格方块，Markdown 用 `ut md` 显示成带样式的文字；PNG 在能显示图片的终端里用 kitty 协议画出原图，见下文“pane 里的图片”），在文件上按 `l` 可以滚动它；`.` 显示或隐藏隐藏文件，`-` 回到 pane 的目录。换了所选 pane、或这个 pane 换了目录，`[0]` 跟着走。每个条目前面有表示类型的 emoji：📁 文件夹（内容正显示在右边的那个是 📂），🐍 Python，🦀 Rust，📄 不认识的文件；Git 标签页的文件树也一样（下面列出了内容的文件夹是 📂）；终端用的是 Nerd Font 时，`set -g dashboard-icons nerd` 换成 Nerd Font 的图标。窗口更窄时，按 `0` 让 `[0]` 临时占据左边那一栏。（0.60 及以前右边是 `[0]`，现在是 `[4]`。）

按 `>` 翻到下一页，`<` 翻回上一页（底栏写着 `page 2/3` 这样的页码，窗口窄得放不下所有按键时也保留它）。打开 dashboard 时，回到上次离开时的那一页和选中的那一行（pane 按编号、分享按序号记；server 记着，`board-pick`，重启 server 后从第 1 页开始）；记住的 pane 已经不在了，就选打开它的那个 pane。第 3 页：`[0]` 和系统信息不变，`[1]` 列出这台机器分享出去的东西（`keepane share`，见下文），每个标出 `active`、`missing`（文件暂时不在）、`stopped`、`expired` 或 `used`（一次性，已被下载），还有剩余时间和下载次数；`[2]` 是这些分享经历的事，最新的在前；`[4]` 是所选的那个，分两个页签（`[`/`]` 切换）：`Preview` 显示它的文件（图片放在每张图都一样大的框里，文本显示内容，文件夹列出内容），下面是它的状态和链接；`Details` 显示链接、谁打开过、经历的事、扫码用的二维码。在 `[0]` 按 `S` 分享光标所在的东西（选时长、是否一次性，要确认）；在 `[1]` 上 `x` 停止一个（`X` 全部）、`e` 延长（链接不变）、`r` 换新链接重新分享、`y` 复制链接、`a` 显示或隐藏已结束的。分享、停止、重新分享都要先确认。

第 2 页是群聊（见上文）：`[1]` 频道，写着成员数、你没读的条数、tags 和最后一句是多久以前，下面一行是那一句（`/` 按名字或 tag 筛选；下次打开 dashboard 时选中上次选的那个，网页宽屏时也一样；它记在服务端（`chat-pick`），所以在手机上选的，电脑上打开也是它）；`[2]` 所选频道的成员，每个用自己的颜色，写着角色、在哪、pane 忙不忙；`[4]` 频道里说的话，最新的在底部：每人说的话放在自己颜色的气泡里（同一频道最先加入的 6 个人颜色互不相同；同一人 5 分钟内连说的放在一个气泡里；你说的靠右；点名 `@you` 的气泡左边是粗线），每个 `@称呼` 用那个人的颜色，每到新的一天和你没读的开始处各有一条分隔线。`[2]` 里离线的成员是灰色的 `○`，写着 `offline` 和最后在哪。`[4]` 底部是输入行：在 `[1]`、`[2]` 或 `[4]` 上按 `s`（在 `[4]` 上也可以按 `i`）开始输入；打 `@` 时上方列出可以点名的成员（在线的在前），`↑`/`↓` 选，`Tab` 或 `Enter` 填入，列表关着时 `Enter` 发送。在 `[1]` 上 `s` 以你的身份发言，`n` 新建频道（先名字，后面是 topic），`t` 改 topic，`#` 改 tags（`+a -b`）；在 `[2]` 上 `o` 跳到成员的 pane，`s` 对它说话。显示着的频道里你没读的，算作读过。这一页的 `[0]` 是所选频道的群文件（`[0] Group files`），最新的在前：名字、大小、谁发的；光标所在的那个显示在 `[4]`（标题右边是它跟着发出的那一行的号和日期，如 `#9 2026-11-27`），和 `[0] Files` 显示文件一样（这台机器没有 `ut` 时，图片那里写一句装上 UnifyTerm 的 `ut view` 就能看）。别的机器的频道里的文件，先经它的链接下载（只走 http/https，最多 50 MiB，存到临时目录下）。`Enter`（或 `l`）进入 `[4]` 滚动它，`y` 复制路径（或链接），`d` 删除（先确认）。`set -g chat-layout im` 让 `[4]` 像聊天软件那样画（手机网页一直是这样）：名字和时间单独一行，话在下面的实心气泡里，你说的靠右。

也能直接操作。对 pane：`s` 发消息、`r` 改名、`m` 改工作模式、`R` 标记就绪（解卡）、`o` 跳过去（顺带关掉弹窗）、`x` 关掉。对收件箱：`d` 删除排队消息（`u` 撤销）、`K`/`J` 上下移、`t` 放到最前、Enter 进到右边滚动阅读。关 pane、删消息、把 pane 切到 `shell`（从此收到的文字会被当命令执行）这三样会先确认。设计见 [docs/design/dashboard.md](docs/design/dashboard.md)。 `L` 在底栏列出配对的机器，每台后面写着它在本机有什么（`has full`、`has all to see`、`has 2 shared`、`has nothing`）：`j`/`k` 选一台，`c` 连接、`x` 断开、`R` 收回它在本机的全部权限、`D` 删除配对（见下文 `keepane link`；`R` 和 `D` 会先问）。

### agent 用了多少、花了多少

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-agents-light.gif">
    <img src="docs/img/keepane-agents.gif" width="880"
         alt="三个 pane 里三个 agent 在干活，每块的边框上写着模型、已花费用和上下文占比；dashboard 把它们列在一起，标题里是总花费；keepane list-agents 给脚本打印同样的内容">
  </picture>
</p>

（录屏里的 agent 是替身，按 Claude Code 和 Codex 的格式写会话记录；keepane 读真的 agent 也是一样。）

keepane 认得 pane 里跑的 agent：Claude Code、Codex、pi 和 Cursor CLI（看程序名，或看 `node` 跑的是什么；Cursor 的 `agent` 只认 Cursor 自己目录里的那个）。keepane 不读 Cursor 的对话，所以 Cursor 只有 CPU、内存和它的 hook 报的模型。其余每个 agent 都会为它的工作目录写一份会话记录（`~/.claude/projects`、`~/.codex/sessions`、`~/.pi/agent/sessions`；也认 server 启动时的 `CLAUDE_CONFIG_DIR`、`CODEX_HOME`）。keepane 每 2 秒读一次，只读上次之后新写的部分，从中得到模型、用掉的 token、调用工具的次数、回复的次数、上下文占了多少；再从进程表读 agent 及其子进程的 CPU 和内存。Claude Code 的 subagent 算在它的 pane 上。Codex 的数字按 Codex 自己的算法：上下文占比扣掉任何会话开头都有的 12000 个 token（和它自己状态栏显示的一样）；它的服务商给出套餐限额时（`rate_limits`：5 小时窗口和每周窗口，各用了多少、何时重置），也一并读出。

花费：pi 自己记了花费，直接用。其余的按 [LiteLLM 的公开价目表](https://github.com/BerriAI/litellm/blob/main/model_prices_and_context_window.json) 给每个模型的 token（新输入、读缓存、写缓存、输出）分别计价；Codex 的累计数每次增加的部分记到当时的模型上，会话中途换了模型就分段计价。价目表用 `curl` 下载，一天一次（失败了 1 小时后再试），只在有 pane 跑 agent 时才下载，存在数据目录里。表上是各家的 API 标价：订阅（Claude Max、ChatGPT Pro）另有计费，所以这个数是“同样的活走 API 要花多少”。价目表里没有的模型不计价，这时花费后面带 `+`（`$2.10+`：至少这么多）。`set -g agent-cost off` 不下载，也不显示花费；环境变量 `KEEPANE_PRICE_LIST` 可以指定自己的价目表（LiteLLM 的格式）。

在哪里看：dashboard 的 pane 列表（`claude $2.10 34%`：花费、上下文），所选 pane 上方一行列出全部数字；手机网页上 agent pane 的卡片多一行；`keepane list-agents`（`-J` 输出 JSON，每个数都是数字，不知道的是 `null`）；还有格式变量 `agent` `agent_model` `agent_cost` `agent_tokens` `agent_context` `agent_cpu` `agent_mem` `agent_tools` `agent_turns` `agent_limit`（Codex 的限额用量，`34%/12%`），可以放进边框或状态栏：

```tmux
set -g pane-border-status top
set -g pane-border-format " #{pane_index} #{?agent,#{agent_model} #{agent_cost} ctx #{agent_context},#{pane_current_command}} "
```

### agent 正在一步步做什么

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/trace-light.png">
    <img src="docs/img/trace.png" width="880"
         alt="The dashboard's Trace tab: an agent's turn as a waterfall, each model call and tool a bar where it ran, coloured by kind, the failed test run red">
  </picture>
</p>

同样这些 transcript 也记下了 agent 每一步做了什么、什么时候做的：每一轮（从你的提问到它最后一次回复），以及这一轮里每次调用模型、每次运行工具的起止时间，和有没有失败。dashboard 右边切到 Trace 标签页（按 `T`，或用 `]` 切过去），会把所选 pane 的 agent 画成瀑布图，每 2 秒刷新：

```
claude  claude-opus-5-5  $2.50  41k tokens  model calls 3  tools 4  ✗ 1 failed
▸ add the share command                                            5.0s
▾ fix the test running  read 2 · run 1 · agent 1                  1m40s
  opus-5-5 1.2k tokens             10s  █████
  Read …\src\share.rs              10s       █████
  $ ✗ cargo test                   30s            ███████████████
  Task find it                     10s                           █████
    Glob **/*.rs                   1.0s                           █
  opus-5-5 thinking                40s                                ████▶
```

每种步骤一种颜色：模型品红，读取和搜索青色，改文件黄色，运行命令蓝色，子 agent 绿色，联网和浏览器亮青和亮蓝，skill 和记忆亮品红和亮黄，hook 暗色，其他工具不着色；失败的红色并标 `✗`，transcript 说了原因就写上（`denied`：你拒绝了；`hook: …`：被 hook 拦下）；还在进行的加粗，末尾有 `▶`。颜色说明列出模型和出现过的种类。模型调用显示是哪个模型（换了模型写成 `◆ opus-5-5 → fable-5-2`），命令跟在 `$` 后面按原样显示，文件显示路径末尾。同一种已结束的步骤连着 3 步以上（模型调用、子 agent、失败的、后台的除外）折成一行：显示最后一步，后面写 `+N`（一步接一步）或 `×N`（同时发出）。每一轮用你的提问命名；不是你提问开始的，用开始它的东西命名：后台任务完成（它的摘要）、`!` 命令、定时任务、别的会话发来的消息；旁边是这一轮各种步骤的次数（`read 12 · run 4 · net 1`）。Claude 子 agent 的步骤排在启动它的那次调用下面。最上面是 agent 在等你做什么（比如等你批准权限，来自 `keepane setup` 装的 hook），以及还在后台跑的任务，直到任务说它完成了、被 agent 停掉或 agent 重新启动；顶上的失败数只数最近一轮的，hook 的失败单独计。默认展开最新的一轮，之前的每轮只显示一行（按 `e` 全部展开）；一轮结束后，显示 agent 已经等你多久了。标签页停在底部，新的步骤来了也一直显示最新一步（`g` 到顶部，`G` 回到底部）。transcript 是一件事做完才写一行，所以模型调用要等回复写下来才显示；一轮还在进行、又没有工具在跑时，就是模型从上一步起一直在工作（`thinking`）。`keepane trace-pane -t <pane>` 把同样的内容打印成树，`-J` 输出 JSON（每一步的类型、名字、参数摘要、起止毫秒数、父步骤、失败原因、是否后台；以及在等你做什么）。

只读 keepane pane 里的 agent。但如果别处（另一个终端、编辑器）的 agent 同时在同一个目录里工作，它的记录写在同一个文件夹，会被算进这个 pane。

消息及 pane 状态变化会写入事件日志：`%LOCALAPPDATA%\keepane\events\<socket>\2026-09-26.jsonl`，保留 30 天（`event-log`、`event-log-days`、`event-log-max`）。`list-tasks`、`show-task`、`trace-message`、`list-events` 读的就是它。服务端停止时，未投递的消息会被丢弃，并留下日志记录。pane 名字和工作模式随 session 保存。设计细节见 [docs/design/mailbox.md](docs/design/mailbox.md)。

## 安装

keepane 的文件（日志、事件日志、会话存档、pane 历史）放在它的数据目录：Windows 上是 `%LOCALAPPDATA%\keepane`，Linux 上是 `~/.local/share/keepane`，macOS 上是 `~/Library/Application Support/keepane`。下文的路径按 Windows 写。

### Linux 和 macOS

用 [Homebrew](https://brew.sh) 安装（macOS 的 Apple 芯片和 Intel、Linux x86_64）：

```bash
brew install newdee/tap/keepane
```

也可以先加 tap、信任一次 keepane，之后用短名字安装（Homebrew 6 起只加载信任过的第三方 tap 里的 formula；`brew trust --formula` 只信任这一个，不是整个 tap）：

```bash
brew tap newdee/tap
brew trust --formula newdee/tap/keepane   # Homebrew 6 起需要
brew install keepane
```

以后用 `brew upgrade keepane` 升级。也可以从 [Releases](https://github.com/newdee/keepane/releases) 下载 `keepane-v<版本>-linux-x86_64.tar.gz`（静态编译，任何 x86_64 Linux 都能跑）、`keepane-v<版本>-macos-aarch64.tar.gz`（Apple 芯片）或 `keepane-v<版本>-macos-x86_64.tar.gz`（Intel），解压后把 `keepane` 放进 `PATH`：

```bash
tar xzf keepane-v<版本>-linux-x86_64.tar.gz
install keepane-v<版本>-linux-x86_64/keepane ~/.local/bin/
```

也可以从源码编译（见下）。server 监听的 socket 在 `$XDG_RUNTIME_DIR/keepane-<uid>/`（没有这个变量就用 `/tmp/keepane-<uid>/`），这个目录只有你自己能进。`keepane startup on` 让 server 在登录时启动（macOS 上是 launchd agent，Linux 上是 systemd 用户 unit，见下文）。`keepane update` 和 Windows Terminal 配置是 Windows 上的功能：在 Linux 和 macOS 上，升级按当初的安装方式来（`brew upgrade keepane`，或从 Releases 下载；`keepane update` 会告诉你用哪种）。

### Windows

需要 Windows 10 1809 或更新版本（支持 ConPTY），别的都不用装：C 运行库已经编进 keepane.exe，不需要 Visual C++ 运行库。从 [Releases](https://github.com/newdee/keepane/releases) 下载：

- `keepane-v<版本>-windows-x86_64.zip`：里面是一个目录 `keepane-v<版本>-windows-x86_64`，`keepane.exe` 在这个目录里。解压后将该目录加入 `PATH`。不需要管理员权限。
- `keepane-<版本>-windows-x86_64.msi`：安装到 `Program Files`，供所有用户使用，并加入系统 `PATH`；可在“应用和功能”中卸载。需要管理员权限（静默安装：`msiexec /i keepane-<版本>-windows-x86_64.msi /qn`）。
- `keepane-<版本>-windows-x86_64-user.msi`：只为当前用户安装，装到 `%LOCALAPPDATA%\Programs\keepane`，加入用户 `PATH`。安装和 `keepane update` 都不需要管理员权限，通过 SSH 也能装、能升级。

zip 和两个 MSI 里，`keepane.exe` 旁边还有 `conpty.dll` 和 `OpenConsole.exe`：微软的控制台宿主（MIT 许可，原文在 `ConPTY-LICENSE`），比 Windows 自带的新，每个 pane 都在它里面运行。Windows 自带的会把不认识的序列丢掉，kitty 图片也在其中（见"pane 里的图片"）。三个文件要放在一起；只有 `keepane.exe` 也能运行，那时用的是 Windows 自带的。

Scoop 可直接使用仓库中的清单安装 zip，无需管理员权限：

```powershell
scoop install https://raw.githubusercontent.com/newdee/keepane/master/packaging/scoop/keepane.json
```

通过 SSH 使用时，Windows 11 不允许 SSH 会话穿过普通用户创建的 junction，而 Scoop 的 `current` 目录正是一个 junction，shim 会报"无法遍历该路径，因为它包含不受信任的装入点"。让 Scoop 的 shim 直接指向版本目录：

```powershell
scoop config no_junction true
scoop reset keepane
```

Scoop 只在一个应用的程序都没在运行时才更新它（否则提示"Running process detected, skip updating."）。从 1.20.0 起，Scoop 安装的 server 从 `%LOCALAPPDATA%\keepane\server` 里它自己的副本运行，不在 Scoop 的目录里：Windows 防火墙按程序文件的路径认程序，所以只对这个副本问一次，不再每次更新后都问。终端里 attach 着的 keepane 仍从 Scoop 的目录运行，所以有它在时，直接 `scoop update keepane` 什么也不会变。`keepane update` 会为它让路：一个放在 Scoop 目录外的 keepane 副本保存会话、停掉 server（pane 里的程序会重新启动，和 `restart-server` 一样），运行 Scoop，再带着这些会话启动 server；做了什么写在 `server.log` 旁边的 `update.log` 里。

通过 SSH 时，按机器安装的 MSI 需要在桌面上确认权限，没人能点；`keepane update` 遇到这种情况会直接说明，请改用按用户安装的 MSI、zip 或 Scoop。

WinGet 的清单（装 MSI）在 `packaging/winget/`，`winget validate` 通过；合进 winget-pkgs 之后 `winget install newdee.keepane` 就行，在那之前可以在克隆里 `winget install --manifest packaging/winget/manifests/n/newdee/keepane/<版本>`。细节见 `packaging/README.md`。

### 从源码编译

从源码编译需要 Rust 1.88 或更新版本：

```bash
cargo install --git https://github.com/newdee/keepane --locked   # 直接装最新的 master
cargo install --path .                                         # 本地克隆
```

构建 Windows 的 MSI 时，如果本机没有 WiX，脚本会临时下载：

```powershell
cargo build --release
pwsh -File installer/build-msi.ps1        # 产物在 target\keepane-<版本>-windows-x86_64.msi
```

## 日常用法

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-demo-light.gif">
    <img src="docs/img/keepane-demo.gif" width="880"
         alt="把一个 shell 切成几块、用 set sync 一次输入到所有 pane、用 h/j/k/l 移动、全屏、pane 菜单、给所有 pane 设变量并用 C-b e 查看、窗口选择器、脱离后再接回来">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-alerts-light.gif">
    <img src="docs/img/keepane-alerts.gif" width="880"
         alt="部署在没人看的窗口里跑完，状态栏出现 # 标记，prefix M-n 跳过去，失败的命令把 pane 和退出码留在原地，弹窗里显示窗口列表">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-chart-light.gif">
    <img src="docs/img/keepane-chart.gif" width="880"
         alt="C-b w 打开结构图：最上面是 keepane，下面依次是 session、窗口和 pane，每个都是空心框；h j k l 移动，a 一次展开全部，v 切到树状视图和纯文字列表">
  </picture>
</p>

Windows 上，keepane 以 Windows 原生的 win32-input-mode 转发键盘事件，支持 PSReadLine 组合键、`Ctrl+Space`、`Shift+Enter`、带修饰键的方向键、中文输入法，以及 WSL 中的 vim 和 htop。可在 Windows Terminal、传统控制台、VS Code 终端和其他 Windows 控制台宿主中运行。Linux 和 macOS 上，它读取终端发来的按键序列（带修饰键的 xterm 按键、括号粘贴、SGR 鼠标），再像终端一样转给程序，所以任何兼容 xterm 的终端和 SSH 里都能用。打进另一台机器的 pane 的按键，按那台机器的程序读得懂的方式送过去：发给 Windows 的用 win32-input-mode，发给 macOS 和 Linux 的用 xterm 按键。

```bash
keepane                      # 回到上次所在的 session；没有在跑的就恢复存档；都没有才新开
keepane new                  # 总是新开一个 session
keepane new -s work          # 起个名字
keepane new -d -s bg htop    # 后台开一个跑 htop 的 session
keepane ls                   # 看看有哪些 session
keepane attach -t work       # 接回去（换一个终端窗口也行）
keepane send-keys -t work "git status" Enter
keepane capture-pane -p -t work   # 把 pane 上的文字打印出来（-S -200 连带回滚）
keepane kill-server
```

和 tmux 一样，命令名可以使用无歧义的前缀：`keepane att`、`keepane lsp`、`keepane splitw -h`。`keepane kill` 会被拒绝，因为有四个命令以它开头。`keepane list-commands` 列出全部；和 tmux 的逐条对照在 [docs/tmux-parity.md](docs/tmux-parity.md)，命令和按键都有。

批量创建 pane：`keepane split-window -N 3` 会再开三个并把窗口平铺（加 `-d` 焦点留在原处）。窗口太小放不下时，放得下的那些会留着，并告诉你开了几个。

进入 session 后，先按前缀键 `Ctrl+b`，再按下表中的键：

| 按键 | 作用 |
| --- | --- |
| `c` / `n` / `p` / `Tab` / `0-9` | 新窗口 / 下一个 / 上一个 / 刚才那个 / 按编号跳（超过 9 个窗口用 `'` 输入编号） |
| `,` / `&` | 重命名 / 关掉当前窗口 |
| `%` / `"` | 左右分 / 上下分 |
| `h` `j` `k` `l`（或方向键）/ `o` / `;` | 在 pane 之间移动（vim 键位）/ 下一个 pane / 刚才那个 pane |
| `H` `J` `K` `L`、`Alt`+方向键 / `Ctrl`+方向键 | 调整当前 pane 大小，每次 5 格 / 1 格 |
| `Shift`+方向键 | 窗口比这个终端大时（`window-size` 听了别的客户端），平移自己的视口，每次 5 行 / 10 列；敲键时视口自动跟着光标（往下跟时，只要光标看得见就一直到窗口底部，所以光标下面的几行，比如 Agent 输入框下面的状态栏，不会被截掉） |
| 移动、改大小、`n` / `p`、`{` / `}` 都能连按 | 按一次前缀之后半秒内（`repeat-time`）接着按同一个键就行，不用再按前缀 |
| `z` | 当前 pane 放大到整个窗口，再按一次还原；放大时切到同窗口的别的 pane（`h` `j` `k` `l`、`q` 加数字、`;`），放大会跟过去，直到再按 `z`（`set -g keep-zoom off` 则切换即还原，和 tmux 一样） |
| `x` | 关掉当前 pane |
| `u` | 把 10 秒内关掉的 pane 或窗口放回原处（`undo-kill`） |
| `C-t` | 在每条命令那一行的末尾显示开始时间、耗时和成败（`pane-timestamps`） |
| `/` | 按 pane 和日期翻看输出过的历史（`choose-history`） |
| `y` | 把上一条命令的输出（不含提示符和命令本身）复制到粘贴缓冲区和剪贴板（`copy-output`） |
| `Y` | 从所有 pane 跑过的命令里挑一条（最新的在前）：跳过去、复制它的输出、再跑一次（`choose-marks`） |
| `@` | 挑一台 `ssh` 去过的机器：跳到连着它的 pane，或在新窗口、分屏里连接（`choose-ssh`，见 SSH 机器） |
| `F` | 给屏幕上的路径、网址和 git hash 都标上字母；按字母复制，按大写字母打开（`hints`，见下文） |
| `e` | 用彩色显示每个 pane 拿到的环境变量：`set-environment` 设的，和 keepane 自己设的（`show-environment`，见"环境变量"） |
| `{` / `}` | 和前一个 / 后一个 pane 交换位置 |
| `q` | 每块显示自己的编号（下面显示名字和工作模式，如 `%名字 · ai`），按数字立刻跳过去（超过 9 个时，紧接着再按一位就接着跳：`1` `2` 是第 12 块） |
| `Space` / `M-1`…`M-5` / `E` | 轮换布局 / 直接选一种（左右平分、上下平分、主窗在上、主窗在左、平铺）/ 把旁边这一排 pane 拉成等宽等高 |
| `C-o` / `M-o` | 让所有 pane 在布局里轮转一格 |
| `!` | 把当前 pane 拆成一个独立窗口 |
| `m` / `M` | 标记这个 pane / 取消标记（`join-pane` 默认搬走被标记的那个） |
| `T` / `f` | 给这个 pane 起名 / 按名字或标题找窗口 |
| `#` / `-` / `=` | 列出粘贴缓冲区 / 删掉最新的 / 挑一个粘贴 |
| `t` / `~` / `r` | 时钟，下面写着日期（和 UTC 时间）、其他地方的时间（`clock-mode-zones`）、等你处理的事（agent、窗口，见下文）、这个 pane（程序、目录、分支、跑了多久、安静了多久）、它的上一条命令（花了多久、结果；目录或命令太长时用 `…` 缩短，保证后面的内容显示完整）、它的 agent（模型、花费、上下文）和这台机器，放得下时再显示当月月历并标出今天（`clock-mode-info off` 只显示时间；`clock-mode-style 12`、`clock-mode-colour`）；再往下是随机器负载变化的动画（见下文）；按 `p` 显示手机网页的二维码，按 `q` 退出 / 最近的提示消息 / 重画 |
| `S` | 开关 `synchronize-panes`：敲的东西同时进这个窗口的所有 pane，状态栏会多个 `S` |
| `[` / `PgUp` | copy mode（下面单独说） |
| `]` | 粘贴剪贴板 |
| `:` | 命令行（`:split-window -h -c C:\src`、`:set mouse off` 之类；Tab 补命令名、flag、`-t` 后的目标和选项名；↑ / ↓ 或 `C-p` / `C-n` 翻出之前在这里执行过的命令，保留最近 100 条，server 停止后清空；`show-prompt-history` 列出它们，`clear-prompt-history` 清空它们） |
| `C-s` / `C-r` | 保存所有 session（各存各的文件）/ 恢复保存过的 session |
| `d` | 脱离 |
| `?` | 列出所有按键。这类输出（还有 `:show-messages`、`:show-prompt-history`）比窗口长时，和 tmux 的 view mode 一样先显示末尾，可以滚动：↑ ↓ 或 `j` `k`、PgUp PgDn、`g` `G`、鼠标滚轮；`/` `?` 在里面搜索（找到的词反色显示），`n` `N` 接着找；按其他键关闭 |
| （停一下） | 按了前缀，半秒内没按下一个键，就弹出按键提示面板，按组列出每个键做什么（pane、窗口、session、工具，以及你自己绑定的键）；接着按的键照常生效（`prefix-hint`、`prefix-hint-delay`） |
| `s` / `w` | 挑一个 session / 窗口，`w` 一直展开到每个 pane。默认是结构图：第一排居中是 `keepane`，第二排是所有 session，第三排是当前所在 session 的窗口，第四排是那个窗口的 pane，每排横向铺开（一排比屏幕宽时左右滚动，两端显示 `‹` `›`；整张图比屏幕高时上下滚动，让选中的那一排留在屏幕里），每个节点是一个空心框，框按类型着色（session 蓝、窗口紫、pane 绿；名字用正文色，其余淡色），选中的那个是实心的：用高亮（`mode-style`）填满，边框用主题的强调色（`pane-border-active-style`），框的上边写着它是什么（`host`、`session`、`window`、`pane`）；`h` `l` 或 ← → 在同一排移动，下面几排跟着变，`k` 或 ↑ 到父节点，`j` 或 ↓ 到当前窗口或活动 pane。`a` 一次展开所有节点，每个父节点在自己的子节点上方；放不下时框先变窄，再变成每个节点一行字，再只剩编号，还是太宽就左右滚动，跟着选中的节点（再按 `a` 回到只展开选中分支）。和别的机器配对过（`keepane link`，见下文）时，`keepane` 下面多一排机器，本机在最前，别的机器的框上面是机器名（对方报过名字以后），下面是地址。每个 session 只列在它所属的机器下面：本机的框下面只有本机的 session。给了本机 `--full` 的机器，下面是它的 session、窗口和 pane，按 Enter 就进去操作；只共享了一部分的机器（`link share`，见下文），下面是它共享的部分（chart 开着时每 5 秒问一次；对方不回答时显示 `offline`），在它的 pane 上按 Enter 开一个窗口实时看它（`keepane link watch`，见下文）。光标在某台机器的框上时，按键行先写它在本机有什么（`has full`、`has all to see`、`has 2 shared`、`has nothing`）；`c` 连接，`x` 断开（本机不再问它，框里写 `disconnected`），`R` 收回它在本机的全部权限，`D` 删除配对（这两个先问一句）。对别的机器的 session、窗口、pane 按 `x` 或 `D`，会先问一句，并写明是在哪台机器上关。`s` 把本机的 session、窗口或 pane 共享给配过对的机器（配了几台时弹菜单选），再按一次收回；共享的标上 `shared`。`v` 切到方块树（一行一个，↑ ↓ 跳到父节点、第一个子节点，← → 在同一层移动，`-` / `+` 折叠、展开 session 或窗口），再按切到纯文字列表（`j` `k` 或方向键上下，`-` / `+` 或左右方向键折叠），再按回到结构图。树和列表里 `j` `k` 逐行移动；三种都是`g` `G` 到头到尾，数字直接跳（能选的行都有编号，超过 9 连按两位，`1` `2` 是第 12 行），`Enter` 跳过去，`q` 取消；`f` 输入子串过滤（边打边筛，`Enter` 留下，`Esc` 还原），`t` 给当前行打标记（`T` 清掉），`x` 杀掉标记的行（没标记就是当前行）；`D`（或 Delete 键）杀掉的同时删掉 session 的保存文件，`resume` 不会再带回来。对 session 按这两个键都会先问一句 (y/n)。`set -g choose-tree-style tree`（或 `list`）改成默认打开方块树（或列表） |
| `(` / `)` | 切到上一个 / 下一个 session |
| `D` | 列出连着的客户端，挑一个踢下线 |
| `>` / `<` | pane 菜单 / 窗口菜单（括号里的字母直接执行，`Enter` 执行选中那条） |
| `M-n` / `M-p` | 跳到下一个 / 上一个有提醒的窗口（见 `monitor-activity`） |

pane 里再跑一个 keepane（比如 ssh 到服务器上跑的）时，它的前缀也是 `C-b`，而外面这个 keepane 先收到。`C-b C-b` 把一个 `C-b` 发进去，所以 `C-b C-b c` 是在服务器上开新窗口。要在里面连续操作，按 `F12`：这个 pane 收到所有键，前缀和 `bind -n` 绑的键也给它，状态栏显示 `passthrough`。再按 `F12` 把前缀收回来。这个开关属于这个 pane：别的 pane 照常用前缀，鼠标点别的 pane 也照常。脚本里用 `passthrough [-t pane] [on|off]`；想换键就 `bind -n <键> passthrough`（只有绑到它的键不会被放过去）。

开着中文、日文、韩文输入法时，按出来的全角字符（`[` 出来 `【`，`:` 出来 `：`，`y` 出来 `ｙ`）照样当作那个键：前缀之后、copy mode、选择列表和菜单、y/n 确认、dashboard 里都是。打进 pane 的字，以及提示框里输入的文字（比如窗口名）保持原样；如果你把全角字符本身绑成了键，就按你的绑定来。

pane 放大、还原及焦点切换带有动画，默认持续 160 毫秒。程序仅按动画结束后的尺寸调整，不必等待动画完成。在列表里（prefix w、菜单、dashboard 的各个面板），选中条移到的那一行立即选中，离开的那一行在同样的时长里保留高亮，从右端往回收，让眼睛看到选中条从哪里来。用 `set -g animation off` 关闭这两种动画，或通过 `animation-time` 调整时长（毫秒）。

时钟（prefix t）下方剩余的行里有一段随机器负载和 keepane 自身活动变化的动画（`clock-mode-animation`）：

- `pulse`：监护仪。心跳频率随 CPU 变化，核心空闲时每分钟 60 下，全部满载时 150 下；keepane 每送达 1 条消息，心脏提前跳 1 下（最多积攒 4 下）。网络波形的高度随流量变化；磁盘波形像呼吸，磁盘越忙，呼吸越快越深；系统波形随上下文切换变快，随中断变高。每条波形旁边写着对应数字（`♥ 92  CPU 35% 67W  61°C  ✉ 2`、`NET ↓1.2M ↑80K  3.1k pkt/s`、`DISK r12M w0`、`SYS 48k/s  312 proc 4.3k thr`）。`67W` 是 CPU 封装功耗；`PWR 20W` 是机器用电池运行时电池的输出功率；`✉ 2` 是这次打开时钟以来送达的消息数。
- `matrix`：字符雨。CPU 越忙下落越快，内存占用越高下落的列越多，有网络流量时出现青色的列，磁盘越忙字符闪烁越快，中断越多散落的品红色字符越多；每送达 1 条消息，落下 1 列以 `✉` 开头的白色字符。
- `bars`：均衡器。每个核心一根柱，然后是内存、磁盘（读、写）、网络（收、发）、温度，以及窗口里每个 pane 各一根的输出量柱；放得下时再加上消息（来一条打满，然后回落）、CPU 功耗、电池功耗、交换区，以及上下文切换和中断。每组下面有标签，峰值标记缓慢下落。
- `fire`：火焰。每个核心一簇火苗，核心越忙火苗越高；CPU 越热，火尖从黄色变为亮黄色再变为白色；中断越多火星越多；每送达 1 条消息，有 1 个 `✉` 从火里升起。
- `starfield`：星空穿梭。进程越多星星越多；网络流量越大飞得越快（高速时拖出光线）；每送达 1 条消息，飞过 1 颗以 `✉` 为头的彗星。
- `sharks`：俯视的海。窗口里每个 pane 一群鱼（最多 6 群），pane 输出越多游得越快，上下文切换越多转向越多；一条鲨鱼在追鱼，CPU 越忙饿得越快，内存占用越高鲨鱼越长；网络流量越大，水流把鱼和鲨鱼推得越远；磁盘越忙水面闪光越多；每送达 1 条消息，水面荡开 1 圈波纹，中间是 `✉`，鲨鱼冲过去。
- `bonsai`：盆景。树在一天里长大（午夜后是小树苗，早上长出大半，晚上长全）；窗口里每个 pane 一根主枝（最多 6 根），叶子一直轻轻晃动（上下文切换越多晃得越快），pane 输出越多那根枝的叶子抖得越厉害；内存占用越高叶子越多，网络流量越大叶子被风吹得越斜；不时有叶子飘落，磁盘越忙落叶越多；每送达 1 条消息，有 1 个 `✉` 从叶子上飘落。
- `sea`：月光下的海。月亮随时间划过天空（18:00 从左边升起，午夜最高，06:00 在右边落下；白天颜色变淡）；夜里有星星，内存占用越高星星越多，上下文切换越多闪得越快；CPU 越忙浪越大、越快；网络流量越大，水面上的月光越闪；窗口里每个 pane 一条船，pane 输出越多船开得越快；每送达 1 条消息，有 1 个 `✉` 漂向岸边。
- `cat`：睡着的猫。CPU 越忙呼吸越快，每呼吸一次飘起 1 个 `z`；网络流量越大尾巴摆得越多，磁盘越忙耳朵抖得越多；一个毛线球滚过，窗口里的 pane 输出越多滚得越快；每送达 1 条消息，有 1 个 `✉` 落在猫旁边，猫醒来 3 秒。
- `dino`：小恐龙跑过沙漠。CPU 越忙跑得越快（右上角的分数就是跑过的距离），遇到仙人掌就跳过去；窗口里 pane 越多仙人掌越多；网络流量越大云飘得越快；每送达 1 条消息，有 1 个 `✉` 落到它头上，它开心地冒出一颗心。
- `penguins`：冰面上的企鹅，远处是海。窗口里每个 pane 一只企鹅，在自己那段冰面上摇摇摆摆地来回走，pane 输出多时趴下来滑；CPU 越忙海浪越快，网络流量越大雪越大，内存占用越高极光越亮；每送达 1 条消息，有 1 条鱼从海里跃上冰面，上面带着 `✉`。
- `synthwave`：霓虹网格向你奔来，CPU 越忙越快；地平线上是落下的条纹太阳（pane 输出越多条纹滑得越快），两边的山随内存占用变高，星星随网络流量闪烁；每送达 1 条消息，有 1 颗以 `✉` 为头的流星划过天空。
- `fireworks`：夜晚的城市上空放烟花。窗口里的 pane 输出越多升起的烟花越多，炸开成一圈圈下落、渐暗的火花，CPU 越忙炸得越大；内存占用越高城里亮着的窗户越多；每送达 1 条消息，升起 1 枚两倍大的烟花，炸开的地方显示 `✉`。
- `owl`：夜里，树枝上每个 pane 一只猫头鹰，CPU 越忙眨眼越快；输出最多的那个 pane 的猫头鹰会叫（`♪`），其他猫头鹰转头看它；萤火虫在周围飘，网络流量越大星星闪得越多；每送达 1 条消息，有 1 只鸽子带着 `✉` 飞过。
- `bees`：草地上每个 pane 一朵花，pane 有输出时花开；蜜蜂在花之间飞，CPU 越忙蜜蜂越多、飞得越快；右边的蜂蜜罐随内存占用变满；每送达 1 条消息，有 1 只蜜蜂带着 `✉` 飞向蜜罐。
- `train`：铁轨上的火车，每个 pane 一节车厢，pane 有输出时车窗亮起；网络流量越大开得越快，CPU 越忙烟越多；每送达 1 条消息，轨道旁的信号旗升起，旁边是 `✉`。

时钟下方信息行的最后一行是 keepane 自己的情况：会话数、pane 数，以及启动以来送达的消息数。

`pulse`、`matrix`、`starfield` 的颜色，以及鲨鱼的眼睛和盆景的叶子，随 CPU 温度从绿色变为黄色再变为红色，读不到温度时随 CPU 负载变化；`bars` 的柱子下段绿色、中段黄色、顶段红色。`random`（默认）每次在 pane 上打开时钟时从 16 种里随机选 1 种，不会和这个 pane 上一次的相同；元旦和春节（内置到 2034 年的日期）固定选 `fireworks`；12 月在选中的动画上飘雪，雪只落在动画没画东西的格子里；`cycle` 轮流使用；写名字就固定用那一种；`off` 或 `animation off` 时钟就不动。`aquarium`、`life`、`donut`、`weather`、`hourglass`、`orbits`、`radar` 在 0.46 去掉了；从 0.77 起，配置里还写着它们的会和别的错名字一样报错。时钟显示时按 `/` 换下一种、按 `?` 换上一种，动画名在右上角显示 1 秒；只管这一次显示，不改选项（`clock-mode-animation off` 时按 `/` 会开始动画，`animation off` 时不会）。时钟只在按 `q` 时退出（tmux 是按任意键退出）；时钟显示时前缀键照常可用。动画只用主题的 16 种颜色（`pane-colours`；主题没设时用终端自己的颜色），所以每个主题有各自的配色。只在时钟显示时读取机器数据，每秒读 2 次。系统给不出的数字就不显示，不会编造：macOS 没有中断和功耗数字，上下文切换和线程数只算你能查看的进程，不是整个系统的；温度只来自真实的 CPU 传感器（Linux：thermal zone 和 hwmon；Windows：运行中的 LibreHardwareMonitor 或 OpenHardwareMonitor，因为 Windows 自带的 ACPI thermal zone 在很多机器上是个固定值；macOS：没有）。CPU 功耗来自 CPU 自带的功耗计（RAPL）：Windows 上有这个功耗计的 CPU 任何用户都能读；Linux 大多数系统只允许 root 读（`/sys/class/powercap`），所以只在能读时显示。

日期（和其他地方的时间）下面紧接着用黄色写一行“等你处理”，覆盖所有 session：先列等你的 agent（它的权限 hook 运行了 `pane-wait`，显示为 `work:1.0 claude waits`，它继续往下做后消失），再列状态栏上带标记的窗口（各 session 的当前窗口不会有标记）：`bell`、`message`、`activity`、`silence`。没有要处理的就不显示这一行。

手机网页开着时（`keepane web`），时钟最后一行会写 `p: phone page`：按 `p` 在时钟上显示网页的二维码，不管什么主题都是黑底白码，显示 1 分钟或到按下别的键为止。二维码里带着网页的 key，所以不会一直留在没人看的屏幕上。网页没开时，按 `p` 会提示怎么打开。

`clock-mode-look` 让任何一种动画改用一套字符来画：`dots`（`·` `•` `●`）、`blocks`（`░` `▒` `▓` `█`）、`binary`（`1` `0`）、`ascii`（`.` `:` `-` `=` `+` `*` `#` `%` `@`）、`lines`（`-` `=` `≡`）或 `dither`（`▀` `▄` `█`：按 4×4 有序抖动决定每个格子的上半格、下半格亮不亮，深浅变成半格组成的图案）。每个格子换成墨量最接近的字符；墨量看原来的字符占了格子多少、颜色有多亮。颜色不变，数字、名字和消息的 `✉` 也不变。`plain`（默认）用动画自己的字符。

`clock-mode-face` 换一种方式画时间本身：`blocks`（默认）用实心方块；`smooth` 用圆角数字；`segments` 是七段数码管，没亮的段显示成灰色；`analog` 是带时针、分针、秒针的表盘（占 18 列 9 行，放不下时改用 `blocks`）。`animation on` 时，整分钟变化的那一位数字会向上滚动到新数字。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-clock-light.gif">
    <img src="docs/img/keepane-clock.gif" width="880"
         alt="一个正在编译的 pane 上打开七次时钟：心跳随 CPU 加快、放慢的监护仪，字符雨，每个核心、内存、磁盘、网络和 pane 输出的柱状图，月光下的海（随后改用 dots 字符），以及被消息叫醒的睡猫，奔跑的小恐龙和落日下的霓虹网格">
  </picture>
</p>

<p align="center">
  <img src="docs/img/clock-pulse.png" width="436" alt="监护仪：心跳、网络、磁盘、系统各一条波形，旁边写着对应数字">
  <img src="docs/img/clock-bars.png" width="436" alt="柱状图：每个核心、内存、磁盘、网络、温度和每个 pane 的输出各一组，带标签">
</p>

copy mode 的常用操作：

- 移动：`h` `j` `k` `l` 或方向键；`w` `b` `e` 按词移动；`0` `^` `$`、`H` `M` `L`、`{` `}`、`g` `G` 跳转；`[` `]` 跳到上一条 / 下一条命令输入的位置。`0` 和 `$` 跳到这一行的开头和结尾；一行太长折成几行显示时，也跳到整行的开头和结尾。`$` 停在最后一个字符上，不停在后面的空白处。`f` 加一个字符，跳到本行下一个该字符；`F` 往回找；`t` `T` 停在它旁边一格；`;` 按同一方向再跳一次，`,` 按反方向。
- 翻页：`PageUp` / `PageDown` 或 `C-b` / `C-f`；`C-u` / `C-d` 翻半页。由于 `C-b` 也是前缀键，在 copy mode 中按 `C-b C-b` 可上翻一页。数字可指定重复次数，例如 `3j`。
- 选择与复制：`Space` 或 `v` 开始选择，`V` 按整行选择（再按 `V` 取消），`C-v` 切换矩形选择，`Enter` 或 `y` 复制到粘贴缓冲区和 Windows 剪贴板。
- 搜索：`/` 开始搜索、`?` 反向搜索，`n` / `N` 跳到下一个结果；在 `/` 提示符里按 ↑ / ↓ 翻出之前搜过的词，保留最近 100 条；`q` 退出。

脚本可用 `send-keys -X <命令名>` 执行对应操作，命令名与 tmux 相同。

鼠标可用于选择 pane、拖动边框调整大小，以及点击状态栏切换窗口。滚轮在普通界面上会进 copy mode 往回翻，在全屏程序里变成方向键，程序自己要鼠标事件的话就原样转过去；脚本里用 `send-keys WheelUp`（或 `WheelDown`）给程序发同样的滚轮输入（普通界面上什么也不发，那里滚轮翻的是 keepane 自己的历史）。拖选一段文字，松手就复制到 Windows 剪贴板了（在哪里松手都算）；右键把剪贴板贴进 pane，和终端本身的右键一样。设 `set -g copy-on-release off` 后，松手不复制、选区保留，由你手动复制：右键、回车或 `y` 复制；Shift+点击（或复制模式的方向键）把选区延长，长内容可以分几次划完；Esc 放弃。没有选区时右键照旧粘贴。拖到 pane 的最上一行或最下一行（或更外面），pane 会一直滚动，所以能选中超过一屏的内容。选区按列复制：两列宽的汉字整个复制。

`C-b F`（`hints`）给屏幕上各个 pane 里的路径、网址和 git hash 都标上一两个字母：编译器给的 `src/main.rs:12:5` 或 `App.cs(12,5)`、`https://…`、`af9af7e`。按标签字母就把它复制到粘贴缓冲区和剪贴板（路径不带行号）；按大写字母就打开：网址用浏览器开；路径在 PATH 里有 `code` 时用 VS Code 跳到那一行，没有就在新窗口里用 `$VISUAL` 或 `$EDITOR` 打开（`vim +12 src/main.rs`），再没有就交给系统默认程序。相对路径按那个 pane 的当前目录算。按 Esc 收起标签。没有斜杠也没有行号的单个名字（`notes.txt`）只在文件确实存在时才算，所以普通文字不会被标上；被终端折到下一行的内容找不到。

`set -g hint-open '<命令>'` 可以换成自己的打开方式：一条 keepane 命令，`{file}`、`{line}`、`{col}` 原样填进去，路径可能带空格的话用单引号括起来：

```tmux
set -g hint-open "new-window hx '{file}:{line}:{col}'"
set -g hint-open "run-shell 'idea --line {line} {file}'"
```

## pane 里的图片

pane 里的程序可以用 kitty 图形协议发图片，keepane 像保存 pane 的文字一样保存它：图片跟着文字滚动、进历史、分屏时被裁，`restart-server` 或重启电脑后也还在。能显示这类图片的终端（UnifyTerm、kitty、WezTerm、ghostty）在图片第一次进入视野时收到它；别的终端（Windows Terminal、conhost）在那里显示 `▧ image 640×480`。两种终端同时 attach，各画各的。

```tmux
set -g kitty-graphics on     # 默认开；off 时照旧丢掉
set -g image-disk-limit 1G   # 保存的图片在磁盘上最多占多少
```

- 每张图片只存一份，放在保存的会话旁边（`images/<sha256>.<扩展名>`），收到后过两秒还在才写盘（动画的帧一帧接一帧替换，不会写盘）；只在发送时放在内存里：一分钟没画到的图片，keepane 和终端都会释放，再进入视野时重新读。同一个编号再发一张，终端里替换掉上一张。
- 当作文字时它是空白：`capture-pane`、复制模式和读屏幕的 agent 在那里看到的是空格。
- dashboard 在 `[0]`、频道的群文件和分享的预览里用它画 PNG。每张图都放在同样大小的框里（和面板一样宽，最多 64 列，长宽比 4:3）：横图和竖图占的地方一样大，居中显示，空出的地方用主题的 `@bar` 填上。别的图片由 UnifyTerm 的 `ut view` 画，也放进同一个框。
- 别的机器的 pane（`link-mirror`）里的图片也能显示：显示时向那台机器要，存到本机（每张最多 8 MiB；更大的在那边显示成标签）。
- 开着时 pane 里有 `KEEPANE_GRAPHICS=kitty`，给按环境变量判断的程序看；向终端询问的程序会得到回答。

## 在 UnifyTerm 里用

keepane 在 [UnifyTerm](https://github.com/newdee/unifyterm) 里运行时，你所在的 pane 里每结束一条命令，都会告诉 UnifyTerm：它让窗口边缘亮一下（成功是绿色，失败是红色），你在别处时结束的长命令会在那个标签上做个记号。keepane 发的是 `OSC 633;P;UtCommandEnded=<退出码>,<毫秒>`，不是 shell 自己的 `OSC 133;D`：UnifyTerm 会把 133;D 当成它自己的 shell 跑的那条命令（也就是 `keepane`）结束了。退出码：bash、zsh 给的是命令自己的；PowerShell 的钩子只说失败没有，失败一律是 1。

```tmux
set -g terminal-command-end auto   # 默认：只在 UnifyTerm 里；on：任何终端；off：不发
```

要让 UnifyTerm 会动的背景透过 pane 显示：用 `terminal` 主题，或者在别的主题之后设 `set -g window-style bg=default`（保留主题的颜色，背景交给 UnifyTerm；这时 `pane-dim` 没有颜色可以调暗，不起作用）。
- Windows 上，pane 里程序发的图片要经过新版控制台宿主（`keepane.exe` 旁边的 `conpty.dll` 和 `OpenConsole.exe`）才到得了 keepane，Windows 自带的会把它丢掉。

## 命令时间和历史

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-history-light.gif">
    <img src="docs/img/keepane-history.gif" width="880"
         alt="每条命令行尾显示时间，其中一条失败；C-b Y 列出各 pane 跑过的命令；历史面板按 pane 位置和日期列出；在查看器里打开某一天；按 / 搜索所有天；手滑关掉的 pane 按 C-b u 找回">
  </picture>
</p>

PowerShell、bash、zsh 的 pane 会通过 keepane 启动时装上的提示符钩子报告每条命令的运行情况（钩子在你自己的 `~/.bashrc` 或 `.zshrc` 之后加载，不改你的提示符）。macOS 自带的 `/bin/bash`（3.2）不报告命令何时开始（`PS0` 是 4.4 才有的），keepane 就用回车进入 pane 的那一刻代替，所以那里的时间从按键算起，而不是从 shell 开始执行算起。按 `prefix C-t`（或 `set -g pane-timestamps on`），命令所在那一行的右端就会显示它什么时候开始、跑了多久、有没有失败：

```text
PS C:\src> cargo build                                     14:03:22 41s ✓
PS C:\src> cargo test                                      14:04:10 12s ✗
```

时间信息显示在行尾空白处，不改变 pane 宽度或程序输出；copy mode 和 `capture-pane` 不会包含这段信息。如果行尾空间不足，就不显示。脚本要用的话，`keepane list-marks` 打印同样的信息；`list-marks -J` 输出 JSON，还带上每条命令占的行（命令可能折行，提示符可能占两行）和命令本身。手机上在视图菜单里打开“每条命令的时间”，时间显示在左边一栏。

既然知道每条命令从哪开始、到哪结束，`C-b y`（`copy-output`）就把上一条命令的输出（它和下一个提示符之间的行，最多 4 MB）复制到粘贴缓冲区和剪贴板：测试失败的输出，直接贴进 issue 或者发给 agent。`keepane copy-output -p -t %3` 改成打印出来，给脚本用。copy mode 里 `[` `]` 在命令之间跳。

`C-b Y`（`choose-marks`）列出所有 pane 的 shell 跑过、屏幕上还在的命令，最新的在前：结果（✓、✗）、时间、耗时、在哪个 pane。Enter 跳到那条命令（进入 copy mode，停在它那一行）；`y` 复制它的输出，和 `C-b y` 对上一条命令做的一样；`r` 在原 pane 再跑一次（只在那个 shell 停在提示符时）；`f` 过滤列表（输入 `✗` 只看失败的）。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-fix-light.gif">
    <img src="docs/img/keepane-fix.gif" width="880"
         alt="左边 pane 里测试失败；C-b y 复制它的输出；send-message 交给右边的 agent，agent 改好代码、报告空闲；测试随后通过">
  </picture>
</p>

测试失败；`C-b y` 取下它的输出；一条消息交给旁边的 agent（`keepane send-message --to %claude "fix this: $(keepane show-buffer)"`），它空闲时就收到。（录屏里的 agent 是写会话记录的替身；用 `keepane setup` 装好的 agent 也一样。）

### SSH 机器

`C-b @`（`choose-ssh`）在一个圆角框里列出 `ssh` 去过的机器：正连着的排在最前（绿点，加上所在 pane），其余按上次连接时间排。每行是名字、用户和地址（`root@10.0.0.5:2222`）、多久前、连过几次；还没从 pane 连过的，标出来源（`config`、`seen`、`history`）。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/ssh-light.png">
    <img src="docs/img/ssh.png" width="880"
         alt="pane 上方的 ssh 框：正连着的机器带绿点和所在 pane，其余按上次使用时间排，按键写在框的下边">
  </picture>
</p>

Enter 跳到连着这台机器的 pane，没有就新开一个以它命名的窗口运行 `ssh`；`s` 在旁边分屏连接，`y` 复制命令，`d` 把它从列表里去掉，`f` 过滤。`ssh` 连不上时（马上以它自己的错误码 255 退出，或 10 秒内以别的错误码退出），窗口照旧关掉，同时弹出一个框，写着 ssh 说了什么：`r` 在新窗口里再连一次，`q` 关掉这个框。任何程序本身就是 `ssh` 的窗口或 pane 都这样；开着 `remain-on-exit`（`on` 或 `failed`）时，窗口不关，ssh 说的话就留在上面。

列表来自四处：keepane 在 pane 里看到的每个新 `ssh`（每次记一次，带时间）、`~/.ssh/config` 的 `Host` 行、`~/.ssh/known_hosts` 里的名字（哈希过的看不出名字，跳过），以及第一次时从各 shell 历史文件里读到的 `ssh` 命令。连接过的机器存在 `%LOCALAPPDATA%\keepane\ssh-hosts.json`：名字、用户、端口、时间和次数。不读也不存任何密码或密钥。`keepane ssh-hosts` 打印这个列表（`-J` 输出 JSON，MCP 工具 `list_ssh_hosts` 给 agent 的就是它）；`#{pane_ssh_host}` 给出 pane 里的 `ssh` 连到哪，dashboard 把它显示成这个 pane 在运行的东西。

带脚本或命令启动的 shell（`pwsh -File`、`bash -c`）keepane 不去动它，也就没有 hook；可以在那个脚本里自己装上：PowerShell 里写 `Invoke-Expression (keepane __shell-hook | Out-String)`，bash 里写 `eval "$(keepane __shell-hook)"`。

fish 也有 hook（fish 4 自己标记命令，keepane 补上其余部分）。以 `wsl.exe` 启动的 pane 也有（`default-shell wsl`，或者不带命令的 `wsl.exe -d Ubuntu`）：keepane 启动 WSL 用户自己的 shell（bash、zsh 或 fish），先按登录 shell 的方式读启动文件，再装上 hook。这种 pane 用发行版自己的历史；`set-environment` 的变量通过 `WSLENV` 传进去，和 PowerShell 一样能拿到。别的 shell 用 Windows Terminal 和 VS Code 也认的那套序列（OSC 133）报告命令。SSH 到别的机器上的 bash，或者在 PowerShell pane 里自己启动的 WSL shell：

```bash
PS0='\e]133;C\e\\'
PROMPT_COMMAND='printf "\e]133;D;%s\e\\\e]133;A\e\\" "$?"'
```
pane 的输出也可保存到磁盘（`log-history`，默认开）：每个 pane 位置每天一个纯文本文件，放在 `%LOCALAPPDATA%\keepane\history\<session>\<窗口>.<pane>\2026-09-25.log`，留 30 天（`log-history-days`），每个文件每天最多 20 MB。一行字从 pane 顶上滚出去的时候才写，所以进度条、正在编辑的提示符只留下最后的样子；vim 这类全屏程序什么都不留；pane 关掉时屏幕上还剩的内容，那时一起写进去。报告过的命令前面有一行它的时间（`── 14:03:22 · 41s · ✓ ──`）。

`prefix /`（`choose-history`）列出有历史的 pane 位置和它们的日期。在某一天上按 Enter，就在弹出框里用查看器打开。查看器从末尾开始看，用法和 `less` 一样：`j` `k`、`Space` `b`、`g` `G`，`/` `?` 搜索，`n` `N` 找下一个，`[` `]` 在命令之间跳，`q` 退出。`keepane view 文件` 用它打开任何文件（`-n 行号` 从那一行开始，`-s 文字` 预设好搜索）。在这个列表里按 `/`，就一次搜遍所有 pane 的所有日期（最新的一天在前，最多 500 行）：列出含这段文字的行和它的日期、pane，Enter 在查看器里打开，停在那一行，搜索也设好了。脚本用 `keepane find-text -H 关键词`，和屏幕上的结果一起给出：`work:0.1  2026-10-21:1234  error: …`。`set -g log-history off` 就不记了。

用 `kill-pane` 或 `kill-window` 关掉的 pane 或窗口（`prefix x`、`prefix &`）会保留 10 秒，里面的程序继续跑。这期间按 `prefix u`（`undo-kill`）就放回原处。过了 10 秒就和以前一样彻底没了。秒数用 `undo-kill-time` 改；设成 0 就立刻结束，关程序是为了释放端口或文件的时候就该这样。一个 session 的最后一个 pane 不保留，因为 session 会跟着它一起结束。

## 重启之后接着用

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/keepane-resume-light.gif">
    <img src="docs/img/keepane-resume.gif" width="880"
         alt="一个三块的 session：git status、名为 builder 的编译、服务器日志；C-b C-s 保存；server 像重启时那样停掉；再运行一次 keepane，各块、它们的名字和目录、原来显示的内容都回来了">
  </picture>
</p>

每个 session 的结构（有哪些窗口、每个窗口怎么分的、每块里跑的是什么命令、在哪个目录）都会存成一个文件，放在 `%LOCALAPPDATA%\keepane\sessions` 下面（用 `-L 名字` 启动的 server 存在旁边的 `sessions-名字` 里，各存各的，不会把别的 server 的 session 恢复过来）。结构一变就存一次，`kill-server` 的时候也存。所以不管是重启还是崩溃，文件都还在；手滑 `kill-session` 也不怕，存档只是挪到一边：下次启动和直接运行 `keepane` 都不会带回它，`resume` 或 `resume 名字` 能找回。session 里最后一个程序退出（比如在最后一个 shell 里敲了 `exit`）时，它的保存文件 10 秒后删掉（机器正在关机时不删）；`C-b w` 里按 `D` 或用 `delete-saved` 可以手动删掉。所以：

```powershell
keepane resume              # 把存过的 session 全恢复出来，进第一个
keepane resume work         # 只恢复 work（要是它本来就在跑，那就直接进去）
keepane resume --prev work  # 换成它窗口或 pane 上一次变化之前的存档
keepane list-saved          # 有哪些能恢复，最新的排前面
keepane delete-saved old    # 不要了
keepane save-session -a     # 现在就把每个 session 各存一遍（prefix C-s 也是这样）
```

直接运行 `keepane` 也会接着用：有 session 在跑，就回到上次所在的那个（别的机器的 session 也算：在那里按 `C-b d`，回来还在那里；那台机器已经不在了、或者连接断了，就进本机最近用的，并弹框说明原因，按任意键关掉；正停在这种 session 里时，连接一断先在状态栏提示，`link-lost-after` 秒（默认 30）后还没连上，就移到本机 session）；一个都没在跑，就把存档全恢复出来（手动 kill 掉的除外），进最近存的那个；什么都没有才新开一个（`keepane new` 总是新开）。所以反复打开 keepane 不会攒下一堆空 session，下次恢复时也不会冒出来。

恢复出来的是布局、每个 pane 的启动命令、所在目录，还有每块屏幕上最后 `save-history` 行（默认 500 行；`set -g save-history all` 把整段 scrollback 连颜色一起存下来）的输出。程序当时跑到哪是回不来的，谁也做不到。存档是自动的：布局一变就存，pane 上的文字每 30 秒存一次，Windows 关机、重启、注销时再整个存一遍（server 会把关机拖住那一瞬间）；Linux 和 macOS 上 server 收到 SIGTERM 或 SIGHUP 时也一样。关机时 Windows 可能先结束 pane 里的程序、后通知 keepane：被系统这样结束的 pane 在窗口里留 10 秒，存档里就还有它；10 秒内没有关机就照常关掉。存档的窗口或 pane 和上一次不同时，上一次的存档会留一份（`名字-….json.prev`），`keepane resume --prev work` 能把它找回来（先关掉正在跑的 work）。`kill-session` 会把这个 session 的存档挪到一边：下次启动和直接运行 `keepane` 时它都不会自己回来，`resume` 或 `resume 名字` 仍能找回，`list-saved` 会标出它是被 kill 的。server 一启动就会自己恢复所有保存的 session，不管是怎么启动的（`keepane`、`keepane new -s x`、登录自启动），所以不会在存档旁边另起一个同名的新 session：`work` 有存档时，`keepane new -s work` 会说它已存在（加 `-A` 就进入它）。`set -g restore-on-start off` 改为只在 `resume` 时恢复；不想存就 `set -g autosave off`；`sessions-dir` 可以换目录。

重启后恢复出来的 session、窗口、pane 编号（`$1`、`@3`、`%4`）不变。server 把计数器存在存档目录里（`next-id`），所以同一台机器上一个编号只会给一个 pane：脚本或别的机器记着 `%4`，找到的就是那个 pane，或者找不到。同一个 server 运行期间先 kill 再恢复的 session 会拿新编号；编号已被占用时也拿新编号。

每个 PowerShell、bash、zsh pane 的命令历史（按 ↑ 翻出来的那些）也各自保存，放在会话存档目录下，所以恢复后的 pane 翻到的是它自己跑过的命令，而不是所有 pane 混在一起的。新开的 pane 会复制一份它来源的那个 pane 的历史（分屏时是被分的那个，新窗口时是当前在用的那个），没有来源就复制这个 shell 自己的历史文件。没有 pane、也没有存档再引用的历史文件，超过 `log-history-days` 天会被清掉。

发给 `shell` 模式 pane 的消息在那里也是一条命令，会带着信封头（`<# keepane #12 from %builder #>`）进这个历史。`keepane shell-history -t %3` 把历史读出来，消息那行会标出来（`✉ #12 %builder  cargo test`）；`-c` 只看命令，去掉消息；`-m` 改为列出事件日志里所有发给这个 pane 的消息（任何模式），带上每条的处理结果；`-n 20` 只看最后 20 条。

想让这一切在登录时自动发生：

```powershell
keepane startup on          # 登录时启动 server，把存过的 session 全恢复出来
keepane startup status      # 看看注册了什么
keepane startup off         # 取消
```

在 Windows 上，它只在当前用户的 `Run` 注册表键下写一个值，不需要管理员权限，也不碰任务计划；server 通过 `conhost --headless` 启动，登录时不会闪出控制台窗口。在 macOS 上，它写一个 launchd agent：`~/Library/LaunchAgents/tech.dfine.keepane.plist`。在 Linux 上，它写一个 systemd 用户 unit：`~/.config/systemd/user/keepane.service`，挂在 `default.target` 下。这两种都记下运行 `startup on` 时的 `PATH`、`SHELL` 和语言区域设置，所以 pane 里能找到的程序和你的 shell 一样。写完不会马上启动 server，下次登录时才启动。Linux 上注销时 server 会停（先保存）；用 `loginctl enable-linger` 让用户的 systemd 一直运行，server 就不停，开机时也会启动。没有 systemd 的地方（容器、没开 systemd 的 WSL），`startup on` 会说明原因，什么也不写。重启之后 `keepane attach` 进去，东西都在。手机页面（`keepane web`，见下文）原来开着的话，也会按原来的参数重新打开（加 `-k`，二维码就不变）；登录后网络还没就绪时，每 10 秒重试一次。

登录启动项按完整路径运行 keepane，下面的 Windows Terminal profile 也一样。升级后新版装进了自己的文件夹（Scoop 设了 `no_junction`、每个版本一个文件夹、Homebrew 的 Cellar）时，之后第一次运行的 keepane 会把这两处都改成自己，每改一处用一行字告诉你；旧文件夹已经被删掉时也一样。keepane 不会从更新的版本手里接过来。在 macOS 和 Linux 上，`startup on` 登记的是 `PATH` 里找到的那个名字（Homebrew 的 `bin/keepane`，每次升级都会指向新版），不是 Cellar 里带版本号的文件。

升级：装了新版 keepane，已经在跑的 server 不会被换掉。它还是旧程序，你的 session 都在它里面。

```powershell
keepane version          # 这个 keepane 的版本；server 版本不同时一并显示
keepane update --check   # 有没有新版
keepane update           # Windows：按当初的安装方式（MSI 或 scoop）装新版
keepane restart-server   # 把正在跑的 session 全部挪到新版本的 server
```

`restart-server` 会先存档正在跑的 session，停掉旧 server，起一个新版本的，再只恢复刚才在跑的那几个（布局、历史、目录都在）；接着的终端会自己重新接上（0.10 起；更老的 server 上的终端会被断开，`keepane attach` 接回去）。在 pane 里面运行时，它会跑到 pane 外面去完成，结果写进 `%LOCALAPPDATA%\keepane\restart.log`。选项和按键绑定会重新从配置文件读，和 `kill-server` 之后一样：之后用 `set` / `bind` 临时改的不会带过去（旧 server 分不清哪些是默认值、哪些是你改的，全搬过去会把旧版本的默认值钉在新版本上）。终端接着一个不同版本的 server 时，标题栏会提示。`update` 下载 MSI 后先核对旁边发布的 SHA-256 再交给 Windows Installer；任何安装都不会在后台偷偷进行。

server 每天会向 GitHub 查一次最新发布的版本号（用 `curl` 向 `api.github.com` 发一个请求，不发送任何关于你或你的 session 的信息）。如果比当前版本新，状态栏会显示出来（比如 `⇡ 0.19.0`，也就是格式变量 `#{keepane_update}`），`show-messages` 里也会说明怎么升级。查到的结果存在数据目录里，所以 server 重启后当天不会再查。不想让它联网，就 `set -g update-check off`（或者设置环境变量 `KEEPANE_NO_UPDATE_CHECK`）。

PowerShell、bash、zsh、fish 里的 Tab 补全（命令名、每条命令的 flag、`-t` 后面从运行中的 server 取 session / 窗口名、`set` / `show` 后面的选项名和取值；`splitw` 这样的别名、`split-w` 这样的前缀都按它代表的命令补）由程序自己吐出一段补全脚本，加一行就能用。PowerShell 里对别名成 `tmux` 的也有效。Windows PowerShell 5.1 不会拿 `-` 开头的词来问程序的补全脚本，所以那里 flag 只在 PowerShell 7 里能补。用 Homebrew 装的，bash、zsh、fish 的补全会自动装好。

```powershell
keepane completion powershell | Out-String | Invoke-Expression   # $PROFILE
```

```bash
eval "$(keepane completion bash)"                                # ~/.bashrc
source <(keepane completion zsh)                                 # ~/.zshrc，放在 compinit 之后
keepane completion fish > ~/.config/fish/completions/keepane.fish
```

`keepane opencli` 把所有命令、每条命令的 flag 和一句"它做什么"按 OpenCLI 格式（JSON，github.com/spectreconsole/open-cli）打印出来，给边输入边提示、解释命令的终端用。`keepane opencli --install` 把它交给 UnifyTerm（`ut program add -`，要有 `ut program` 的 UnifyTerm）：打 `keepane sp` 时列表里出现 `split-window` 和说明，命令打错、运行失败后给出改好的命令，Ctrl-Shift-E 不用模型就解释每个词。server 启动时，UnifyTerm 里的清单和自己版本不同就换成自己这一版的，所以不管用什么方式升级，清单都跟着更新。

keepane 里面 `:` 命令行按 Tab 也能补：命令名、输到 `-` 时这条命令的 flag（别名和前缀按它代表的命令算，已经写过的不再列）、`-t` 后面的目标、`set` / `show` 后面的选项名（缩写也行：`sync`、`mon-act`），以及只有几个取值的选项的值（`on`/`off`、`top`/`bottom`）；多个候选时补到相同的部分为止，候选列在提示符里。

PowerShell 默认不给 Ctrl+D 绑任何功能（bash 里是退出），所以它也关不掉 pane。想让它在空行上退出，在 `$PROFILE` 里加一行：

```powershell
Set-PSReadLineKeyHandler -Chord Ctrl+d -Function DeleteCharOrExit
```

想让 keepane 出现在 Windows Terminal 的下拉菜单里：

```powershell
keepane windows-terminal install    # 一个 "keepane" profile，打开就接上（或新建）名为 main 的 session
keepane windows-terminal status
keepane windows-terminal remove
```

这是一个 profile *片段*，也就是 keepane 自己的一个 JSON 文件，放在 `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\keepane\` 下，Windows Terminal 会把它合并进来，不碰你的 `settings.json`；重装也保持同一个 profile 身份，你给它改的字体、配色都还在。从它开的每个标签页都进同一个 session，和 `tmux new -A -s main` 一样。

### pane 记住自己在哪个目录

pane 的目录跟着 shell 的 `cd` 走，不用你配置：启动 PowerShell（pwsh 或 Windows PowerShell）、bash、zsh、fish 和 `wsl.exe` pane 里的 shell 时 keepane 挂一个 prompt 钩子，每次提示符后面追加一段不可见的 OSC 9;9 或 OSC 7 上报目录（你自己的 prompt、oh-my-posh 之类照旧）；`cmd.exe`、`sh` 和其他程序则直接读进程自己的工作目录。shell 自己上报的目录（OSC 9;9，带不带引号都行；OSC 7，从 WSL 来的 `/mnt/<盘符>/...` 会映射回 Windows 的盘）优先采信，`keepane set-cwd`（不带参数就是你运行它时所在的目录）可以手动指定，也可以 `keepane set-cwd -t work:0.1 D:\proj` 给别的 pane 指定。

`list-panes` 能看到每个 pane 记的目录，状态栏里用 `#{pane_current_path}` 显示。

## 在 AI agent 里用

pane 里的 agent 收发的是和别人一样的消息。要让它顺畅，需要两样东西：一个在 agent 每轮结束时运行 `keepane pane-ready -q` 的 hook（这样 `ai` 模式的 pane 才算准备好了），以及 `keepane mcp`，一个把上面那些命令作为工具提供的 MCP 服务端（stdio）。它从 `KEEPANE_PANE` 知道自己服务的是哪个 pane，所以 agent 发出的消息，发送方就是这个 pane。

`keepane setup` 列出它认识的每个 agent：本机装没装、hook 和 keepane 的 MCP 服务端配好没有。`keepane setup <agent>` 打印这个 agent 需要的配置；加 `--install` 就替你装上，每个文件改之前先备份，只加 keepane 自己的条目：

| agent | `setup` 后面写 | hook（session 开始、每轮结束） | 等待 hook | MCP 服务端 |
|---|---|---|---|---|
| Claude Code | `claude` | `~/.claude/settings.json` 里的 `SessionStart`、`Stop` | `Notification`（`permission_prompt\|elicitation_dialog`） | `claude mcp add --scope user` |
| Codex | `codex` | `~/.codex/hooks.json` 里的 `SessionStart`、`Stop` | `PermissionRequest` | `codex mcp add` |
| Gemini CLI | `gemini` | `~/.gemini/settings.json` 里的 `SessionStart`、`AfterAgent` | `Notification` | 同一个文件的 `mcpServers` |
| Cursor CLI | `cursor` | `~/.cursor/hooks.json` 里的 `sessionStart`、`stop` | 没有 | `~/.cursor/mcp.json` |
| opencode | `opencode` | 一个插件 `~/.config/opencode/plugins/keepane.js`，启动时和 `session.idle` 时运行 | 没有 | `opencode.json` 的 `mcp` |
| pi | `pi` | 一个扩展 `~/.pi/agent/extensions/keepane.ts`，在 `session_start` 和 `agent_end` 时运行 | 没有 | 没有（pi 不接 MCP 服务端；它在自己的 shell 里用 `keepane` 发消息） |
| CodeWhale（定义文件，见下文） | `codewhale` | 追加到 `~/.codewhale/config.toml`：`session_start`、`session_idle`；`session_busy` 运行 `pane-busy` | `waiting_for_user` | `~/.codewhale/mcp.json` 的 `servers`（或 `mcpServers`） |

hook 运行的都是 `keepane pane-ready -q`：在 keepane 之外什么也不做，在不是 `ai` 模式的 pane 里被忽略。Cursor 的 stop hook 说回合是被人打断的（`status` 为 `aborted`）时，它正在处理的消息记为没做完，和 Codex 会话记录里说的一样。它读 hook 在标准输入上给的内容（最多 1 秒，手工运行时什么都不读）：会话、会话记录的路径、模型。这份会话记录就算这个 pane 的 agent 的，放在哪里都读（比如几周前的 Codex 会话被续上），同一目录里别的文件不会被算进来（比如别的程序的会话）；模型从一开始就显示，不用等会话记录写出来。没有 hook 时照旧去猜：这个目录里最后启动的那个同类 agent。

Codex 和 Cursor 问你问题时，会话记录里一个字也不写，所以 keepane 按 herdr 的规则读它们的屏幕：Codex 的标题出现 "Action Required"，或最后几行出现 "press enter to confirm or esc to cancel"、"enter to submit answer"、"allow command?"；Cursor 的 "waiting for approval"、"run this command?"。这和等待 hook 报的等待一样（Trace、时钟、`done-events`），屏幕不再显示时结束。Cursor 最后几行出现 "ctrl+c to stop" 表示它在干活，这行消失 2 秒后 pane 回到空闲，不需要 hook；但最后一次看到它在干活之后有人按了键或送进了消息，就不算（那是 stop hook 已经结束的回合，下一个还没画出来）。设计稿：[docs/design/agent-accuracy.md](docs/design/agent-accuracy.md)。

等待 hook 在 agent 问你问题时运行 `keepane pane-wait -q`：要权限，或者提了一个问题（Claude Code 在问题等了约 6 秒没人回答时才触发）。它按 `done-events` 的 `wait` 通知你（见下文）。0.52.0 之前装过的，再运行一次 `setup <agent> --install`，它只补缺的。Codex 的 `notify` 只能填一个程序，keepane 不碰它；Codex 的新 hook 要你在 Codex 里用 `/hooks` 确认信任一次才会运行。不是纯 JSON 的文件（比如带注释）不会被改，`setup` 会告诉你手工加什么。这些都按各家的文档写，端到端实测过的只有 Claude Code。自己手写 hook 时，程序路径不要加引号（或者写成 `& "C:\路径\keepane.exe" pane-ready -q`）：Windows 上 agent 可能用 PowerShell 执行 hook，在 PowerShell 里"带引号的路径后面跟参数"是语法错误。别的 agent 只要能在每轮结束时运行一条命令、能用 stdio 上的 MCP 服务端，也一样能接；启动它之前在它的 pane 里运行 `keepane set-work-mode ai`，或者给它写一个定义文件（见下文）。

#### keepane 没有代码支持的 agent

有 hook 的 agent（能在自己的事件发生时运行命令）不用改 keepane：写一个定义文件，说明怎么认出它的进程、它的哪些事件表示空闲、忙、在等你、hook 的输入里哪里是会话和模型、`keepane setup` 往哪写什么、它的屏幕上会出现哪些文字、怎么接着原来的对话。keepane 自带 CodeWhale 的定义（仓库里的 `agents/codewhale.toml`，所以 `keepane setup codewhale` 能直接用）；你自己写的放在 `~/.keepane/agents/*.toml`（或 `KEEPANE_AGENTS_DIR` 指定的目录）。`keepane agent-defs` 列出所有定义，以及被跳过的文件和原因；改了文件后用 `agent-defs -r` 重新读（`keepane setup` 每次都会读）。定义文件不能占用 keepane 有代码支持的 agent 的名字，也不能和已有的定义重名。格式见 [docs/design/agent-defs.md](docs/design/agent-defs.md)，里面以 CodeWhale 的文件为例。

它装的 hook 在每轮结束时运行 `keepane pane-ready -q --agent 名字`，每轮开始时运行 `keepane pane-busy -q --agent 名字`，问你问题时运行 `keepane pane-wait -q --agent 名字`；`--agent` 指定用哪个文件来读 hook 的输入。`pane-busy` 是给 agent 自己开始的一轮用的（定时任务、自动续跑）：这时没人按键，也没有消息送进去，没有它，keepane 会把 pane 当成空闲，可能在它干活中途贴进一条消息。定义的 agent 不读会话记录：它的 token、花费和 Trace 未知，和 Cursor 一样。

Codex（0.160 起）和 pi（1.0 起）默认在备用屏幕里画界面，和 vim 一样：它们输出的内容不会进滚动历史，在 keepane、tmux 或任何终端里都一样，所以往上翻不到历史。滚轮（以及手机上的滑动）仍然能翻，翻的是它们自己的界面。想让历史留在 pane 里，就让它们用内联模式：Codex 在 `~/.codex/config.toml` 的 `[tui]` 下写 `alternate_screen = "never"`（或者用 `codex --no-alt-screen` 启动）；pi 在 `~/.pi/agent/settings.json` 里写 `"tuiMode": "regular"`。

发给 `ai` 模式 pane 的消息，如果这个 pane 的 agent 启动以来从没报告过空闲，消息就会排队等着。`send-message` 会直接说明，并给出补上 hook 的 `setup` 命令；dashboard 和手机页上也会提示（`#{pane_unheard}`）。对 Claude Code、Codex 和 pi，keepane 还会读 agent 的会话记录（和统计花费一样，每 2 秒读一次）：记录里一轮结束了，即使没有 hook 也会把 pane 设为空闲，最多晚约 3 秒；用户按 Esc 打断时 hook 不会运行，但会话记录会记下，pane 同样变为空闲，正在处理的消息记为未完成。有 hook 时会立即生效。

26 个工具：

| 工具 | 用途 |
|---|---|
| `whoami`、`list_panes` | 自己的 pane，以及所有 pane：地址、名字、模式、忙闲、收件箱、程序、状态 |
| `send_message`、`reply`、`wait_message`、`current_message` | 发消息、回复发送方、在一轮之内取下一条消息、查看正在处理的消息（以 keepane 记录的为准） |
| `list_messages`、`trace_message`、`drop_message`、`move_message` | 收件箱，以及一条消息后来怎样了（shell 命令的输出也在里面）；`pane` 是别的机器的 pane 时，在那台机器上查、在那台机器上改 |
| `create_session`、`create_window`、`split_pane`、`rename_pane`、`kill_pane` | 开 pane（可以带名字、模式和第一条消息），给任意 pane 改名、关掉任意 pane |
| `set_status`、`set_work_mode` | 报告自己在做什么（dashboard 上显示）；改自己 pane 的模式 |
| `list_tasks`、`show_task`、`query_events` | 消息链（任务）和事件日志 |
| `wait_output` | 等某个 pane 打出含某段文字的一行（服务器就绪、构建报错），拿到这一行 |
| `list_links`、`link_info`、`read_screen`、`create_remote_pane`、`push_repo` | 配过对的机器、某台机器的信息、某个 pane（本机或另一台）的屏幕、在另一台机器上开 pane（用 `kill_pane` 关），以及把当前分支的提交送过去 |

通过 MCP 开的 pane，没指定模式时：跑 `claude`、`codex`、`gemini`、`cursor-agent`、`opencode` 的是 `ai` 模式，跑 `pwsh`、`powershell`、`bash`、`zsh` 的是 `shell` 模式，其他是 `normal`。agent 能启动的程序限于 `agent-commands`（Windows 上是 `pwsh powershell claude codex`，其他系统是 `bash zsh sh claude codex`），它和它开的 pane 一共能开多少个受 `agent-pane-limit`（32；`set -g agent-pane-limit N` 可改，0 到 256）限制。这两个选项，以及其他决定 agent 能做什么、事情发到哪里的选项（`message-hop-limit`、`done-webhook` 和 `feishu-` 开头的、`settings-file`），归你：agent 的 pane 只能读，改不了。这能让用 keepane 命令的 agent 守在限制内；存心绕过的程序以你的身份运行，挡不住它。Claude Code 调用你没放行过的 MCP 工具前会先问你。

## 在手机上用

编译、部署或者 AI 助手在电脑上跑着，人走开了也想看一眼、回一句：

```powershell
keepane web
```

终端里会打出一个二维码。手机连同一个网络，用相机扫一下，浏览器就打开一个页面，用的是终端主题的配色；底部（宽屏时在左边）有四个入口：现在、Pane、群聊、分享。“现在”排第一：每个在等你的 agent，写着它用自己的话问了什么、等了多久，以及它屏幕上给出的回答，做成按钮（它的菜单，`❯ 1. Yes`、`2. No`；最后一行问 `[y/n]` 时是 `y` 和 `n`；它文字里的编号列表不算菜单）：点一下就发到那个 pane。下面是在干活的（距上次输出的时间一直往上数；这一轮结束了、但还有任务在后台跑的 agent 也在这里，写着后台有几个），再下面是最近做完的，写着时间和结果。“现在”上的数字是有几个在等你。

“Pane”按 session 列出所有 pane（session 名字旁边是它多数 pane 所在的目录），在等你的排在最前：每个 pane 的名字（大字显示；没起名字就显示程序自己设的标题，再没有就显示程序名），所在窗口是旁边的小标签，下面一行是在跑的程序，目录和 session 的不同时也写出来；最后输出的一行（不算提示符；在等你时是它问的话）、多久没有新输出；一个表示状态的标记，看形状也能分辨（等你是会呼吸的圆点，干活是转动的圆环，空闲是空心圆，已退出是方块；列表里写着哪个是哪个）、收件箱里排队的消息数，以及状态栏上那几个提醒标记（开了 `monitor-activity` 这类选项时：`#` 有输出，`!` 响铃，`~` 太久没动静），不用点进去就知道哪个任务跑完了。“群聊”是群聊（上面的数字是你没读的条数）：频道像聊天软件那样列出，最近有人说话的在最上面，写着最后一句和未读数；点开一个（宽屏时在列表右边；列表可以折叠成一列频道图标，带未读数，设备会记住）就能看到每个成员用自己颜色的消息，带角色和时间，你说的在右边，每到新的一天、你没读的开始处各有一条分隔线，`@称呼` 用那个成员的颜色，成员按钮里是谁在线、谁离线。在底部输入就以你的身份发言：打 `@` 会列出可以点名的成员（`↑`/`↓` 选，`Tab` 或回车填入），回车发送，Shift+回车换行。只读模式下只能看。点进一个 pane，就能看到它的屏幕，颜色都在；屏幕一有变化 keepane 就把新内容推过来，不用等刷新。在屏幕上左右滑动可以切到上一个、下一个 pane，点标题可以直接选一个；从屏幕左边缘向右滑回到列表。刷新页面后仍停在原来打开的 pane。在下面输入框里打的字会边打边发到 pane（在框里删字，那边也跟着删；输入法选好字才发），回车就是回车。在视图菜单（pane 标题栏里的滑块图标）里可以改成等回车再发，每台设备各自记住：点"发送"只发输入框里的文字，不带回车（输入框空着时再点一次就是回车），或者发出去并直接执行。手机竖屏时，输入框这一行只放输入框、话筒和发送；下面说的输入框旁边的其他按钮（历史、键盘、📎、信封、全屏时的按钮）收在左边的 + 里，点开后在输入框上方排成一行，开始打字就收起。输入框左边的历史按钮可以调出发过的命令（☆ 设为常用，固定在最上面）。agent 在等你时，输入框上方写着它问的话和可选的回答。手机键盘上没有的键在输入框上面一排：在触屏上打字时出现，其他时候点输入框旁边的键盘按钮才显示（设备会记住）：Esc、Tab、方向键，更多的在 ⋯ 里；Ctrl+C 和回车固定在这一排的最右边，不会被滚走。先点 Ctrl、Alt 或 Shift（可以同时按住几个），再点这一排的键或输入一个字母，就是带着它们按下（比如先点 Shift 再点 → 就是 Shift+→）。pane 标题栏右边的 ⋯ 菜单，以及在列表里对 pane 右键（手机上长按），可以分屏、开新窗口（手机打开新 pane，电脑上的终端仍看着原来的地方）、重命名 pane 或它所在的窗口和 session（pane 名字留空就去掉名字）、关掉 pane、打开它的收件箱（点卡片上的"排队 N 条"或"处理中 #N"也能打开）：正在处理的消息、排队中每条消息的全文（可以置顶、上移、下移、删除，删了能撤销），以及最近完成的几条。其余的在视图菜单里：“每条命令的时间”在左边加一栏，显示每条命令开始的时间（点一下看日期、耗时和退出码，还可以复制这条命令或它的输出，见“命令时间和历史”一节）。点 session 可以折叠、展开（设备会记住）；对它右键或长按可以重命名或折叠。列表顶部的两个按钮可以把列表换成网格（设备会记住）：每个 pane 一格，手机竖屏一行两格，屏幕更宽时一行更多；每格有状态、名字、收件箱、所在窗口，以及它最后输出的 4 行（终端的配色）。点一格打开那个 pane，长按打开它的菜单。比手机屏幕宽的 pane，长行会在手机屏幕边缘自动换行（视图菜单里可以关掉，适合全屏程序）。视图菜单里的“适配这块屏幕”把 pane 适配到手机：它占满所在窗口，整个会话变成手机的行列数，vim、htop、agent 这类全屏程序就按手机的大小重画。适配期间，电脑和其他连着的手机看这个会话也是手机的大小（一个会话只有一个大小，页面和状态栏都会提示）；离开这个 pane、回到列表或者锁屏，就恢复原来的大小，没有手机看它 10 秒后 keepane 也会自动恢复。命令都在电脑上执行，手机只负责看和输入。“添加到主屏幕”之后，它打开起来就像一个 App。

屏幕下面是这个 session 的状态栏，和终端里画的一样，颜色也一样，前提是一整行放得下；放不下时（比如手机竖屏），点 pane 顶部工具栏里（全屏时在输入框旁边）的状态栏按钮，从侧边打开它，什么都不截掉：窗口一行一个，下面是两端的每一段，颜色照旧。点一个窗口就打开它。标成当前窗口的是页面上正在看的那个（页面有自己的视图，终端里的当前窗口不变）。视图菜单里的“状态栏”只在这台设备上隐藏它；`set -g status off` 在所有地方都隐藏。

在 shell 或 ai 模式的 pane 里，输入框旁边的信封按钮让发送变成发消息：内容进这个 pane 的收件箱，发送者是 user，和别的消息一样排队（同 `send-message`）。⋯ 菜单和卡片的菜单可以设置 pane 怎么处理收到的消息：normal 留着等，shell 在提示符下执行，ai 交给 agent。视图菜单里还能在输出里查找（含查找内容的行会标出来，用 ↑ ↓ 切换）、复制屏幕文字、调整字号（也可以双指缩放屏幕，每台设备各自记住）。顶部的 + 在你的主目录开一个新 session。程序已经退出的 pane（开了 `remain-on-exit`）会写出退出码，点“重新运行”再启动一次。全屏程序（默认设置下的 Codex、pi，还有 vim）不留历史：在它的屏幕上上下滑动，会像电脑上的滚轮一样让它自己滚动，pane 标题栏会注明。

输入框旁边的 📎 把手机上的文件传到这个 pane 的文件夹：默认是 pane 当前目录下的 `keepane-uploads`（和项目自己的 `uploads` 分开；没有就新建，并在里面放一个内容为 `*` 的 `.gitignore`，`git status` 不受影响；目录原来就在则什么都不加），也可以 `set -g web-upload-dir <文件夹>`（相对路径放在 pane 的目录下，绝对路径就是所有 pane 都放那里）。可以一次选几个文件，逐个上传并显示进度，传完显示完整路径，旁边有复制按钮（不会往 pane 里打字）。同名文件不会被覆盖，新的那个存成 `report (1).pdf`。单个文件最大 `web-upload-max`（默认 2G）；每收到一个，状态栏都会说一声，并写明来自哪个地址。用 `--read-only` 启动的页面没有这个按钮；从别的机器复制过来的 pane 不能上传（文件会落到这台机器上）。

输入框旁边（pane 的和群聊的）有话筒：说的话在这台电脑上转成文字，不发到任何别的地方。先运行一次：

```powershell
keepane web voice
```

它下载 CrispASR 和语音模型（约 500 MB，固定版本，核对 SHA-256），放进 keepane 的数据目录；也可以用 `web-asr-bin`、`web-asr-model` 指向已有的。国内网络用 `keepane web voice --from hf-mirror` 从 hf-mirror.com 下载模型（`set -g web-asr-source hf-mirror` 记住这个选择，设置板里也能切）；一个来源连不上（连两次、每次 20 秒都连不上，或一分钟内低于 1 KB/s），自动换另一个，最后从 keepane 自己的 GitHub Release 下载。不管从哪里下载，都核对 SHA-256。按住话筒说话、说完松开，或者点一下、说话、再点一下：文字进输入框（边打边发的 pane 马上收到），语言跟页面语言。第一次录音时电脑才启动模型（不到 1 秒），空闲 10 分钟后停掉。一次最长 120 秒。普通 HTTP 下浏览器不让网页录音，这时话筒打开手机自带的录音。

在 Windows 的终端里，按住右 Ctrl 说话，松开后文字打进当前 pane，不带回车。录音时 pane 上有一个浮框显示声音。点一下右 Ctrl 就一直录，再点一下结束；Esc 取消。macOS 和 Linux 的终端不报告单独按下的右 Ctrl，在那里给 `voice` 绑一个键（`keepane bind-key -n F8 voice`）。

同一个页面也能在电脑浏览器里用：宽屏时最左边一列是四个入口，旁边是“现在”或 pane 列表，右边是 pane。J、K 换到下一个、上一个 pane（在等你的排在前面）；焦点不在输入框里时，1、2、3……或 Y、N 回答打开着的那个。列表顶部的按钮把列表收成一条窄栏（每个 pane 一个按钮），再按一次展开；触屏上在列表上左滑收起，在窄栏上右滑展开。齿轮按钮（宽屏在入口一列的底部，手机在右上角）管页面的外观：配色（终端主题，默认；日间；夜间；跟随系统；每台设备各自记住）、样式（默认、清爽、紧凑、活泼、液态玻璃、强交互、手绘、终端、柔光浮雕：换字体、圆角、疏密、阴影、图标和动效，不换颜色，也不改 pane 里终端的样子；每台设备各自记住；强交互下把消息气泡往右滑就是回复它）、语言（跟随系统：系统是中文就显示中文，否则英文；中文；英文），以及终端主题（`theme`，见“主题”一节）：终端主题是电脑上的，电脑的终端会跟着变，所有页面里的 pane 也都按它显示。旁边显示到电脑的往返时间（如 `23 ms`，100 ms 以下绿点，300 ms 以下黄点，再高或连不上是红点和“离线”）。地址末尾加 `&v=chat`（或 `now`、`panes`、`shares`）就打开那个入口。pane 工具栏里的全屏按钮只留下屏幕和输入框，浏览器支持时铺满整个屏幕（iPhone 上铺满整个页面）；输入框旁边的按钮或浏览器自己的退出全屏都能回来，旁边的列表按钮可以不退出全屏直接换到别的 pane。（页面由 `web/` 构建，用 React 和 HeroUI，打包成一个文件编进 keepane。）

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/img/phone-zh-light.png">
    <img src="docs/img/phone-zh.png" width="620"
         alt="手机上的 keepane web：左边是 pane 列表和各自在跑的程序，右边是一个 pane 的屏幕，显示彩色的 git log，左侧一栏是每条命令的时间，下方是一排按键和输入框">
  </picture>
</p>

二维码里是地址加一个密钥，密钥每次启动重新生成（128 位随机数）。除了页面本身，没有密钥什么都拿不到；手机只能看、往 pane 里输入、用那个 ⋯ 菜单，发不了任何自己的 keepane 命令。不启动就不开。启动以后由 keepane 的 server 在后台提供服务，运行 `keepane web` 的终端马上就空出来了；它会一直开着，直到你关掉它或者 server 退出：

```powershell
keepane web status   # 地址，以及谁连着（在看哪个 pane）
keepane web stop     # 关掉；连着的手机随之断开
keepane web          # 开着的时候再运行一次：重新打出同一个二维码
```

session 恢复时（`keepane startup`、`keepane restart-server`），它也跟着按原来的参数重新打开，直到你运行 `keepane web stop`。想让它随 keepane 一直开着，就在 `~/.keepane.conf` 里加一行 `web-start -k`：server 启动时自己把它打开，每次都是同一个二维码（`-k` 见下）。没写 `--bind` 时，它每 10 秒重新查一次本机的地址：新出现的地址（登录后才连上的 Tailscale、换了一个 Wi-Fi）也会开上。

开着的时候，状态栏会显示 `web` 和当前连接数（自己配状态栏可以用 `#{web_url}` 和 `#{web_clients}`）；dashboard（`prefix v`）的 pane 列表标题上也显示同样的数字。有手机连上，或者有人用错误的密钥访问，状态栏都会提示。

```powershell
keepane web --read-only     # 只能看，不能输入
keepane web --keep-key      # 下次还用同一个二维码，收藏的网页一直能用
keepane web --port 8080 --bind 192.168.1.23   # 换端口，或者指定网卡
keepane web --bind 192.168.1.23,10.0.0.5     # 多张网卡：每个地址都监听（也可以写多个 -b）；二维码用第一个
```

同一个端口也提供 HTTPS，证书由 keepane 自己的本地 CA 签发。在手机上装一次这个 CA，页面就自己换到 HTTPS：网络上不再能读到密钥，话筒也能直接在网页里录音。设置菜单里的“HTTPS：装证书”写了 iPhone、Android 和电脑的步骤；`keepane web ca` 打印 CA 的指纹（用来核对）和下载它的二维码。这个 CA 只能签内网、Tailscale、本机地址和 `.local` 名字，冒充不了公网网站；`keepane web ca --forget` 删掉它。tailnet 打开了 Tailscale 的 HTTPS 证书时，`set -g web-tls-tailscale on` 让 keepane 为这台机器在 tailnet 里的名字申请一张正式证书，所有浏览器都认，什么都不用装。它默认关闭：这张证书会让机器名进入公开的证书透明日志。

同一个端口仍然提供普通 HTTP，给没装 CA 的手机用：在公共网络上，抓包的人能看到那里的密钥。在外面想用，就在中间加一层 Tailscale 这类私有网络：`keepane web` 会同时监听本机的局域网地址和 Tailscale 地址（`web status` 会列出来）。第一次运行时 Windows 会问是否允许 keepane 联网，选“专用网络”允许即可。

### 网页上的 UnifyTerm 插件

装了 [UnifyTerm](https://github.com/newdee/unifyterm) 0.41.0 或更新的版本和它的插件，网页上会多一处“UT 插件”（和下面讲的 keepane 自己的插件是两回事）：左边是插件，右边是选中的那个，带它的视图和筛选。表格（进程、容器）点表头排序，能按树形收起展开，一行的详情显示在旁边；收件箱显示一段对话、它的附件和回复框；日志按级别和关键词看新来的行。每个动作都是一个写着名字的按钮，要先确认的，用插件自己的话问；动作要开的命令，你确认后才在电脑上的新窗口里运行。网页还画不了的视图（图表、日历）会请你去 UnifyTerm 里看。没装 UnifyTerm 或没有插件时，网页上没有这一处。只读的网页只能看。

### 分享文件或文件夹

一个命令把文件或文件夹分享出去：手机扫二维码，或者在别的电脑上打开链接，就直接下载。

```powershell
keepane share report.pdf            # 分享一个文件：打印二维码和链接
keepane share ~/photos --for 2h     # 分享一个文件夹（下载为 photos.zip），2 小时内有效
keepane share build.log --once      # 完整下载一次后失效
keepane share                       # 列出正在分享的（也可以加 -l；-l -J 输出 JSON）
keepane share stop 2                # 取消一个；--all 取消全部
keepane share extend 2 --for 7d     # 延长，链接不变
keepane share again 2               # 同一个东西换一个新链接
```

每次分享有自己的链接（一个随机令牌，不是手机页面的密钥）：拿到链接的人只能下载这一个东西，别的什么都看不到。默认 24 小时有效，`--for` 可以改（`30m`、`2h`、`7d`；`0` 表示一直有效，直到取消）。文件原样下载，下载中断后能从断开的地方接着下；文件夹边读边打成 zip 下载（里面的符号链接不打包）。在浏览器里打开链接，分享的内容占满屏幕，名字和「Download」按钮在底部一条细条里：Markdown 渲染后显示（也可以看源码），文本带行号显示（前 256 KiB），图片直接显示，PDF 用浏览器自带的查看器，音频（MP3、WAV、AAC、Ogg、FLAC、M4A）和视频（MP4、WebM、QuickTime）用浏览器自带的播放器播放，可以拖动进度，HTML 页面放在一个沙箱里显示——沙箱不是手机页面所在的站点，页面里的脚本能运行，但它引用的样式和图片不会加载；它按笔记本窗口的宽度排版，再整体缩小到放得进屏幕（Fit；选 100% 就按屏幕本身的宽度排版）；文件夹列出里面的文件，每个文件点开有自己的预览页；其它类型说明没有预览。`curl`、`wget` 这类程序照旧直接下载；链接加 `?dl=1` 也是下载。`--once` 的链接先不显示内容，按「View」才显示，看过一次和下载一次一样会结束这个链接。状态栏会分开提示谁在看、谁在下载。手机网页的“分享”入口列出这台机器分享的东西：状态、剩余时间、下载次数、链接，分享中的在上、已结束的在下，每组按分享时间从新到旧；「查看」在列表上面的窗口里打开这个分享自己的预览页（渲染好的内容、文件夹的文件列表，下载也在那里；有按钮在新标签页打开；一次性的和已结束的显示成预览，看一眼不会把它用掉），分享可以延长（从现在起 1 小时、24 小时、7 天，或不限时）或停止（先确认）；只读网页只能看。链接用的是手机页面的地址和端口：手机页面没开时，`share` 会把它打开。每次分享、谁在下载、什么时候下完，状态栏都会提示；pane 里的 agent 发起的分享也一样。链接和手机页面一样走 HTTP 或 HTTPS：在不信任的网络上请走 Tailscale。设计稿：[docs/design/share.md](docs/design/share.md)。

## pane 完成时通知你

keepane 知道 pane 什么时候"完成"了：一条跑了一段时间的命令结束（靠 shell 报告的命令记录，和命令时间是同一个来源）、agent 这一轮结束（它的 hook 运行了 `keepane pane-ready`）、agent 在等你（要权限或提问题：它的 hook 运行了 `keepane pane-wait`）、一条消息的任务结束、程序退出，或者没有 agent 的 pane 响了铃。agent 这一轮结束、但还有任务留在后台跑（等 CI、跑构建）时，也算完成，并写明还在跑什么（"still running in the background: gh run watch 7"）；在它跑完之前，手机“现在”里它仍在“在干活”下（`后台 1 个`），dashboard 里名字后面有 `▶1`（`#{agent_background}`）。它会通过这几种方式告诉你：

- **手机页**（页面开着的时候）：顶部弹出一条横幅（点一下就跳到那个 pane），响一声，安卓手机会震动，标签页标题上显示未读数。页面在后台时完成的，切回页面时会补告诉你。普通 HTTP 的页面没法弹系统通知，手机锁屏或切走后浏览器也会暂停页面，所以锁屏也要收到的话，用 hook 或 webhook。
- **电脑桌面**：`set -g notify on`。
- **webhook**：`set -g done-webhook <地址>`，keepane 每次都用 `curl` 往这个地址发一条，格式由 `done-webhook-format` 决定：`json`（keepane 自己的格式）、`text`（只有那一行文字：ntfy、Bark）、`feishu`（飞书）、`wecom`（企业微信）、`dingtalk`（钉钉）、`slack`、`discord`（聊天工具的群机器人 webhook）。发到聊天工具的消息以 `keepane` 开头，飞书、钉钉机器人的"关键词"安全设置可以填它；对方拒收的话，`show-messages` 里能看到原因。飞书、钉钉机器人开了"签名校验"的，把它的密钥填进 `done-webhook-secret`，keepane 就按机器人要求给每条消息签名。
- **`pane-done` hook**：想接别的服务就用它。这次完成的信息在环境变量里：`KEEPANE_DONE_KIND`（`command`、`agent`、`wait`、`task`、`exit`、`bell`）、`KEEPANE_DONE_TEXT`（那一行文字）、`KEEPANE_DONE_OUTPUT`（pane 最后输出的几行）、`KEEPANE_DONE_PANE`、`KEEPANE_DONE_NAME`、`KEEPANE_DONE_OK`（成功 1、失败 0，知道时才有）、`KEEPANE_DONE_EXIT`（退出码，shell 报告了才有：PowerShell 只说成功还是失败）、`KEEPANE_DONE_SECONDS`、`KEEPANE_DONE_GIT`（agent 这次工作在仓库里做了什么，一行，见下文），以及 `KEEPANE_DONE_JSON`。

```sh
set -g done-webhook https://open.feishu.cn/open-apis/bot/v2/hook/<token>  # show-options 只显示主机名
set -g done-webhook-format feishu
set -g done-webhook-secret <密钥>   # 机器人开了签名校验时
# ntfy（iOS、安卓都有 App），用 hook：Linux、macOS 上是 sh
set-hook -g pane-done run-shell 'curl -s -d "$KEEPANE_DONE_TEXT" ntfy.sh/<你的频道>'
# Windows 上是 PowerShell
set-hook -g pane-done run-shell 'curl.exe -s -d $env:KEEPANE_DONE_TEXT ntfy.sh/<你的频道>'
```

哪些算"完成"、对哪些 pane：

```sh
set -g done-events command agent wait  # command agent wait task exit bell 任选；all 全部；none 都不要
set -g done-after 30              # 命令至少跑多少秒才算
set -g done-panes named           # 有名字或 ai/shell 模式的 pane；all 是所有 pane
set -g done-lines 5               # 一起带上 pane 最后输出的几行（0 不带）
```

每条通知都带上 pane 最后输出的几行（命令自己的输出；agent 则是它最后一次 `pane-status` 说的话），聊天工具和桌面通知里写在那一行下面，keepane 的 JSON 里是 `output`。

同一个 pane 三秒内只通知一次：agent 这一轮结束和它完成的任务算一次。`keepane list-done` 列出最近 100 条。

`wait` 来自 agent 的等待 hook（`keepane setup`，见上文），带着它说的话：`waits for you: Claude needs your permission`。pane 最后几行一起带上（`done-lines`）：要权限时是问题和几个选项，命令本身就在选项里。别的程序也可以发：`keepane pane-wait "要部署到生产环境吗？"`。`bell` 默认不开，只管没有 agent 的 pane：agent 响铃表示它这一轮结束了或者有问题，`agent` 和 `wait` 说得更清楚。同一个 pane 的响铃一分钟最多通知一次。

## 在飞书里回复 pane

用你自己的飞书应用（国际版 Lark 也行），通知由应用私聊发给你，你在聊天里直接回复。长连接由 keepane 主动连向飞书：这台电脑不对外开任何端口，也不需要公网地址。

- **回复"在等你"的通知**（`wait`）：回复立刻送进 pane。单个键按原样按下：`1`、`2`、`y`、`n`、`esc`、`enter`、`up`、`down`、`tab`。其他文字先打进去，再按回车。
- **回复其他通知**：回复作为一条消息发给那个 pane，和 `send-message` 一样。agent 的 pane 等 agent 空闲时收到；`normal` 模式的 pane 留着等 `read-message`。agent 用 `send-message -r` 回答时，回答会回到飞书聊天里。
- **命令**：`/panes`（列出 pane，以及哪些在等你）、`/to <pane> <文字>`（发消息）、`/key <pane> <按键>`（立刻按键）、`/screen <pane>`（看屏幕）、`/help`。

只认你放进白名单的人，只收和机器人的单聊。消息能发给 agent 的 pane 和 `normal` 模式的 pane，按键能发给 agent。没有 agent 的 pane 收到按键、`shell` 模式的 pane 收到消息，都会执行命令，所以要加 `--shell` 授权。`/screen` 会把屏幕内容传到飞书的服务器，所以要加 `--screen` 授权。这台电脑上别的机器的 pane（给了本机 `--full` 的机器，见下文）不列在 `/panes` 里，`/to`、`/key`、`/screen` 也够不着，除非用 `--remote` 给这个人授权：那台机器信任的是你，不是你放进机器人的每个人。授权只能在 pane 外面运行，agent 不能给别人开权限。已经结束的提问，再回复按键也不会按下去。每条通知都带着 pane 最后几行，和 webhook 一样（`done-lines`；设成 0 就一行都不带）。收到的每条消息、做了什么，都写进事件日志（`list-events`）。

配置步骤：

1. 在飞书开放平台（open.feishu.cn；Lark 是 open.larksuite.com）创建企业自建应用，打开"机器人"能力。
2. 开两个权限：读取用户发给机器人的单聊消息、以应用的身份发消息。
3. 把应用的 App ID 和 App Secret 写进 `keepane.conf`（见下），等 `keepane feishu` 显示 `connected`。
4. 在应用的"事件与回调"里选"使用长连接接收事件"并保存（keepane 连着的时候飞书才让保存），再添加事件 `im.message.receive_v1`。Encrypt Key 留空。
5. 发布应用版本。
6. 给机器人发一条消息。它会回复你的 open_id 和授权命令：在 keepane 外面的终端里运行这条命令。

```sh
set -g feishu-app-id cli_xxxxxxxx
set -g feishu-app-secret <密钥>       # show-options 只显示 (set)
set -g feishu-domain feishu           # Lark 填 lark
set -g feishu-notify on               # 通知由应用发出
```

```sh
keepane feishu                        # 连上没有，白名单里有谁
keepane feishu allow ou_xxxx          # 放一个账号进来
keepane feishu allow ou_xxxx --shell --screen
keepane feishu allow ou_xxxx --remote   # 也能碰这里的别的机器的 pane
keepane feishu remove ou_xxxx
```

同一个应用有多个连接时，飞书把每个事件只随机发给其中一个。所以一台电脑用一个应用：两台电脑共用一个应用，消息会随机落到其中一台。设计稿：[docs/design/feishu.md](docs/design/feishu.md)。

## pane 所在仓库的 git 信息

pane 的目录在 git 仓库里时，keepane 读两样东西：仓库现在的状态，以及 agent 这次工作做了什么。

现在的状态显示在状态栏和时钟的分支名后面：`main ●3 ↑2 ↓1 !1` 表示改了 3 个文件（含新文件）、比上游领先 2 个提交、落后 1 个、1 个文件有冲突；没有的项不显示。对应的变量是 `git_branch`、`git_head`（提交号，短）、`git_changed`、`git_ahead`、`git_behind`、`git_conflicts`（为 0 时为空），以及把上面合在一起的 `git_marks`，可以用在 `pane-border-format` 或自己的状态栏里。dashboard 在选中 pane 的信息里也有一行显示同样的内容。

agent 这次工作做了什么，在 `ai` 模式的 pane 里随工作结束一起给出。起点是工作开始时仓库所在的提交（消息送达时，或者 agent 空闲时有人给它打字时）。内容包括之后新增的提交、工作区与起点相比改了哪些文件（每个文件增删的行数），以及 git 还没跟踪的新文件：

```text
git:
main 1a2b3c4..5d6e7f8: 1 commit, 2 files +40 -12, 1 new file
  5d6e7f8 parse the header
  src/parser.rs +38 -12
  src/lib.rs +2 -0
  new notes.md
```

它出现在 `trace-message` 里消息的下面（JSON 里是 `git`），所以 lead 用 `trace-message <id> -w` 等结果时会一起拿到；也随完成通知一起发出（`list-done`、webhook、桌面通知、`KEEPANE_DONE_GIT`、`KEEPANE_DONE_JSON` 里的 `git`）。消息要等这些读完才算完成并发出通知。git 在单独的线程里运行，不会让其他事情等待（实测：仓库里有 3000 个新文件时约 0.1 秒）。如果工作结束时所在的仓库不是开始时的那个，或者起点提交已被 rebase 掉，就从结束时的提交算起，并注明 `(start unknown)`；git 在但回答不了时写 `changes unknown (git failed)`。它统计的是工作开始以来工作区里所有的改动，不管是谁改的：两个 agent 共用一个工作区时会混在一起，需要分开时给每个 agent 一个独立的 worktree（`git worktree add`）。

只有 git 才能回答的问题才运行 git。git 不在 server 等待时运行，每次最多 10 秒（agent 的一次工作最多运行 4 次），也不会抢 agent 正在用的 index 锁（`--no-optional-locks`）。keepane 会自己在 pane 所在的任何仓库里运行 git，所以关掉了仓库配置可以让 git 启动的程序：文件监视（`core.fsmonitor`）、外部 diff、文本转换和分页器。你自己运行 `git status` 时仍会运行的程序（例如 Git LFS 的 filter），keepane 运行时也会运行。有东西在显示状态时，最多每 10 秒重新读一次；pane 里的命令或 agent 一轮结束后立即重新读。keepane 先用 PATH 上的 git，找不到再去 Git for Windows、GitHub Desktop、Homebrew 的安装位置找；`set -g git-command <路径>` 可以指定。没有 git 时，分支和提交号照样从仓库文件里读出，其他数字留空，agent 的工作写 `changes unknown (git not found)`。

## 跨电脑

两台电脑上的 pane 也能像同一台上那样互发消息，走的是 `keepane web` 监听的那个端口，前提是两边的 keepane server 配过对。做法和 SSH 的公钥一样：每个 server 有自己的一对密钥，还有一张“允许哪些机器进来”的表；配对就是把双方的公钥各写进对方的表里，只做一次。在要配对的那台机器上运行 `keepane web`，拿到它打出的地址（就是手机扫的那个，带密钥）；然后在这台上：

```powershell
keepane link add http://100.64.0.3:7681/#k=...     # 配对，一次双向生效
keepane link list                                  # 配过对的机器，以及双方各给了对方什么
keepane link panes 100.64.0.3:7681                 # 对方给这台机器看的 pane
keepane send-message --to 100.64.0.3:7681/%worker "run the tests"
```

对方的 pane 写成 `主机:端口/` 加上它在那台机器上的名字（`%worker`、`$1:@3.%7`）。消息到了那边，信封里的 `from=` 是这台机器和发送的 pane，所以那边用 `send-message -r` 回信就直接回到这里，并且归到同一个任务里。两边都要开着 `keepane web`；web 密钥只在配对那一次用到，之后每个请求都用 server 自己的密钥签名，所以 web 换了密钥也不影响。认的是公钥，不是地址：对方换个网络出现（从局域网换到 Tailscale），还是同一台机器。两边的时钟相差不能超过两分钟。

配对之后双方什么都还看不到。规则只有一条：谁的 pane 被看，就在谁那台上设置。一共两档：

```powershell
keepane link share 100.64.0.3:7681 work          # 共享一个 session：对方只能看
keepane link share 100.64.0.3:7681 work:logs     # 共享一个窗口
keepane link share 100.64.0.3:7681 %worker       # 共享一个 pane
keepane link unshare 100.64.0.3:7681 work        # 取消共享；--all 取消全部
keepane link allow 100.64.0.3:7681 --full        # 完全：整台电脑给它，和坐在这台电脑前一样
keepane link allow 100.64.0.3:7681 --none        # 什么都不给，共享的也一起收回
```

共享出去的部分，对方能看到（它的 `C-b w` 结构图、`link panes`、`link capture`、`link watch`）；这台电脑的其余部分对它来说不存在。`link share 100.64.0.3:7681 --all` 把全部共享给它。共享一个 session 或窗口，以后在里面新开的也算共享。只是共享，对方就只能看：不能按键、不能执行命令、不能发消息（回信也算），也不能在这边的频道里发言。原因是消息是 pane 里程序的输入，agent 会照着做；这些都要 `--full`。（1.0.5 及以前，共享的 pane 收消息，只有 `shell` 模式的不收。）给已经有 `--full` 的机器共享，什么都不标记，会说明原因。在 `C-b w` 里按 `s`，把光标处的 session、窗口或 pane 共享给配过对的机器（配了几台时弹菜单选），再按一次 `s` 收回；共享的会标上 `shared`。共享标记记在 session、窗口、pane 本身上，不是记名字，所以后来新建的同名东西不会被共享；标记随 session 一起保存，`resume` 时恢复。

`--full` 就是全部：所有 pane 都能看到，也能在里面打字（`keepane link watch`），所有 session 都能在对方那边进去操作（列在对方 `C-b w` 里这台机器的名下），发来的消息和频道发言都收（`shell` pane 里执行），还能在这边开 pane、关 pane、送提交和项目。两台机器的 pane 要互发消息，就互相给 `--full`：回信也是消息。普通 HTTP 在局域网里谁都能抓包看到，所以 `--full` 只对 Tailscale 地址（或本机）生效；从局域网地址来的请求只按共享的部分处理，并且会说明原因。`--full --lan` 则对任何网络都生效。

共享和 `--full` 都要在 keepane 之外的终端里、或者 `C-b :` 提示符里做，不能在 pane 里做，否则 agent 就能自己把别的机器放进来。0.56 和 0.57 里，共享出去的 `shell` pane 会执行对方发来的消息。0.55 及以前是五个开关（`--shell`、`--screen`、`--panes`、`--push`、`--agents`）。到 0.76 为止还读得懂那时的表（五个全开算 `--full`）；从 0.77 起不再读这些词：0.56 以前配对、之后没再授权过的机器什么都没有，要重新 `link allow --full` 或 `link share`。

```powershell
keepane link disconnect 100.64.0.3:7681        # 断开：本机不再问它（只管本机这一边，它在本机的权限不变；link connect 恢复）
keepane link remove 100.64.0.3:7681            # 解除配对，两边一起；共享的也一起收回（再用要重新 link add）
keepane link trust 100.64.0.3:7681 <公钥>      # 手工加一台，公钥是它那边 `keepane link id` 打出来的（也可加 --full）
keepane link rekey                             # 换一对新密钥：所有配对都要重做
```

除了对方的 pane 列表，还能问到：

```powershell
keepane link info 100.64.0.3:7681              # 对方机器：主机名、系统、keepane 版本、开机多久、CPU、内存、共享给这台的 pane 数
keepane trace-message 12 -w 60                 # 发过去的消息在那边怎么样了（shell 命令还有输出）
keepane link capture -S 100 100.64.0.3:7681/%worker   # 对方某个 pane 现在显示的内容（要共享给这台机器）
keepane link watch 100.64.0.3:7681/%worker            # 在这个终端里实时看那个 pane
keepane link attach 100.64.0.3:7681 work              # 进入那个 session，和在那台电脑上 attach 一样（要 --full）
keepane link mirror 100.64.0.3:7681                   # 立刻重新取它的 session（--stop：不再取，直到再运行）
keepane show-mirror 100.64.0.3:7681                   # 这边存着它的什么（-t %3：某个 pane 的屏幕）
keepane link list -J                                  # 配对的机器，JSON，不去问对方
```

给了这台 `--full` 的机器，它的 session 可以在这边操作。它们是那台机器的，只列在那台机器名下：`C-b w`（和 `C-b s`）的结构图里每台配对的机器一个框，下面是它的 session；树和列表里每台机器一行标题；`C-b v` 按机器分组。`list-sessions` 只列本机的；`C-b )` `(` 在当前 session 所属那台机器的 session 之间切换。按 Enter 进去以后，和别的 session 一样查看、打字，快捷键、主题、复制模式都用本机的；打的字送到对方那个 pane（连接断着时打的字直接丢掉，`show-mirror` 会计数）。对方那边只有一个 pane（单独一个，或 zoom 着）的窗口，在这边看时会变成这边终端的尺寸，和对方 `window-size latest` 对待它自己的客户端一样：回到那边操作，变回那边的尺寸；回到这边操作，再变成这边的（`set -g link-fit off` 关掉；两边都要 keepane 1.0.3）。分屏的窗口保持那边的尺寸。它的状态栏写着 `work@100.64.0.3:7681`；命令里用 `100.64.0.3:7681/work` 指它，`100.64.0.3:7681/%3` 指它的 3 号 pane，它里面的 `#{pane_machine}` 是 `100.64.0.3:7681`，`#{pane_host}` 是那台机器的名字。它的 pane 保留在对方的名字（`#{pane_name}`、`C-b v` 里看得到），但这边的 `%名字` 永远指本机的 pane。在这边对它分屏、关闭、改大小、缩放、改名（用快捷键、拖边框或命令都行），都交给对方机器去做，做完在这边显示。用按键关 pane、窗口、session 时会先问一句，并在问题后面写明在哪台机器上：`kill-pane 1? (y/n)  on DFINE (100.64.0.3:7681)`（机器名长时被屏幕边缘截掉的是机器名，不是问题）。从别的机器关掉的 session，存档留在原机器上，那台机器的 server 下次启动会把它带回来；在原机器上亲手关掉的仍然不会自己回来。分屏或开新窗口后，这边的视线落在新 pane 上，对方自己的终端仍看着原来的地方（对方要 keepane 0.69 或以上）。缩放放大的是指定的那个 pane，对方那边也是。这边看哪个 pane 由这边决定：对方看哪里、对方把放大挪到别的 pane，都不会改这边的选择，除非这边选的 pane 没了。pane 不能在两台机器之间搬，在这边对它接管道、录制、保存会被拒绝。在这边看它不会改对方的尺寸。对方要 keepane 0.63 或以上才接受这些操作。终端比 session 小时只显示一部分，和别的过大 session 一样平移。每台配对的机器各自经一条加密连接跟随；没给 `--full` 的会拒绝，一分钟后再问一次。它的 session 不会保存在这边，第三台机器也不能经过这台看到它们。（0.71 及以前，它们作为"副本"和本机自己的 session 列在一起。）

每台机器自己决定两件事，只管自己这一边：

- **连接**：本机问不问对方。`keepane link disconnect 100.64.0.3:7681` 让本机不再问它：它的 session 从这边消失，这边不问它、不给它发消息；重启后仍是断开，`keepane link connect`（要在 pane 之外运行）恢复。这只是本机这一边：对方什么时候连过来由对方决定，它在本机有的权限照旧。
- **它在本机有什么**：本机给对方的权限，`link share` / `link unshare`、`link allow --full`。`keepane link allow 100.64.0.3:7681 --none` 全部收回：配对还在，但它在本机什么都看不到、碰不到。`keepane link remove` 解除配对，两边都删。

所以不想看某台机器，就断开它；想挡住它，就收回权限或者解除配对。（0.79 及以前，断开也会拒绝对方的请求，两边都要重新连接。）`C-b w` 的结构图里，光标在机器的框上时，按键行写着它在本机有什么（`has full`、`has all to see`、`has 2 shared`、`has nothing`）；`c` 连接、`x` 断开、`R` 收回它在本机的全部权限、`D` 删除配对（`R` 和 `D` 先问一句）；`C-b v` 里按 `L` 列出配对的机器，做同样的事。

另一台机器的 pane 可以在这里实时打开：在 `C-b w` 结构图里对着它按 Enter，就开一个窗口看它（这个窗口还开着时，再按 Enter 就跳过去）；`keepane link watch` 在任何终端里做同样的事。窗口按那个 pane 在对方的名字（没有就用它所在窗口的名字，再没有就用编号）和对方机器的名字命名，例如 `raqs@macbook`；`C-b v` 里它在跑的程序写作 `watch raqs@macbook`（`#{pane_watch}`）。查看器是普通 pane 里的普通程序，所以缩放、分屏、复制模式、`C-b v` 都和对待别的 pane 一样，`resume` 也会把它恢复。它按那个 pane 的大小显示，放不下时截掉，并跟着光标走（光标看得见时显示到 pane 底部）。只有对方给了这台 `--full`，打的字才会送到那个 pane：在 shell 里打字就能执行任意命令，所以能控制一个 pane 和控制全部没有区别。只是共享的 pane 只能看，按 `q` 关掉。

对方给了这台 `--full`，还能像坐在那台电脑前一样用它：`keepane link attach 100.64.0.3:7681 [session]` 在任何终端里进入那边的一个 session。对方按这个窗口的大小开一个客户端，和在那边运行 `keepane attach` 一样，并把画面画出来；状态栏、前缀键、快捷键、复制模式、`C-b :` 都是对方的，所以 `C-b c` 在对方那边开窗口。所有键都发过去，前缀键也一样：这边的窗口会切到 `passthrough`，按 F12 把键交回本机（再按 F12 又交过去）。在对方那边按 `C-b d` 断开，窗口随之关闭。网络断了，对方 15 秒后放掉这个客户端；网络恢复时窗口会重新进入。

对方给了这台机器 `--full` 的话，还能在对方那台电脑上开 pane：

```powershell
keepane link start 100.64.0.3:7681 -n helper -- claude   # 返回它在那边的地址
keepane send-message --to 100.64.0.3:7681/%helper "look at the failing test"
keepane link kill 100.64.0.3:7681/%helper               # 只能关这台机器在那边开的 pane（包括在它的 session 里开的）
```

程序必须在对方的 `agent-commands` 白名单里，参数不限。数量受对方的 `agent-pane-limit` 限制（默认 32，按这台机器单独计数）。开出来的 pane 放在以这台机器命名的 session 里（`-s` 可以指定别的），工作模式和 agent 开的 pane 一样按程序自动定（`-m` 可以指定）。agent 也能通过 MCP 做同样的事：`create_remote_pane`，以及用地址调用 `kill_pane`。

有 `--full` 的机器能关那边任何一个 pane；它对那边的 pane 或 session 执行 `pipe-pane`、`record`、`set-work-mode`、`set-cwd`、`save-session`，都转到那台机器上执行。1.0.5 及以前，它只能关自己开的 pane，这几条命令被拒绝；这些限制挡不住什么，因为它能在那边的 pane 里输入任何命令（见 [docs/design/permissions.md](docs/design/permissions.md)）。

`keepane web --read-only` 的机器也不收别的机器的消息。对方连不上时立刻报错，不会在本机排队等以后再发；加 `-w` 时由对方等到投递为止，时间到了还在排队就算超时（和发给本机 pane 一样，退出码非 0）。配对和解除配对会在状态栏提示并记进事件日志；被拒的请求也一样，但同一个地址一分钟只记一次，有人大量乱发时不会刷屏，也不会把事件日志写满。设计和每条决定见 [docs/design/link.md](docs/design/link.md)。

### 把提交送到另一台电脑

对方给了这台机器 `--full` 的话，可以把本机仓库的提交送过去：单向，只送已提交的内容。在仓库目录里运行：

```powershell
keepane clone 100.64.0.3:7681                  # 在对方建副本，放在它的 link-clone-dir 下（~/keepane/<本机仓库目录名>）
keepane clone 100.64.0.3:7681 ~/src/proj       # 或放到对方指定路径（必须不存在，或是空目录）
keepane push                                   # 以后：把当前分支的新提交送到上次的位置
keepane push 100.64.0.3:7681 ~/src/proj        # 送到对方已有的仓库（必须是同一个项目），以后记住这个位置
keepane push --tell %worker                    # 送到后再给那边这个 pane 发一条消息
keepane push -l                                # 本机各仓库送到了哪里
```

本机按对方的公钥记下每个仓库送到了哪里，对方换了地址（换了网络）也照样找得到。`keepane push` 不写机器时，送到这个仓库去过的那台；去过多台时要写明哪台。只送对方没有的提交：打成 git bundle，分块传过去，对方核对整个文件的 SHA-256 后才交给 git。提交在对方放进 `<本机名>/<分支>`；不会丢掉对方任何东西时，分支也跟着前移：能快进，并且分支是当前检出的、已跟踪的文件没有改动时，文件一起更新。对方在这个分支上有自己的提交，或者有改动的文件时，分支保持不动，回复里说明原因，由那边自己合并或变基。路径按对方机器解释（`~` 是对方的家目录）。送到对方已有的仓库时，两边至少要有一个相同的根提交（第一个提交），否则拒绝；对方仓库还没有提交时不受这条限制。浅克隆的仓库不能送（它没有早期历史），会提示先 `git fetch --unshallow`；Git LFS 只送指针文件，不送内容。本机未提交的文件不会送，回复里会写出个数。对方的状态栏会提示收到了什么，事件日志也会记一笔。`link-push-limit`（默认 200M）限制一次的大小，两边各自检查；两边都要装 git。agent 可以通过 MCP 的 `push_repo` 做同样的事。设计见 [docs/design/link-push.md](docs/design/link-push.md)。

### 把项目和 agent 的对话带到另一台电脑

Claude Code、Codex、pi 的对话只存在它们运行的那台电脑上。`send-agents` 把一个项目连同它的对话送到配过对、并且给了本机 `--full` 的电脑上，到那边可以接着聊：

```powershell
keepane send-agents 100.64.0.3:7681 -n         # 只列出会送什么，不送
keepane send-agents 100.64.0.3:7681            # 送这个项目和它的对话
keepane send-agents                            # 以后再送：只送变了的，送到同一个文件夹
keepane send-agents 100.64.0.3:7681 -s 9516c53b   # 只送 id 以此开头的对话
keepane send-agents -l                         # 送出去和收进来的都有哪些
```

在仓库里运行时，提交按 `push` 的方式送，再加上 git 列出的改动过和新加的文件（被忽略的文件不送）；不是仓库的文件夹整个送，跳过 `node_modules`、`target` 这类生成目录。对话里的 `cwd` 改成对方的文件夹。第一次送到对方的 `~/keepane/from/<本机名>/<项目名>`（在它的 `link-clone-dir` 下），回复的最后写出在那边怎么接着聊：

```text
go on there: cd /home/me/keepane/from/laptop/app
  claude --resume 9516c53b-ede9-4566-9d6a-76117964e69b
```

两边都记下这个文件夹在哪里。再送时送到同一个文件夹，只送变了的部分：对方已有开头的对话，只送新增的结尾。从那边送回来时，项目回到它原来的位置。对方的东西不会丢：上次送过之后对方改过的文件保留不动，送过去的那份放在旁边，叫 `<文件名>.from-<本机名>`；对方也接着聊过的对话（哪怕只是打开过一次，resume 也会往里写）作为一段新对话送过去，换一个新 id。全部内容打成一个 gzip 流，分块传过去，整体核对；`link-agents-limit`（默认 1G）限制大小，两边各自检查。

对话里可能有密钥：agent 读过的文件、运行过的命令和输出。link 的请求有签名，但不加密：请在 Tailscale 上用，或只在可信的网络里用。设计见 [docs/design/agent-sync.md](docs/design/agent-sync.md)。

## 手册

`keepane man` 以 Markdown 格式打印完整手册（所有命令、默认按键、配置、环境变量和文件位置），内容就是 [docs/keepane.1.md](docs/keepane.1.md)，可以直接阅读，也可以交给程序或 AI 去读。`keepane man --roff` 把它输出成 man 页面；用 Homebrew 安装会自动装好，所以可以直接用 `man keepane` 查看。手册列出了每个选项、格式变量、环境变量和 MCP 工具，测试保证一个不漏。keepane 1.x 保留哪些、不保证哪些（群聊在某个版本宣布稳定之前都是试验性的），见 [docs/compatibility.md](docs/compatibility.md)。

## 配置

keepane 只读自己的配置，不会去读 `~/.tmux.conf`。想沿用 tmux 的配置，就手动导入一次：

```bash
keepane import-config -n     # 先看看会写进去什么，不改任何文件
keepane import-config        # 从 ~/.tmux.conf（或 ~/.config/tmux/tmux.conf）导入
keepane import-config some.conf -o ~/.keepane.conf   # 任何配置文件，写到指定位置
```

每一行都按 keepane 启动时读配置的方式试一遍。能用的原样写进去（续行和 `%if` 块保持原来的结构，每个分支都检验过）；用不了的以注释形式写进去，并注明原因：TPM 和所有 `@` 开头的插件设置（tmux 的插件在 keepane 里不会运行）、tmux 有而 keepane 用不上的选项（`escape-time`、`mode-keys` 这些）、给 `MouseDragEnd1Pane` 这类鼠标“键”的绑定（keepane 的鼠标行为是固定的）、会执行程序的命令（`run`、`if-shell`：导入时什么都不执行），以及 keepane 不接受的写法。导入写进 keepane 正在读的那个配置文件（一个都没有就新建 `~/.keepane.conf`），并告诉你写到了哪里；同一个文件导入过一次，再导入会被拒绝。已经在运行的 server 只在启动时读配置，用 `keepane source-file ~/.keepane.conf` 可以立刻生效。

配置文件是 `~/.keepane.conf`（也可以放 `~/.config/keepane/keepane.conf`，或者用 `KEEPANE_CONFIG` 环境变量指定；Windows 上 `~` 就是 `%USERPROFILE%`），一行一条命令，就是 tmux 那种写法：

```tmux
set -g prefix C-a
set -g default-shell wsl          # Windows：pwsh（默认）、powershell、wsl、cmd 或可执行文件路径；其他系统：$SHELL（默认）或路径
# set -g default-command "wsl.exe -d Ubuntu"
set -g mouse on
set -g history-limit 10000
set -g status-position top
set -g status-style fg=black,bg=colour39
set -g pane-active-border-style fg=colour39
set -g base-index 1               # 窗口和 pane 都从 1 开始编号
set -g pane-base-index 1
set -g repeat-time 500            # `bind -r` 的键在多久之内还能接着按；0 就是关掉
set -g prefix-hint on             # 前缀之后迟迟没按键，弹出按键提示面板
set -g prefix-hint-delay 500      # 等多久才弹，毫秒（0：立刻）

set -g remain-on-exit on          # 程序退出后 pane 留着，告诉你它是怎么没的（failed：只在出错退出时留着）
set -g save-history 500           # 每个 pane 存多少行给 `resume` 用；0 就是不存，all 是整段 scrollback
set -g monitor-activity on        # 后台窗口有输出就在状态栏标 `#`
set -g monitor-bell on            # 响铃标 `!`；默认就是开的
set -g monitor-silence 60         # 60 秒没动静标 `~`；0 是关掉
set -g visual-bell on             # 用状态栏提示代替真的响铃
set -g agent-cost off             # 不下载价目表，pane 里的 agent 不显示花费（默认开）
set -g git-command C:\Tools\git\cmd\git.exe  # 读仓库信息用的 git（默认：自动找）
set -g done-after 60              # 命令跑满一分钟才通知（见"pane 完成时通知你"）

set -g pane-timestamps on         # 每条命令的时间显示在行尾（prefix C-t 切换）
set -g log-history on             # 输出存盘，每个 pane 每天一个文件（prefix / 翻看）
set -g log-history-days 30        # 留几天；0 永久保留（log-history-dir 改存放位置）
set -g undo-kill-time 10          # 关掉的 pane / 窗口保留几秒可以找回（prefix u）；0 不保留
set -g keep-zoom off              # 切到别的 pane 就取消最大化，和 tmux 一样（on：最大化跟着走）
set -g pane-border-lines single   # pane 之间的分隔线：heavy（默认，粗线）、single、double 或 simple（ASCII）
set -g pane-frames on             # 每个 pane 一个圆角边框，pane-border-format 的文字写在上边框（默认关：边框四周各占 1 格）
set -g animation off              # 不要焦点框飞过去的动画，也不要列表选中条的拖尾（animation-time 160：毫秒数，0 到 10000）
set -g clock-mode-animation bars  # 时钟下方：pulse、matrix、bars、fire、starfield、sharks、bonsai、sea、cat、dino、penguins、synthwave、fireworks、owl、bees、train、random（默认）、cycle 或 off
set -g clock-mode-look dots       # 用 dots、blocks、binary、ascii、lines 或 dither 字符画；plain（默认）用动画自己的字符
set -g clock-mode-face analog     # 时间画成表盘；也可以是 smooth、segments、blocks（默认）
set -g clock-mode-zones "Asia/Shanghai,America/Los_Angeles"  # 时钟日期下方显示其他地方的时间（IANA 名称，也可以只写城市：tokyo）
set -g dashboard-icons nerd       # dashboard 的 [0] Files 用 Nerd Font 图标标出类型（默认 emoji）
set -g web-upload-dir keepane-uploads  # 手机网页 📎 上传的文件放哪里：pane 目录下（写绝对路径就固定放那里）
set -g web-upload-max 2G          # 单个文件最大多少（字节，或带 K、M、G）

bind | split-window -h
bind - split-window -v
bind -r C-h resize-pane -L 5      # -r：按一次前缀之后可以连着按
bind -n M-Left previous-window     # -n：不用按前缀
bind -n M-Right next-window
bind r source-file ~/.keepane.conf

# 选项名和命令名一样可以缩写，只要不产生歧义：
# set sync          = set synchronize-panes（不给值就是切换）
# set mon-act on    = set monitor-activity on（按 - 分段各写前缀）
# set mou           = 翻转 mouse
# set mon           会报歧义，并列出三个 monitor-* 让你选

set -ag status-right " | keepane"    # -a 是往原值后面追加，不是覆盖
source-file ~/.keepane/themes/nord.conf
```

### 主题

keepane 默认是纸上写字的样子（`paper-dark`）：pane 用 dfine.tech 夜间代码块的配色（Vitesse Dark，底色是偏暖的近黑），状态栏是淡墨色，全屏只有一种强调色朱砂，用在会话名色块、当前窗口和当前 pane 的描边上。仓库里的 `themes/` 还放了几套现成配色（Nord、Gruvbox dark、Dracula、Catppuccin Mocha、Tokyo Night、Tokyo Day，以及浅色的 Prism、Citrus、Aurora、Synth Day），Paper Dark 本身也有一份方便改，另外 `plain.conf` 是 tmux 那种朴素的绿色状态栏。它们就是普通的 keepane 命令文件，`source-file` 一下就行，想改直接改：

```tmux
source-file ~/.keepane/themes/dracula.conf
source-file ~/.keepane/themes/plain.conf   # 换回 tmux 的样子
```

<p align="center">
  <img src="docs/img/themes.webp" width="900"
       alt="17 套内置主题，每套都是同样的两个窗口、三个 pane：paper-dark、paper、terminal；tokyo-night、tokyo-day、nord、gruvbox-dark、catppuccin-mocha、dracula；prism、citrus、aurora、synth-day；y2k-sky、y2k-candy、y2k-goth、y2k-netcafe">
</p>

手机网页在配色之外，还有自己的 9 种样式：

<p align="center">
  <img src="docs/img/styles-zh.webp" width="800"
       alt="手机网页的聊天在 9 种样式下的样子：默认、清爽、紧凑、活泼、液态玻璃、强交互、手绘、终端、柔光浮雕">
</p>

内置十七套主题，一个选项就能切换（手机页面上也能切）：默认的 `paper-dark` 和它的浅色版 `paper`（白纸，像 dfine.tech 白天的代码块）；`terminal`，所有颜色都用终端自己的（文字、背景和 16 色都跟着终端，终端的半透明、背景图和主题都会透出来，换终端主题时 keepane 跟着变）；0.37 及以前的默认 `tokyo-night` 和它的浅色版 `tokyo-day`；四套带两种强调色的浅色主题，手机页面把它们画成从一种渐变到另一种：`prism`（电光紫到青绿）、`citrus`（血橙到品红）、`aurora`（青绿到靛蓝）、`synth-day`（亮粉到海蓝）；还有 `nord`、`gruvbox-dark`、`catppuccin-mocha`、`dracula`；以及四套 Y2K 主题，取 2008 年网吧和聊天软件的气质，状态栏像聊天软件显示好友那样写当前 pane 的 agent（`[在线]`、`[忙碌中]`、`[等你回话]`）：浅色的 `y2k-sky`（白底天蓝栏）、`y2k-candy`（糖果粉），深色的 `y2k-goth`（黑底玫红紫，状态字用火星文）、`y2k-netcafe`（CRT 青绿）。Y2K 主题还有自己的形状：每个 pane 顶上一条标题栏（编号、标题和 agent 的在线状态），线型和窗口列表的位置也各不相同：`y2k-sky` 双线、窗口画成按钮；`y2k-candy` 细线、小花、窗口列表居中；`y2k-goth` 粗线、匕首、窗口列表靠右；`y2k-netcafe` ASCII 线、窗口列表正中。你自己设的形状（`pane-border-lines`、`pane-border-status`、`pane-border-format`、`status-justify`）换主题时会保留，`set -u` 还给主题。除了 `terminal`，别的主题都给 pane 画自己的背景色，终端会把它画成不透明的。

```tmux
set -g theme paper
```

自己的主题放在 `~/.keepane/themes`（`theme-path`）里，文件名是 `主题名.conf`：每行一条 `set -g`，和内置主题一样，只能设主题会设的选项（颜色、状态栏、边框）；没写的选项用 `paper-dark` 的，所以换主题时照样整套替换。每次 `set -g theme 主题名` 都重新读文件，所以 `theme-path` 要写在它前面（`save-settings` 会按这个顺序写）；和内置主题同名的文件不算。`list-themes` 列出所有主题；`pick-theme` 打开主题列表，光标或鼠标移到哪个就立刻换成哪个，Enter 保留，Esc 换回打开前的样子。设置板（`prefix g`）和手机页面里也能选到自己的主题。这三处都按组列主题：keepane 自己的、经典配色、双色渐变、Y2K、你自己的；手机页面上每个主题旁边有一块色样。

每套主题都在开头把颜色各命名一次：`@paper`（pane 底色）、`@ink`（pane 文字）、`@bar` 和 `@soft`（状态栏和它的文字）、`@muted`、`@line`（边框）、`@accent`、`@warn`、`@pick`（选中行的底色：强调色混进底色，主题文字在上面看得清；自己的主题设了底色或强调色、没设 `@pick` 时，用它们算出一个）；后面的行写 `#{@accent}` 这样的引用。选项的值里写 `#{@名字}`，在设置这个选项的那一刻替换成那个 `@` 选项当时的值（没设过的名字原样保留；密钥原样保存；只改 `@` 颜色不会让 `theme` 变成 `custom`）。所以自己的主题可以从一份副本开始、改一处颜色就全改，也可以只设 `@` 颜色、其余沿用 paper-dark 的。

每套主题都自己画 pane 的颜色，在哪个终端里看都一样：设置 `window-style`（pane 的默认文字色和背景色，和 tmux 一样）和 `pane-colours`（程序用的 16 种颜色，也就是调色板的前 16 个）。文字颜色（黑色除外，程序一般把黑色用在色块上）在 pane 和状态栏上的对比度都不低于 4.5:1，线条不低于 3:1（WCAG AA），测试逐套主题、逐段状态栏颜色检查。原配色达不到的颜色（Nord 的红、多数主题的暗灰）只调了亮度，每个主题文件里写明调了哪些。主题会同时设置这些颜色和状态栏、边框，所以先设主题，自己的改动写在它后面。这些选项只要有一个用别的方式改过（加载主题文件、手动设置），外观就不再是哪套内置主题，`show -gv theme` 会显示 `custom`。想在别的主题下让 pane 用终端自己的颜色：`set -g window-style default` 加 `set -g pane-colours ""`。

默认外观用的是 24 位真彩色。在不支持真彩色的终端上（macOS 自带的 Terminal，除非它声明了 `COLORTERM=truecolor`），keepane 会自动换成 256 色里最接近的颜色，keepane 自己的界面和 pane 里程序的输出都一样。

`.tmux.conf` 里常见但 keepane 用不上的选项（`escape-time`、`focus-events` 这些）如果还是被设置了（比如用 `source-file` 读了一份 tmux 配置），会被接受然后忽略；`import-config` 不会导入它们。`default-terminal`（不设就是 `xterm-256color`）是 Linux 和 macOS 上 pane 拿到的 `TERM`；Windows 上终端由 ConPTY 安排，这个选项不起作用。

### 设置板

`C-b g`（弹窗）或 `keepane settings`（任何终端）把所有选项分进 9 个框：Look（外观）、Status line（状态栏）、Keys（按键）、Windows and panes（窗口和 pane）、Sessions and history（会话和历史）、Alerts（提醒）、Agents and messages（agent 和消息）、Machines, web, Feishu（其他机器、网页、飞书）、System（系统）。框的位置固定：`z` 把当前框放大到整个板（多显示每项的默认值、谁设的、能填什么），`z` 或 `Esc` 还原；框不能移动、隐藏或删除。

- `j`/`k` 选项，`Tab` 或 `1`-`9` 换框，`/` 筛选，`m` 只看和默认值不同的。
- `←`/`→` 直接选：开关、枚举（`theme`、`pane-border-lines`）、按步长加减的数字、颜色。其余的按 `Enter` 在底行输入；密钥显示成圆点，前缀键直接按下新键。`r` 恢复默认。
- 在放大的框里输入格式串（`status-left`、`pane-border-format` 等）时，下面每按一个键就显示它展开后的样子，带颜色（命令行用 `show-format` 也能看）。里面的 `#(命令)` 在这里不会运行，敲到一半的命令不会被执行。
- Keys 框在选项下面列出 prefix 表的每个键（`C-b c  new-window`）。选中一条按 Enter，再按下它要换到的键；那个键已被占用时两行都标红，再按 Enter 交换。`r` 放回你的配置文件给它的位置。
- 改动马上生效（弹窗后面的状态栏就能看到），标 `●`，按 `w` 才写进 `~/.keepane/settings.conf`（`settings-file`）。keepane 先运行 `~/.keepane.conf`，再运行这个文件；设置板从不改 `~/.keepane.conf`，你写的注释、`%if` 块和顺序都保持原样。这个文件也可以手改，改完按 `R`：所有选项先回到默认，再运行两个文件（会先问）。

`show-settings` 列出每个选项的值和最后是谁设的（配置文件的哪一行、`theme paper`、`set`）；`set -gu 选项名` 把一个选项恢复默认。设计见 [docs/design/settings.md](docs/design/settings.md)。

### 环境变量

`set-environment 名字 值` 给每个 pane 拿到的环境变量加一个或改一个，`set-environment -u 名字` 去掉它。之后新开的 pane 一启动就有。已经开着的 shell 在下一次显示提示符时拿到这个变化（PowerShell、bash、zsh、fish 和 `wsl.exe` pane 里的 shell，通过 keepane 的提示符钩子），之后它运行的程序都有。已经在跑的程序还是启动时的环境：一个程序改不了另一个程序的环境，要新值就重启它（`respawn-pane -k`）。shell 自己在启动后（或这个名字上次变化后）设的值不会被覆盖。这张表和会话存在一起，服务器重启后还在；`~/.keepane.conf` 先读，它设的名字以它为准。

服务器启动时就带着的变量，`-u` 也能去掉：新 pane 从服务器自己的环境开始，而服务器的环境来自启动它的那个 shell。比如从 agent 的 shell 启动的服务器带着它的 `NO_COLOR=1`，pane 里遵守这个约定的程序就不显示颜色；`set-environment -u NO_COLOR` 之后新开的 pane 就恢复颜色。去掉的名字在服务器重启后也保持去掉。

```tmux
set-environment GOPROXY https://goproxy.cn    # 每个 pane 从下一次提示符起都有
set-environment -u GOPROXY                    # 再去掉
set-environment -u NO_COLOR                   # 服务器启动时就带着的，也能去掉
```

一个 pane 也可以有自己的变量：`set-environment -t PANE 名字 值`（`-u` 只在这个 pane 里去掉），或者在建 pane 时用 `-e 名字=值`（`new-session`、`new-window`、`split-window`、`respawn-pane`）。它们优先于那张表，同样在下一次提示符时进到这个 pane 的 shell，和 pane 一起保存，`resume` 时随 pane 恢复，pane 被关掉就没了。`show-environment -t PANE` 列出它们。别的机器上的 pane（那台机器给了本机 `--full`）也一样：命令发到那台机器，变量存在 pane 运行的那台机器上；那边的 keepane 早于 1.15 时，它会回答不认识这个命令。

```tmux
split-window -e AWS_PROFILE=staging          # 这个 pane 用 staging
set-environment -t %3 AWS_PROFILE prod       # 那个 pane 用 prod，从下一次提示符起
```

shell 自己设的（`export`、`$env:`、`source` 进来的文件）属于 shell 自己：keepane 看不到，也不保存。看起来像密钥的值（名字里有 `KEY`、`TOKEN`、`SECRET`、`PASSWORD`，或者值像 `sk-...`）照样保存，keepane 会提示：文件里是明文（Unix 上只有你能读）。这类值最好放在 shell 的启动文件或密码管理器里。

`prefix e` 用彩色显示：先是 `set-environment` 设的变量，再是 keepane 自己在每个 pane 里设的（`KEEPANE`、这个 pane 自己的 `KEEPANE_PANE`、带 keepane 目录的 `PATH` 等），去掉了哪些名字，以及当前 pane 自己的变量。脚本用 `keepane show-environment` 拿到普通的 `名字=值` 行。

所有窗口和 pane 命令都支持 tmux 风格的 `-t`：`session`、`session:window`、`:window`、`session:window.pane`，窗口那一段可以是编号、名字、`+`、`-` 或 `!`。`%N` 是按编号指定 pane（`list-panes` 里显示的那个），别的 pane 增减时它指的还是同一个；`list-panes -F` 按格式串逐个 pane 输出。

### 状态栏

`set -g pane-border-status top`（或 `bottom`）会在每个 pane 的边框上放一行 `pane-border-format` 的内容，默认是 pane 编号和标题，当前 pane 加粗；`ai` 或 `shell` 模式的 pane、以及程序已退出的 pane，后面再写它在做什么（`busy` 黄、`idle` 绿、`exited` 红、`typing` 青，其余暗色，和 dashboard 一样）。

有主题时，不是当前的 pane 背景比当前 pane 暗一点（`pane-dim`，默认开；`set -g pane-dim off` 关掉）。内置主题的状态栏只在工作模式不是 `normal` 时才显示它；终端窄时先藏不那么要紧的：不到 120 列藏 CPU、内存和电池，不到 100 列再藏目录。

keepane 自己界面的颜色有单独的选项，和程序用的 16 色分开：`mode-style`（列表、菜单、dashboard、设置面板里选中的一行，选中的块；每套主题都设置它，主题文字色铺在 `@pick` 上，paper-dark 的是 `fg=#cecabe,bg=#3f2624,bold`）、`message-style`（提示和消息；默认 `fg=brightwhite,bg=black`）、`popup-border-style`（弹窗、菜单、面板的边框；默认空，各用自己的颜色）。写法和 tmux 一样（`fg=`、`bg=`、`bold`、`dim`、`italics`、`underscore`、`reverse`、`no…`、`none`、`default`）。

`status-left`、`status-right`、`window-status-format`、`window-status-current-format`、`pane-border-format` 接受 tmux 的格式串：`#S` session 名，`#W` 窗口名，`#I` 窗口编号，`#P` pane 编号，`#T` pane 标题，`#H` 主机名，`#F` 标记，`#{session_name}` 这种长写法，`#{?条件,真,假}` 条件（条件可以是变量名，也可以是 `变量==值` / `变量!=值`），`%H:%M` 之类的时间字段，`#[fg=colour39,bg=black,bold]` 改样式，还有 `#(命令)`：每隔 `status-interval` 秒（默认 15）跑一次，取输出的第一行（`display-message -p`、`jobs -F` 这种一次性命令会当场跑，最多等 3 秒）。`status-left-length` / `status-right-length` 限制长度。`status-justify left|centre|right|absolute-centre` 决定窗口列表放在哪，`window-status-separator` 是窗口标签之间的分隔（默认一个空格）。窗口多到放不下时，右端保持完整，当前窗口和它周围的窗口占用剩下的位置，两端有空位时用 `<`、`>` 标出有窗口被省略（同 tmux），被省略的窗口里有提醒时，那一侧的标记反色显示；只有右端长到放不下当前窗口时，右端才让出位置，而且只让出当前窗口和标记需要的宽度，从开头截断并标上 `…`，末尾的时钟保留。

```tmux
set -g status-right "#[fg=yellow]#(pwsh -NoProfile -c (Get-Date).ToString('HH:mm'))#[default] #H"
```

可用变量按类别列出：

- session：`session_name` `session_id` `session_windows` `session_attached` `session_created`
- window：`window_name` `window_id` `window_index` `window_panes` `window_active` `window_last_flag` `window_zoomed_flag` `window_width` `window_height` `window_bell_flag` `window_activity_flag` `window_silence_flag` `window_flags`
- pane：`pane_index` `pane_id` `pane_title` `pane_current_command` `pane_start_command` `pane_current_path` `pane_width` `pane_height` `pane_active` `pane_dead` `pane_dead_status` `alternate_on` `mouse_any_flag` `pane_synchronized` `pane_in_mode` `pane_passthrough` `pane_pid` `pane_start_time` `pane_activity` `pane_dead_time` `pane_last` `pane_mode` `pane_top` `pane_left` `pane_bottom` `pane_right` `pane_at_top` `pane_at_bottom` `pane_at_left` `pane_at_right` `cursor_x` `cursor_y` `history_size` `history_limit`
- client：`client_width` `client_height` `client_name` `client_session` `client_created` `client_activity` `client_prefix`
- server：`host` `host_short` `socket_path` `version` `pid`。另外还有 `session_activity` `session_last_attached` `window_activity` `window_start_flag` `window_end_flag` `window_layout`。

系统信息直接从进程读取，无需 `#(命令)`：`cpu_percentage` `ram_percentage` `ram_used` `battery_percentage`（没电池就是空）`battery_charging` `uptime`。其他常用变量：`git_branch`（pane 所在目录的分支，读 `.git` 得来，不在仓库里就是空；`git_marks` 等其他 `git_*` 见 [pane 所在仓库的 git 信息](#pane-所在仓库的-git-信息)）、`pane_current_path_short`（家目录写成 `~`）、`pane_pid_command`（pane 里此刻在跑的程序，编译时是 `cargo`）、`pane_output_count`（pane 输出过多少次；脚本比较前后两次的值就知道有没有新输出，只精确到秒的 `pane_activity` 做不到）。`keepane_update` 是每日检查发现的新版本号。`agent_*` 变量说的是 pane 里跑的 agent（见 [agent 用了多少、花了多少](#agent-用了多少花了多少)）。

网络：`local_ip` 是本机上网所用的地址（向系统查询，不发送任何数据），`public_ip` 是外网看到的地址。后者只有外部服务知道，所以只有当某个正在显示的格式用到 `#{public_ip}` 时，keepane 才会去问（`api.ipify.org`，每 10 分钟一次）；没用到就不会问任何人。默认外观里两者都没有，想显示就加上：

```tmux
set -ag status-right " #{local_ip} #{public_ip}"
```

默认的 `status-right` 用的是系统信息那几个变量（完整写法见 `themes/paper-dark.conf`，它就是默认外观；tmux 那种朴素的见 `themes/plain.conf`）；`set -g status-right ...` 整条换掉，`set -g status off` 整行关掉（之后提示和消息临时显示在最底下一行）。

比较运算与 tmux 一样：`#{==:a,b}` `#{!=:a,b}` `#{<:a,b}` `#{>:a,b}` `#{<=:a,b}` `#{>=:a,b}` `#{&&:a,b}` `#{||:a,b}`、`#{m:通配符,文本}`（`m/i:` 忽略大小写）得到 `1` 或 `0`，可以做 `#{?…}` 的条件，也可以做配置文件里 `%if` 的条件。

修饰符也与 tmux 一样：`#{=10:pane_title}` 取前 10 个字符，`#{=-10:…}` 取后 10 个，`#{b:pane_current_path}` 取文件名部分，`#{d:…}` 取目录部分，`#{t:session_created}` 把时间戳显示成时间，`#{s/foo/bar/:…}` 替换，可以套着用（`#{=8:b:pane_current_path}`）。

## 插件

插件结构与 tmux 类似：一个目录，里面放一个 `<名字>.keepane`（或 `plugin.keepane`）写 keepane 命令，再放上它需要的脚本，什么语言都行。脚本要和 keepane 说话就调命令行：环境变量 `KEEPANE` 是 socket 名，`KEEPANE_PANE` 是所在 pane，所以脚本里写 `keepane -L $env:KEEPANE display-message ...` 就能找到对的 server。

```tmux
# ~/.keepane.conf
set -g plugin-path ~/.keepane/plugins       # 默认就是这里
set -g @plugin demo                       # 加载 ~/.keepane/plugins/demo/demo.keepane
set -g @plugin C:\src\my-plugin           # 也可以直接给路径（目录或文件）
```

插件文件里能用配置文件的全部命令，再加上：

- `run-shell [-b] [-t target] 命令`：通过 pwsh 跑一条命令，带着 keepane 的环境变量，跑完把输出显示出来（`-b` 就不管输出了）。
- `set-hook -g <钩子> <命令>`：某件事发生时执行一条命令。钩子有 `after-new-session`、`after-new-window`、`after-split-window`、`after-select-window`、`after-select-pane`、`after-kill-pane`、`client-attached`、`client-detached`、`pane-exited`、`pane-done`（见"pane 完成时通知你"）。`set-hook -gu <钩子>` 取消，`show-hooks` 查看。
- `set -g @随便什么 值` 存一个插件自己用的选项，`show-options -gqv @随便什么` 读回来（脚本里：`keepane -L $env:KEEPANE show-options -gqv @随便什么`）。
- 状态栏里的 `#(命令)`，见上面。
- 运行时 `load-plugin 名字或路径`、`list-plugins`。

以下插件在状态栏显示 agent 任务进度，并用 `prefix A` 打开日志：

```tmux
# ~/.keepane/plugins/agent-status/agent-status.keepane
set -g status-right "#[fg=cyan]#(pwsh -NoProfile -File ~/.keepane/plugins/agent-status/summary.ps1)#[default] %H:%M"
set -g status-interval 5
bind A run-shell "pwsh -NoProfile -Command Get-Content $env:TEMP\agent.log -Tail 30"
```

脚本和按键绑定中还可使用这些命令（`keepane list-commands` 会全部列出来，命令名写前缀就行）：

- `pipe-pane [-o] [-I] [-O] [-t 目标] [命令]`：把 pane 打印的所有东西灌进一个命令的标准输入（`-O`，默认）；不给命令就是停。`keepane pipe-pane "$input | Add-Content build.log"` 就能一边编译一边留日志（PowerShell 会先把输入读完再跑，所以这个文件是管道停下时才写；想逐行落盘用 `cmd.exe /c findstr ... > 文件` 这种命令）。`-I` 反过来：命令打印什么就往 pane 里敲什么，命令输出完管道就结束（`-IO` 两个方向都要）。
- `wait-for [-L|-U|-S] 通道`：挂在那儿等别人发信号（或者解锁），两个脚本可以互相等：一边 `keepane wait-for ready`，另一边 `keepane wait-for -S ready` 放行。
- `wait-output [-t pane] [-a] [-i] [-w 时长] 文字...`：等到这个 pane 打出一行含其中任一段文字，打印这一行，退出码 0。比如先起开发服务器，等它开始监听再跑测试，不用反复 `capture-pane`：

  ```sh
  keepane send-keys -t dev 'npm run dev' Enter
  keepane wait-output -t dev -w 2m 'Local:' 'error' && npm test
  ```

  只算光标之后新出现的内容（开始等之后才敲进去的命令也算，因为它显示在 pane 里）；`-a` 把 pane 里已有的内容也算上，全屏程序则按它当前的屏幕算。`-i` 不分大小写；`-w` 到时间就放弃（`90`、`2m`、`1h`），退出码 1，pane 里的程序结束或 pane 被关掉时也一样。agent 用 MCP 工具 `wait_output`。
- `display-menu [-T 标题] 名字 键 命令 ...`：在窗口上弹个菜单，名字给空字符串就是一条分隔线。`display-popup [-E] [-w 宽] [-h 高] [-x 列] [-y 行] [-d 目录] [命令]` 是在窗口上开个小框跑程序（`-E` 程序退出就关，`-C` 从外面关掉；`-x` / `-y` 可以是列号/行号、百分比、`C` 居中、`R` / `B` 贴右边/底边，不给就居中）。
- `choose-client`：列出连着的客户端，选一个踢下线。
- `send-keys -X <copy 命令>`：用脚本开 copy mode 干活（`search-backward`、`begin-selection`、`copy-selection` ……名字和 tmux 一样）。
- `capture-pane -p [-e] [-J] [-S -N]`：把 pane 的内容打出来，`-e` 连颜色一起，`-J` 把被折行的长行拼回一行，`-S -N` 带上 N 行回滚（`-S -` 全部）。
- `find-text 关键词`：在所有 pane 打印过的内容里找，告诉你在哪个 pane、往回第几行：`ft:0.0  -8  REDIS-TIMEOUT-here`。`-C` 区分大小写，`-t` 限定 session 或窗口，`-n` 限制每个 pane 最多几条，`-H` 连历史日志的每一天也一起搜（每条带上日期和行号）。keepane 的 `find-window` 只搜窗口名和标题。
- `jobs`：任务板。整个 server 上每个 pane 一行：程序还在跑还是已经退出（退出码多少）、跑了多久、多久没有输出、pid、命令、目录。`-t session` 只看一个 session；`-F 格式` 自己定输出（`#{pane_start_time}`、`#{pane_activity}`、`#{pane_dead_time}` 是原始时间戳）。`prefix B`（`choose-jobs`）是同一张板的可操作版：`Enter` 跳到那个 pane，`x` 杀掉，`r` 重启，开着的时候行会原地刷新。

  ```
  PANE       STATE    UP     IDLE   PID    COMMAND       DIR
  build:0.0  running  2h13m  4s     21608  cargo build   C:\src\keepane
  web:0.0    exit 1   2h13m  1h02m  28748  npm run dev   C:\src\site
  ```
- `record [-t 目标] out.cast`：从现在起把这个 pane 打印的一切写成 [asciinema](https://asciinema.org) v2 文件（连窗口尺寸变化一起）；`record -t 目标` 不带路径就是停。`asciinema play` 能回放，也能上传或嵌进网页。
- `notify [-T 标题] 消息`：弹一个 Windows 桌面通知（toast，通知中心里以 keepane 自己的名字出现）；`set -g notify on` 之后每次告警都弹，终端被别的窗口盖住时也能收到。告警的通知带一个“Go to pane”按钮：点了打开一个 `keepane://` 链接，执行 `focus-pane`，让所有接着的客户端切到那个 pane 并把窗口提到前面（尽力而为：Windows Terminal 不一定允许别的进程把它拉到前台）。第一次弹 toast 会在 `HKCU\Software\Classes` 下登记两个键（AppUserModelID 和 `keepane:` 协议），不碰系统范围；弹不出 toast 时退回托盘气泡。
- `focus-pane %N`：单独用这条命令，所有接着的客户端都切到 pane `%N`（`list-panes` 和 `#{pane_id}` 显示的那个 id）。

窗口和 pane 相关的命令都接受 `-t 目标`，写法和 tmux 一样：`session`、`session:窗口`、`:窗口`、`session:窗口.pane`，窗口那段可以是编号、名字，也可以是 `+`、`-`、`!`。只有 `select-pane` 例外，它的 `-t` 跟的是要跳到哪个 pane（`next`、`last` 或编号），和 `-L` `-R` `-U` `-D` 是一类。

## 它是怎么工作的

`keepane` 命令本身是客户端。首次运行会启动后台 server（`keepane __server`），由 server 管理所有 session。两者通过按用户隔离的通道通信：Windows 上是命名管道（`\\.\pipe\keepane-<用户名>-<socket>`），其他系统上是 Unix socket（`keepane-<uid>/<socket>`，位置见“安装”）；用 `-L` 指定 socket。

每个 pane 使用一个伪终端（Windows 上是 ConPTY）。server 用 `vt100` 维护终端画面，将可见 pane、边框和状态栏合成一帧，只向客户端发送变化的格子；客户端再用 VT 序列写入控制台。最后一个 session 结束后，server 退出。Windows 上，server 启动时会尽可能脱离创建它的 job，避免从 SSH 启动时随连接断开而退出；Linux 和 macOS 上，server 自成一个会话，终端或 SSH 连接挂断的信号到不了它。

pane 里能看到两个环境变量：`KEEPANE`（socket 名）和 `KEEPANE_PANE`（pane 编号）。pane 里还有 `TERM_PROGRAM=keepane`、`TERM_PROGRAM_VERSION`（keepane 的版本）和 `COLORTERM=truecolor`；启动 server 的那个终端留下的身份变量（`WT_SESSION`、`WT_PROFILE_ID`、`KITTY_WINDOW_ID`、`KITTY_PID`、`ITERM_SESSION_ID`、`LC_TERMINAL`、`LC_TERMINAL_VERSION`）在 pane 里会去掉，和 tmux 设 `TERM_PROGRAM=tmux` 一个道理：pane 里的程序画在 keepane 上，不是外面的终端上，所以 `ut view` 这类按终端选画法的程序不会发 keepane 会丢掉的 sixel 图片；`KEEPANE_GRAPHICS=kitty` 表示 kitty 图片会被保存（见“pane 里的图片”）。`set-environment` 设了它们的话以那个为准。在 pane 里敲 `keepane` 命令会自动连到管着这个 pane 的 server（和 tmux 用 `$TMUX` 一个道理），所以 `keepane ls` 之类不用再写 `-L`。server 日志位于 `%LOCALAPPDATA%\keepane\server.log`，`KEEPANE_LOG=debug` 会记得更详细。超过 5 MB 会改名为 `server.log.1` 再开新文件，跑几个月的 server 日志也最多占 10 MB 左右。

如果按键没有响应（例如前缀键），可在同一终端运行 `keepane show-keys` 再按它：每按一个键，会打印控制台交过来的是什么、keepane 把它认成哪个键，按 `q` 退出。什么都没打印，说明是外面托管终端的程序自己把键吃掉了（比如 VS Code 自己绑了 `Ctrl+B`）。有些宿主把输入当字节转交而不是键盘事件（SSH、一些远程工具），`Ctrl+B` 到这里只是字符 0x02、不带 Ctrl 标志；keepane 按 tmux 的读法解读控制字符，所以它照样是 `C-b`。

命名管道带了只允许当前用户（和 SYSTEM）访问的 DACL，相当于 tmux 那个 0700 的 socket 目录（Unix socket 用的就是这样的目录）。Windows 上每个 pane 都跑在一个 kill-on-close 的 job object 里，其他系统上 pane 的整个会话会被一起挂断，所以 `kill-pane`、`kill-session`、server 退出都会把整棵进程树带走，不留孤儿。客户端写控制台慢的时候，server 不会无限缓冲帧，而是直接改成全量重绘。

`vendor/vt100` 是 vt100 0.16.2 加了一处修复：pane 缩小时刚好切到一个宽字符（比如中文）会越界，详见 `vendor/vt100/KEEPANE-PATCH.md`。server 里任何一条命令 panic 都会记到日志里然后继续跑，不会把 session 全丢了。

## 开发

```bash
cargo test              # 单元测试 + 端到端测试（Windows 上拉起 cmd.exe，其他系统上拉起 sh）
cargo clippy --all-targets
```

CI 在 Windows、Linux、macOS 上都跑这两步。平台相关的代码在 `src/platform/windows` 和 `src/platform/unix`，两边模块一一对应（见 `docs/design/platform.md`）。Windows 上 `tests/console.rs` 会把真的 `keepane.exe` 塞进一个 ConPTY 里跑，所以控制台那条路（raw 模式、备用屏幕、脱离时的清理）不用人坐在键盘前也能测到。

网页有自己的浏览器测试（`web/tests`，用 [e2e](https://github.com/tester-army/e2e) 跑），见 `web/README.md`。

## 还没做的

Linux 和 macOS 上暂时没有 `keepane update`（只提示怎么升级，用 Homebrew 装的就提示 `brew upgrade keepane`）和带“跳到 pane”按钮的桌面通知。

与 tmux 相比，目前有这些差异：

- 多个客户端连接同一 session 时，共享窗口尺寸。`window-size latest|smallest|largest|manual` 决定采用最近使用、最小、最大客户端的尺寸，或只接受 `resize-window` 手动设置。较小的客户端显示自己的视口，可用 `Shift`+方向键（`refresh-client -U/-D/-L/-R`）平移；输入时视口跟随光标，往下跟时光标看得见就到窗口底部。
- hook 仅支持前文列出的事件；`choose-tree` 按子串过滤，不支持 tmux 格式串过滤。
- `display-popup` 中，前缀键仍归 keepane 处理；连按两次可将前缀键发送给弹窗中的程序。

pane 消息：`shell` 工作模式依赖 keepane 的提示符钩子（PowerShell、bash、zsh、fish，以及 `wsl.exe` pane 里的这些 shell），所以 cmd、sh 暂时不会自己接收消息（可以用 `read-message` 取）；keepane 0.15 之前启动的 pane 用的是旧钩子，要重开才行。手机页面能看每个 pane 的收件箱，dashboard 里的任务和事件还没有上手机页面。

命令和按键逐条对照见 `docs/tmux-parity.md`。

## 原名 wmux

0.13.1 及以前的版本名为 wmux。由于 GitHub、winget 和 crates.io 上已有同名项目，0.14.0 起更名为 keepane。名字取自 keep + pane：终端断开后，pane 中的程序继续运行。

从 wmux 过来：

- 到 0.76 为止，keepane 认 wmux 的旧名字，`keepane migrate` 能一次把 wmux 的东西搬过来；从 0.77 起两样都没有了。要么先装一次 keepane 0.76，运行 `keepane migrate`（搬还在运行的 wmux 服务端里的会话、`%LOCALAPPDATA%\wmux` 下的东西、开机启动、Windows Terminal 的 profile、通知链接）；要么手动改名：`~/.wmux.conf` 改成 `~/.keepane.conf`，`WMUX_*` 改成 `KEEPANE_*`，`~/.wmux/plugins` 改成 `~/.keepane/plugins`，`*.wmux` 插件文件改成 `*.keepane`，没有服务端在运行时把 `%LOCALAPPDATA%\wmux` 改成 `%LOCALAPPDATA%\keepane`。
- MSI 会替换掉"应用和功能"里的 wmux。`wmux update` 已经找不到新版了，请从 Releases 手动装一次 keepane。用 scoop 的话：`scoop uninstall wmux`，再装 keepane 的清单（见“安装”一节）。
- 仓库搬到了 github.com/newdee/keepane（旧链接会跳转过去），网站在 dfine.tech/keepane。
- `$PROFILE` 里的 `tmux` 或 `wmux` 别名要改成指向 keepane。
