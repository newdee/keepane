//! The page a share's link opens in a browser (`keepane share`): what it
//! shares, shown, and a button to download it (docs/design/share-preview.md).
//! Built here as one HTML document with no script and nothing loaded from
//! elsewhere; every name and every text from the shared file is escaped.
//! What is shown is chosen by `share::serve` from the file's first bytes.

/// What goes with the page: its own styles, pictures from this link or
/// inline, frames from this link; no script, no form, no base.
pub const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:; media-src 'self'; \
                          frame-src 'self'; base-uri 'none'; form-action 'none'";

/// A shared HTML file, sent to its frame: its scripts run, in a sandbox
/// that is not this site (no `allow-same-origin`), so they reach nothing of
/// keepane's page, its key or its API; nothing it links to loads.
pub const HTML_POLICY: &str = "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline'; \
                               style-src 'unsafe-inline'; img-src data:";

/// What the page shows of the file.
#[derive(Debug, PartialEq)]
pub enum Preview {
    /// Markdown, rendered (`markdown`); `cut`: the whole size when only the
    /// first part was read.
    Markdown { html: String, cut: Option<u64> },
    /// Text as it is, with line numbers.
    Text { text: String, cut: Option<u64> },
    /// A picture, from `src` (this link's `raw`, or a `data:` URI).
    Picture { src: String },
    /// A PDF, in the browser's own viewer.
    Pdf { src: String },
    /// A sound, in the browser's own player.
    Audio { src: String },
    /// A video, in the browser's own player.
    Video { src: String },
    /// An HTML page, in a sandboxed frame.
    Html { src: String },
    /// A folder: its entries, each a link to its own page.
    Folder { entries: Vec<Entry> },
    /// Nothing to show, and why.
    None { why: String },
    /// A link for once: nothing shown until asked (`view`), as seeing it
    /// ends it; `can_view`: whether this kind can be seen at all.
    Once { view: String, can_view: bool },
}

/// One entry of a shared folder.
#[derive(Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    pub href: String,
}

/// A sound's or a video's kind as a person reads it, by its media type.
pub fn media_label(mime: &str) -> &'static str {
    match mime {
        "audio/wav" => "WAV sound",
        "audio/mpeg" => "MP3 sound",
        "audio/aac" => "AAC sound",
        "audio/ogg" => "Ogg sound",
        "audio/flac" => "FLAC sound",
        "audio/mp4" => "M4A sound",
        "video/mp4" => "MP4 video",
        "video/quicktime" => "QuickTime video",
        "video/webm" => "WebM video",
        m if m.starts_with("video/") => "Video",
        _ => "Sound",
    }
}

/// The page's top: what is shared and what can be done with it.
#[derive(Debug)]
pub struct Meta {
    pub name: String,
    /// `Markdown`, `PNG picture`, `Folder`...
    pub kind: String,
    /// `4.2 KB`, `7 files`...
    pub size: String,
    /// `23 h left`, or empty for a share with no end.
    pub left: String,
    pub once: bool,
    /// Where the download is.
    pub download: String,
    /// `Rendered` / `Source` and the like: (label, link, the one shown).
    pub tabs: Vec<(String, String, bool)>,
    /// A note over the preview (the HTML sandbox).
    pub banner: Option<String>,
}

/// `s` safe in HTML text and attributes.
pub fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Markdown as HTML: CommonMark with tables, strikethrough and task lists.
/// HTML written in it is shown as text, never taken as HTML.
pub fn markdown(src: &str) -> String {
    use pulldown_cmark::{Event, Options, Parser, html};
    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let events = Parser::new_ext(src, opts).map(|e| match e {
        Event::Html(t) | Event::InlineHtml(t) => Event::Text(t),
        e => e,
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}

/// A size as people read it: `312 B`, `4.2 KB`, `1.8 MB`.
pub fn size_text(n: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1000.0;
    let mut unit = 0;
    while v >= 1000.0 && unit + 1 < UNITS.len() {
        v /= 1000.0;
        unit += 1;
    }
    format!("{v:.1} {}", UNITS[unit])
}

/// The page for a share.
pub fn page(meta: &Meta, preview: &Preview) -> String {
    let mut sub = vec![esc(&meta.kind), esc(&meta.size)];
    if !meta.left.is_empty() {
        sub.push(esc(&meta.left));
    }
    if meta.once {
        sub.push("<span class=once>works once</span>".into());
    }
    let sub: String = sub.iter().map(|s| format!("<span>{s}</span>")).collect();
    let tabs: String = meta
        .tabs
        .iter()
        .map(|(label, href, on)| {
            format!(
                "<a href=\"{}\"{}>{}</a>",
                esc(href),
                if *on { " class=on aria-current=page" } else { "" },
                esc(label)
            )
        })
        .collect();
    let tabs = if tabs.is_empty() { String::new() } else { format!("<nav class=tabs>{tabs}</nav>") };
    // What is good to know but not to look at all the time: behind the ⓘ.
    let banner = meta.banner.as_ref().map(|b| format!("<p class=banner>{}</p>", esc(b))).unwrap_or_default();
    let body = preview_html(preview);
    // A page, a PDF or a video takes all the room there is, edge to edge.
    let fill = matches!(preview, Preview::Html { .. } | Preview::Pdf { .. } | Preview::Video { .. });
    // The preview first and largest; what it is and its download in one
    // thin bar under it.
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width, initial-scale=1\">\
         <meta name=referrer content=no-referrer><title>{name}</title><style>{STYLE}</style>\
         <main{main_class}>{body}</main>\
         <footer class=bar>{tabs}<div class=meta><h1 title=\"{name}\">{name}</h1><p class=sub>{sub}</p></div>\
         <details class=info><summary aria-label=\"About this link\" title=\"About this link\">i</summary>\
         <div class=pop>{banner}<p>Shared from keepane · this link shows only what was shared</p></div></details>\
         <a class=btn href=\"{download}\" download>Download</a></footer></html>",
        name = esc(&meta.name),
        download = esc(&meta.download),
        main_class = if fill { " class=fill" } else { "" },
    )
}

/// The page for a link that no longer shares anything.
pub fn ended_page(why: &str) -> String {
    nothing_page("Share ended", "This link has ended", why, "Ask whoever shared it for a new link.")
}

/// The page for a live link whose file is not there now (moved, a drive
/// not there): it comes back with it.
pub fn away_page(why: &str) -> String {
    nothing_page("Not here now", "Not here right now", why, "It comes back when the file does: try again later.")
}

/// The page for a file or folder not in what a live link shares (`?f=`).
pub fn missing_page(why: &str) -> String {
    nothing_page("No such file", "No such file here", why, "Go back to the list of what is shared.")
}

fn nothing_page(title: &str, heading: &str, why: &str, then: &str) -> String {
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width, initial-scale=1\">\
         <title>{}</title><style>{STYLE}</style><main class=ended><h1>{}</h1><p>{}</p><p>{}</p></main></html>",
        esc(title),
        esc(heading),
        esc(why),
        esc(then)
    )
}

fn cut_note(cut: Option<u64>) -> String {
    cut.map(|n| {
        format!(
            "<p class=note>The first {} of {} shown. Download it for the whole file.</p>",
            size_text(crate::web::preview::TEXT_MOST as u64),
            size_text(n)
        )
    })
    .unwrap_or_default()
}

fn preview_html(p: &Preview) -> String {
    match p {
        Preview::Markdown { html, cut } => format!("<article class=md>{html}</article>{}", cut_note(*cut)),
        Preview::Text { text, cut } => {
            let lines: String = text.lines().map(|l| format!("<span>{}</span>", esc(l))).collect();
            format!("<pre class=text>{lines}</pre>{}", cut_note(*cut))
        }
        Preview::Picture { src } => format!("<div class=picture><img src=\"{}\" alt=\"\"></div>", esc(src)),
        Preview::Pdf { src } => format!("<iframe class=pdf src=\"{}\" title=PDF></iframe>", esc(src)),
        Preview::Audio { src } => format!("<audio class=audio controls preload=metadata src=\"{}\"></audio>", esc(src)),
        Preview::Video { src } => {
            format!("<video class=video controls preload=metadata playsinline src=\"{}\"></video>", esc(src))
        }
        Preview::Html { src } => {
            format!("<iframe class=html sandbox=allow-scripts src=\"{}\" title=\"The shared page\"></iframe>", esc(src))
        }
        Preview::Folder { entries } => {
            let rows: String = entries
                .iter()
                .map(|e| {
                    let size = if e.dir { String::new() } else { size_text(e.size) };
                    format!(
                        "<li><a href=\"{}\"><span class=n>{}{}</span><span class=s>{}</span></a></li>",
                        esc(&e.href),
                        esc(&e.name),
                        if e.dir { "/" } else { "" },
                        size
                    )
                })
                .collect();
            if rows.is_empty() {
                "<p class=none>This folder is empty.</p>".into()
            } else {
                format!("<ul class=folder>{rows}</ul><p class=note>Open a file to see it here.</p>")
            }
        }
        Preview::None { why } => format!("<p class=none>{}</p>", esc(why)),
        Preview::Once { view, can_view } => {
            let ask = if *can_view {
                format!("<p><a class=btn2 href=\"{}\">View</a></p>", esc(view))
            } else {
                "<p>This kind of file is not shown on a link for once: download it to open it.</p>".into()
            };
            format!(
                "<div class=none><p><b>This link works once.</b></p>\
                 <p>Viewing or downloading it ends the link for everyone.</p>{ask}</div>"
            )
        }
    }
}

/// The page's look: keepane's paper-dark colours; the preview takes the
/// screen, what it is and its download a thin bar under it.
const STYLE: &str = "\
:root{--paper:#1c1b19;--bar:#262420;--line:#3a3732;--ink:#cecabe;--faint:#8a857a;--pick:#3f2624;--accent:#dd625e;--warn:#d9a441}\
*{box-sizing:border-box}\
html{background:var(--paper);color:var(--ink);font:15px/1.5 system-ui,-apple-system,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif}\
body{margin:0;display:flex;flex-direction:column;height:100vh;height:100dvh}\
main{flex:1;min-height:0;overflow:auto;padding:16px 20px 28px}\
main.fill{padding:0;overflow:hidden}\
.bar{flex:none;position:relative;display:flex;align-items:center;gap:10px;padding:5px 10px 5px 14px;padding-bottom:calc(5px + env(safe-area-inset-bottom));background:var(--bar);border-top:1px solid var(--line)}\
.meta{flex:1;min-width:0;display:flex;align-items:baseline;gap:10px}\
h1{font-size:13px;font-weight:600;margin:0;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}\
.sub{margin:0;color:var(--faint);font-size:12px;display:flex;gap:8px;white-space:nowrap}\
@media (max-width:560px){.sub>span:not(:has(.once)){display:none}}\
.once{color:var(--warn)}\
.btn,.btn2{display:inline-block;border-radius:8px;padding:8px 16px;font-weight:600;text-decoration:none}\
.btn{flex:none;background:var(--accent);color:#1c1b19;padding:4px 12px;border-radius:6px;font-size:12.5px}\
.btn2{border:1px solid var(--accent);color:var(--ink)}\
.btn:focus-visible,.btn2:focus-visible,a:focus-visible,summary:focus-visible{outline:2px solid var(--ink);outline-offset:2px}\
.tabs{flex:none;display:flex;gap:2px;padding:2px;border-radius:7px;background:var(--paper)}\
.tabs a{color:var(--faint);text-decoration:none;padding:2px 9px;border-radius:5px;font-size:12px}\
.tabs a.on{color:var(--ink);background:var(--line)}\
.info{flex:none}\
.info summary{list-style:none;cursor:pointer;width:22px;height:22px;border-radius:50%;border:1px solid var(--line);color:var(--faint);display:grid;place-items:center;font:italic 600 12px/1 Georgia,serif}\
.info summary::-webkit-details-marker{display:none}\
.info[open] summary{color:var(--ink);border-color:var(--faint)}\
.pop{position:absolute;right:10px;bottom:calc(100% + 6px);z-index:2;max-width:min(420px,calc(100vw - 20px));padding:10px 14px;border:1px solid var(--line);border-radius:10px;background:var(--bar);color:var(--faint);font-size:12.5px;box-shadow:0 10px 30px rgba(0,0,0,.45)}\
.pop p{margin:0}.pop p+p{margin-top:6px}\
.banner{color:var(--ink)}\
.md{max-width:780px;margin:0 auto;background:var(--bar);border:1px solid var(--line);border-radius:10px;padding:20px 28px;overflow-wrap:anywhere}\
.md a{color:var(--accent)}\
.md code{font-family:ui-monospace,Consolas,monospace;background:var(--paper);padding:1px 5px;border-radius:4px}\
.md pre{background:var(--paper);padding:12px;border-radius:8px;overflow:auto}\
.md pre code{padding:0}\
.md table{border-collapse:collapse}.md td,.md th{border:1px solid var(--line);padding:4px 10px}\
.md blockquote{margin:0;padding-left:12px;border-left:3px solid var(--accent);color:var(--faint)}\
.md img{max-width:100%}\
pre.text{font:12.5px/1.55 ui-monospace,Consolas,monospace;background:var(--bar);border:1px solid var(--line);border-radius:10px;padding:12px 0;margin:0;overflow:auto;counter-reset:ln}\
pre.text span{display:block;padding-right:14px;white-space:pre}\
pre.text span::before{counter-increment:ln;content:counter(ln);display:inline-block;width:48px;padding-right:12px;text-align:right;color:var(--faint);user-select:none}\
.picture{display:grid;place-items:center;border:1px solid var(--line);border-radius:10px;padding:12px;background:repeating-conic-gradient(#222 0 25%,#2a2a2a 0 50%) 50%/20px 20px}\
.picture img{max-width:100%;height:auto}\
iframe{display:block;width:100%;height:100%;border:0}\
iframe.html{background:#fff}\
audio.audio{display:block;width:100%}\
video.video{display:block;width:100%;height:100%;object-fit:contain;background:#000}\
.folder{list-style:none;margin:0;padding:0;border:1px solid var(--line);border-radius:10px;overflow:hidden}\
.folder li+li{border-top:1px solid var(--line)}\
.folder a{display:flex;justify-content:space-between;gap:12px;padding:9px 14px;color:var(--ink);text-decoration:none}\
.folder a:hover{background:var(--pick)}\
.folder .s{color:var(--faint);font-variant-numeric:tabular-nums}\
.note{color:var(--faint);font-size:12.5px}\
.none{text-align:center;padding:60px 20px;border:1px dashed var(--line);border-radius:10px;color:var(--faint)}\
.none b{color:var(--ink)}\
.ended{max-width:480px;margin:80px auto;text-align:center;color:var(--faint)}\
.ended h1{color:var(--ink);white-space:normal}\
";

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> Meta {
        Meta {
            name: "a<b>\"c\".md".into(),
            kind: "Markdown".into(),
            size: "4.2 KB".into(),
            left: "23 h left".into(),
            once: false,
            download: "?dl=1".into(),
            tabs: vec![("Rendered".into(), "?".into(), true), ("Source".into(), "?view=source".into(), false)],
            banner: None,
        }
    }

    /// The preview first, from the top; what it is, its tabs and its
    /// download in one bar under it; what is good to know behind the ⓘ. A
    /// page fills the room edge to edge, a text does not.
    #[test]
    fn the_preview_comes_first_and_the_rest_is_a_bar_under_it() {
        let mut m = meta();
        m.banner = Some("Shown in a sandbox".into());
        let html = page(&m, &Preview::Html { src: "?raw=1".into() });
        let at = |s: &str| html.find(s).unwrap_or_else(|| panic!("no {s} in {html}"));
        assert!(at("<main class=fill>") < at("<footer class=bar>"), "{html}");
        for in_bar in
            ["<nav class=tabs>", "<h1 title=\"a&lt;b&gt;&quot;c&quot;.md\">", "<details class=info>", ">Download</a>"]
        {
            assert!(at(in_bar) > at("<footer class=bar>"), "{in_bar} in the bar");
        }
        assert!(at("<p class=banner>Shown in a sandbox</p>") > at("<details class=info>"), "the banner behind the ⓘ");
        assert_eq!(html.matches("<header").count(), 0, "nothing above the preview");
        let text = page(&meta(), &Preview::Text { text: "x".into(), cut: None });
        assert!(text.contains("<main><pre class=text>"), "a text scrolls in its own room: {text}");
    }

    /// The page carries no script and loads nothing from elsewhere; the
    /// file's name, its text and a folder's names are escaped everywhere.
    #[test]
    fn the_page_escapes_what_it_shows_and_runs_nothing() {
        let shown = [
            Preview::Text { text: "<script>alert(1)</script>\nline 2".into(), cut: None },
            Preview::Markdown { html: markdown("<script>alert(1)</script>\n\n**bold**"), cut: Some(9_000_000) },
            Preview::Folder {
                entries: vec![Entry {
                    name: "<img src=x onerror=1>".into(),
                    dir: false,
                    size: 3,
                    href: "?f=%3C".into(),
                }],
            },
            Preview::Picture { src: "\"onload=x".into() },
            Preview::Audio { src: "\"onload=x".into() },
            Preview::Video { src: "\"onload=x".into() },
        ];
        for p in &shown {
            let html = page(&meta(), p);
            assert!(!html.contains("<script"), "{html}");
            assert!(!html.contains("<img src=x"), "{html}");
            assert!(!html.contains("\"onload=x"), "{html}");
            assert!(html.contains("<title>a&lt;b&gt;&quot;c&quot;.md</title>"), "{html}");
            assert!(html.contains("href=\"?dl=1\" download"), "the download button");
        }
        assert!(page(&meta(), &shown[1]).contains("<strong>bold</strong>"), "rendered");
        // A sound and a video: the browser's player, its source this link's.
        let sound = page(&meta(), &Preview::Audio { src: "?raw=1".into() });
        assert!(sound.contains("<audio class=audio controls preload=metadata src=\"?raw=1\"></audio>"), "{sound}");
        let video = page(&meta(), &Preview::Video { src: "?raw=1&f=a%20b.mp4".into() });
        assert!(
            video.contains("<video class=video controls preload=metadata playsinline src=\"?raw=1&amp;f=a%20b.mp4\""),
            "{video}"
        );
        assert!(POLICY.contains("media-src 'self'") && !POLICY.contains("script-src"), "played from here, nothing run");
        assert_eq!(
            (media_label("audio/mpeg"), media_label("video/webm"), media_label("audio/x-new")),
            ("MP3 sound", "WebM video", "Sound")
        );
        assert!(page(&meta(), &shown[1]).contains("The first 262.1 KB of 9.0 MB shown"), "said cut");
        assert!(page(&meta(), &shown[0]).contains("aria-current=page>Rendered</a>"), "the tab shown");
    }

    /// Markdown's HTML is text: a tag in it shows as written.
    #[test]
    fn html_in_markdown_is_shown_as_text() {
        let out = markdown("hi <b onclick=x>there</b>\n\n<div>block</div>\n\n| a | b |\n|---|---|\n| 1 | 2 |");
        assert!(out.contains("&lt;b onclick=x&gt;") && out.contains("&lt;div&gt;"), "{out}");
        assert!(!out.contains("<b ") && !out.contains("<div>"), "{out}");
        assert!(out.contains("<table>"), "tables: {out}");
    }

    /// A link for once shows nothing of the file until asked; the kinds it
    /// cannot show say to download.
    #[test]
    fn a_link_for_once_asks_first() {
        let m = Meta { once: true, ..meta() };
        let asks = page(&m, &Preview::Once { view: "?view=1".into(), can_view: true });
        assert!(asks.contains("works once") && asks.contains("href=\"?view=1\">View</a>"), "{asks}");
        let cannot = page(&m, &Preview::Once { view: "?view=1".into(), can_view: false });
        assert!(!cannot.contains(">View</a>") && cannot.contains("download it to open it"), "{cannot}");
    }

    #[test]
    fn sizes_read_as_people_read_them() {
        assert_eq!(size_text(312), "312 B");
        assert_eq!(size_text(4_200), "4.2 KB");
        assert_eq!(size_text(1_800_000), "1.8 MB");
        assert_eq!(size_text(24_000_000_000), "24.0 GB");
    }
}
