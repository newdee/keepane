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
