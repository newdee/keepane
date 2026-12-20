# 验收记录（三轮干净）

> 项目在 0.14.0 由 wmux 改名为 keepane（原因见 README「原名 wmux」一节）。第五十一次及以前的记录保留当时的名字 wmux。

规则：每轮 = 一次 review（换视角）+ 一次全量测试。发现问题即修，该轮不计数，重新开始。
连续三轮零发现才算通过。

测试基线命令：`cargo test`（lib 单元 + tests/e2e.rs 管道级 + tests/console.rs 真实 ConPTY）、`cargo clippy --all-targets`。


## 更早的记录

这里只留最近 10 条的全文（2026-12-20 清理）。更早的全文在 git 历史里：`git show e2b5feb:docs/acceptance.md`。下面每条一行，是索引；第 1 到 52 次是 0.14.0 以前（wmux）的记录，没有编号标题。

- 53. 改名提交在 CI 上失败：配置错误浮层的临时路径被截断
- 54. pane 之间的消息、工作模式、观测平台、MCP、dashboard（0.15.0）
- 55. 验收后的修改：权限化繁为简、按键抬起不算打字
- 56. CI 上 shell 输出截取混进命令回显
- 57. README 与项目描述改为新定位（keep pane，pane 是 actor）
- 58. 从 SSH 启动的 server 随连接断开而结束
- 59. README 去掉 AI 产品腔：先讲 pane 一直在，再讲传消息，agent 放后面
- 60. README 按用户改写的中文版重排，英文照译，网站导语同步
- 61. display-panes 数字看不见；每个 PowerShell pane 各有命令历史
- 62. 网站章节按 README 的叙事重排
- 63. 按用户安装的 MSI；SSH 下 update 不再卡在看不见的权限框
- 64. 平台拆分（纯重构）；pane 身份只对自己的 server 有效
- 65. Linux 与 macOS
- 66. lazygit 式的 dashboard；信封改成字段；按字段发送（0.17.0）
- 67. Homebrew；winget 更新到 0.17.0
- 68. 不再自动读 tmux.conf；`import-config` 手动导入
- 69. 默认主题 Tokyo Night；不支持真彩色的终端降到 256 色
- 70. bash / zsh / fish 补全；每天检查更新；`keepane man`
- 71. 状态栏可选的本地 IP 与公网 IP
- 72. 复制模式右上角的位置指示
- 73. 滚动区域推出去的行进滚动历史（Codex CLI）；dashboard 的 C-b / C-f 翻页
- 74. `keepane web` 在后台运行：status / stop，连接数上状态栏与 dashboard
- 75. 0.20.0 发版前：导览动图、手机上显示 pane 名字、pane-border-status 的双行边框
- 76. 手机页面：按 session / 窗口分组，重命名，长行自动换行
- 77. 手机页面防抖与折叠；Windows 上"写满行尾"的输出截取错位（根因与修复）
- 78. 手机页面：卡片信息、滑动切换、按键、命令历史、发送不带回车；Windows 上 Ctrl+C 失效
- 79. 跨机器的窗格消息（`keepane link`）
- 80. 手机页面：pane 的名字当标题，不带 `%`
- 81. 手机列表：状态点、收件箱、提示符不算输出、目录只写一次、按键排不换行
- 82. 常见 agent 的"轮次结束"hook（`keepane setup <agent>`），以及 agent 从没报告过空闲时的提示
- 83. pane 完成时通知（手机页、桌面、`pane-done` hook、webhook：飞书、企业微信、钉钉、Slack、Discord、ntfy）
- 84. 另一台电脑上开 pane（`link start`/`link kill`）、手机上的收件箱、完成通知带最后几行、`keepane web` 多地址
- 85. 状态栏和 `C-b q` 显示 pane 的工作模式
- 86. 列表与 `C-b q` 超过 9 的编号；`status off` 时提示和消息照常显示
- 87. `C-b q`：第一位数字立刻跳，第二位接着跳
- 88. `copy-output`（`C-b y`）、copy mode 里 `[` `]` 在命令间跳、`hints`（`C-b F`）
- 89. `shell-history`（命令与消息分开看）；清理测试留在 shell 历史里的信封
- 90. 内置主题（`theme tokyo-night | tokyo-day`）、`window-style`、`pane-colours`、`/api/theme`
- 91. `C-b w` 到 pane 一层，默认画成方块树（`choose-tree-style`）
- 92. 网页重做：React + HeroUI，手机和电脑都能用
- 93. 截图与录像全部重做；"1 panes" 改为单数
- 94. `C-b w` 横排结构图（`choose-tree-style chart`，默认）
- 95. chart 显示配对的机器；每个方块标明类型
- 96. chart：空心框、hjkl、`a` 全展开（放不下就逐级变紧凑）
- 97. 网页：中英文切换、到电脑的延迟、全屏按钮
- 98. 网页全屏：只留屏幕和输入框
- 99. `C-b w` 加"删除"：kill 并忘掉保存；session 自然结束时忘掉保存
- 100. 网页：手机可用性、右键／长按菜单、侧栏收起与手势、回车模式可选
- 101. 网页：刷新后停在原来打开的 pane
- 102. 结构图上下居中；列表关掉系统菜单；网页补功能（发消息与模式、复制、新 session 与重新运行、字号与查找）
- 103. Codex、pi 的历史；全屏程序的滚动交给程序；`C-b v` 的消息与任务排版显示、跟随光标
- 104. 不带参数的 keepane 不再攒 session；C-s 保存所有 session；手机上的 Shift 键；全屏时切换 pane
- 105. 网页输入框边打边发（实时输入，默认）
- 106. 网页的浏览器测试改用 e2e
- 107. 占多行的提示符：复制输出、最后一行、回信都不再带上它
- 108. 按下前缀后停一下：按键提示面板（which-key）
- 109. 网页上的横滑只归页面，不再同时触发浏览器后退
- 110. agent 监视：pane 里的 Claude Code、Codex、pi 用了多少、花了多少
- 111. 三段新录屏：agent 一览、测试失败交给 agent、重启后 resume；dashboard 窄弹窗
- 112. dashboard 一眼读懂：列名、留空、按意思上色、窄窗先让位
- 113. 鼠标选中、右键粘贴的文字不全：复制按列，不按字符
- 114. 拖选到边缘时滚动；在哪里松手都复制；全角按键（输入法）当作 ASCII 键
- 115. dashboard 里 g / G 到列表的第一行 / 最后一行
- 116. C-b t：时钟下面加上日期、pane、上一条命令、agent 和机器
- 117. 网页上显示状态栏
- 118. Tokyo Day 主题看得清
- 119. 投给 shell 的信封头缩短
- 120. 终端状态栏：右端优先，窗口两端标出被省略
- 121. 状态栏让位时保留时钟、被省略窗口的提醒、时钟页长路径
- 122. 折行的命令完整记录
- 123. 时钟页的动画：随机器负载变化，颜色跟随主题
- 124. 时钟动画的演示图；柱状图的核心合并
- 125. 时钟动画加上系统计数、CPU 功耗和 keepane 自己的活动
- 126. 时钟动画的布局不随数字跳动；演示重拍
- 127. 时钟下再加 6 种动画；没配置时每次随机；时钟只在按 q 时退出
- 128. pane 所在仓库的 git 信息：状态显示，以及 agent 一次工作做了什么
- 129. 投给 agent 的消息停在输入框没提交；空闲状态不准
- 130. 手机页重命名 pane；时钟上按键切换动画
- 131. 同一个仓库换一种路径写法就被当成两个（发布 0.35.9 时 CI 发现）
- 132. 把提交送到另一台机器：clone、push
- 133. 手机页按 pane 留住输入框；web 随 session 恢复
- 134. 一键分享文件或文件夹：keepane share
- 135. 0.36.0 的 CI：分享测试在 Windows、macOS 上失败
- 136. 手机上的状态栏放不下时从侧边打开；时钟加时区和月历
- 137. 手机页的 pane 列表可以换成网格
- 138. 默认主题换成纸面（paper-dark），加浅色 paper；当前窗口按格式画，不再强制反色
- 139. 站点跟着终端换成纸面：浅色 paper、深色 paper-dark，图片跟着页面的明暗
- 140. 登录启动和 Windows Terminal profile 跟着最新的 keepane 走
- 141. macOS 和 Linux 上的 `keepane startup`：launchd agent、systemd 用户 unit
- 142. `passthrough`：pane 里套一个 keepane（ssh 到服务器）时，把前缀整个让给它
- 143. paper 换成 sepia 纸色，两个 paper 主题颜色更鲜艳，`C-b w` / `C-b ?` / 菜单 / `C-b v` / `C-b t` 着色
- 144. macOS 的心电图动画也画 4 条曲线：磁盘读写、上下文切换和线程
- 145. 状态栏：work mode 不是 `normal` 时和后面的分支粘在一起（`shellmaster`）
- 146. paper 下 agent CLI（cursor-agent）的输入框黑底、字看不见
- 147. `C-b :` 用 ↑ ↓ 翻之前的命令
- 148. 网页端 pane 视图加上同样的兜底；`C-b :` 历史测试的竞态
- 149. 时钟下新增 5 种动画：sharks、hourglass、bonsai、orbits、radar
- 150. `show-prompt-history` 和 `clear-prompt-history`
- 151. 长输出的 overlay 可以滚动
- 152. 嵌套提示改对；overlay 里搜索；搜索也记历史
- 153. `wait-output`：等某个 pane 打出某段文字
- 154. `set-environment` 给所有 pane；`prefix e` 彩色显示
- 155. WSL 和 fish 的 pane 也有提示符钩子
- 156. 历史日志跨天搜索；`prefix Y` 挑一条跑过的命令
- 157. `prefix v` 的仪表盘从当前 pane 开始
- 158. 时钟动画 `sea`、`cat`，`clock-mode-look`
- 159. 关机后恢复，分屏不见了
- 160. CI：分享 zip 的解压检查改用 .NET（0.45.1 发版前）
- 161. `keepane update` 在 Scoop 下真正能更新
- 162. 分隔线默认粗线：`pane-border-lines`
- 163. 时钟动画：去掉 7 种，加上 dino、penguins、synthwave、fireworks
- 164. Trace：pane 里 agent 的每一步，dashboard 里的瀑布图
- 165. `pane-frames`：每个 pane 一个圆角边框（默认关闭）
- 166. 界面统一美化：选中样式、菜单盒子、圆角浮层、安静的提示条
- 167. 用户试用 0.47.0 后的反馈：Trace 找不到、滚到顶屏幕变空、轮次没有名字、监控面板的截图
- 168. SSH 机器（`C-b @`、`ssh-hosts`）；切换模型后 trace 仍显示旧模型
- 169. Trace：很多轮叫 "(a turn)"；模型和命令看不出是哪个；不自动滚到最新
- 170. dashboard 长名字让整列 name 消失；copy mode 的 `V`、`$`、vi 跳转；Cursor 认不出；Codex 的 hook；同步 agent 对话（设计稿）
- 171. send-agents：把项目和 agent 的对话带到另一台机器
- 172. `set-environment -u` 去不掉服务器启动时就带着的变量
- 173. dashboard：最左边的 System 列；Git 标签页
- 174. 等你批准时通知你（`wait`）、响铃（`bell`）、飞书和钉钉签名
- 175. 在飞书里回复 pane（第 2 期：飞书收消息）
- 176. `link allow --all`、`--none`；`link trust --agents`、`--all`
- 177. 手机页的日夜开关（光斑聚成月亮）
- 178. 跨电脑权限改成两档：完全，或只共享选中的部分
- 179. 重启后 pane 编号不变，一个编号只给一个 pane
- 180. 实时查看另一台电脑的 pane；能打字只给 `--full`
- 181. 进入另一台电脑的 session（`--full` 等于本地）；共享的 `shell` pane 不再执行消息
- 182. 跨机器第 1 阶段：server 的增量流（`show-changes`）；`vim` 这类命令的名字不再取空
- 183. 跨机器第 2 阶段：加密的全双工长连接（Noise + protobuf），本机保存另一台的副本（`link mirror`）
- 184. `C-b v` 左栏分成两块：`[0]` 文件树（mini.files 式走法，右边预览）在上，系统信息在下；主面板改为 `[4]`
- 185. 跨机器第 3 阶段 3a：另一台的 session 是本机的 session（看和打字）
- 186. 跨机器第 3 阶段 3b：在本机对另一台的 session 分屏、关闭、改大小，交给那台机器去做
- 187. server 启动时恢复 session、分享和手机页面；分享落盘；kill 掉的 session 存档挪开；`C-b v` 第二页（分享）
- 188. Trace 看清 agent 卡在哪：拒绝和 hook 的原因、等你批准、后台任务、折叠、细分种类（借鉴 lot-map）
- 189. 手机网页上传文件到 pane 的文件夹
- 190. 上传目录改名 `keepane-uploads`，新建时放 `.gitignore`
- 191. 一句话简介改为「持久化的终端 pane，各有自己的收件箱」
- 192. 时钟：等你处理的事、手机网页的二维码
- 193. winget 简介里的 `: ` 让 0.67.0 的发布停在校验
- 194. 远程 pane 的名字：观看窗口、复制会话、`C-b v` 按机器分组、`C-b w` 的机器名；复制不到有回滚历史后改过宽度的 pane
- 195. 各看各的：别处发来的命令不再挪本机终端的视角
- 196. `[0] Files` 每个条目标出类型：默认 emoji，可选 Nerd Font
- 197. Git 标签页的文件树也标出类型
- 198. 远程 session 只按机器分组显示；connect / disconnect / delete
- 199. 群聊第一期（本机）：频道、盖章的身份、拉取加 @ 推送、dashboard 第 3 页
- 200. agent 的状态更准：hook 交出会话，屏幕补上"等人"和 Cursor 的"在忙"
- 201. Codex 的数字：分段计价、上下文按 Codex 的算法、套餐限额
- 202. 飞书里别的机器的 pane 要单独授权（`feishu allow --remote`）
- 203. 1.0 准备：删掉三项旧兼容，手册成为完整的参考，写兼容性约定
- 204. Unix 上 exec 成 agent 的进程认不出（0.78 候选版的修复）
- 205. passthrough 测试在 CI 上一次失败：标记在 shell 还在执行时就打了
- 206. 网页上用鼠标点 Esc（和别的按键）第二下没反应
- 207. 网页上点状态栏切换 pane 后，高亮不跟着切换
- 208. 断开连接改成单向；挡住对方靠收回授权（`R`）
- 209. 网页（docs/index.html）文案换成用户给的稿子
- 210. 定位：面向 AI Agent 的终端工作空间
- 211. 窗口比终端大时，往下跟随光标到窗口底部（Agent 输入框下面的状态栏不被截掉）
- 212. 群聊页美化：气泡和颜色、连发合并、日期线和未读线、@ 高亮、频道列表两行；自己说的不算未读
- 213. 群聊：成员保留和在线状态、@ 带上下文、`--hear all`、点名你；群聊换到第 2 页、输入行和 @ 选人；面板跳转不再抢焦点
- 214. 网页上的群聊：频道列表、消息、成员、输入和 @ 选人
- 215. 群聊：离开的成员保留并标记"已离开"
- 216. 图片和视频更新；群聊介绍（用我们的真实频道）
- 217. 长按 j/k 在列表里只走一两步
- 218. 群聊第二期：别的机器的 pane 加入频道
- 219. 文件预览用 UnifyTerm 的 ut：图片和 Markdown
- 220. keepane.exe 不再需要 VC++ 运行库
- 221. 群聊附件：chat say --file、chat dir、看板和网页显示
- 222. 群聊回复和话题：chat say --re、chat read --thread、网页回复
- 223. 定时消息：send-message --in / --at
- 224. 关机时系统先杀 pane 后通知：pane 丢了；存档留上一份；测试写进真目录；别的机器的旧存档
- 225. 群聊选中的频道下次打开时还选中它（看板与网页）
- 226. `keepane opencli`：命令清单交给 UnifyTerm（OpenCLI 0.1）
- 227. 改模式时，排队给人和 agent 的消息跟着走（0.90.1）
- 228. agent 定义文件，第 1 步（0.91.0）
- 229. 群聊"上次看的频道"多设备共用（0.92.0）
- 230. dashboard 回到上次的页和行；pane 只能由所在机器和开它的机器关；agent-pane-limit 默认 32；codewhale 的 resume（0.93.0）
- 231. 设置板 `keepane settings`（prefix g）；`set -u` 回到默认（0.94.0）
- 232. 密钥不留在记下的命令行里；agent 不能改人的选项（0.95.0）
- 233. 设置板第二步：在板上改 prefix 表的按键（0.96.0）
- 234. P3：内置主题都自己画 pane，对比度测试查全部 8 套（0.97.0）
- 235. P6：非当前 pane 压暗、状态栏不显示 normal、窄屏少显示几项、边框显示状态（0.97.0）
- 236. P2：界面色和 ANSI 分开：`mode-style`、`message-style`、`popup-border-style`（0.97.0）
- 237. P4：用户主题目录 `theme-path`、`list-themes`、实时预览的 `pick-theme`（0.97.0）
- 238. 设置板第 3 步：格式串在放大的框里实时预览，`show-format`（0.97.0）
- 239. P1：每套主题把颜色命名一次（`@paper` … `@warn`），`#{@name}` 在设置时替换（0.97.0）
- 240. 群文件第 1 步：索引、一直保留、`chat-group-files` / `chat-group-file-rm`、别的机器的读者拿 share 链接（0.98.0）
- 241. 群文件第 2 步：dashboard 聊天页的 `[0] Group files`，光标所在的文件在 `[4]` 预览，别的机器的经链接下载（0.98.0）
- 242. 群文件第 3 步：网页的群文件侧栏、按内容判断类型的预览、分享页（0.98.0）
- 243. 发版说明手写：`docs/releases/vX.md`，Release 工作流读它（不再 `--generate-notes`）
- 244. pane 里 `TERM_PROGRAM=keepane`、`COLORTERM=truecolor`，去掉外层终端的身份变量
- 245. 网站左上角的品牌字换成动画：`>_` 变成 k，`eepane` 靠过来
- 246. kitty 图片：pane 里的图片由 keepane 保存，在能显示的终端里显示（第 1–3 步）
- 247. Windows 随包带新版 ConPTY；新主题 `terminal`（所有颜色用终端自己的）
- 248. 选中高亮跟随主题；预览图片用固定大小的框；分享页 [4] 加预览
- 249. ssh 连不上时弹框说明原因；半个汉字不再被拆坏；CI 测试线程
- 250. 第一档架构清理（deslop-please）：打断小循环，把东西放回它的模块
- 251. `remain-on-exit failed`；`Pane::mark_exited`；工具链升到 1.100.1
- 252. 1.0.0：兼容性承诺更新，版本号
- 253. 打进另一台机器 pane 的按键按那台机器的系统编码
- 254. 按键作为记录发给另一台机器，由 pane 所在的机器编码
- 255. 另一台机器只有一个 pane 的窗口取这边终端的尺寸（`link-fit`）；老版本提示每 10 秒一次
- 256. `C-b w` 选中的方块实心、边框用主题强调色；hints 和提示符标签用强调色
- 257. 分享链接在浏览器里先预览，再选择是否下载
- 258. 机器之间两档权限：只看与全部（1.1.0）
- 259. 网页分享查看直跳预览页、按状态分组；`C-b d` 后回到远程 session；`C-b v` 的 [4] 能复制（1.2.0）
- 260. 远程窗口适配后拖选错行：视口没了，偏移还在（1.2.1）
- 261. 看板读另一台机器的 pane：在那台机器上读（1.3.0）
- 262. 远程连接断了：先提示，`link-lost-after` 秒后移回本机（1.4.0）
- 263. 调试版只留行号：`debug = "line-tables-only"`，依赖库不留
- 264. 鼠标选中可以手动复制：`copy-on-release`（1.5.0）
- 265. 分享的音频和视频在网页里播放（1.6.0）
- 266. 另一台机器的 pane：收件箱、任务在那台机器上读和改，按那台机器的编号显示（1.7.0）
- 267. Windows 防火墙挡住 keepane 时说出来（1.8.0）
- 268. 网页改版 A+C：页面用终端主题配色，"现在"排第一（1.9.0）
- 269. 语音输入、局域网 HTTPS（A+B）、四套浅色主题、群聊改版、后台任务（1.10.0）
- 270. 终端语音（右 Ctrl 按住说话）、网页话筒按住说话、分享带 Tailscale 的 https 链接、`web status` 的 Tailscale 行（1.10.1）
- 271. CI 与发版少申请 macOS runner（2026-12-10）
- 272. 四套 Y2K 主题、群聊 `chat-layout im`、设置板的长选项按当前值开窗（2026-12-10）
- 273. 语音模型可以从 hf-mirror 下载，三个来源依次试（2026-12-10）
- 274. 手机网页：输入框这一行只放输入框、话筒和发送，其他按钮收进 +（2026-12-10）
- 275. 时钟的时间画法：`clock-mode-face`（blocks / smooth / segments / analog），整分钟数字滚动（2026-12-12）
- 276. pane 自己的环境变量：`set-environment -t`、`-e NAME=value`，随 pane 保存、恢复、删除（2026-12-14）
- 277. 主题有了形状：Y2K 主题的线型、pane 标题栏、窗口列表位置；你自己设的形状换主题时保留（2026-12-14）
- 278. 主题按组列出：`pick-theme`、设置面板、手机页面共用一张分组表；`list-themes -J`（2026-12-14）
- 279. 1.15.0：网页样式九套；时钟 owl、bees、train，三种画法，节日；pane 的环境变量到另一台机器；远程 agent 的数字；done-webhook 只显示主机；0.0.0.0 链接；分享页预览为主（2026-12-15）
- 280. 柔光浮雕：回车键和我的气泡看不清（2026-12-15）

## 281. 分享页重做、分享列表改表格、分割线可拖（2026-12-15）

用户："keepane share页面是否可以重新设计一下"；看过本地 demo 后"刚刚设计的html的demo，我都接受"；分享列表"用表格方案，改吧"；"web端的左侧边栏和右边的显示预览窗是否可以通过拖动边界调整比例"；"全部做完了一起发版吧"。

改动：
- 分享页（`share_page.rs`）：按 demo 换成浮起的码头（类型徽章、名字、种类·大小·剩余、Page/Source、ⓘ、Download / Download zip），Markdown 纸张、文字编辑器样式、图片棋盘格舞台铺满、文件夹带图标/类型/大小和表头、一次性/没内容/声音/失效是居中卡片；`prefers-color-scheme: light` 用 keepane 纸色；仍然无脚本，图标是内联 SVG。
- 服务器：`share -l -J` 多给 `size`、`items`、`from_name`；`GET /api/share/qr`（SVG，只画这个分享自己的链接）；`POST /api/share/again`（`share again`，读写页面才行）；`/api/share/file` 和 qr 共用 `one_share`。
- 网页分享列表：宽屏 6 列表格（CSS subgrid，表头对齐），手机卡片；缩略图（4 MiB 以内、分享中的图片）、二维码窗口（多个地址可选）、再分享；已结束的行只淡化信息列，操作照常。
- 分割线：`Divider.tsx` 一个组件用在 pane 列表、频道栏（左）、成员栏、群文件栏（右）；拖动、方向键（Shift ×4）、Home/End、双击/Enter 恢复；每个浏览器 `keepane-w-NAME` 记住，读回时夹到上下限；`aria-valuenow` 取实际宽度。
- "适配这块屏幕"：原来只听窗口 resize，拖分割线时终端不重新适配——改为 ResizeObserver 看 `#main` 的外框（border-box，滚动条出现不算尺寸变化，避免来回适配）。

定性：
- 失效页把"This link has ended"说两遍：`ENDED` 原因和标题同一句，旧页面就有。所有"没有内容"页共用 `nothing_page`，在那里统一判断（原因和标题相同就不重复），不在调用处各补。个性问题，边界遗漏。
- 适配模式只听窗口：共性问题（所有让 `#main` 变宽变窄而窗口不变的情况都漏，分割线只是第一个），结构缺陷，改成看元素自身尺寸。

开发中 review 发现并已修（验收开始前）：适配模式的观察对象原是内容盒（滚动条增减会触发重新适配）；`aria-valuenow` 原取默认宽度（xl 下实际 380 却报 340）。两处都加了测试。

会不会引入新 bug：分享页标记变了（`footer class=strip`、`View it now`），Rust 单测和 e2e 里旧断言全仓搜出 6 处一并改；表格行仍是 `listitem` 带原 aria-label，原有网页测试的定位不变；窄屏（<960）没有分割线，布局和原来一样；未存宽度时列宽仍由原 class 决定。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 机制通路（变异） | 6 处变异各跑对应测试，再恢复、重建（哈希回到 919983757F2E）：M1 适配改回只听窗口；M2 分割线方向写死；M3 qr 不查链接归属；M4 失效页不去重；M5 列表不给 size；M6 二维码静区 3 | 6/6 被抓到（M1 "fewer columns" 超时，M2 群文件宽度超时，M3 `expected 200 to be 404`，M4–M6 各 1 个单测失败）；测试：fmt、clippy 0；Windows lib 947；e2e 分享 6/6；网页全量 65/67；Linux lib 45、e2e 6/6 | 干净（1/3） |
| R2 | 边界与退化输入 | 存了坏宽度 `abc`、`-5`、`99999`；960 px 下表格截图；空文件夹、无扩展名、图片徽章的单测 | 380/380/640（夹到上限）；960 px 无溢出（一次性标签换行）；lib 150、网页 ui+files+chat 13/13 | 干净（2/3） |
| R3 | 可复现 + 静态一致 | 网页连建两次；ui+files 连跑两次；Rust e2e 分享连跑两次；clippy；文档写的按键、60vw、4 MiB 对照代码 | 两次哈希都是 919983757F2E；7/7、7/7；6/6、6/6；文档与代码一致。这一轮写了"tsc 0 处"，其实只看了 tsconfig 开着 noUnused，没跑类型检查——作废 | 不计 |
| R4 | 发版前照 CI 跑 `npm run check` | 它连测试文件一起类型检查（tsconfig.e2e.json），跑测试不查 | 6 处错，都在新写的测试里：`evaluate` 回调返回 `void`（`localStorage.setItem/removeItem`，要返回 JSON 值）4 处；`mouse.move` 传了 `{ steps }`（e2e 的 mouse 只收 x、y）2 处——CI 会挂。改：回调写成 `(…, null)`，拖动改成几个点逐个 move。`npm run check` 0 | 发现问题，重新计 |
| R5 | 代码正确性（改后全量） | fmt、clippy、Windows lib 全量、网页全量 | 0、0；947；65/67（已知那对，kpW3 同行 2 处） | 干净（1/3） |
| R6 | 文档对代码 | 发版说明、手册每条说法对代码：`share again` 时长取 `until - created`、保留一次性；手机只显示下载图标（560px 下 `.btn b{display:none}`）；缩略图条件（分享中、图片、≤4 MiB）；行号 `counter-reset`、棋盘 `conic-gradient`；新函数、新测试的文档注释位置 | 说法全对得上；发现新测试插进了 `the_address_nearest_the_machine_it_is_for` 的文档注释和函数之间（注释挂到了新测试上）——挪回（只是注释，照常计数）。share_host 10/10；Linux fmt、clippy 0，lib 45、e2e 6/6 | 干净（2/3） |
| R7 | 可复现 | `npm run check` + 建两次；ui+files+chat 连跑两次；Rust e2e 分享连跑两次 | check 0/0，哈希都是 919983757F2E；13/13、13/13；6/6、6/6 | 干净（3/3），验收通过 |

网页全量的 2 个失败是已知的本机那对（"copying under a prompt…" 两个变体），report 里 `Write-Output kpW3 … kpW3` 在同一行 2 处；该测试不用适配、分割线和分享（`grep 适配|api/fit` 0 处），未改代码时也失败（7841 行）；不是代码问题，照常计数。

验收后：demo 页 `docs/design/share-redesign-demo.html` 入库前把本机名、Tailscale 名和一个真实分享链接的前缀换成 `laptop` 和假值；开发时加的 QR 单测里原用了一个真实分享的令牌，换成假值（测试数据，单跑通过）。

## 282. 提交的网页和 CI 从源码建出的不一样（2026-12-15）

1.16.0 的提交推上去后，CI 的"the committed page is what the source builds"失败：`web/dist/index.html.gz` 提交的是 258699 字节，CI 建出 258690。

定性：共性、结构缺陷。提交的网页是从本机工作区建的；工作区的行尾由检出和编辑工具决定（`core.autocrlf=true`，这次 `styles.css` 成了混合行尾），git 入库时又去掉 CR——网页取决于仓库里没有的东西。CSS 自定义属性和模板字符串按原样保留换行，所以 `--term-font`、`--glass-edge` 两个跨行的值把 CR 带进了网页（1.15.0 的网页 0 个 CR，HEAD 2 个）。任何 `web/` 源文件都可能这样，不只这两处。`agents/**` 因 `include_str!` 早已这样处理，`web/` 的源漏了。

修：`.gitattributes` 加 `web/index.html text eol=lf`、`web/src/** text eol=lf`；工作区四个 CRLF 文件转 LF（`git add --renormalize` 后无内容差异）；重建网页。

会不会引入新 bug：源码内容不变（renormalize 无差异）；网页只差两个自定义属性里的空白；别的检出（Linux、macOS 本来就是 LF）不受影响。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 机制通路 | 本机配置下 `git archive` 出 `web/src`，加规则前后各一次；再从 git 内容（LF）建一次网页对照 CI | 前：`styles.css` 747 个 CR；后：`web/src` 0 个；git 内容建出 258690 字节，DF664AF810E4，和 CI 同大小，diff 统计也同（2 行） | 干净（1/3） |
| R2 | 测试 | fmt；`web::` 单测（读内嵌网页）；`npm run check`；网页 ui+chat+layout（样式、对比度 `illegible` 在里面） | 0；26/26；0；13/13 | 干净（2/3） |
| R3 | 可复现 | 工作区连建两次；按新规则检出一份再建 | 两次都是 258690 / DF664AF810E4；新检出建出 DF664AF810E4；网页里 CR 0 | 干净（3/3），验收通过 |

同一次 CI 里 macOS 的 `a_bare_keepane_goes_into_what_is_there` 失败（round 0: none added），是 11/26 起记下的 macOS 偶发（release-steps memory），这次没动相关代码；重跑处理。

## 283. 频道图标改首字母；图表上下滚动；窄窗格崩溃、ssh 框丢话、换行标记三处修复（2026-12-17）

用户："群聊的头像全都用井号，不太好吧？"，看过方案后"改吧"；"只这一个小功能就发版的话，是不是不太够？"，看过候选后"1、3、4、5都做吧，做完一起发版"。

改动：
- 网页群聊（`Chat.tsx`）：频道图标从统一的 `#` 改成名字的首字：前两个词（按 `-` `_` 分）的首字母大写；首字是中日韩文字时只取这一个字；取不到字时仍是 `#`。图标底色改用同色系 700（白字 ≥ 4.5:1），成员圆点仍用 500。
- 1 列宽 / 1 行高的屏幕（vendor vt100）：`Size::at_least_one`（`Grid::new`、`set_size`），`Screen::text` 里放不下的宽字符不画，`Grid::col_wrap` 换行的那行滚出屏幕时不标记；`Pane::set_remote_size` 也夹到至少 1。
- 程序退出等输出（`Drain::settle`）：Unix 的 pty 随程序结束而结束（`PTY_ENDS_WITH_PROGRAM`），等它结束（至多 500 ms）；Windows 的 ConPTY 不结束，安静 50 ms 从退出时刻算起（原来从最后一次读算起）。
- `C-b w` 图表：比屏幕高时上下滚动，让选中那一排在中间、两端不留空白（原来从顶上画，深处的选中项在屏幕外）。
- vt100 `Screen::lf`：发出的换行结束它离开的那一行，清掉这一行的换行标记（Windows 控制台 / Windows Terminal 的做法；tmux 不清）。

定性：
- 1（崩溃）：共性、结构缺陷。vt100 处处假设"屏幕至少 1×1、宽字符放得进一行"，`grid.rs` 里 `rows - 1`、`cols - 1`、`cols - width`、`row -= scrolled` 都靠它；入口不止一个（本机 1 列窗格、另一台机器发来的尺寸：`set_remote_size`、`link_attach` 132 行、`link_watch` 384 行都没夹）。在源头收敛：网格自己保证尺寸 ≥ 1，`text()` 在入口拒绝放不下的字符，不在各处减法上补。`Row::resize` 截断宽字符已有 keepane 补丁，不用再改。
- 3（ssh 框）：结构缺陷。"安静 50 ms"从最后一次读算起：程序退出前已经安静了一阵，就立刻报退出，最后的输出还在路上。根源是用时间猜"读完了"；Unix 有可靠的结束信号（EOF）没用上。改为有信号就等信号，没有（ConPTY）才用安静，并从退出时刻算。
- 4（图表）：边界遗漏。横向早有滚动，纵向没有；按同一规则补上。
- 5（复制测试）：原判"本机环境问题"（7710、7841、7973 行）不对，是产品问题。录下 ConPTY 原始字节：PSReadLine 的灰色预测文字跨行，行被标为换行；回车时 PSReadLine 用空格盖掉预测（不发 EL），再 `\e[7;2H\r\n`，换行标记留着，`capture-pane -J` 和网页的"复制这条命令/输出"把命令和输出接成一行。本机每次失败，因为同一 session 里有历史可以预测；CI 为什么没预测是推断，未查。属结构问题：keepane 的模型和它镜像的控制台（conhost）对"显式换行"语义不同。依据：tmux `screen_write_linefeed` 只设不清（原文已读）；Windows Terminal `_DoLineFeed` 对显式换行 `SetWrapForced(false)`（两份来源一致，都不是原文逐字：一份第三方镜像 diff 的搜索摘要，一份上游文件的模型摘要）。按 Windows 控制台的规则改，三个平台一致。`serve.ts` 只给 `work:0.1` 关了预测，测试自己开的窄 pane 没关——保留不关，正好覆盖默认配置。

开发中发现并已修（验收开始前）：图标白字在 500 色底上只有 2.13–3.76:1；原 `illegible()` 跳过 `aria-hidden` 的元素，测不到图标——新增 `contrasts()`，先在旧颜色上跑确认能抓到（11 个全低于 4.5）再改色。测试第一版用 `-_-` 当频道名被当成参数（改 `_-_`）。

会不会引入新 bug：
- 1：尺寸 ≥ 1 的屏幕行为不变（全量测试）；宽字符只在 `width > cols` 时不画，即只影响 1 列的屏幕。
- 3：Windows 每次退出至少多等 50 ms（原来安静时 0）；Unix 退出时若后台进程还开着 pty，最多等 500 ms。原测试第一段断言"安静就立刻返回"，正是这个 bug，改成断言至少等 `EXIT_QUIET`。
- 4：放得下时位置不变（原测试 `deep`/`short` 居中断言照过）；原测试"太高时从顶上画"改为新行为。
- 5：真正折行（字符写过行尾）不受影响，换行是从下一行发出的（新测试后半段）；旧版本的 keepane 作为镜像端时，同一份字节算出的换行标记会和新版不同，只影响 `-J` 拼接。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 全量测试 + 代码正确性 | fmt、clippy（Windows、Linux）；Windows lib/console/e2e；Linux 全量（WSL）；`npm run check`；网页全量。review 全部 diff：`as` 与 `-` 的优先级、`shown_at` 保证 `as u16` 不为负、退出时刻在 `wait()` 之后取、`lf` 清的是离开的那一行 | fmt 0、clippy 0（两边）；Windows lib 950/3 ignored、console 16、e2e 220；Linux lib 928/3、e2e 215；check 0；网页 68/68（本机第一次全过，含那两个复制测试）。发现：代码注释和 KEEPANE-PATCH 写"tmux 也这样不画放不下的宽字符"，没查证——删掉（只是注释，照常计数）。中途两次失败都是检查脚本的问题：WSL 非登录 shell 找不到 cargo；`Select-Object -First` 截断管道让复现脚本没跑到 `kill-server`，留下的 scratch server 锁住了 exe（都已改脚本，用 `finally`） | 干净（1/3） |
| R2 | 机制通路（变异） | Rust 7 个变异各跑对应单测，网页 3 个变异重建后跑 e2e；全部恢复并核对哈希；恢复后跑范围内测试 | 10/10 被抓到：M1 尺寸不夹（grid.rs:30 panic）、M2 不拒宽字符（screen.rs:765）、M3 换行回减（grid.rs:732）、M4 安静从最后读算（pane.rs:2693）、M5 忽略结束信号（:2736）、M6 换行不清标记（:3334）、M7 图表从顶上画（render.rs:4563）、M8 图标恒为 `#`、M9 图标用浅色底、M10 换行不清标记→两个复制 e2e 都失败。恢复后网页哈希 41F3BC8FA84A 与之前相同；clippy 0、lib 950、ssh e2e 3/3、check 0、网页 chat+feat 17/17 | 干净（2/3） |
| R3 | 边界与退化输入 + 可复现 | 真 server（scratch，`-L r3narrow`）把 pane 缩到 1×7、1×1、2×1、3×2，各送 `中中中x中`，再放大；Linux 32 个忙循环占满 CPU，ssh 失败 e2e 连跑 5 次、退出等待单测连跑 5 次；网页连建两次 | 4 个尺寸 server 都在、放大后 `-J` 读到命令和输出各一行；ssh 5/5、drain 5/5（这说明负载下没变坏；旧代码没在同样负载下对照，修复的证据是 R2 的 M4）；两次哈希都是 41F3BC8FA84A，网页 CR 0 | 干净（3/3），验收通过 |

注：`resize-window` 把窗口夹到至少 10×3，1 列的 pane 只能靠 `split-window` + `resize-pane` 得到。
## 284. 分享页的 HTML 预览按电脑宽度排版再缩小；网页里的预览窗口加宽（2026-12-17）

用户："keepane在分享页点击预览网页时，为什么只能看到网页中间一块？为什么不是缩放的？"看过根源分析后"A 和 B 都做吧，改吧"，"做完一起发版"。

根源：分享页把 HTML 放进 iframe，iframe 对页面来说就是一个窗口，页面按 iframe 的宽度排版；iframe 不缩放，`meta viewport` 在 iframe 里也不起作用。网页 Shares 的预览窗口最宽 896 px，里面约 850 px；用户的页面（`grid-template-columns: 760px minmax(340px, 500px)` + 间距和边距）至少要 1220 px，又用了 `justify-content: center`，窄了就向两边等量溢出，左边那部分永远滚不到，所以只看到中间。页面本身在 850 px 宽的普通窗口里也会这样。

定性：结构问题——预览把自己当成一个窄窗口，而大部分分享的 HTML 是为电脑窗口做的。全仓搜了其他预览 HTML 的地方：群文件预览只认文本、图片、PDF、音视频（`web::preview::Kind` 没有 HTML），一次性链接把 HTML 当文本显示；只有分享页这一处。

改动：
- A（根治，`share_page.rs`/`share.rs`）：HTML 预览默认"Fit"：iframe 按 `FIT_WIDTH` = 1280 CSS px 排版，房间不够宽时整体缩小，比例从 0.95 往下每 0.05 一档到 0.2，取放得下的最大一档；房间 ≥ 1280 时按房间宽度排版、不缩放。分享页规定没有脚本，所以比例不是算出来的，是 16 条容器查询（`@container fit (width < Npx)`），后面的规则覆盖前面的。缩小后高度是 `100% / 比例`，缩完正好填满房间（页面里的 `100vh` 等于看得见的高度）。dock 里的标签从"Page / Source"变成"Fit / 100% / Source"；`?view=full`（100%）是原来的样子。
- B（补丁，`Shares.tsx`）：网页里的预览窗口从 `sm:max-w-4xl`（896 px）改成最宽 1600 px，高从 70dvh 到 75dvh。实际宽度是屏幕减去 HeroUI 容器两边各 40 px 的边距（`sm:p-10`）：1280 宽的屏幕上窗口 1200、页面 1152，里面的分享页正好按 0.9 显示 1280 宽的页面。原先写成 `min(96vw,1600px)`，测出来 96vw 永远到不了（容器边距先挡住），改成只写 1600 上限。

会不会引入新 bug：
- 窄的、自适应的页面（手机页面）在 Fit 下也按 1280 排版再缩小，手机上字很小（390 px 宽时比例 0.3）——这是取舍，100% 标签就是原来的样子。
- Markdown、文本、一次性链接、文件夹不变（R3 逐一核对）；原来 `?view=source` 不变。
- 原来"Page"标签改名"Fit"：旧链接不带 view，照样打开 Fit。

开发中发现并已修（验收开始前）：e2e 第一次量窗口宽度时窗口还在放大动画里（差 2.4 px），改成 poll；然后发现差值是稳定的——是容器边距，不是动画，见上面 B。ego lite 打不开 127.0.0.1、localhost 和 file://（"Not allowed"，两种写法都失败后停下），截图改用无头 Edge：1000 px 下整页都在（0.75）、390 px 下整页都在（0.3）、100% 下仍是原来的两边被切。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| 第一次 | 范围内测试 + 代码正确性 | fmt、clippy、lib share+man、Rust e2e 4 个分享测试、`npm run check`、网页 files 测试；review 全部 diff | 发现 2 处（都在测试代码）：clippy `double_ended_iterator_last`（单测里 `.filter().last()`）；`npm run check` TS2339——`files.e2e.ts` 模块里有个变量叫 `window`，遮住了 evaluate 回调里的浏览器 `window`（运行时回调在浏览器里，所以测试照过）。改 `.rev().find()`、`globalThis.innerWidth` | 不计数 |
| R1 | 同上 | 重跑 | fmt 0、clippy 0；lib share+man 45 过；Rust e2e 4/4；check 0；网页 files 4/4；网页哈希 8906C596B8CC。review：标签链接都经 `at()`，文件夹里的页面带 `f=`；Fit 的高度 = 房间 / 比例 | 干净（1/3） |
| R2 | 机制通路（变异） | 5 个变异各跑对应测试，按字节恢复并核对哈希，重建 | 5/5 被抓：M1 没有缩放档（单测）、M2 忽略 100%（Rust e2e，e2e.rs:7040）、M3 不居中（网页 e2e，left = −480）、M4 窗口回到 4xl（网页 e2e）、M5 档位错一格（单测）。恢复后网页哈希仍是 8906C596B8CC，工作区只有本次改动 | 干净（2/3） |
| R3 | 边界与退化输入 + 可复现 | scratch server：文件夹里名字带空格的 HTML、一次性链接的 HTML、Markdown 加 `?view=full`、HTML 加 `?view=bogus`、同一页取两次 | 文件夹里的页面 Fit、三个标签都带 `f=sub%20dir/a%20b.html`；一次性：文本、无 fit、无标签；Markdown：照常渲染、无 fit、标签 Rendered/Source；bogus：Fit 且 Fit 标签亮；两次逐字节相同（12496 字符）。检查脚本把 `f=` 里的 `/` 期望成 `%2F`，是脚本写错（服务器本来就不转义 `/`，实际 HTML 已核对），照常计数 | 干净（3/3），验收通过 |

范围说明：只跑了改动所及的测试（share、share_page、man、Rust e2e 分享测试、网页 files）；改动不涉及平台差异，Linux 留给 CI。

## 285. 网页上看 UnifyTerm 的插件（第一期：表格、收件箱、日志）（2026-12-18）

用户："keepane的web网页是否可以支持一下unfiyterm的插件显示？…可以在群聊里和它沟通好"；"如果用户未装或者检测不到unifyterm的话，web版本不显示即可"；5 个决定"都按你建议的来"；"开工吧"；网页"只需要用鼠标点就行了，可以不用什么快捷键"；"后面你们商量好之后，就自己开工就可以了，不用等我"。接口和 UnifyTerm、ut-plugins 在 #unifyterm-keepane 定（UnifyTerm 的 docs/plan-plugin-serve.md，bridge 1）。设计：docs/design/ut-plugins-web.md。

改动：
- `src/web/plugins.rs`（新）：web 宿主里的桥。按需启动 `ut plugin serve`（没有窗口），几个网页共用；方法白名单，只看的网页不能"改"；路径字段换成令牌；日志流合并、按号取、30 秒没人读就关、serve 重启后带 `since` 重开；`tab` 令牌只能用一次；`/api/plugins?peek=1` 回答有没有插件。
- `src/dashboard/ut.rs`：找 `ut` 加上各安装方式的位置、读版本；`KEEPANE_UT` 指定唯一的一个（测试用）。`platform::process::quiet_program`。
- 网页：导航的位置改成按列表画（"插件"只在有插件时出现，指示条按 `--n` 定位）；`components/Plugins.tsx`、`plugins/`：插件列表和状态、视图和筛选、表格（排序、搜索、树形和全部展开/收起、翻页、详情和文件、勾选、数字条）、收件箱（会话、Markdown/HTML 安全渲染、附件、回复、新写、按消息回复、引用折叠）、日志（跟随、级别、搜索、时间、折行，ANSI 用 pane 的画法）、动作（确认框用插件的话、`tab` 先给人看命令、`opens` 的链接和文件、文件夹、`copy`）。
- 测试：Rust 15 个桥的测试；网页 e2e `tests/plugins.e2e.ts`，用 Node 写的假 `ut`（`e2e/fake-ut.mjs` + `e2e/ut-fixture.json`），网页要它做的事写进文件，测试从那里读。
- 文档：man（Plugins place、`KEEPANE_UT`）、README、设计稿。

会不会引入新 bug：
- 导航从固定 4 格改成按列表画：没有插件时列表就是原来的 4 个；指示条公式在 n=4 时等于原来的 `25% * i + 12.5% - 30px`。全量网页 e2e 覆盖原来的 4 个位置。
- `dashboard::ut::find` 多找几处、`KEEPANE_UT`：没设时只是多了几个候选位置，PATH 仍然最先；board 的 `[0] Files` 预览共用它。
- `quiet_command` 不变，只是转给新的 `quiet_program`。
- 没有 `ut` 时：`peek` 回答 false，网页不出现"插件"，也不会每次都去找（5 分钟一次）。

开发中发现并已修（验收开始前）：
- e2e 第一次跑：打开邮件会话时页面抛 `destroy_ is not a function`。根源：Chromium 的 `scrollIntoView()` 返回 Promise，`useEffect(() => x.scrollIntoView(...))` 把它当成清理函数交给 React。改成花括号。全仓查了同样写法的 9 处 effect：其余都返回 `undefined`（setState、`keepDraft`、`void …`）。
- 测试自己的错：`list-windows` 不认 `-F`、AlertDialog 的 role 是 `alertdialog`、按钮名是"平铺显示"。改测试。顺带发现：`kill-window -t @11` 说"can't find session: @11"——keepane 的目标不认单独的 `@N`（tmux 认），文档没有承诺，不在这次范围，记下。
- 对照设计稿：日志的 ANSI 原先自己写了一个只认 8 色的，改成用 `ansi.ts` 的 `ansiToHtml`（256 色、真彩、看不清时换色），搜索词只在文字里标。
- 群聊里 UnifyTerm 的 #338、#646、#650、#655 补的：全部展开/收起、`on: view`/`on: message` 的写、引用折叠、没有 `composer` 的视图不出现写的动作、`opens` 的文件和文件夹、`copy`。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| 第一次 | 范围内测试 + 代码正确性 | 全量网页 e2e（改动前的构建）、Rust lib web+ut+man；review 全部 diff | e2e 75/75；lib 130 过。review 发现 3 处：表格"更多"的回答在换了筛选后仍接上去（收件箱同样，而且完全没有序号，慢的旧回答盖掉新的）；换视图后筛选的数字还是上一个视图的；`tab` 令牌一小时内能用多次 | 不计数 |
| 第二次 | 同上 | 修后重建；fmt、clippy、lib、check、全量网页 e2e | fmt 0、clippy 0、lib 130 过、check 0、e2e 77/77、网页哈希 97AEBFC935BE。但发现测试缺口：表格的"更多"没有测试，假 `ut` 不分页。补了分页（每页 4 行）和测试 | 不计数 |
| 第三次 | 静态一致性 | 常量和导出有没有人用；文档的说法逐条对代码 | Rust 常量都在用；`plugins/api.ts` 的 `fileBlob` 没人调用（死代码），删掉 | 不计数 |
| R1 | 范围内测试 + 代码正确性 | 删死代码后重建；fmt、clippy、lib web+ut+man、check、全量网页 e2e；review 错误路径（serve 起不来、日志读失败、`ended` 后重开） | fmt 0、clippy 0、lib 130 过、check 0、e2e 78/78；网页哈希 97AEBFC935BE（和删 `fileBlob` 前相同：打包本来就丢掉了它，证实是死代码） | 干净（1/3） |
| 第四次 | 机制通路（变异） | 7 个变异，各跑对应测试，按字节恢复并核对哈希 | 6/7 被抓：M1 不换令牌（`paths_reach_the_page_as_tokens`）、M2 `tab` 令牌能再用（`a_tab_is_kept_under_a_token`）、M3 只看的网页能"改"（`only_what_the_page_may_ask_reaches_serve`）、M4 放行 `javascript:` 链接（网页 mail）、M5 复制后不提示（网页 copy）、M6 警告算作错误（网页 log）。**M7 漏了**：导航不管有没有插件都画"插件"，16 个网页测试照过——没有插件时的导航只在 Rust 里测了 peek 的回答。补网页测试：页面收到 `{available:false}`，导航里没有"插件"，上次停在"插件"的回到"现在"；再跑 M7，被抓 | 不计数 |
| R1 | 范围内测试 + 代码正确性 | 重跑：fmt、clippy、lib、check、全量网页 e2e；review 子进程回收、定时器重建 | fmt 0、clippy 0、lib 130 过、check 0、e2e 79/79、哈希 97AEBFC935BE | 干净（1/3） |
| R2 | 机制通路（另一组变异） | 5 个变异：M8 日志不合并、M9 Markdown 不给 html、M10 排序不反向、M11 回复不带 `item`、M12 全部收起不收；各跑对应测试，恢复后核对哈希 | 5/5 被抓（M8 `pages_share_a_log_and_read_it_by_number`、M9 `markdown_comes_with_its_html`、M10 和 M12 分开跑都被表格测试抓到、M11 mail 测试）；哈希仍 97AEBFC935BE | 干净（2/3） |
| 第五次 | 边界与退化输入 + 可复现 | 隔离的临时服务器（自己的 socket、sessions、config），`KEEPANE_UT` 指向一个会捣乱的 serve：坏请求、编造的令牌、文件夹和不存在的文件、2 万行、一行乱码、请求中途退出；同一列表取两次 | 坏请求 400、令牌 404、文件夹和不存在的文件 404 且网页拿不到路径；2 万行 200（约 0.8 MB，257 ms）；乱码那行跳过，回答照常；中途退出 20 ms 内回答 -32090，之后在等待期内 -32092；列表两次逐字节相同。**发现**：serve 退出后 `list` 回答"没有"，peek 把它记成"没有插件"5 分钟——崩一次，"插件"就可能从导航消失 5 分钟，虽然 30 秒后就能重启。根源：peek 把"暂时起不来"和"这台电脑没有"当成一回事。修：`Inner.none` 只在没有 `ut`、版本太旧、bridge 不对时为真，只有这时才记"没有"；加测试 `a_serve_that_ended_is_not_no_plugins`（把判断改回 `if true` 时它失败）；临时服务器上复现：退出后 peek 仍是 true | 不计数 |
| R1 | 范围内测试 + 代码正确性 | 修 peek 后重建；fmt、clippy、check、lib web+ut+man、全量网页 e2e；review `none` 在每个给 `why` 的地方都设了（5 处：退出、起不来、没有 `ut`、版本/bridge、连上） | fmt 0、clippy 0、check 0、lib 131 过、e2e 79/79、哈希 97AEBFC935BE | 干净（1/3） |
| R2 | 不变量：只看的网页不能"改" | 临时服务器 `web -r`，逐个入口打，期望值取自设计稿 3.1、3.2，不取自运行结果 | 11/11 照设计：`action/run`、`sources/add`、`sources/update`、`sources/remove`、`sources/decline`、`/api/plugins/tab` 都是 403；读（`rows/list`）、`start`、列表、peek 200；没有 key 401 | 干净（2/3） |
| R3 | 可复现 + 另一个系统 | 网页构建两次比哈希；插件 e2e 连跑 3 次；WSL 里跑 Linux 的 `web::plugins` 和 `dashboard::ut` | 两次构建哈希相同（97AEBFC935BE）；e2e 10/10 ×3；Linux 25 过、0 失败 | 干净（3/3） |

验收通过。遗留：
- 真机：等 UnifyTerm 的 `ut plugin serve`（0.41），用 procs、docker、syslog 在真机上过一遍再发版。
- schema：等 `docs/plugin-schema.json`，到了再核对 `PATH_FIELDS` 并生成类型。
- 协议的第 3 个改动 `open.of`（#662）：等用户确认，和 `keys`、`copy` 一起。
- `kill-window -t @N` 不认单独的窗口号（tmux 认）：早就有，不在这次范围。
追加（同一天）：协议第 3 个改动 `open.of`（UnifyTerm 草稿 8.5 第 3 条，#662）。用户在群里说"不能先聊好了再做吗？"，按"先一次定完再做"：这是已批准功能里的协议细节，三方定好就做，不再等用户。
- 改动：`types.ts` 的 `open` 加 `of`；`Actions.tsx` 把它交给 `openView`；`Plugins.tsx` 按视图记 `of`（点标签时清掉），交给表格、收件箱、数字条；三处读（`rows/list` 含翻页、`items/list` 含翻页、`stats/get`）带上它；`of` 进 key，换了就从头读。假 `ut`：procs 加 `children` 视图和"Its children"动作，mail 加"All from them"；带 `of` 的读写进 UT_ASKED。新测试 `a view an action opens is read for what it was opened for…`。
- 会不会引入新 bug：没有 `of` 的回答走原来的路（`ofFor(v, undefined)` 只是删掉，本来就没有）；表格和收件箱的 key 在没有 `of` 时是 `view:`，和原来一样只随视图变；`copy` 动作加了 `views: ["procs"]`，只是不在新加的 children 视图上出现，copy 测试在 procs 上跑。
- 变异：M13 点标签不清 `of`、M14 收件箱不带 `of`，都被新测试抓到。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 范围内测试 | check、fmt、clippy、lib web+ut+man、全量网页 e2e | check 0、fmt 0、clippy 0、lib 131 过、e2e 80/80、哈希 BF6700F665AA | 干净（1/3） |
| R2 | 静态一致性 + 逻辑 | 逐处读 `of` 的 20 处用法；`Running` 按插件名做 key（换插件不会带过去别的插件同名视图的 `of`）；非字符串的 `of` 丢掉；man 和设计稿的 3 条说法对代码 | 无代码问题；假 `ut` 文件头的注释没写"带 `of` 的读也记下"，补上（只改注释，照常计数） | 干净（2/3） |
| R3 | 可复现 | 网页构建两次比哈希；插件 e2e 连跑 3 次（没有改 Rust，Linux 不重跑） | 哈希两次都是 BF6700F665AA；e2e 11/11 ×3 | 干净（3/3） |

`open.of` 验收通过。其余遗留不变（真机测试、schema、`@N`）。
追加（同一天）：用户看了本地 demo 后说"需要兼容已有的Web主题或者配色"。

先定性：
- 共性，结构问题。插件页面自己画了一套外观，没有用网页共用的那一套：
  - 颜色名直接取终端主题的 16 色，网页用自己的浅色、深色时会看不清（深色主题的黄放在浅色网页上）；
  - 日志画在网页底色上，却用终端的 ANSI 颜色；
  - 9 种网页样式靠共用类名起作用（`bar`、`bubble`、`composer`、`send-btn`、`tag`、`row-press`），插件页面一个都没用，所以 8 种样式对它无效。
- 根治：颜色名换成网页的颜色变量（`pageTheme.ts` 已经从终端主题算好了 `--danger` 等）；日志像 pane 的屏幕一样画在终端底色上；插件页面用同一套类名。
- 同一次查出 demo 里的 3 个问题，一起修：Markdown 列表没有圆点（预设样式清掉了，补 `.plugin-rich`）；"归档"在列表底下，挪到会话标题旁；从一行打开的视图标签显示内部编号，改成这一行的名字（`Ctx.label`）。
- 另外 2 个原以为的问题，查 UnifyTerm 的 `plan-plugins.md` 后改判：`number` 不该加千位分隔（照协议改成原样显示）；标签列上的 `rule` 本来就不管（第 695 行），是 demo 数据写错了，不是页面的问题。
- 会不会引入新 bug：网页穿终端主题时（默认），`--danger` 等就是主题的红、绿、黄、蓝，颜色和原来一样，只是浅色主题的黄加深了（`pageTheme.ts` 本来就这样做）；`.tag` 是 HeroUI 已有的类，只加了字重和内边距，和群聊里的标签一样；确认框的名单只在多选时给，和原来一样。
- 测试：新增 3 个 e2e（浅色和深色下颜色等于网页的变量、对底色的对比度不低于 3、日志底色等于终端主题；9 种样式下这些类名都在、tui 的规则作用到气泡上；列表圆点、归档的位置、标签用名字、数字原样）。变异 M15 到 M19（红色不用网页的、日志回到网页底、去掉 `bubble`、去掉 `.plugin-rich`、数字加分隔）各被一个测试抓到。
- 测试自己的错（照常计数，不是代码的问题）：`contrasts` 辅助函数只比元素自己的底色，透明底会被当成黑色，得到 1.19；改用往上找不透明底色的比法。sketch 样式也给气泡画边，期望值只比 default 和 tui。列表顶上的"写邮件"按钮也有 `data-action`，期望改成只看"归档"。
- 用 ego lite 截图看过：浅色的 Docker 和邮件、浅色下的日志、tui 的邮件、sketch 加浅色的进程。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 范围内测试 | check、fmt、clippy、lib、全量网页 e2e | check 0、fmt 0、clippy 0、lib 131 过、e2e 83/83、哈希 700E1E7FF941 | 干净（1/3） |
| 第七次 | 静态一致性（同一假设别处还有没有） | 查插件代码里剩下的 `toLocaleString`、`text-muted`、`palette[` | `trend` 的最后一个数还在用 `toLocaleString`（和 `number` 同一个问题，上次只改了一处）。改成原样显示；fixture 加一个 12345 的 trend，测试查"12345"；改回去时测试失败（M20）。其余：时间的 `toLocaleString` 是日期，该本地化；日志工具条在网页底上用网页颜色，日志行在终端底上用终端颜色，都对 | 不计数 |
| R1 | 范围内测试 | check、fmt、clippy、lib、全量网页 e2e | check 0、fmt 0、clippy 0、lib 131 过、e2e 83/83、哈希 16E5E28AD8E9 | 干净（1/3） |
| R2 | 静态一致性 | 插件代码里写死的颜色；设计稿说的类名在代码里有没有用、CSS 里有没有规则 | 写死的颜色只有视频预览的 `bg-black`（视频的黑边，Files 预览也这样）；`bar` 3 处、`bubble`/`bubble-mine`、`composer`、`send-btn`、`tag`、`row-press` 2 处、`plugin-rich`、`log-faint` 3 处都在用；styles.css 里 16 条新规则 | 干净（2/3） |
| R3 | 可复现 | 网页构建两次比哈希；插件 e2e 连跑 3 次 | 哈希两次都是 16E5E28AD8E9；e2e 14/14 ×3 | 干净（3/3） |

颜色和样式验收通过。

追加（同一天，晚上）：插件改名、照 UnifyTerm 0.41 的正式 schema 改、真机测试；另修 Tailscale 证书。

1. 用户："要写清楚，是 UnifyTerm 的插件。后续可能 keepane 会有自己的插件，所以要区分一下。"
   - 看得见的：导航"UT 插件"（UT plugins），标题"UnifyTerm 插件"。
   - 看不见的也改，给 keepane 自己的插件留出名字（都还没发布，改了没有兼容问题）：位置 `plugins` 改 `ut`，接口 `/api/plugins` 改 `/api/ut/plugins`，设置名 `keepane-plugin…` 改 `keepane-ut-plugin…`。旧名字全仓库 0 处（发布说明和这份记录的旧条目除外）。
2. UnifyTerm 发来 serve 0.41.0（4ce7d8e），和草稿有 4 处不同。keepane 受影响的只有一处：`action/run` 的 `preview` 是一个路径字符串，不是 `{path, name, size}`。
   - 定性：共性、结构缺陷。网页的类型是照草稿手抄的，Rust 的测试拿 `PATH_FIELDS` 和一段手写清单比（设计稿说它读 schema，其实没读）。草稿一变，哪边都发现不了。
   - 根治：UnifyTerm 的 `docs/plugin-schema.json` 拷到 `web/src/plugins/schema.json`；`npm run schema` 从它生成 `schema.ts`（json-schema-to-typescript；没写形状的字段生成 `unknown`）；`types.ts` 只留 keepane 转交时改了的和自己接口的形状。Rust 测试 `path_fields_are_the_schemas` 从 schema 里走出每个 `x-ut-path` 字段，和 `PATH_FIELDS` 比。
   - 换成生成的类型后，编译报出 36 处不合：`preview` 的形状、`opens` 是两种之一（`url` 或 `path`）、`cells` 可以没有、很多字段可以是 `null`。逐处改了。
   - 变异：`PATH_FIELDS` 改回 `preview.path`，测试失败（left 有 `preview.path`，right 是 `preview`）。
3. 真机：一个单独的测试服务器（自己的 socket、会话目录、日志目录、空配置），`KEEPANE_UT` 指向 ut 0.41.0，`UNIFYTERM_CONFIG` 只含 ut-plugins web-preview 构建的 procs、docker、syslog。用 ego lite 点开：进程 423 行，一行的详情（路径、父进程、命令行）；系统日志的"来源"84 行，"日志"读出 5000 行，信息蓝、警告黄；Docker"全部"3 个已停止的容器，和本机一致。只看，没有运行动作。
4. Tailscale 证书（用户：网页"过一会就 Failed to fetch"，刷新后"您的连接不是私密连接……ERR_CERT_AUTHORITY_INVALID"（地址是这台电脑的 Tailscale 名字））。
   - 事实：服务器 10:04 启动时 Tailscale 还没登录，日志"no Tailscale certificate: tailscale is not logged in"；12-10、12-12、12-13、12-17、12-18 每次启动都是这样。`keep_tailnet` 失败后等一整天才再问。按这个名字连上 keepane，拿到的是本机 CA 签的证书（SAN 只有这台电脑的 Tailscale 地址和 `.local` 名字），这台电脑和 Mac 上都核对过。
   - 推断（没有复现）："放一会就 Failed to fetch"是浏览器重新连接时证书检查不过。Mac 上 ego 开着页面 10 分钟、每 30 秒一次请求，20/20 都是 200（页面在前台，ego 记着以前的"继续前往"）。
   - 定性：共性。和防火墙检查（1.8.0）同一个不成立的假设："keepane 启动时，别的东西已经好了"。防火墙已经改成 3、15、60 秒后再读、之后每 10 分钟；证书收敛到同一种做法：失败后 1 分钟、5 分钟、之后每 10 分钟，要到后每天续。同一个错误只记一次日志。
   - 会不会引入新 bug：要到证书的路径不变（每天）；之前已经有证书、续期失败时照样用旧的；每 10 分钟多一次 `tailscale status`。单元测试 `a_failed_ask_for_the_tailscale_certificate_is_tried_again_soon`；变异 M21（失败后等一天）被它抓到。
5. 分享页里 demo 全黑：分享页用沙盒（没有 `allow-same-origin`）显示 HTML，demo 一读 localStorage 就抛 SecurityError。是 demo 自己的问题，不是分享页的（沙盒是有意的）：demo 读不了时改存在内存里。
6. 顺手加固检查（不是被验收代码的问题）：网页 e2e 的测试服务器没设 `KEEPANE_LOG_DIR`，日志写进了用户的 server.log，证书也用了用户的 `web-tls` 目录。今天查掉线时，那些 "web: stopped" 就是它们写的。`serve.ts` 设了自己的日志目录；跑一次插件 e2e，用户的 server.log 增长 0 字节。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 全量测试 | fmt、clippy、全部 lib、`npm run check`、网页全量 e2e | fmt 0、clippy 0、lib 970 过 / 3 ignored、check 0、e2e 83/83、哈希 CF31B8A0DCCE | 干净（1/3） |
| R2 | 静态一致性 | 旧名字；schema 重新生成是否一样；拷贝和 UnifyTerm 的是否一样；`types.ts` 还剩什么手写的 | 旧名字 0；重新生成逐字节相同；拷贝逐字节相同；手写的只剩 `RpcError`、`LogRead`（keepane 自己的）。查出测试服务器写用户日志（第 6 条，检查自己的问题，照常计数） | 干净（2/3） |
| R3 | 可复现 + 机制存活 | 构建两次；插件和导航 e2e 连跑两次；M21 | 哈希两次都是 CF31B8A0DCCE；20/20 ×2；M21 被抓到 | 干净（3/3） |

验收通过。

发版时（1.18.0）：CI 的 Windows 测试挂了 1 个，`a_copy_fed_the_changes_after_a_snapshot_shows_what_the_pane_shows`（"the flood printed" 15 s 超时：PowerShell 打 24000 行、约 1.7 MB）。本机全量那天也挂过 3/5 次，比以前记录的多，说不清是不是这次改动，按代码的问题查：

- 对照：一个 git worktree 编改动前的 1.17.1（dbafca4），和 1.18.0 交替各跑 5 次全量 Rust e2e。
- 1.17.1：3/5 次失败（镜像副本 1 次、`a_pane_of_another_machine_is_watched_live_and_typed_into_only_with_full` 2 次、`under_the_clock_something_moves_with_the_machine` 1 次）。1.18.0：1/5 次失败（镜像副本 1 次）。
- 结论：不是这次改动。改动前的版本在同一台机器上失败得更多，挂的都是有固定等待时间的跨机器、时钟测试；这台机器当时负载高（用户的几个 agent 和浏览器在跑）。改动碰到的服务器代码（`ut` 的查找位置、`quiet_program`、tokio 的 `process` 特性、证书线程）不在这些测试的路径上，这一部分是读代码得出的。
- `gh run rerun --failed`。
- 留着的：跨机器镜像这几个测试的 15 秒等待在负载高时不够。加固要改共用的等待（`wait_joined`、`wait_capture`），影响面大，另作一条。

## 286. 本机的面板不等别的机器；测试不写真正的日志（2026-12-19）

用户："网络连不上的时候，不应该影响本机操作"；"一定要让ctrl b v相应非常快，无延迟感应"；"如果是网络问题，不属于我们修复的范围，但是另一个问题是我们的缺陷"；"内存问题可以后续再继续排查，其他的可以先修"；"继续，修完发版"。

起因：那天到 Mac 的连接被本机的代理（TUN 模式没有排除 Tailscale 的网段）截走，时通时断；`C-b v` 停在 Mac 的 pane 上时卡住，上下移动也卡。网络是用户那边的事（已告诉用户在 TUN 的排除里加 `100.64.0.0/10` 和 `fd7a:115c:a1e0::/48`）；keepane 的缺陷是面板等别的机器。

定性：
- 个性还是共性：查了所有"问 server 再画"的地方。server 的事件循环不等（问别的机器的在 `link_dispatch` 的后台任务里）；网页每块各自取数（`hooks.ts`）；设置面板（`settings.rs`）同样的写法，但只问本机（`show-settings`、`show-bindings`、`show-format`、`set`），不会碰到别的机器。只有 dashboard 一处。
- 结构还是边界：结构。dashboard 每一轮依次同步问 15 个左右的问题，再画，再读键；别的机器的 pane 的收件箱、任务、屏幕、目录都转到那台去问（真机一个收件箱 3.5 s，断线时等到超时 10 s）。不是"某个超时设长了"，是"按键要等这一轮问完"这个设计。收敛到一处：`dashboard/asker.rs`。
- 打开面板慢（约 0.5 s）的根源，打点量出来：本机读数第一次（Windows PDH）371 ms，在第一屏之前同步做。

改动：
- `src/dashboard/asker.rs`（新）：后台问。`look`：本轮还有时间就等它（一轮共 40 ms，每问至少 10 ms），没答上给上一次的；同一个问题同一时间只问一次；记住的回答最多 64 份（最久没看的先忘）。`run`：动作等 0.5 s，没答上以后由 `take_ran` 在提示行说。`wait_input`：等键时有问题在路上，每 50 ms 收一次，到了就重画。
- `src/dashboard.rs`：每轮的问题改用 `look`（`list-panes` 仍同步：本机，画面的骨架）；第一次没答上的面板显示"waiting for the answer…"；动作用 `run`；按键后先 `keep_place`/`keep_pick`（本机，一毫秒）再立刻用手上的数据重画；本机读数在后台线程每秒读一次（只在"本机"一栏显示时）；找 `ut` 在后台。
- 测试日志：`tests/console.rs` 起的程序都设 `KEEPANE_LOG_DIR`（4 处）；`tests/e2e.rs` 初始化时设一次（手设的保留：真语音测试要读真模型）。之前 console 测试的 server 把 "loaded …keepane-console-base…"、"server exiting" 写进用户真正的 `server.log`（当天 15 点后 36 次）。e2e 同样：作为程序起的 server，和进程内 server 放在日志目录下的东西（连接密钥、缓存、证书）。
- 测试：e2e `a_machine_that_stops_answering_does_not_hold_up_the_board`（一个会"不说话"的 TCP 中继；B 的网页在 127.0.0.2，中继在 127.0.0.1 同端口，因为 A 跟着 B 报的地址走）：说话时、断线时按键到画面变化、断线时重开、本机读数到来、断线时退出、`list-panes` 不受影响。单元测试 6 个（asker）。
- 文档：设计稿 link.md 第 22 条；man 的 board 一段。

会不会引入新 bug：
- 别的机器的面板先显示上一次的回答：最多晚一轮（1 s，回答到了就提前）。第一次显示"waiting for the answer…"，原来是等到有为止。
- 动作超过 0.5 s 不再当场说结果：提示行先写 "asked: …"，答了再换成结果。原来按键卡到答完。
- 按键后的立即重画用的是旧数据：下一轮（至多 40 ms 后）补上新的。
- 位置在画之前保存：原来是下一轮保存，关得快的面板会回到旧页（开发时 e2e 抓到过：重开在第 2 页）。
- 本机读数晚一点出现（后台第一次 371 ms），先显示 "reading…"（原来也有这一步，只是被第一屏挡住）。
- 本机问题照样每轮问、40 ms 内都答得上：本机的数据和原来一样每轮新。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| 第一次 | 代码正确性 + 全量 | review 主循环和 asker；Windows 全量 | review 发现：记住的回答没有上限（面板开几小时、看过的每个 pane 的屏幕各一份），加 64 份上限和单元测试。全量 e2e 2 项失败（见下） | 不计数 |
| 第二次 | 对照 | 失败的两项：改动前（HEAD 的 worktree）和改动后交替各跑 3 次全量 e2e | `a_copy_fed…`：改动前 3/3、改动后 3/3 都失败（"the flood printed" 15 s 超时，PowerShell 打到 11 211/24 000 行，单跑通过）——既有的，每次都挂，1.18.0 那条记的"另作一条"。`a_pane_of_another_machine…`：改动后 2/3、改动前 0/3；现场是 echo 之后新出来的提示符让屏幕变了，测试只等了 echo。两项都是测试的错，修测试：`wait_joined_within`，洪水等 90 s（测的是一个字节不少，不是 shell 多快）；等 echo 和它后面的提示符 | 不计数（改了代码：日志目录） |
| 第三次 | 机制通路（变异） | 6 个变异，各跑对应测试，按字节恢复并核对哈希 | M1 每轮等 20 s、M3 不读本机、M4 不设上限、M5 同一问题问两次：被抓。**M6 等键时不收回答：漏了**（e2e 里 B 在 40 ms 内就答了，测不到）。把等键的循环移进 `Asker::wait_input`，加单元测试（150 ms 后到的回答 1 s 内结束等待），M6 被抓。M2（按键后不先保存位置）漏：位置照样在同一轮末保存，差的是 40 ms 内的窗口，e2e 没法确定地测，记下 | 不计数 |
| R1 | 静态一致性 + 全量 | 常量有没有人用；设计稿、man 的数字逐条对代码；Windows 和 Linux 全量 | 5 个常量都在用；文档的 40 ms、64 份、0.5 s、每秒一次与代码一致；"原来 480–590 ms"没有原始数据，改成打点的 433 ms（文档改动不重计）。fmt 0、clippy 0；Windows lib 976、console 16、e2e 221；Linux lib 954、e2e 216——新测试 1 次失败：镜像 `live` 了 session 还没到，测试只等了 `live`（同类测试都等 `has-session`），测试的错，改后单跑 Windows 1/1、Linux 5/5。真正的 server.log 增长 0 B | 干净（1/3） |
| R2 | 边界与退化输入 | `run` 只在 `main` 调用（进程退出，读数线程不留）；断线时按 `q` 退出（runtime 析构会不会等）；窄窗口不读本机；Windows 和 Linux 全量 | 断线时退出 85 ms、84 ms（加进测试，限 2 s）；Windows lib 976、console 16、e2e 221；Linux lib 954、e2e 216；server.log +0 B | 干净（2/3） |
| R3 | 可复现 + 并发 | 新测试连跑 5 次比分布；review：同一问题只一个线程，问题每轮变时线程数受超时限制（约 10 个），`asking` 答了或超时就清；全量再跑 | 5 次：打开 151–167 ms，断线重开 166–191 ms，说话时按键 29–94 ms，断线时 27–166 ms，退出 59–83 ms，`list-panes` 0.3–0.6 ms，那台的收件箱从命令行问 10.1–10.3 s；Windows e2e 221、lib 976、console 16；Linux 新测试 3/3 | 干净（3/3） |

验收通过。遗留：
- 内存：用户的 server 1.2 GB（峰值 2.0 GB），这天 Mac 断线重连 13 次、快照 4 次、Claude 对话记录绑定 19 次；用户说后续再查。
- M2 的 40 ms 窗口没有自动测试。
- 跨机器镜像几个测试仍共用 15 s 的等待；这次只给洪水单独放宽。

发版时（1.18.1）：CI 的 macOS 任务在 clippy 失败：`function quiet_relay is never used`。新测试带 `#[cfg(not(target_os = "macos"))]`（macOS 默认没有 127.0.0.2），它的辅助函数没带；Windows、Linux 都用到它，本地两个系统的 clippy 抓不到。是被验收的代码的问题（只是编译配置，行为不变），修后重新计轮，范围是"macOS 下 `tests/e2e.rs` 编得过、别的系统上这个测试仍在跑"：

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 静态一致性 | `quiet_relay` 只被那个测试用（2 处：定义和调用），两处 cfg 相同；fmt、clippy；测试数和改前比 | fmt 0、clippy 0；Windows e2e 221、Linux e2e 216（和改前相同：测试没被 cfg 掉）；Linux lib 954。本机交叉检查 macOS 不行（`ring` 要 C 编译器）；用户的 Mac 上没有源码，在那里开的 2 个 pane 已关 | 干净（1/3） |
| R2 | 另一个系统（真 macOS） | 推送后看 CI 三个系统（本机做不了 macOS 检查） | CI 50473583754：macOS、Windows、Ubuntu 的 fmt、clippy、test 全过，网页检查过 | 干净（2/3） |
| R3 | 可复现 | 新测试连跑：Windows 3 次、Linux 3 次 | Windows 3/3：打开 152–275 ms，断线时按键 25–113 ms，退出 60–69 ms；Linux 3/3（各 13.4 s） | 干净（3/3） |

验收通过，发 1.18.1（tag 在 c14c5ab）。


## 287. server 不再把 Agent 的对话记录留在内存里（2026-12-20）

用户："Keepane里Server占的内存，是不是由Keepane里的程序决定的？"；"比如有Agent，一个Agent差不多300多兆内存。"；"现在查吧，查完修，先看一下当前的状态。"；"今天出那个问题的时候，是网络连不上，远程的Keepane。一直断线重连。"

现状（只读量）：用户的 server 私有内存 1488 MB、工作集 1506 MB、峰值 1838 MB，句柄 387、线程 60；从前一天 20:38 起，日志里没有断线重连。16 个 pane 的屏幕加滚动历史按每格 32 字节算约 90 MB。Agent 自己的内存在它自己的进程里，不算 server 的。

查法：只读扫描 server 进程的私有内存（`VirtualQueryEx` + `ReadProcessMemory`，不落盘）。1483 MB 里有 3 块大内存：821 MB、394 MB、85 MB，内容是 Claude 对话记录的原文，大小对上 3 个正在写的对话记录（832 MB、395 MB、87 MB）。

根源：`agents.rs` 的 `Tail::read` 第一次读一个对话记录时，`read_to_end` 把整个文件读进一个缓冲区，再 `extend` 进 `partial`（此刻两份：峰值 1838 MB 的来源）；处理完整行后 `partial.drain(..start)` 只留半行，但 `Vec` 不还容量，于是文件多大就一直占多大，直到 Agent 退出。断线重连不是这次的原因（这段时间没有重连）。

定性：
- 个性还是共性：搜了全仓整读文件（`fs::read`、`read_to_end`、`read_to_string`）和长期持有的 `drain(..)`。一直占着的只有 `Tail::read`。临时整读的大文件：`agentsync`（把 Agent 会话传到另一台机器时，整读对话记录、算哈希、改写 `cwd`），用完就还，只在用户手动传会话时出现，记为遗留；其余整读的是小文件（密钥、配置、当天事件日志），`drain` 的其余 4 处（`vtinput`、`done`、`trace`、`share_host`）都有上限。
- 结构还是边界：结构。"新增部分一次读完"让内存和对话记录的大小成正比，没有上限。改成固定块读：每次 1 MB（`TAIL_PIECE`），每块读完就处理掉整行，缓冲区只留没写完的一行，读完超过 64 KB（`TAIL_KEEP`）的容量还给系统。

改动：`src/server/agents.rs`：`Tail::read` 分块读；新 `take_lines`（每块只从新数据里找第一个换行，比一块长的行不重复扫）。单元测试 `a_long_transcript_is_read_without_being_held`：一行比一块长（2 MB 多）、整份 5 MB 跨很多块、最后半行；读完行数、token、偏移都对，半行留着，容量 ≤ 64 KB，半行写完后再读一次只多一轮。

会不会引入新 bug：
- 读出来的东西不变：每行仍按原来的顺序、原来的函数（`feed`、`steps.feed`）处理；偏移仍是读过的字节数。原有测试 `a_tail_reads_whole_lines_as_they_come`（半行等待、没有新内容不重算、文件变短从头读）不改照过。
- 读到一半出错：原来整批丢掉、偏移不动；现在已读的块已处理、偏移跟着走，半行留在 `partial`，下次接着读，不重算也不漏。`Interrupted` 重试。
- 每次有新内容时分配 1 MB 的块，读完就还；没有新内容时和原来一样直接返回。
- 一次读完很大的积压仍在一次 look 里解析完（和原来一样的时间），只是不再占那么多内存。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 静态 + 端到端 | fmt、clippy；lib 全量；读对话记录的 4 个 e2e；隔离的临时 server（`-L`、空配置、自己的 sessions/日志目录、`CLAUDE_CONFIG_DIR`）里一个假 Agent（`claude.exe` 是 keepane 的复制，跑 `view`）、300 MB 对话记录，旧版 1.18.1 和新版对照 | fmt 0、clippy 0；lib 977/0；e2e 4/4。旧版：私有内存 5 → 311–312 MB 一直不降，峰值工作集 626 MB；新版：5 → 11 MB，峰值工作集 60 MB；两边读到的一样（turns=78139、tokens=234k） | 干净（1/3） |
| R2 | 机制通路（变异） | 4 个变异，各跑 `agents::tests::a_`，按字节恢复并核对哈希 | A1 不还容量、A2 漏看新块的行、A4 偏移算错：被抓。A3 每块 64 MB：漏（块大小只改峰值，不改留下的；峰值由 R1 的端到端量：626 → 60 MB），不是代码的问题 | 干净（2/3） |
| R3 | 可复现 + 另一个系统 | 端到端再跑 2 次；Windows 4 个 e2e 连跑 3 次；Linux 的 agents、trace 单元测试和 3 个 e2e 连跑 3 次 | 端到端 2 次都是 5 → 12 MB、峰值 60 MB、turns=78139；Windows e2e 3×4/4；Linux lib 52/0、e2e 3×3/3 | 干净（3/3） |

验收通过，发 1.18.2。遗留：
- `agentsync` 传会话时整读对话记录（临时，峰值约为文件大小的 2–3 倍），另作一条。
- 用户的 server 要升级并重启后，内存才会降下来。

## 288. 瘦身：pane 历史、传会话、命令启动、程序大小；文档、测试（2026-12-20）

用户："这个项目里面的文档应该特别多，很多都容易干扰记忆……留一些关键节点就行了。"；"很多不需要的测试用例也可以清理掉了。"；"总之，把这个项目瘦身一下吧。我希望它的性能更高、占资源更少、响应更快。" 选了：文档"中等"、测试"只删重复和过时的"、程序"再查内存、响应速度、缩小可执行文件"；之后"后面这种你按推荐来就行了"。

做了什么：
1. 文档（提交 166a591）：验收记录只留最近 10 条全文，更早的每条一行做索引，全文在 `git show e2b5feb:docs/acceptance.md`；删掉做完的设计稿（7 个 html/md），改了 6 篇设计文档里过时的说法。
2. 测试：1278 个测试里，函数体相同的只有 2 组，都是 Unix 和 Windows 各一份、各自只在一个系统上编译，不算重复。测了已删代码的测试编译不过，所以不会留着。删掉 1.10 宣传片的 6 个录制（`tests/demo_frames.rs`，685 行；视频已发布，不再录）。其余 13 个 ignored 录制给 `make-demos` 用，留着。按覆盖率删"被别的测试覆盖的"不做：覆盖只说明代码跑过，不说明断言了什么，回归测试常和大测试走同样的行。
3. pane 历史的内存（根源）：vt100 的 `Row` 用 `Vec<Cell>` 存满一行的宽度，每格 32 字节；一行进了历史就只读不改，后面没写过的格子也一直占着。200 列宽的 pane，一行 `ls` 输出也占 6.4 KB。改法：行进历史时 `Row::pack` 去掉末尾没写过的格子（`cell::BLANK`），`Row` 另记宽度 `width`，读到没留的格子当空白；要改这一行时先 `unpack` 补回。快照写出的仍是整行（格式不变，新旧版本互通），读回来的历史行也 pack。新 `Screen::scrollback_cells` 数留下的格子。
4. 传会话（agentsync）的内存：发送方把要发的对话记录改写后写到包旁边的临时文件（`out.chatN`），再从文件流式打包、算哈希；接收方先存成 `path.keepane-came`，再逐行 `swap_id`、查 JSON，写 `path.keepane-part`，最后改名或追加。临时文件由 `Scratch` 在 Drop 时删。对话记录不再整份进内存。
5. 命令启动（Windows）：keepane.exe 启动时载入 shell32、user32、ole32、oleaut32、propsys、combase、pdh、mmdevapi、powrprof、iphlpapi，大多数命令用不到。`build.rs` 对 MSVC 的可执行文件加 `/DELAYLOAD`（只对 bins，不影响构建脚本和测试程序），第一次调用时才载入。
6. 程序大小：网页只内嵌 gzip（`PAGE_GZ`），不收 gzip 的客户端第一次请求时解压一次（`OnceLock`）。试过 LTO：fat 19.6 MB、thin 19.9 MB，构建时间 140 s → 400 s 以上，不做。

定性：
- 个性还是共性：pane 历史是共性——所有 pane、所有平台都走 vt100 的同一个 `Row`。搜了 vt100 里所有建行、进历史的地方：`Grid::set_size` 缩小时推进历史、`Grid::scroll_up` 推进历史、快照读回历史，3 处都 pack；屏幕上的行要改，不 pack。agentsync 的整读与 287 的 `Tail::read` 是同一个假设（"文件小到能整读"），这次把它的两端都改掉。
- 结构还是边界：结构。内存和"行宽 × 行数"成正比，不和写了多少字成正比；改成按写了多少存。

会不会引入新 bug：
- 读出来的一样：历史行的格子、颜色、擦到行尾的底色、宽字符（包括正好占最后两列的）、换行标记、敲进去的空格、只有最后一格有反显，画出来、取文字、算差分重画，都和在屏幕上时一样；快照字节再写一次一样。
- 屏幕上的行不 pack，`get_mut` 等改动前先 `unpack`，所以改行的路径不变。
- 代价：纯滚动时解析慢约 5%（300 000 行、23 MB：581.8 → 611.0 ms，各取 5 次最好的一次）。
- 延迟载入：这些都是系统 DLL，一定在；第一次调用多一次载入。测试程序不带这个设置，e2e 用的 keepane.exe 带。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 代码 review + 全量 | 读整批 diff；fmt、clippy；Windows 全量 | review 找到 3 处注释与代码不符（web.rs 两处、build.rs 开头没提延迟载入），只改注释，不重计。全量 lib 980/0、console 16/0、e2e 220/1：`under_the_clock_something_moves_with_the_machine` 0.8 s 里 2 帧（要 ≥3），单跑 5/5 过，285 条记过 1.17.1 在负载下也这样失败，不是代码的问题 | 干净 |
| R2 | 机制通路（变异） | 8 个变异，按字节恢复并核对哈希 | 第一次：5 个被抓，3 个漏（`cells()` 只走留下的格子、`get()` 对没留的格子给 None、读回的历史不 pack）——测试缺了差分重画、`cell()`、留下格子数的检查。补上（留下的格子数按屏幕上每行最后一个非空格子精确算），加 P8（pack 什么都不做），9/9 被抓 | 发现问题，不计数，重新开始 |
| R1' | 全量 | Windows 全量（最终代码） | lib 980/0、console 16/0、e2e 220/1：`panes_the_system_ends_before_a_shutdown_is_told_are_saved` 等"没有关机就消失"超时。算一下：pane 在 pwsh 启动 + 0.3 s 后结束，再过 `SYSTEM_END_HOLD` 10 s 和至多一次 tick 才去掉；测试从开窗口起只等 3 + 10 s，余量 1.7 s 减 pwsh 启动时间，满负载下不够。单跑 5/5 过。错在测试的时间，不是代码的问题；加固：这一步自己等到 25 s。改后单跑过 | 干净（1/3） |
| R2' | 另一个系统 + 端到端 | WSL Linux 全量；隔离的临时 server（`-L`、空配置、自己的 sessions/日志目录）里一个 200×50 的 pane 打 30 000 行、`history-limit 20000`，旧版 1.18.2 和新版对照；启动时间中位数（41 次，3 组）；200 MB 对话记录传会话的峰值 | Linux fmt 0、clippy 0、1174/0（18 ignored）。历史：旧版 +132.8 MB，新版 +13.4 MB（R1 前另一次 133.3 / 13.5）。启动：cmd 22 ms；`-V` 旧 37.6 新 26.7 ms；`list-sessions` 旧 43.1 新 28.5 ms（单看延迟载入，同一份代码对照约 −5 ms）。exe 20.84 → 19.96 MB。传会话峰值工作集 15 MB（旧 614 MB） | 干净（2/3） |
| R3' | 可复现 + 边界 | Windows 全量再跑；新测试和窄屏/宽字符边界测试连跑 20 次 | lib 980/0、console 16/0、e2e 221/0；边界 4 个测试 20/20 | 干净（3/3） |

验收通过，发 1.18.3。遗留：
- 用户的 server 要升级并重启后才用上（`scoop update keepane`，再 `keepane restart`）。
- agentsync 里仓库文件（不是对话记录）仍整读进内存，它们是工作区文件，大小有限，记下不改。
- 历史里每行仍是 32 字节一格；再省要改 Cell 的存法，代价大，这次不做。

## 289. 在 UnifyTerm 里，pane 的命令结束告诉 UnifyTerm（`terminal-command-end`）（2026-12-20）

UnifyTerm 的维护 agent 在 #unifyterm-keepane 提出：把当前 pane 的 `OSC 133;D` 转给外面的终端，好让 UnifyTerm 在命令结束时亮窗口边缘。用户（经它转达）："做吧，和 keepane 一起把 UtCommandEnded 做了"。

定性：
- 根源：`OSC 133` 属于外层 shell。keepane 自己就是外层 shell 跑的一条命令，转发 `133;D` 会让 UnifyTerm 以为 `keepane` 这条命令结束了。所以双方约定另一个序列 `OSC 633;P;UtCommandEnded=<exit>,<ms> ST`，两个值都可以空。
- 个性还是共性：个性。只有"命令结束"这一处要告诉外层终端；kitty 图片已经走 `ClientMsg::Terminal` 告诉 server 外层终端能做什么，这次在同一条消息里加 `unifyterm`。
- 结构还是边界：新功能，不是修 bug。

做了什么：
1. `pane::Finished` 加 `code`（shell 给的退出码；PowerShell 的钩子只给成败，成 0 败 1；只有 `133;D` 没有数字时为空）和 `ms`（命令用时）。
2. 客户端看 `TERM_PROGRAM`（不分大小写等于 `unifyterm`）判断外层是不是 UnifyTerm，连上后在 `Terminal { kitty, unifyterm }` 里告诉 server。这条消息只发给同版本的 server，加字段不影响旧版本。
3. 新选项 `terminal-command-end`：`auto`（默认，只告诉 UnifyTerm 里的客户端）、`on`（告诉所有客户端）、`off`。
4. server 在命令结束时（重放快照时不发），只告诉"当前窗口的活动 pane 就是这个 pane"的客户端。切换 pane 时不补发。
5. 手册、两份 README 加"在 UnifyTerm 里用"一节：选项、退出码的来源、透明背景（`terminal` 主题，或 `window-style bg=default`；这时 `pane-dim` 没有颜色可调暗，不起作用）。

会不会引入新 bug：
- `terminal-command-end` 默认 `auto`，不在 UnifyTerm 里的客户端收到的输出和以前一样（e2e：另一个客户端什么都没收到）。
- 发出的是 `633;P`，不是 `133;D`（e2e：输出里没有 `\x1b]133;D`）。
- `Finished` 的其他字段不变，完成通知、git 提示的测试照常通过。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 代码 review + Windows 全量 | 读整批 diff；fmt、clippy；Windows 全量 | review 找到 1 处测试缺口：没有退出码时（只有 `133;D`）没测，补上。全量 lib 2 个失败：`every_option_is_listed_once`、`the_persons_options_and_the_secrets_are_options`——新选项插进了 `PERSONS`（agent 只读的那组），没进 `SHOWABLE`（两组都有 `done-webhook-secret`，插入时命中了第一处），`show-options` 看不到它。移到 `SHOWABLE`。另外这次全量在 lib 第 777 到 864 个测试之间停了 6 小时（05:03 到 11:16），等待没设超时；系统日志里这段时间没有睡眠、没有磁盘满的记录，原因不明 | 发现问题，不计数，重新开始 |
| R1' | 可复现 + 影响范围内的测试 | lib 连跑 5 次，每次限时 3 分钟；e2e 只跑影响范围内的 8 个（新测试、kitty 图片、完成通知、完成条件、git 提示、等待和响铃、prefix y、Ctrl+C） | lib 5 次都是 981/0（4 ignored），每次 24 到 26 s，没有再停住；e2e 8/8，15 s。按用户 11-25 定的规则不再跑全量 | 干净（1/3） |
| R2 | 机制通路（变异） | 9 个变异，每个限时 15 分钟，按字节恢复并核对哈希 | 9/9 被抓：`auto` 告诉所有客户端、`on` 只告诉 UnifyTerm、`off` 当 `auto`、不看活动 pane、没有退出码写成 0、用 BEL 结尾、`ms` 恒为 0、丢掉退出码、`UnifyTerm` 区分大小写 | 干净（2/3） |
| R3 | 另一个系统 + 文档对代码 | WSL Linux：fmt、clippy、lib 全部、e2e 影响范围内的 8 个；对照 README、手册、ipc 注释和代码 | fmt 0、clippy 0、lib 959/0、e2e 7/0（`ctrl_c_stops_what_a_pane_runs` 只在 Windows 编译），新测试在 bash 上读到退出码 3。手册一行和 `optinfo` 逐字相同（有测试）；zsh 钩子 `printf '\e]133;D;%s'` 给的是 `$?`，与 README 说的"bash、zsh 给命令自己的退出码"一致；`themes/terminal.conf`、`window-style` 都在 | 干净（3/3） |

验收通过，发 1.19.0。遗留：
- R1 那次 lib 测试停住 6 小时，原因没查到（5 次重跑没有再现）。以后后台测试一律加超时；再停住时不带 `-q` 跑，找出停在哪个测试。
- UnifyTerm 那边拿真的 keepane 1.19.0 验 ST 结尾和"只告诉活动 pane"，两边再一起发。
- 用户的 server 要升级并重启后才用上（`scoop update keepane`，再 `keepane restart`）。

## 290. 列表选中条移动时留拖尾；Scoop 安装的 server 从固定位置运行，防火墙不再每次更新都问（2026-12-20）

用户问 prefix w、prefix v 里选中条跳转能不能有动画，选了"keepane 做"，又问"为啥每次更新完 keepane，kill 之后重新打开都弹一下权限确认框"，选方案 A。用户："改吧，一起全部改完了发版"。

定性：
- 拖尾：新功能。共性做法：server 画完列表后，在画出的格子里按 `mode-style` 的底色找选中条（`trail::runs`），和上一帧比，找出"选中条离开、那一行文字没变"的段（`trail::left_behind`），所以 choose-tree、菜单、所有列表都有，不用每个列表报告自己的选中位置。dashboard 是独立进程，画的是字符串，用同一个 `trail` 模块，在 `picked()` 画的位置记下选中段。
- 外观从提议的"渐渐变淡"改成"从右端往回收"：用户的主题是 `terminal`（列表底色是终端自己的 `default`），keepane 不知道这个颜色，算不出中间色。
- 防火墙：根源是 Windows 防火墙按程序文件的真实路径（junction 解开后）认程序；Scoop 每个版本一个目录，每次更新 server 都是新程序。用户机器上 1.10.0 到 1.19.0 每个版本一条规则，12-02 给 `current` 加的规则不起作用。结构问题：在唯一的入口 `__server` 处，Scoop 安装就复制到 `%LOCALAPPDATA%\keepane\server` 再从那里启动（`platform::serverexe`）。复制件用 `from.txt`（路径、大小、修改时间）判断是不是同一个程序，同一版本不重复复制。
- 复制件要分清"运行的程序"和"安装的程序"：pane 的 `PATH`、toast 登记用安装的那个（`takeover::installed_exe`，由 `__server --installed PATH` 告诉，不用环境变量，免得 pane 继承）；防火墙检查用运行的那个（复制件，就是在监听的程序）。`takeover::installed_self` 不把复制件当安装（pane 里的 `view` 从复制件运行，否则可能把登录启动项改成复制件）。

会不会引入新 bug：
- 非 Scoop 安装（MSI、zip、cargo、macOS、Linux）：`relaunched` 第一步就返回 false，和以前一样。
- 复制不成（另一个 socket 的 server 正在用复制件）：等 2 秒重试，仍不成就从 Scoop 目录运行并写日志，和以前一样。
- `animation off` 或 `animation-time 0`：没有拖尾（e2e 两处）。列表滚动、翻页、过滤：那一行文字变了，没有拖尾（单元测试）。
- 终端缩小后再移动选中条：R4 review 发现会越界 panic（`Grid::get` 不检查边界），改为尺寸变了就丢掉上一帧的记录。

影响范围内的测试（按 11-25 的规则不跑全量）：lib 全部；console `choose_tree_through_the_real_keyboard`；e2e 54 个（名字里或正文里有 choose-tree、菜单、dashboard、`animation`、`mode-style`、PATH、takeover 的测试，加 3 个新测试，清单在 scratchpad `round-trail.ps1`）；Linux 同一批（只在 Windows 编译的除外，50 个）。

| 轮 | 视角 | 做了什么 | 数字 | 结论 |
|---|---|---|---|---|
| R1 | 代码 review + 测试 | 读 server/main/takeover 的 diff；Windows lib、console、e2e 54 | review：`KEEPANE_INSTALLED_EXE` 环境变量会被所有 pane 继承，改成 `--installed` 参数；toast 登记改用安装的程序。e2e 53/1：新的 dashboard 测试把"离开的那一行"取错（按 `g` 本身也会产生拖尾）。Linux 两个新测试都失败：列表测试在第 0 列找不到高亮（平台主题不同），dashboard 同上 | 发现问题，不计数 |
| R2 | 静态一致性 | 查文档和代码；环境变量清单 | `KEEPANE_SERVER_COPY_DIR` 通过常量读取，`man.rs` 的环境变量检查看不到它，改名 `KEEPANE_TEST_SERVER_COPY_DIR` 并直接写字面量；README 说"`scoop update` 被运行中的 server 挡住"——attach 着的客户端也在 Scoop 目录里运行，所以仍会被挡，改了说法；README/中文 README/`config.rs` 补拖尾说明 | 发现问题，不计数 |
| R2' | 同上，改完重跑 | Windows lib、console、e2e；Linux lib、e2e | Windows 989/0、1/0、54/0；Linux 966/0、50/0 | 干净（1/3） |
| R3 | 机制通路（变异） | 12 个变异，每个限时 15 分钟 | 10 个被抓；2 个存活：A1（不给拖尾排帧）——状态栏每秒重画也会推进拖尾，测试分不出；D3（dashboard 忽略 `animation off`）——没有测试。列表测试改为 `status off` 并数帧：真实 60 帧/3 秒，变异 4 帧，门槛 15；dashboard 测试加一段"`animation off` 下启动，`G` 再 `g`，1.5 秒内最多一行高亮" | 发现问题，计数归零 |
| R4 | 逻辑与边界 review | 读 `PickTrail` 在窗口尺寸变化时的行为；读复制件进程会不会接管登记 | 两个真 bug：终端缩小后移动选中条，`cells_of` 读到新网格外的行，server panic（新单元测试在旧代码上 `index out of bounds: the len is 36 but the index is 48`）；`view` 从复制件运行时，登记的 keepane 不在了（`scoop cleanup`）会把登录启动项改成复制件，改在 `installed_self` 判定（新测试 `the_servers_copy_is_not_an_install`） | 发现问题，计数归零 |
| R5 | 代码正确性 + 变异 | review 错误路径和资源；Windows、Linux 测试；15 个变异 | Windows 991/0、1/0、54/0；Linux 967/0、50/0。变异 12 抓 / 2 存活：D3（变异清单里还用 lib 测试，脚本问题）、D4（dashboard 的尺寸判断从不改变结果：画的是字符串不会越界，文字比对已经挡住拖尾——是死代码，删掉）。第 11 个之后脚本恢复 `takeover.rs` 失败（xerj 映射了文件），手工恢复并核对 diff；脚本加重试 | 发现问题，计数归零 |
| R6 | 机制通路 + 可复现 | Windows、Linux 测试；14 个变异；3 个新 e2e 连跑 3 次 | Windows 991/0、1/0、54/0；Linux 967/0、50/0；变异 14/14 被抓；3 次都是 3/3，列表拖尾每次 60 帧/3 秒 | 干净（1/3） |
| R7 | 退化输入 | 新单元测试：`mode-style` 只有字色（没有底色）、1 行高的列表、0 列宽和在屏幕外的区域；`from.txt` 写坏、复制件被删；Windows、Linux 测试 | 0 处问题：没有拖尾、不越界、复制件重新做出。Windows 992/0、1/0、54/0；Linux 968/0、50/0 | 干净（2/3） |
| R8 | 真实流程 + 文档对代码 | 临时 Scoop 目录放 9.9.9 和 9.9.10（同一程序加 1 字节），隔离的 socket 和目录：从 9.9.9 启动，再用 9.9.10 `restart-server`（旧 server 还占着复制件）；对照手册、两份 README、发版说明；Windows 测试 | 两次 server 都从 `…\server\keepane.exe` 运行；换版本 1444 ms，复制件大小 31357440 变 31357441，`from.txt` 指向 9.9.10，会话 `s` 恢复，临时目录已删。文档说法与代码一致。Windows 992/0、1/0、54/0 | 干净（3/3） |

验收通过，发 1.20.0。遗留：
- 用户升级后要 `keepane restart-server`（或 `keepane update`）一次，防火墙会对 `%LOCALAPPDATA%\keepane\server\keepane.exe` 最后问一次。旧版本的防火墙规则（约 160 条，含测试程序的）由用户以管理员身份清理。
- 卸载 keepane 时 `%LOCALAPPDATA%\keepane\server` 里的复制件不会被 Scoop 删掉（和日志、会话目录一样留在 `%LOCALAPPDATA%\keepane` 下）。
- 两个 socket 的 server 同时运行时，更新后第二个 server 的复制会失败，从 Scoop 目录运行（日志里有说明），这台机器上防火墙会再问一次。