# 网页的 HTTPS 和语音输入（设计稿）

状态：已实现，1.10.0 发布（2026-12-09）。下面是当时的设计。用户先说"做一下 Web 版的语音输入吧。用 Nano Q8_0，可以在终端 Web 的输入界面，也可以在群聊界面里用语音输入。RAQS 里面刚刚也加了这个功能"；讨论局域网 HTTPS 后定："按推荐来吧，A+B，再保留系统录音兜底"。

## 1. 目标与非目标

目标：
- 手机网页的两个输入框（pane 的输入框、群聊的输入框）旁边有话筒：说话，文字进输入框，和打字一样往下走。
- 转写在 keepane server 所在的电脑上做，用 CrispASR + Cohere Transcribe 2 Nano（Q8_0 GGUF），音频不离开这台电脑，不保存。
- 手机网页能用 HTTPS 打开，浏览器把它当"安全上下文"：能直接录音（`getUserMedia`），剪贴板 API 能用，同一网络的人嗅探不到页面密钥。
- 没有 HTTPS 时，话筒仍然能用（系统录音兜底）。
- 原来的 HTTP 地址、二维码、书签、`link` 的连接照常能用。

非目标：
- 不把模型或 CrispASR 打进 keepane（模型约 480 MB）。由人运行 `keepane web voice` 下载，或者在配置里指定已有的。
- 不做实时逐字转写（边说边出字）。一段说完再转写，和 RAQS 一样。
- 不运营任何中心服务（不做 Plex 那样的 `*.keepane.xx` 证书，第 10 节第 3 条）。
- 不改 Tailscale 的设置。tailnet 没开 HTTPS 证书时，只提示怎么开。

## 2. 现状（查过代码和环境）

| 项 | 现状 |
|---|---|
| 网页服务 | `src/web.rs`：自己在 `TcpStream` 上读写 HTTP（`connection`、`write_response`、`watch`、`upload`）；`server/web_host.rs` 绑定地址，每 10 秒重新看本机地址 |
| 同一个端口上的其他东西 | 分享链接（`share`）、其他机器的 `link`（`link_stream`，WebSocket） |
| TLS | 已依赖 `rustls 0.23`（ring），只用作客户端（`tokio-tungstenite`）；没有服务端 TLS |
| 下载 | 用系统的 `curl`（`dashboard/group_files.rs`），Windows 10 起自带 |
| `setup` | 已有 `keepane setup pi` 这类子命令 |
| 本机 Tailscale | 1.104.7；`tailscale status --json` 里 `CertDomains` 有 1 个：这个 tailnet 已开 HTTPS 证书 |
| CrispASR v0.8.57 | MIT；CPU 版有 Windows x64（zip 9.9 MB）、macOS arm64 / x64、Linux x64 / arm64；每个文件有 SHA-256 |
| RAQS `d378c73`（§240） | Node：首次请求时在回环地址启动 `crispasr --server`，开 webrtc 语音检测（静音不出字），4 线程（10 秒音频 0.33 秒转完），同时最多 2 个，最长 120 秒；浏览器自己把录音解码、重采样成 16 kHz 单声道 WAV |

## 2.1 优先级（用户 2026-12-09 定）

用户："局域网 iOS 可以先不用管它，那如果支持的话最好，不支持就算了。"

1. **主路径：Tailscale + `*.ts.net` 名字（A）。** 正式证书，iPhone、Android、电脑都不用装东西就是安全上下文，能直接录音。条件：手机连着 Tailscale、开着 Tailscale DNS、用名字打开（不是 `100.x` IP）、tailnet 开了 HTTPS 证书。只有 Tailscale 有这条路：ZeroTier、普通 WireGuard 只给 IP，走 B。
2. **局域网本地 CA（B）：** 给 Android 和电脑。iOS 能用最好，不能用不为它花额外功夫（`.mobileconfig` 照做，因为成本小；第 11 节第 2 条的 iOS 验证降为可选）。
3. **系统录音：** HTTP 下的兜底。

## 3. 总体：一个端口，两种连接，三种证书来源

1. **同一个端口同时收 HTTP 和 HTTPS。** 连接进来先看第一个字节：`0x16` 是 TLS 握手，交给 TLS；其他照旧按 HTTP 处理。旧地址、旧二维码、`link` 都不变。
2. **按客户端要的名字（SNI）选证书**：
   - 要的是本机的 `*.ts.net` 名字：用 Tailscale 的证书（A）。
   - 要的是 IP 地址（没有 SNI）或 `主机名.local`：用 keepane 本地 CA 签的证书（B）。
3. **两个都没有**：只有 HTTP。话筒走系统录音（第 6 节）。

处理 HTTP 的代码改成对"任何可读写的流"通用（`AsyncRead + AsyncWrite`），TLS 流和 TCP 流走同一套路由。这是本稿最大的一处结构改动（第 9 节）。

## 4. A：Tailscale 证书

- 只在 `web-tls-tailscale on` 时做（默认 `off`，见下面的注意）。网页服务开始时，读 `tailscale status --json`：`Self.DNSName` 和 `CertDomains`。本机名字在 `CertDomains` 里，就运行 `tailscale cert --cert-file … --key-file … 名字`，文件放在 keepane 的数据目录（`web-tls/ts.crt`、`ts.key`）。
- 证书 90 天有效。每天运行一次 `tailscale cert`（它自己缓存，没到续期时间就直接给旧的），在自己的线程里跑，不占 server 线程；网页服务停了线程就退出。
- 没有 Tailscale、tailnet 没开 HTTPS 证书、命令失败（比如权限）：只记日志，`web status` 写一行原因和开启的方法（"DNS › HTTPS Certificates"），退到 B。
- 二维码和 `web status` 的地址不变（仍是 http）。页面打开后自己试 `https://名字.ts.net:端口/icon.svg`，能连通就换过去（第 5.2 节同一个机制，A 先试，B 后试）。`/api/info` 的 `tailnet` 给出这个名字。

**注意：** 证书由 Let's Encrypt 签发，会进公开的证书透明日志。也就是说，机器在 tailnet 里的名字（如 `desk.tail1234.ts.net`）会公开。这是 Tailscale 的已知行为。所以 `web-tls-tailscale` 默认是 `off`，由人自己打开；选项说明和手册都写明这一点。

## 5. B：keepane 本地 CA

### 5.1 证书

- **CA**：第一次需要时生成，ECDSA P-256，10 年。私钥只存在这台电脑（`web-tls/ca.key`，只有本人可读），不出现在任何网页或命令输出里。
- **Name Constraints**（关键扩展，标记为 critical）：只允许 `10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`、`100.64.0.0/10`（Tailscale）、`169.254.0.0/16`、`127.0.0.0/8`、`fc00::/7`、`fe80::/10`、`::1`，以及 DNS 名 `.local` 和 `localhost`。遵守这个扩展的系统上，这个 CA 冒充不了任何公网网站。
- **服务证书**：按连接到达的本机地址签，一个地址一张，缓存在内存里。SAN 是这个地址、`主机名.local`（回环地址再加 `localhost`）；CN 是 "keepane on 主机名"。有效期 397 天（Apple 的上限；`not_before` 往前 1 小时，总长不超过 398 天）。快到期时重签。本机地址变了，新地址第一次连进来时签新的。CA 不变，手机不用再动。
- 生成证书用 `rcgen`（新依赖，纯 Rust，支持 Name Constraints）；TLS 用已有的 `rustls`，加 `tokio-rustls`。

### 5.2 把 CA 装到手机上

- 网页在 HTTP 下、电脑有 CA 时，设置菜单多一项"HTTPS：装证书"，打开"装证书"页（不弹提示，不打扰）：
  - iPhone：下载 `.mobileconfig` 描述文件 → 设置里安装 → "关于本机 › 证书信任设置"里打开。页面一步一步写清楚。
  - Android：下载 `.crt` → 设置 › 安全 › 加密与凭据 › 安装证书 › CA 证书。
  - 电脑：给 Windows / macOS 的导入命令（只是显示，不替人运行）。
- `keepane web ca` 在终端打印 CA 的下载二维码和指纹（SHA-256），可以和手机上显示的指纹对照。
- CA 证书本身是公开信息，下载地址 `/ca.crt`、`/ca.mobileconfig` 不需要密钥。
- **自动换到 HTTPS**：HTTP 页面在后台用 `no-cors` 试取 `https://同一地址:端口/icon.svg`（4 秒超时）。手机已经信任 CA 时它能连通，页面就换到 HTTPS 地址（带上原来的 `#…`，密钥不经过 HTTP 再传一次）；连不通就留在 HTTP，不打扰。

### 5.3 撤掉

- `keepane web ca --forget`：删掉 CA 和服务证书。之后手机上那个旧 CA 再也签不出新证书。手机上的旧 CA 要人自己在设置里删，手册写明位置。

## 6. 语音输入

### 6.1 电脑这一侧

- `keepane web voice`：用 `curl` 下载这个系统对应的 CrispASR CPU 版和模型。版本和 SHA-256 固定写在代码里，核对不上就删掉、报错。放进 keepane 的数据目录（`asr/`）。约 500 MB，开始前说明大小。
- 也可以用 `web-asr-bin`、`web-asr-model` 两个选项指向已有的文件。
- server 在第一次收到转写请求时，在回环地址的空闲端口启动 `crispasr --server`，参数照 RAQS（4 线程、webrtc 语音检测、前后各留 500 ms）。
- 和 RAQS 不同：keepane server 会一直运行，模型常驻要占几百 MB 内存。所以 **空闲 10 分钟就停掉 CrispASR**，下次请求再启动（启动时间要实测，写进手册）。server 退出时一起结束它。
- `POST /api/transcribe?lang=zh|en`：要密钥，只读页面不给用；body 是一段 16 kHz 单声道 WAV，最长 120 秒；同时最多 2 个；返回 `{"text": …}`。不保存音频，不写日志内容（只记时长和用时）。
- 语言跟页面语言（中文页面 `zh`，英文 `en`）。
- 没装好时，`/api/info` 说 `asr: false`，网页不显示话筒。

### 6.2 手机这一侧

- 话筒按钮放在两个输入框旁边。
- **安全上下文（HTTPS，或电脑上的 localhost）**：按一下开始录音，再按停止，显示录了多久；最长 120 秒自动停。浏览器把录音解码、重采样成 WAV（照 RAQS 的 `recording.ts`），发给 server。
- **不是安全上下文（HTTP）**：话筒调起系统录音：`<input type="file" accept="audio/*" capture>`。拿到文件后同样在浏览器里解码成 WAV 再发。iPhone 可能打开的是录像（第 11 节第 1 条），录像的声音同样能解码出来。
- 转写回来的文字：
  - pane 的输入框：放进输入框，和输入法确定一个词一样。"边打边发"模式下它马上发到 pane（不带回车）；"等回车"模式下等人按发送。
  - 群聊：放进输入框，人再按发送。
- 什么都没听到：提示"没听清"，不放任何文字。出错：提示原因，不丢输入框里原有的字。

## 7. 选项和命令（新增）

| 名字 | 默认 | 说明 |
|---|---|---|
| `web-tls` | `on` | `off`：只用 HTTP，和现在一样 |
| `web-tls-tailscale` | `off` | `on`：申请 Tailscale 证书（机器名会进公开的证书日志） |
| `web-asr-bin`、`web-asr-model` | 空 | 指向已有的 CrispASR 和模型；空时用 `web voice` 装的 |
| `web-asr-source` | `huggingface` | `web voice` 先从哪里下载模型：`huggingface`（设了 `HF_ENDPOINT` 就用它）或 `hf-mirror`；连不上换另一个，最后是 keepane 自己的 Release `asr-models-1`（2026-12-10 加，用户要求国内能用镜像）。`web voice --from` 只管这一次 |
| `keepane web voice` | — | 下载并核对 CrispASR 和模型 |
| `keepane web ca [--forget]` | — | CA 的二维码和指纹；删掉 CA |

这些都是人的选项（`config::PERSONS`），pane 里的 agent 改不了：它们决定了网页的安全边界和是否下载 500 MB。

## 8. 安全

- 本地 CA 的私钥只在这台电脑，权限只有本人；不进网页、日志、`show-options`。
- Name Constraints 限定 CA 只能签内网地址和 `.local`（第 11 节第 2 条要实测 iOS 是否遵守；不遵守时在手册里写明"装了这个 CA，等于信任这台电脑上的 keepane 可以签任何网站"）。
- HTTPS 之后，HTTP 仍然开着（兼容）。HTTP 页面里不再显示密钥以外的新东西；能换到 HTTPS 时自动换。
- 转写接口要密钥，限 120 秒、同时 2 个，防止被当成免费算力。
- `web voice` 只从固定地址下载固定版本，核对 SHA-256。

## 9. 结构改动和会不会引入新 bug

- `web.rs` 里 `connection`、`watch`、`upload`、`write_response`、`link_stream` 现在都拿 `TcpStream`。改成泛型流以后：
  - HTTP 路径的行为必须逐字节不变：现有网页 e2e 和 Rust e2e 全部跑，作为"原行为不变"的验收。
  - `link_stream`（其他机器连过来）走 HTTPS 也能用，但对方现在只会用 HTTP 连，不强制。
- 首字节判别：读第一个字节时不能吞掉它（用 `peek`）。慢客户端：首字节等待加超时，和现在读请求头的超时一致。
- 证书热更新：服务证书重签后，新连接用新证书；已经建立的连接不断。
- CrispASR 子进程：启动失败、中途退出、无响应，都由下一次请求重新启动（照 RAQS）；server 退出时结束它；空闲定时器在每次请求后重置。

## 10. 用香农六法检查过的取舍

1. **简化**：只要"手机能录音"，最简单的是系统录音（不需要 HTTPS）。但 iPhone 上它不可靠（第 11 节），所以不能只靠它。
2. **相似问题**：RAQS 已经解决了"浏览器录音 → 本地 CrispASR → 文字"，直接照它的参数和流程；Plex、mkcert 解决过"局域网 HTTPS"。
3. **换说法**：问题不是"要 HTTPS"，是"浏览器要安全上下文"。安全上下文还管剪贴板、PWA，所以 HTTPS 值得独立做。
4. **推广**：同一个 TLS 层以后可以给分享链接、`link` 用。
5. **结构分析**：拆成三块，各自能单独验收：TLS（A+B）、转写服务、网页话筒。
6. **逆向**：从"手机上点话筒就能说"往回推，必须有：安全上下文或系统录音；电脑上有模型；接口要密钥。没有中心服务这一条，排除了 Plex 式做法。

## 11. 要在真机上验证的事（需要用户的手机）

1. **iPhone 的系统录音**：`<input type="file" accept="audio/*" capture>` 在现在的 iOS 上打开的是什么（WebKit bug 242110 说按录像处理，返回 QuickTime）。验证：录一段，看网页能不能解码出声音并转写。
2. （可选，第 2.1 节）**iOS 是否遵守 CA 的 Name Constraints**：用约束外的名字签一张测试证书，看 iPhone 是否拒绝。结果写进手册。
6. **iPhone 经 Tailscale 用 `ts.net` 名字打开时能直接录音**（主路径，必须验证）。
3. **Android Chrome 是否信任用户装的 CA**，信任后 `getUserMedia` 是否可用。
4. **第一次 `tailscale cert`**：会让机器名进证书透明日志，运行前先问用户。
5. 在 Windows 上，非管理员能否运行 `tailscale cert`。

## 12. 实现顺序

1. 转写服务：`web voice`、CrispASR 子进程、`/api/transcribe`（Rust 单元测试 + 用真的 CrispASR 跑一次）。
2. 网页话筒，先用系统录音（HTTP 下就能用），pane 输入框和群聊两处。
3. TLS 层：泛型流、首字节判别、B（本地 CA、装证书页、自动换 HTTPS）。
4. A：Tailscale 证书。
5. 网页在安全上下文里改用直接录音。

每一步单独走三轮验收，最后一起发版（或者 1–2 先发一版）。
