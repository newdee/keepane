# A share's link shown in a browser

User, 2026-11-29: "keepane share的文件，远程是否可以通过浏览器预览，比如html文件，可以在浏览器中直接看，图片也是，markdown也是"; "远程浏览器打开这个链接就可以预览，然后选择是否下载"; after the demo: "可以按推荐来".

## What it does

- A browser opening `/s/TOKEN` (its `Accept` names `text/html`) gets a page: what the link shares, shown, and a Download button (`?dl=1`).
- Any other client (`curl`, `wget`, a script) gets the download, as before 1.0.5. `?dl=1` asks for it from a browser too.
- What is shown is judged by the file's first bytes (`web::preview::kind`), never by its name alone; the name only picks Markdown or HTML among texts.
  - Markdown: rendered on the server (`pulldown-cmark`); HTML written in it is shown as text. `?view=source`: its source.
  - Text: with line numbers, the first 256 KiB, the cut said.
  - Picture: `<img src="?raw=1">`.
  - PDF: the browser's own viewer, `<iframe src="?raw=1">`.
  - HTML: `<iframe sandbox="allow-scripts" src="?raw=1">`, the file sent under `HTML_POLICY`. `?view=source`: its source.
    Fit (the default): the frame is laid out `FIT_WIDTH` (1280) CSS px wide and scaled down to the room, in steps of 0.05 down to 0.2, chosen by container queries (the page has no script); a room 1280 px or wider lays it out at its own width. A page made for a computer (fixed columns side by side) is seen whole instead of as its middle. `?view=full` (100%): laid out as wide as the room, not scaled.
  - Anything else: no preview, the download.
- A folder: its entries (folders first, links left out, at most 2000), each `?f=PATH` with a page of its own; `?f=PATH&dl=1` downloads that file or that folder as a zip.
- The status line says the first view from each address (`… is viewing NAME`) apart from the first download.

## Security

- The share's link is on the phone page's address and port: the same origin. A script of a shared HTML page running in that origin could read the page's key from the browser and drive the terminals.
- So the HTML file is only ever sent (`?raw=1`) with `Content-Security-Policy: sandbox allow-scripts; default-src 'none'; …` and no `allow-same-origin`: its document is an opaque origin, whether framed or opened alone. Its scripts run (user's choice A in the demo); nothing it links to loads.
- The page itself (`share_page::POLICY`) has no script at all, no form, no base; pictures from the link or `data:`, frames from the link. Every name and every text from the file is escaped (`share_page::esc`).
- `?f=` parts must be plain names: no empty part, no `.` or `..`, no `\`, `:`, NUL or control character; no symbolic link on the way (`share::inside`).
- A picture and a text are sent with `sandbox`; a PDF without it (a sandbox stops the browser's PDF viewer) but with `default-src 'none'`; all with `nosniff`.

## A link for once

- Viewing counts as using it (user's choice 1): the page first shows only what it is and a View button (`?view=1`); viewing or downloading ends it.
- The view must be one response, as nothing may be fetched after it ends: Markdown and text in the page; a picture inline as a `data:` URI up to 10 MiB. A PDF, an HTML page or a folder is not shown on a link for once: its page says to download it.
- `?raw=1` on a link for once is refused (404).

## 音频和视频（2026-11-30，用户说"现在分享的文件，如果是音频的话，网页版支持预览吗？支持播放吗？"、"音频视频一起做，改吧"）

- 按文件开头的字节识别（`web::preview::media`）：WAV、MP3（ID3 标签或裸的 layer III 帧头）、AAC（ADTS）、Ogg、FLAC、ISO 媒体文件（M4A 是音频，MP4、QuickTime 是视频）、WebM。JPEG 的开头 `FF D8` 不会被当成 MP3 帧头。文件头标记是普通字母的（`ID3`、`ftyp`、`OggS`、`fLaC`）再多核对一个真实文件必有的字节（版本号、NUL），以这些字母开头的文本仍按文本显示。
- 分享页用浏览器自带的播放器（`<audio controls>`、`<video controls>`，`preload=metadata`），源是这个链接的 `?raw=1`；`send_raw` 已支持 Range，播放器拖动进度时只取需要的那一段。页面策略加 `media-src 'self'`，仍然没有脚本。
- 一次性链接不播放：播放器会多次请求文件，第一次请求就会把链接用掉；页面说明要下载。
- 手机网页的群文件预览（`/api/chat/file?view=1`，50 MiB 以内）和分享列表的本页预览：取成 blob 后放进 `<audio>`/`<video>`。

## 预览为主（1.15.0，用户 2026-12-15："上面那一栏太宽了，导致预览在特别下面……把文件名和那个按钮显示在底部或者其他不起眼的位置"；"用户的注意力基本上主要是在预览里面"）

- 页面是上下两块：预览占满上面，底部一条细条（38 px）。以前 HTML 预览上面有四行：名字和下载按钮、Page/Source、沙箱说明、页尾说明。
- 细条从左到右：Page/Source（或 Rendered/Source）小切换、文件名（一行，放不下就省略）、种类·大小·剩余时间（窄于 560 px 只留"works once"）、ⓘ、Download。
- 沙箱说明和"Shared from keepane"那句收进 ⓘ（`<details>`，不用脚本）：要知道时点开，平时不占地方。
- HTML、PDF、视频不留边距、不加边框，铺满细条以上的全部空间（`main.fill`）；文字、Markdown、文件夹在上面那块里滚动。

## 重新设计（1.16.0，用户 2026-12-15 看过本地 demo（git 历史 `e2b5feb:docs/design/share-redesign-demo.html`）后说"我都接受"）

- 底部细条换成居中、浮起的"码头"（最宽 780 px）：类型徽章（扩展名大写，如 MD、PDF；图片、文件夹用图标）、文件名、种类·大小·剩余时间、Page/Source、ⓘ、Download（文件夹是 Download zip）。窄于 560 px 时副行只留种类和"works once"，Download 只剩图标。
- 每种文件各有样子：Markdown 是一张纸（衬线标题，第一段放大）；文字和代码是编辑器样式，行号淡、指到的行有底色（不做语法高亮）；图片放在棋盘格舞台上铺满；文件夹是带图标、类型、大小的列表，表头写项数和总大小；HTML、PDF、视频仍然铺满。
- 只能看一次、没有可显示的内容、声音：中间一张卡片。链接失效、文件暂时不在、没有这个文件：同样一张卡片，写原因和下一步，底部"Shared with keepane"，没有码头。原因和标题说的是同一句（`this link has ended`）时不再重复。
- 日间配色：浏览器要浅色（`prefers-color-scheme: light`）时用 keepane 的纸色；仍然没有脚本，不从别处加载任何东西（图标是内联 SVG）。

## 网页的分享列表（1.16.0，用户 2026-12-15 选"表格方案"）

- 宽屏是一张表：文件（缩略图或类型徽章、名字、编号·类型·大小）| 状态 | 剩余（剩多久·共多久，加一根按开始到结束时间算的条，不限期不画条）| 下载次数 | 来自（分享它的 pane，`%2 build`；群文件写"用于 …"）| 操作（复制链接、查看、二维码、延长、停止；已结束的是查看、再分享）。手机上每个分享一张卡片。
- 服务器给网页的新数据：`size`、`items`、`from_name`（`share -l -J`）；二维码 `GET /api/share/qr`（只给这个分享自己的链接画，别的链接 404）；再分享 `POST /api/share/again`（就是 `share again`，新链接，时长和原来一样）。
- 缩略图只画 4 MiB 以内、还在分享中的图片，用 `/api/share/file` 取（不算下载）。
