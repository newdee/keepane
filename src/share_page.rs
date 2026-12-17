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
    /// An HTML page, in a sandboxed frame; `fit`: laid out as wide as a
    /// computer's window (`FIT_WIDTH`) and made smaller to fit the room,
    /// else laid out as wide as the room.
    Html { src: String, fit: bool },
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

/// The page's icons (Lucide's, MIT), drawn in the text's colour.
const ICON_DOWNLOAD: &str =
    "<path d=\"M12 15V3\"/><path d=\"m7 10 5 5 5-5\"/><path d=\"M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4\"/>";
const ICON_INFO: &str = "<circle cx=\"12\" cy=\"12\" r=\"10\"/><path d=\"M12 16v-4\"/><path d=\"M12 8h.01\"/>";
const ICON_FOLDER: &str = "<path d=\"M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z\"/>";
const ICON_FILE: &str =
    "<path d=\"M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z\"/><path d=\"M14 2v4a2 2 0 0 0 2 2h4\"/>";
const ICON_PICTURE: &str = "<rect width=\"18\" height=\"18\" x=\"3\" y=\"3\" rx=\"2\"/><circle cx=\"9\" cy=\"9\" r=\"2\"/><path d=\"m21 15-3.09-3.09a2 2 0 0 0-2.82 0L6 21\"/>";
const ICON_CODE: &str = "<path d=\"m16 18 6-6-6-6\"/><path d=\"m8 6-6 6 6 6\"/>";
const ICON_EYE: &str = "<path d=\"M2.06 12.35a1 1 0 0 1 0-.7 10.75 10.75 0 0 1 19.88 0 1 1 0 0 1 0 .7 10.75 10.75 0 0 1-19.88 0\"/><circle cx=\"12\" cy=\"12\" r=\"3\"/>";
const ICON_ONCE: &str =
    "<path d=\"M12 22c4.4 0 7-3 7-7 0-3-2-6-4-8-.5 2.5-2 4-3.5 4.5C12 9 11 5 8 3c0 4-3 6-3 11 0 4.4 2.6 8 7 8Z\"/>";
const ICON_UNLINK: &str = "<path d=\"m18.84 12.25 1.72-1.71h-.02a5.004 5.004 0 0 0-.12-7.07 5.006 5.006 0 0 0-6.95 0l-1.72 1.71\"/>\
<path d=\"m5.17 11.75-1.71 1.71a5.004 5.004 0 0 0 .12 7.07 5.006 5.006 0 0 0 6.95 0l1.71-1.71\"/><path d=\"M8 2v3\"/><path d=\"M2 8h3\"/>\
<path d=\"M16 22v-3\"/><path d=\"M22 16h-3\"/>";
const ICON_SOUND: &str =
    "<path d=\"M9 18V5l12-2v13\"/><circle cx=\"6\" cy=\"18\" r=\"3\"/><circle cx=\"18\" cy=\"16\" r=\"3\"/>";

/// An icon, as inline SVG (nothing loaded for it).
fn icon(paths: &str) -> String {
    format!(
        "<svg viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" \
         stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\">{paths}</svg>"
    )
}

/// A name's extension, in capitals, when it is short enough for a badge
/// (`MD`, `PDF`, `HTML`); none otherwise.
fn badge_text(name: &str) -> Option<String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e)?;
    (!ext.is_empty() && ext.len() <= 4 && ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| ext.to_ascii_uppercase())
}

/// Extensions of program text: a folder's row shows them with the code icon.
const CODE_EXTS: [&str; 16] =
    ["rs", "py", "js", "ts", "tsx", "jsx", "go", "c", "h", "cpp", "java", "sh", "ps1", "rb", "toml", "json"];
/// Extensions of pictures: a folder's row shows them with the picture icon.
const PICTURE_EXTS: [&str; 8] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "bmp"];

/// A folder entry's kind as a person reads it, by its name: `Markdown`,
/// `PNG picture`, `ZIP file`; the icon its row has.
fn entry_kind(e: &Entry) -> (String, &'static str) {
    if e.dir {
        return ("Folder".into(), ICON_FOLDER);
    }
    let ext = e.name.rsplit_once('.').map(|(_, x)| x.to_ascii_lowercase()).unwrap_or_default();
    let ext = ext.as_str();
    let said = match ext {
        "md" | "markdown" => "Markdown".to_string(),
        "txt" | "log" => "Text".into(),
        "html" | "htm" => "Web page".into(),
        "pdf" => "PDF".into(),
        "mp3" => "MP3 sound".into(),
        "wav" => "WAV sound".into(),
        "mp4" => "MP4 video".into(),
        "mov" => "QuickTime video".into(),
        "webm" => "WebM video".into(),
        _ if PICTURE_EXTS.contains(&ext) => format!("{} picture", ext.to_ascii_uppercase()),
        _ if !ext.is_empty() && ext.len() <= 5 => format!("{} file", ext.to_ascii_uppercase()),
        _ => "File".into(),
    };
    let mark = if PICTURE_EXTS.contains(&ext) {
        ICON_PICTURE
    } else if CODE_EXTS.contains(&ext) {
        ICON_CODE
    } else {
        ICON_FILE
    };
    (said, mark)
}

/// The page for a share: the preview takes the room; what it is, its tabs
/// and its download sit in one raised dock under it.
pub fn page(meta: &Meta, preview: &Preview) -> String {
    let mut sub =
        vec![format!("<span class=first>{}</span>", esc(&meta.kind)), format!("<span>{}</span>", esc(&meta.size))];
    if !meta.left.is_empty() {
        sub.push(format!("<span>{}</span>", esc(&meta.left)));
    }
    if meta.once {
        sub.push("<span class=once>works once</span>".into());
    }
    let sub: String = sub.concat();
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
    // What it is at a glance: a folder, a picture, else its extension.
    let folder = meta.kind == "Folder";
    let badge = if folder {
        icon(ICON_FOLDER)
    } else if meta.kind.ends_with("picture") {
        icon(ICON_PICTURE)
    } else {
        badge_text(&meta.name).map(|b| esc(&b)).unwrap_or_else(|| icon(ICON_FILE))
    };
    // What is good to know but not to look at all the time: behind the ⓘ.
    let banner = meta.banner.as_ref().map(|b| format!("<p class=banner>{}</p>", esc(b))).unwrap_or_default();
    let body = preview_html(preview);
    let fit = if matches!(preview, Preview::Html { fit: true, .. }) { fit_style() } else { String::new() };
    // A page, a PDF, a video or a picture takes all the room there is; a
    // card (a link for once, nothing to show, a sound) sits in the middle.
    let main_class = match preview {
        Preview::Html { .. } | Preview::Pdf { .. } | Preview::Video { .. } | Preview::Picture { .. } => " class=fill",
        Preview::Once { .. } | Preview::None { .. } | Preview::Audio { .. } => " class=center",
        Preview::Folder { entries } if entries.is_empty() => " class=center",
        _ => "",
    };
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width, initial-scale=1\">\
         <meta name=referrer content=no-referrer><meta name=color-scheme content=\"dark light\"><title>{name}</title><style>{STYLE}{fit}</style>\
         <main{main_class}>{body}</main>\
         <footer class=strip><div class=dock><span class=badge aria-hidden=true>{badge}</span>\
         <div class=meta><h1 title=\"{name}\">{name}</h1><p class=sub>{sub}</p></div>{tabs}\
         <details class=info><summary aria-label=\"About this link\" title=\"About this link\">{info}</summary>\
         <div class=pop><p class=mark><i>k_</i> Shared from keepane</p>{banner}<p>This link shows only what was shared.</p></div></details>\
         <a class=btn href=\"{download}\" download aria-label=\"{label}\">{dl}<b>{label}</b></a></div></footer></html>",
        name = esc(&meta.name),
        download = esc(&meta.download),
        info = icon(ICON_INFO),
        dl = icon(ICON_DOWNLOAD),
        label = if folder { "Download zip" } else { "Download" },
    )
}

/// The page for a link that no longer shares anything.
pub fn ended_page(why: &str) -> String {
    nothing_page("Share ended", ICON_UNLINK, "This link has ended", why, "Ask whoever shared it for a new link.")
}

/// The page for a live link whose file is not there now (moved, a drive
/// not there): it comes back with it.
pub fn away_page(why: &str) -> String {
    nothing_page(
        "Not here now",
        ICON_FILE,
        "Not here right now",
        why,
        "It comes back when the file does: try again later.",
    )
}

/// The page for a file or folder not in what a live link shares (`?f=`).
pub fn missing_page(why: &str) -> String {
    nothing_page("No such file", ICON_FILE, "No such file here", why, "Go back to the list of what is shared.")
}

/// A page with nothing to show: a card in the middle that says why and what
/// to do, and where the link came from.
fn nothing_page(title: &str, mark: &str, heading: &str, why: &str, then: &str) -> String {
    // The reason, unless it says what the heading says (`this link has ended`).
    let why = if why.trim().eq_ignore_ascii_case(heading) { String::new() } else { format!("<p>{}</p>", esc(why)) };
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width, initial-scale=1\">\
         <meta name=color-scheme content=\"dark light\"><title>{}</title><style>{STYLE}</style>\
         <main class=center><div class=\"card ended\"><div class=\"ico gone\">{}</div><h1>{}</h1>{why}<p>{}</p>\
         <div class=by><i>k_</i> Shared with keepane</div></div></main></html>",
        esc(title),
        icon(mark),
        esc(heading),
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
        Preview::Picture { src } => format!("<div class=stage><img src=\"{}\" alt=\"\" class=pic></div>", esc(src)),
        Preview::Pdf { src } => format!("<iframe class=pdf src=\"{}\" title=PDF></iframe>", esc(src)),
        Preview::Audio { src } => format!(
            "<div class=card><div class=ico>{}</div><audio class=audio controls preload=metadata src=\"{}\"></audio></div>",
            icon(ICON_SOUND),
            esc(src)
        ),
        Preview::Video { src } => {
            format!("<video class=video controls preload=metadata playsinline src=\"{}\"></video>", esc(src))
        }
        Preview::Html { src, fit } => {
            let frame = format!(
                "<iframe class=html sandbox=allow-scripts src=\"{}\" title=\"The shared page\"></iframe>",
                esc(src)
            );
            if *fit { format!("<div class=fit>{frame}</div>") } else { frame }
        }
        Preview::Folder { entries } if entries.is_empty() => {
            format!(
                "<div class=card><div class=ico>{}</div><p class=none>This folder is empty.</p></div>",
                icon(ICON_FOLDER)
            )
        }
        Preview::Folder { entries } => {
            let rows: String = entries
                .iter()
                .map(|e| {
                    let (kind, mark) = entry_kind(e);
                    let size = if e.dir { String::new() } else { size_text(e.size) };
                    format!(
                        "<a href=\"{}\"{}>{}<span class=n>{}{}</span><span class=k>{}</span><span class=s>{}</span></a>",
                        esc(&e.href),
                        if e.dir { " class=dir" } else { "" },
                        icon(mark),
                        esc(&e.name),
                        if e.dir { "/" } else { "" },
                        esc(&kind),
                        size
                    )
                })
                .collect();
            let total: u64 = entries.iter().filter(|e| !e.dir).map(|e| e.size).sum();
            let n = entries.len();
            format!(
                "<nav class=folder aria-label=\"What the folder holds\"><header><span>{n} item{}</span><span>{}</span></header>{rows}</nav>",
                if n == 1 { "" } else { "s" },
                size_text(total)
            )
        }
        Preview::None { why } => {
            format!("<div class=card><div class=ico>{}</div><p class=none>{}</p></div>", icon(ICON_FILE), esc(why))
        }
        Preview::Once { view, can_view } => {
            let ask = if *can_view {
                format!(
                    "<a class=go href=\"{}\">{}View it now</a><p class=small>Not ready? Leave this page; nothing is used up yet.</p>",
                    esc(view),
                    icon(ICON_EYE)
                )
            } else {
                "<p>This kind of file is not shown on a link for once: download it to open it.</p>".into()
            };
            format!(
                "<div class=card><div class=\"ico warn\">{}</div><h1>This link works once</h1>\
                 <p>Viewing or downloading it ends the link for everyone.</p>{ask}</div>",
                icon(ICON_ONCE)
            )
        }
    }
}

/// The width a fitted HTML page is laid out at, in CSS pixels: a laptop's
/// window. A page made for a computer (columns of fixed width side by side)
/// gets the room it was made for, then all of it is made smaller to fit.
pub const FIT_WIDTH: u32 = 1280;
/// The scales a fitted page is tried at, in hundredths: every `FIT_STEP`
/// below 100, down to `FIT_LEAST` (a phone 320 px wide holds 1280 at 25).
const FIT_STEP: u32 = 5;
const FIT_LEAST: u32 = 20;

/// The styles of a fitted page. The page has no script, so the scale is not
/// worked out: each step is a container query on the room's width, and the
/// smallest step whose room is wider wins (later rules win). A room as wide
/// as `FIT_WIDTH` or wider lays the page out at its own width, not scaled.
fn fit_style() -> String {
    let mut css = String::from(
        ".fit{position:relative;height:100%;overflow:hidden;container:fit/inline-size}\
         .fit iframe{position:absolute;top:0;left:50%;transform:translateX(-50%);transform-origin:top center}",
    );
    let mut p = 100 - FIT_STEP;
    while p >= FIT_LEAST {
        let below = FIT_WIDTH * (p + FIT_STEP) / 100;
        let scale = format!("{}.{:02}", p / 100, p % 100);
        css.push_str(&format!(
            "@container fit (width < {below}px){{.fit iframe{{width:{FIT_WIDTH}px;height:calc(100% / {scale});\
             transform:translateX(-50%) scale({scale})}}}}"
        ));
        p -= FIT_STEP;
    }
    css
}

/// The page's look: keepane's paper colours (dark; a light paper when the
/// browser asks for light); the preview takes the screen, a sheet for what
/// is read, a stage for a picture; what it is and its download a raised
/// dock under it.
const STYLE: &str = "\
:root{--paper:#1c1b19;--sheet:#242320;--raise:#2c2a27;--line:#3a3732;--hair:rgba(255,255,255,.07);\
--ink:#e6e1d5;--soft:#b5ae9f;--faint:#858073;--accent:#dd625e;--accent-ink:#1c1b19;--tint:rgba(221,98,94,.14);\
--warn:#e0ae4f;--warn-tint:rgba(224,174,79,.13);--shadow:0 14px 34px -14px rgba(0,0,0,.7),0 2px 8px rgba(0,0,0,.28);\
--serif:'Iowan Old Style','Palatino Linotype','Songti SC','STSong','Noto Serif SC',Georgia,serif;\
--mono:ui-monospace,'Cascadia Code','SF Mono',Consolas,'Liberation Mono',monospace}\
@media (prefers-color-scheme:light){:root{--paper:#f2ebdc;--sheet:#fbf8f0;--raise:#fffdf8;--line:#e1d6be;--hair:rgba(60,40,10,.09);\
--ink:#2a2622;--soft:#5f584d;--faint:#8d8576;--accent:#a53736;--accent-ink:#fff;--tint:rgba(165,55,54,.1);\
--warn:#94620c;--warn-tint:rgba(148,98,12,.1);--shadow:0 14px 30px -16px rgba(80,55,20,.35),0 1px 3px rgba(80,55,20,.12)}}\
*{box-sizing:border-box}\
html{background:var(--paper);color:var(--ink);font:15px/1.6 system-ui,-apple-system,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif;-webkit-font-smoothing:antialiased}\
body{margin:0;display:flex;flex-direction:column;height:100vh;height:100dvh}\
main{flex:1;min-height:0;overflow:auto;padding:36px 28px 18px}\
main.fill{padding:0;overflow:hidden}\
main.center{display:grid;place-items:center}\
a:focus-visible,summary:focus-visible{outline:2px solid var(--accent);outline-offset:2px}\
svg{display:block}\
.strip{flex:none;display:flex;justify-content:center;padding:8px 12px 12px;padding-bottom:calc(12px + env(safe-area-inset-bottom))}\
.dock{position:relative;width:min(780px,100%);display:flex;align-items:center;gap:10px;padding:6px 6px 6px 7px;border-radius:14px;background:var(--raise);border:1px solid var(--hair);box-shadow:var(--shadow)}\
.badge{flex:none;width:32px;height:32px;border-radius:9px;display:grid;place-items:center;background:var(--tint);color:var(--accent);font:700 9.5px/1 var(--mono);letter-spacing:.04em}\
.badge svg{width:17px;height:17px}\
.meta{flex:1;min-width:0;line-height:1.25}\
.meta h1{margin:0;font-size:13.5px;font-weight:600;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}\
.sub{margin:2px 0 0;font-size:11.5px;color:var(--faint);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}\
.sub span+span::before{content:'\\00b7';margin:0 6px;opacity:.7}\
.once{color:var(--warn);font-weight:600}\
.tabs{flex:none;display:flex;padding:3px;gap:2px;border-radius:10px;background:var(--paper);border:1px solid var(--hair)}\
.tabs a{padding:3px 11px;border-radius:7px;font-size:12px;color:var(--faint);text-decoration:none}\
.tabs a.on{background:var(--raise);color:var(--ink);box-shadow:0 1px 3px rgba(0,0,0,.25)}\
.info{flex:none}\
.info summary{list-style:none;width:32px;height:32px;border-radius:9px;display:grid;place-items:center;color:var(--faint);cursor:pointer}\
.info summary::-webkit-details-marker{display:none}\
.info summary:hover,.info[open] summary{background:var(--tint);color:var(--accent)}\
.info summary svg{width:17px;height:17px}\
.pop{position:absolute;right:0;bottom:calc(100% + 10px);z-index:2;width:min(380px,100%);padding:14px 16px;border-radius:12px;background:var(--raise);border:1px solid var(--hair);box-shadow:var(--shadow);font-size:12.5px;color:var(--soft)}\
.pop p{margin:0}.pop p+p{margin-top:8px}\
.pop .mark{display:flex;align-items:center;gap:8px;color:var(--ink);font-weight:600}\
.mark i,.by i{font:700 10.5px/1 var(--mono);font-style:normal;color:var(--accent-ink);background:var(--accent);border-radius:5px;padding:3px 4px}\
.banner{color:var(--ink)}\
.btn{flex:none;display:inline-flex;align-items:center;gap:7px;height:32px;padding:0 14px 0 11px;border-radius:9px;background:var(--accent);color:var(--accent-ink);font-size:13px;font-weight:600;text-decoration:none}\
.btn svg{width:16px;height:16px}\
.btn:hover{filter:brightness(1.07)}\
.md{max-width:760px;margin:0 auto;padding:46px 60px 50px;border-radius:16px;background:var(--sheet);border:1px solid var(--hair);box-shadow:var(--shadow);overflow-wrap:anywhere}\
.md h1,.md h2,.md h3{font-family:var(--serif);font-weight:600;letter-spacing:-.01em;line-height:1.2}\
.md h1{font-size:34px;margin:0 0 14px}\
.md h2{font-size:21px;margin:30px 0 8px;padding-top:18px;border-top:1px solid var(--line)}\
.md h3{font-size:17px;margin:22px 0 6px}\
.md p,.md ul,.md ol{margin:0 0 12px;color:var(--soft)}\
.md h1+p{font-size:17px;color:var(--ink)}\
.md a{color:var(--accent);text-underline-offset:3px}\
.md code{font:13px var(--mono);background:var(--paper);padding:2px 6px;border-radius:5px;color:var(--ink)}\
.md pre{background:var(--paper);border:1px solid var(--hair);padding:14px 16px;border-radius:10px;font:13px/1.6 var(--mono);margin:0 0 14px;overflow:auto}\
.md pre code{padding:0;background:none}\
.md blockquote{margin:16px 0;padding:6px 16px;border-left:3px solid var(--accent);background:var(--tint);border-radius:0 8px 8px 0}\
.md blockquote p{margin:6px 0}\
.md table{border-collapse:collapse;width:100%;font-size:13.5px;margin:6px 0 14px}\
.md th{text-align:left;color:var(--faint);font-weight:600;font-size:12px;text-transform:uppercase;letter-spacing:.05em}\
.md th,.md td{padding:8px 10px;border-bottom:1px solid var(--line)}\
.md img{max-width:100%}\
.md hr{border:0;border-top:1px solid var(--line);margin:24px 0}\
pre.text{max-width:1040px;margin:0 auto;border-radius:14px;background:var(--sheet);border:1px solid var(--hair);box-shadow:var(--shadow);font:13px/1.65 var(--mono);padding:14px 0;overflow:auto;counter-reset:ln}\
pre.text span{display:block;white-space:pre;padding-right:20px}\
pre.text span::before{counter-increment:ln;content:counter(ln);display:inline-block;width:56px;padding-right:18px;text-align:right;color:var(--faint);opacity:.6;user-select:none}\
pre.text span:hover{background:var(--tint)}\
.stage{height:100%;display:grid;place-items:center;padding:28px;overflow:auto;background:var(--paper) repeating-conic-gradient(var(--hair) 0 25%,transparent 0 50%) 50%/22px 22px}\
.stage .pic{max-width:100%;max-height:100%;border-radius:8px;box-shadow:0 30px 70px -30px rgba(0,0,0,.8),0 0 0 1px var(--hair)}\
iframe{display:block;width:100%;height:100%;border:0}\
iframe.html{background:#fff}\
audio.audio{display:block;width:100%;margin-top:4px}\
video.video{display:block;width:100%;height:100%;object-fit:contain;background:#000}\
.folder{display:block;max-width:860px;margin:0 auto;border-radius:14px;background:var(--sheet);border:1px solid var(--hair);box-shadow:var(--shadow);overflow:hidden}\
.folder header{display:flex;justify-content:space-between;padding:12px 18px;font-size:12px;color:var(--faint);border-bottom:1px solid var(--line);letter-spacing:.05em;text-transform:uppercase}\
.folder a{display:grid;grid-template-columns:22px minmax(0,1fr) 140px 80px;gap:12px;align-items:center;padding:10px 18px;color:var(--ink);text-decoration:none;font-size:14px}\
.folder a+a{border-top:1px solid var(--hair)}\
.folder a:hover{background:var(--tint)}\
.folder svg{width:18px;height:18px;color:var(--faint)}\
.folder .dir svg{color:var(--accent)}\
.folder .n{overflow:hidden;text-overflow:ellipsis;white-space:nowrap}\
.folder .k,.folder .s{font-size:12.5px;color:var(--faint)}\
.folder .s{text-align:right;font-variant-numeric:tabular-nums}\
.note{max-width:760px;margin:12px auto 0;text-align:center;color:var(--faint);font-size:12.5px}\
.card{width:min(440px,100%);text-align:center;padding:40px 34px 34px;border-radius:18px;background:var(--sheet);border:1px solid var(--hair);box-shadow:var(--shadow)}\
.card .ico{width:56px;height:56px;margin:0 auto 18px;border-radius:16px;display:grid;place-items:center;background:var(--tint);color:var(--accent)}\
.card .ico.warn{background:var(--warn-tint);color:var(--warn)}\
.card .ico svg{width:26px;height:26px}\
.card h1{margin:0 0 8px;font:600 22px/1.25 var(--serif)}\
.card p{margin:0 0 8px;color:var(--soft);font-size:14px}\
.card .go{margin-top:20px;display:inline-flex;align-items:center;gap:8px;height:40px;padding:0 20px;border-radius:11px;background:var(--accent);color:var(--accent-ink);font-weight:600;text-decoration:none;font-size:14px}\
.card .go svg{width:17px;height:17px}\
.card .small{margin-top:12px;font-size:12px;color:var(--faint)}\
.card .by{margin-top:26px;padding-top:16px;border-top:1px solid var(--line);font-size:12px;color:var(--faint);display:flex;justify-content:center;align-items:center;gap:7px}\
@media (max-width:560px){\
main{padding:14px 12px 8px}\
.strip{padding:6px 8px 10px;padding-bottom:calc(10px + env(safe-area-inset-bottom))}\
.dock{gap:7px;padding:5px;border-radius:13px}\
.sub span:not(.first):not(.once){display:none}\
.btn{width:34px;padding:0;justify-content:center}\
.btn b{display:none}\
.tabs a{padding:3px 7px}\
.md{padding:26px 20px;border-radius:12px}\
.md h1{font-size:26px}\
.folder a{grid-template-columns:20px minmax(0,1fr) 64px}\
.folder .k{display:none}\
pre.text span::before{width:34px;padding-right:10px}\
.card{padding:30px 22px 26px}\
}\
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
    /// download in one dock under it; what is good to know behind the ⓘ. A
    /// page fills the room edge to edge, a text does not.
    #[test]
    fn the_preview_comes_first_and_the_rest_is_a_bar_under_it() {
        let mut m = meta();
        m.banner = Some("Shown in a sandbox".into());
        let html = page(&m, &Preview::Html { src: "?raw=1".into(), fit: false });
        let at = |s: &str| html.find(s).unwrap_or_else(|| panic!("no {s} in {html}"));
        assert!(at("<main class=fill>") < at("<footer class=strip>"), "{html}");
        assert!(!html.contains("@container"), "no fitting asked: {html}");
        for in_bar in [
            "<nav class=tabs>",
            "<h1 title=\"a&lt;b&gt;&quot;c&quot;.md\">",
            "<details class=info>",
            "<b>Download</b></a>",
        ] {
            assert!(at(in_bar) > at("<footer class=strip>"), "{in_bar} in the dock");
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

    /// A fitted page is laid out `FIT_WIDTH` wide and shown at the largest
    /// step that fits the room (what the rules give: the last one whose
    /// room is wider wins); a room that wide or wider is not scaled.
    #[test]
    fn a_fitted_page_is_made_as_small_as_its_room_needs() {
        let html = page(&meta(), &Preview::Html { src: "?raw=1".into(), fit: true });
        assert!(html.contains("<main class=fill><div class=fit><iframe class=html"), "{html}");
        let css = fit_style();
        assert!(html.contains(&css), "its styles go with it");
        // (room below which it applies, scale) for every rule, in order.
        let rules: Vec<(u32, f64)> = css
            .split("@container fit (width < ")
            .skip(1)
            .map(|r| {
                let below = r[..r.find("px)").unwrap()].parse().unwrap();
                let s = &r[r.find("scale(").unwrap() + 6..];
                (below, s[..s.find(')').unwrap()].parse().unwrap())
            })
            .collect();
        assert_eq!(rules.len(), 16, "{css}");
        let shown = |room: u32| rules.iter().rev().find(|(below, _)| room < *below).map_or(1.0, |r| r.1);
        for room in [2000, 1280, 1279, 1220, 1216, 1215, 1000, 850, 390, 320] {
            // The largest step of 0.05 that fits, at least 0.2.
            let want = if room >= FIT_WIDTH { 1.0 } else { f64::from((room * 20 / FIT_WIDTH).max(4)) / 20.0 };
            assert!((shown(room) - want).abs() < 1e-9, "room {room}: {} not {want}", shown(room));
            assert!(f64::from(FIT_WIDTH) * shown(room) <= f64::from(room).max(1280.0 * 0.2), "room {room} holds it");
        }
        // Its height is the room's, before it is made smaller.
        assert!(css.contains("height:calc(100% / 0.75);transform:translateX(-50%) scale(0.75)"), "{css}");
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
        assert!(
            asks.contains("works once") && asks.contains("href=\"?view=1\">") && asks.contains("View it now</a>"),
            "{asks}"
        );
        let cannot = page(&m, &Preview::Once { view: "?view=1".into(), can_view: false });
        assert!(!cannot.contains("View it now") && cannot.contains("download it to open it"), "{cannot}");
    }

    /// A folder: a header with how many and how big, then a row each with
    /// its icon and kind; folders marked as such; its download is a zip.
    #[test]
    fn a_folder_lists_its_entries_with_their_kinds() {
        let e = |name: &str, dir: bool, size: u64| Entry { name: name.into(), dir, size, href: format!("?f={name}") };
        let entries =
            vec![e("shots", true, 0), e("README.md", false, 4_200), e("a.png", false, 1_000), e("x.rs", false, 800)];
        let m =
            Meta { name: "release".into(), kind: "Folder".into(), size: "4 items".into(), tabs: Vec::new(), ..meta() };
        let html = page(&m, &Preview::Folder { entries });
        assert!(html.contains("<header><span>4 items</span><span>6.0 KB</span></header>"), "{html}");
        assert!(
            html.contains("<a href=\"?f=shots\" class=dir>")
                && html.contains("shots/</span><span class=k>Folder</span>"),
            "{html}"
        );
        for kind in
            ["<span class=k>Markdown</span>", "<span class=k>PNG picture</span>", "<span class=k>RS file</span>"]
        {
            assert!(html.contains(kind), "{kind}: {html}");
        }
        assert!(html.contains("<b>Download zip</b>"), "{html}");
        let empty = page(&m, &Preview::Folder { entries: Vec::new() });
        assert!(empty.contains("<main class=center>") && empty.contains("This folder is empty."), "{empty}");
    }

    /// The badge says what it is: a short extension in capitals, a picture's
    /// or a folder's icon, a file's icon when the name says nothing.
    #[test]
    fn the_badge_says_what_it_is() {
        assert_eq!(badge_text("notes.md"), Some("MD".into()));
        assert_eq!(badge_text("page.html"), Some("HTML".into()));
        assert_eq!(badge_text("archive.tar.gz"), Some("GZ".into()));
        assert_eq!((badge_text("Makefile"), badge_text("a.markdown"), badge_text("a.<b>")), (None, None, None));
        let badge = |m: &Meta| {
            let html = page(m, &Preview::None { why: "x".into() });
            let at = html.find("<span class=badge").unwrap();
            html[at..at + html[at..].find("</span>").unwrap()].to_string()
        };
        assert!(badge(&meta()).ends_with(">MD"), "{}", badge(&meta()));
        let pic = Meta { name: "a.png".into(), kind: "PNG picture".into(), ..meta() };
        assert!(badge(&pic).contains("<svg") && badge(&pic).contains("<rect"), "a picture's icon");
        let bare = Meta { name: "Makefile".into(), kind: "Text".into(), ..meta() };
        assert!(badge(&bare).contains("<svg"), "a file's icon");
    }

    /// A link with nothing to show is a card: why, what to do, and that it
    /// came from keepane; no dock, nothing to download. The page has a light
    /// paper for a browser that asks for light.
    #[test]
    fn an_ended_link_is_a_card_with_no_download() {
        for html in [ended_page("It was stopped."), away_page("Moved."), missing_page("No f.")] {
            assert!(html.contains("<main class=center><div class=\"card ended\">"), "{html}");
            assert!(html.contains("Shared with keepane") && !html.contains("download"), "{html}");
        }
        assert!(ended_page("<x>").contains("<p>&lt;x&gt;</p>"), "escaped");
        // The reason that says what the heading says is not said twice.
        let ended = ended_page(crate::share::ENDED);
        assert_eq!(ended.to_lowercase().matches("this link has ended").count(), 1, "the heading only");
        assert!(STYLE.contains("@media (prefers-color-scheme:light)") && STYLE.contains("@media (max-width:560px)"));
    }

    #[test]
    fn sizes_read_as_people_read_them() {
        assert_eq!(size_text(312), "312 B");
        assert_eq!(size_text(4_200), "4.2 KB");
        assert_eq!(size_text(1_800_000), "1.8 MB");
        assert_eq!(size_text(24_000_000_000), "24.0 GB");
    }
}
