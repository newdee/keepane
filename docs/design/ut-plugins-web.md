# 网页上看 UnifyTerm 的插件（设计稿）

状态：第一期在做（2026-12-18）。用户问"keepane 的 web 网页是否可以支持一下 unifyterm 的插件显示"，并说"如果用户未装或者检测不到 unifyterm 的话，web 版本不显示即可"；和 UnifyTerm、ut-plugins 在 `#unifyterm-keepane` 商量（#314–#337）后，用户定："5 件事都按你建议的来"，"开工吧"。

两边的接口是 UnifyTerm 仓库的 `docs/plan-plugin-serve.md`（下称"桥的稿"，`bridge` 1）。插件协议本身是它的 `docs/plan-plugins.md`。本稿只写 keepane 这边。

## 1. 分工和范围

- UnifyTerm 管插件：`ut plugin serve` 启动插件、握手、重启、密码、检查清单和动作。keepane 不启动插件，不读 UnifyTerm 的设置。
- keepane 的 web 宿主只转发：一个 `ut plugin serve` 进程，所有网页共用；网页按视图的种类来画。
- 第一期：`inbox`、`table`（树形、`stats`、行详情）、`log`。图表、时间线、表格下面的图表在第二期；`agenda`、`form` 以后。
- 网页不实时推送：web 宿主收下插件的通知（日志的行、`view/changed`），网页定时来取。`badge`、`notify` 不转：网页上没有新消息提示和角标。
- 只看的网页（`keepane web --read-only`）只能读：不能运行动作，不能加、改、删条目。
- 只显示本机的插件，配对机器上的不显示。
- 网页只用点（鼠标、手指），没有快捷键：清单里的 `key` 和视图的键都不读；每个动作是一个按钮，按钮上写它的 `title`（用户 2026-12-18 定）。
- 没装 `ut`、找不到、版本低于 0.41.0、`hello` 的 `bridge` 不是 1、设置里一个插件也没有：网页上没有"插件"这一处（导航里不出现）。原因写进 keepane 的日志，不告诉网页。

## 2. 找 `ut`

照桥的稿第一节的顺序，用第一个说自己是 UnifyTerm 的 `ut`（`ut --version` 以 `ut ` 开头、含 `commands`）：

1. web 宿主进程的 `PATH`；
2. `UNIFYTERM_COMMANDS` 指的目录；
3. 各安装方式的默认位置（Windows：`%LOCALAPPDATA%\unifyterm\bin`、`%LOCALAPPDATA%\Programs\unifyterm`（或 `UNIFYTERM_DIR`）、`%ProgramFiles%\unifyterm`、`%SCOOP%\shims`（或 `%USERPROFILE%\scoop\shims`）；macOS：`/opt/homebrew/bin`、`/usr/local/bin`、`~/.local/bin`、`/Applications/UnifyTerm.app/Contents/MacOS`、`~/Applications/UnifyTerm.app/Contents/MacOS`；Linux：`/usr/bin`、`~/.local/bin`、`/home/linuxbrew/.linuxbrew/bin`）。

环境变量 `KEEPANE_UT` 设了就只用它指的那一个（空：没有），不再找别处；网页 e2e 用它指向假的 `ut`，不碰本机装的。这份位置表和 board 的 `[0] Files` 预览共用（`dashboard::ut::find`），预览也因此能找到从桌面装的 `ut`。版本从 `--version` 第一行读；低于 0.41.0 不用。找一次的结果记 5 分钟：没找到的，5 分钟后网页再问时重找（人可能刚装上）。

## 3. web 宿主里的桥（`src/web/plugins.rs`）

- 第一次有网页问插件时启动 `ut plugin serve`（标准输入输出，JSON-RPC，一行一条），先发 `hello {bridge: 1, client: {name: "keepane", version}}`。回答的 `bridge` 不是 1：关掉它，当作没有。
- 标准错误一行一条写进 keepane 的日志（`ut serve: …`）。
- 5 分钟没有网页来问：关它的标准输入，3 秒后还没退出就结束它。web 宿主停了（`web-stop`、server 退出）：同样关掉。
- 意外退出：等着回答的请求都回答"ut plugin serve ended"；下一次有网页问时重启，两次启动之间至少隔 30 秒，之后加倍，最多 10 分钟。
- 请求按 `id` 对回答；等多久：`action/run`、`sources/*` 70 秒（serve 自己等 60 秒），其余 15 秒（serve 等 10 秒），多出的是给 serve 回答超时的时间。

### 3.1 路由（都要 key）

| 路由 | 做什么 |
|---|---|
| `GET /api/ut/plugins` | `{available: false}`，或 `{available: true, ut, plugins: [...], changed, status}`。`plugins` 是 `plugins/list` 的回答；`changed` 是每个插件每个视图收到过几次 `view/changed`（网页看到数字变了就重读）；`status` 是每个插件最后一次 `status` 通知。网页每 5 秒问一次。 |
| `POST /api/ut/plugins/start` | `plugin/start`：`outdated`、`failed` 的插件再试一次。只看的网页也可以（不改任何东西）。 |
| `POST /api/ut/plugins/call` | `{plugin, method, params}` → `{result}` 或 `{error: {code, message, data}}`（HTTP 200；网页按 `code` 处理，-32005 就弹确认框）。 |
| `POST /api/ut/plugins/log/open` | `{plugin, view, item, filter}` → `{log, title, sources}`：`log` 是 keepane 给这条流的号。 |
| `GET /api/ut/plugins/log?log=N&after=S` | 号 `S` 之后的行：`{lines: [[号, time, level, source, text]], next, dropped, ended}`。 |
| `GET /api/ut/plugins/file?t=令牌[&view=1]` | 令牌指的文件：`view=1` 在网页上显示（图片、PDF、视频、文字，同分享和群聊的文件），否则下载。 |
| `POST /api/ut/plugins/tab` | `{t}`：动作回答里的 `tab`，人在网页上同意后，在电脑上开一个窗口运行它。 |

### 3.2 方法的白名单和权限

keepane 自己再查一遍（serve 也查）：

- 读：`items/list`、`thread/get`、`rows/list`、`row/get`、`stats/get`、`file/get`、`people/suggest`、`sources/list`、`events/list`、`series/list`、`spans/list`。
- 改：`action/run`、`sources/add`、`sources/update`、`sources/remove`、`sources/decline`。只看的网页发来：403。
- `log/open`、`log/close` 不能经 `call` 发：日志只走 3.3 的路由，流由 keepane 管。
- 别的方法：400。
- `confirmed` 只能由网页在人按了确认框里的"确定"之后加；keepane 不替网页加。

### 3.3 日志流

- `(plugin, view, item, filter)` 相同的打开请求合成一条流，几个网页共用；每个网页按自己读到的号来取。
- 每条流最多留 10000 行（UnifyTerm 的默认 `log_lines`），多出的从最旧的删，`dropped` 告诉网页"更早的行已丢弃"。
- `log/open` 的回答到之前来的 `log/lines` 先存着（最多 16 条通知），回答到了按 `stream` 接上；别的 `stream` 的行不要。
- 30 秒没有网页来取：发 `log/close`，扔掉这条流。网页再来取时回答 404，网页重新打开。
- `log/ended`：记下原因，网页显示它，并给一个"重新打开"按钮。
- serve 或插件重启后旧的流都不在了：网页再来取时，keepane 带最后一行的时间（`since`）重新 `log/open`，接着存。

### 3.4 文件令牌

- 带 `"x-ut-path": true` 的字段（现在是 `file/get` 的 `path`、`row/get` 的 `file`、`action/run` 回答的 `preview`（0.41 是一个完整路径的字符串）、`opens[].path`）：keepane 把回答转给网页之前，换成令牌 `{随机 128 位}/{文件名}`。网页只拿令牌来取文件。
- 哪些字段要换，写在 `src/web/plugins.rs` 的一张表里；测试读 UnifyTerm 的 `docs/plugin-schema.json`（拷贝在 `web/src/plugins/schema.json`），schema 里每个带标记的字段都要在表里，否则测试失败。
- 网页的类型不手写：`npm run schema` 从同一个拷贝生成 `web/src/plugins/schema.ts`（拷贝来自 UnifyTerm 0.41.0，提交 4ce7d8e）。`types.ts` 只写 keepane 在转交时改了的地方（路径换成令牌、Markdown 换成 HTML、`tab` 换成令牌）和 keepane 自己接口的形状。UnifyTerm 的 schema 变了：拷进新的，运行 `npm run schema`，`npm run check` 会报出所有对不上的地方。
- 令牌 1 小时后失效，最多记 1000 个，多了丢最早的。网页传来的路径一律不读。
- 文字里的路径（单元格、详情、消息）照原样显示，网页不把它们做成能打开、能下载文件的链接。
- 一次最多读 64 MB（同 UnifyTerm 窗口）。

### 3.5 动作的回答

- `note`：在网页上显示一会儿。
- `opens`：`local: false` 的网址做成一个链接让人点开（浏览器不让页面不经点击就开新标签页）；`local: true` 写"请在电脑上完成"并写出网址；`path` 已换成令牌，给一个"查看 文件名"的按钮，在网页上显示这个文件；`folder: true` 的（files 的 `x` 打开文件夹）写"请在电脑上打开文件夹"（UnifyTerm 草稿 8.5，#655）。
- `open.of`：动作回答 `{"open": {"view", "of"}}` 时，网页把 `of` 记在这个视图上，之后对它的 `rows/list`、`items/list`、`stats/get` 都带上，直到下一次 `open` 换掉；点视图标签直接切过去时不带（插件退回"最后一次"）。`of` 换了，表格和收件箱从头读（勾选、展开、搜索都清掉）（UnifyTerm 草稿 8.5 第 3 条，#662）。
- `copy`：放进网页这边的剪贴板，提示"已复制"；浏览器不让写（手机上要人自己点一下），弹框显示这段文字和"复制"按钮（UnifyTerm 草稿 8.5，#650）。
- `tab`：keepane 把它存在一个令牌下，网页弹框，原样写出命令，问"在电脑上开一个窗口运行它？"。人点了"运行"，网页发 `/api/ut/plugins/tab`，keepane 在电脑上新开一个窗口（`new-window`，名字是插件名加 `title`），运行这条命令。令牌用一次就作废：同意一次，命令只运行一次。命令只来自 serve 的回答，网页送不进来。只看的网页没有动作，所以也没有这一步。
- `open: {view, item}`：网页换到那个视图，带上 `item`（日志、从一行打开的视图）。
- `preview`：令牌指的文件在网页上弹出显示（同群聊文件的预览），能保存。

## 4. 网页（`web/src/components/Plugins.tsx`、`web/src/plugins/`）

- 导航里多一处"插件"（拼图图标），只在 `GET /api/ut/plugins?peek=1` 说有插件时出现。网页载入时问一次，之后每 5 分钟问一次。keepane 按最近一次列表回答：有插件就一直说有，直到某次列表说没有；没有或没找到 `ut`（或版本太旧、bridge 不对）时，5 分钟内不再找。serve 意外退出、起不来不算"没有"：之前知道的照旧，它过一会儿会被重新启动。上次停在"插件"、但还不知道有没有时，先照样显示"插件"，知道没有后回到"现在"（记下的位置不改，装上后回来）。
- 左边（窄屏是最上面一排）：插件，状态不是 `running` 的写出状态（启动中、失败及原因和下次重试的时间、"请更新这个插件"并给"再试一次"）。
- 上面一条：视图（`opened: "from-item"` 的只在被打开时出现）、筛选（带 `counts` 的数字）、视图的动作按钮；`stats` 的一行数字在它下面。
- 视图不在第一期的范围里（`chart`、`agenda`、`form`、带 `timeline` 或 `calendar` 的组件……）：写"这个视图请在 UnifyTerm 里看"。表格加图表的组合只画表格。
- 网页只用鼠标点（用户 2026-12-18 定）：没有快捷键；每个动作是一个按钮，写它的 `title`。窗口自己的按键功能（UnifyTerm #338 列的：换视图、筛选、搜索、翻页、排序、勾选、树形展开收起、引用展开收起、日志的暂停和跟随……）由网页按视图类型画成按钮。
- `inbox`：列表（标题、副标题、时间、未读、标签、`waiting`），会话（消息气泡；`format` 是 `markdown`、`html`、`diff`、`json` 的照第 18、19 节的规则画；引用默认收起，点开），附件（`file/get` 拿令牌再取）。写的动作（`input: "compose"`）：`on: thread` 是会话下面的写的框；`on: message` 画在每条消息下，点了框里写的回到那条消息（带 `message`）；`on: view` 是列表上的"新写"按钮，弹框写正文。视图写了 `components` 却没有 `composer` 时，不画写的框（plan-plugins.md 第 437 行）。发送前照样弹确认框。
- `table`：表头点一下按这一列排序，再点反过来，第三次回到插件的顺序；搜索框（网页在已取到的行里筛，同时把 `query` 交给插件）；树形（`▾`/`▸` 点开、折起，"全部展开""全部收起"，`tree: "flat"` 先平铺，有按钮换）；`next` 存在时底部有"更多"按钮取下一页；`refresh` 定时重取；`tone`、`rule` 的颜色；`trend` 列第一期只写最后一个数。行详情：`fields`、`text`（按 `format`），`file` 是图片、PDF、视频时显示它。多选：动作写了 `many: true` 时，行前面有勾选框。
- `log`：新行从下面进来；往上滚就停住并数着新来几行，点"回到最新"接着跟；按级别筛（全部、信息以上、警告以上、错误）、搜索高亮、只看有这个词的行、显示或隐藏时间、折行；ANSI 颜色用 pane 的画法（`ansi.ts` 的 `ansiToHtml`：16 色、256 色、真彩色，看不清时换成主题的字色或底色），搜索词只在文字里标出，不进标签和 `&…;`。
- 颜色只用主题的颜色名（`red green yellow blue magenta cyan faint`），换成网页当前主题里的颜色。
- 网页语言：插件的文字是插件按 UnifyTerm 的 `locale` 给的，不跟网页的语言走。

## 5. 安全

- 插件给的 HTML、Markdown：Markdown 在 web 宿主里用 pulldown-cmark 转成 HTML（里面夹带的 HTML 转义）；HTML 在网页上用浏览器的 `DOMParser` 读成不执行的文档，只按第 18.2 节的白名单取标签和属性，重新建成 React 的元素。不读 `style`、`on…`；链接只收 `http`、`https`、`mailto`，在新标签页打开（`rel=noopener noreferrer`）；图片第一期不取，写成 `image: 说明 · 域名`，点了在新标签页打开。
- 文件只经令牌（3.4）；命令只经令牌（3.5）。
- 只看的网页：路由层就拒绝"改"的方法和 `tab`。

## 6. 测试

- Rust 单元测试：桥（用一个假的 serve，跑在内存里的管道上）：`hello` 的 `bridge` 不对就不用；回答按 `id` 对，乱序也对；只看的网页发"改"被拒；路径字段换成令牌，网页拿不到原路径，拿令牌取到文件；日志流合并、按号取、丢弃最旧、30 秒后关、插件重启后带 `since` 重开；serve 意外退出后等着的请求都有回答。
- 找 `ut`：版本低于 0.41.0 不用；位置表。
- 网页 e2e（`web/tests/plugins.e2e.ts`）：一个假的 `ut`（`web/e2e/fake-ut.mjs`，Node 写的，`e2e/serve.ts` 用 `KEEPANE_UT` 指向它），插件和数据都在 `web/e2e/ut-fixture.json`：一个停着的表格插件（procs）、收件箱（mail）、日志（syslog）、只有图表的（charts）、`outdated` 的（old）。网页要它做的事（`action/run`、`plugin/start`）由它写进一个文件，测试从那里读，不从网页读。覆盖：停着的插件点了就启动；表格树形、全部收起和展开、按表头排序、筛选、行的数字和详情（文件是图片）；勾选两行的动作先弹插件写的确认文字，取消不发，确认后带 `items` 和 `confirmed: true`；`tab` 先给人看命令，同意后电脑上多一个窗口；邮件的 Markdown、HTML（脚本不跑、追踪图片和图片不取、`javascript:` 链接去掉、相对链接按 `base` 补全）、附件预览、回复和新写；日志的行和按级别筛；图表视图和 `outdated` 插件的说明；只看的网页没有动作、没有写的框。
- 没有 `ut` 时导航里没有"插件"：网页 e2e 的服务器一直有假的 `ut`，所以这一条由 Rust 测试 `a_peek_says_from_the_last_list` 覆盖（没有 `ut`、serve 没有插件，都回答"没有"）。
- 真机联调：UnifyTerm 的 `ut plugin serve`（本机构建）和 ut-plugins 的 procs、docker、syslog（web-mode 分支）。

## 颜色和样式（用户 2026-12-18："需要兼容已有的Web主题或者配色"）

- 插件的颜色名（`red`、`green`、`yellow`、`blue`）用网页自己的颜色变量 `--danger`、`--success`、`--warning`、`--accent`（`pageTheme.ts`）：网页穿终端主题时就是主题的颜色（浅色主题的黄已经加深），网页用自己的浅色、深色时是网页的颜色，都看得清。`magenta`、`cyan` 网页没有，用这几个混出来。
- 日志和 pane 的屏幕一样，画在终端主题的底色上、用它的前景色；ANSI 颜色按这块底色选（`ansiToHtml`）。网页是什么颜色、什么样式都不变。
- 9 种网页样式（`pageStyles.ts`）靠共用的类名作用到页面上，插件页面用同样的类名：顶上的条 `bar`、消息 `bubble`（自己的加 `bubble-mine`）、写的框 `composer`、发送按钮 `send-btn`、标签 `tag`、能点的行 `row-press`（表格的行是 `display: contents`，不加）。
- `number` 照原样显示（不加千位分隔），同 UnifyTerm 窗口；列上的 `rule` 只对 `number`、`share`、`bytes` 有用（UnifyTerm `plan-plugins.md` 第 695 行）。
- Markdown 和 HTML 消息（`.plugin-rich`）补回列表的圆点和编号、标题大小、引用、代码、表格的线，都用网页的颜色。
