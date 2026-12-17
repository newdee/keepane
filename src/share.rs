//! `keepane share`: a file or a folder given out by a link (docs/design/share.md).
//!
//! The server keeps what is shared (`server::share_host`); the phones' page
//! answers `/s/<token>` with `serve` here: a browser a page showing it
//! (`share_page`), a download otherwise or when asked: a file as it is (one
//! range of it, for a download carried on), a folder as a zip written while
//! it is read. A shared HTML page is shown only under a sandbox that is not
//! the phone page's site (`share_page::HTML_POLICY`).

use anyhow::Result;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};

/// How long a share lasts unless `--for` says.
pub const DEFAULT_FOR: Duration = Duration::from_secs(24 * 3600);
/// `--for` at most.
pub const LONGEST: Duration = Duration::from_secs(365 * 24 * 3600);
/// What a link that ended (or never was) is answered.
pub const ENDED: &str = "this link has ended";
/// Read and sent at a time.
const CHUNK: usize = 256 * 1024;

/// `--for`: `90s`, `30m`, `2h`, `7d`; `0` is no end (None).
pub fn parse_for(s: &str) -> Result<Option<Duration>, String> {
    if s == "0" {
        return Ok(None);
    }
    let bad = || format!("--for: '{s}' is not a time (30m, 2h, 7d; 0 for no end)");
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let n: u64 = num.parse().map_err(|_| bad())?;
    let each = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86400,
        _ => return Err(bad()),
    };
    let secs = n.checked_mul(each).filter(|s| *s > 0).ok_or_else(bad)?;
    if secs > LONGEST.as_secs() {
        return Err(format!("--for: {s} is longer than 365d (0 for no end)"));
    }
    Ok(Some(Duration::from_secs(secs)))
}

/// A time as `--for` takes it, in the largest unit it is a whole number of.
pub fn for_text(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        _ if s >= 86400 && s.is_multiple_of(86400) => format!("{}d", s / 86400),
        _ if s >= 3600 && s.is_multiple_of(3600) => format!("{}h", s / 3600),
        _ if s >= 60 && s.is_multiple_of(60) => format!("{}m", s / 60),
        _ => format!("{s}s"),
    }
}

/// A share's token: 128 random bits, URL-safe (`web::new_key`'s kind).
pub fn valid_token(t: &str) -> bool {
    t.len() == 22 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
};

/// CRC-32 (the zip one, IEEE), fed a piece at a time.
pub struct Crc(u32);

impl Default for Crc {
    fn default() -> Crc {
        Crc(0xFFFF_FFFF)
    }
}

impl Crc {
    pub fn update(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = CRC_TABLE[((self.0 ^ u32::from(b)) & 0xFF) as usize] ^ (self.0 >> 8);
        }
    }

    pub fn value(&self) -> u32 {
        !self.0
    }
}

/// A time as a zip keeps it: MS-DOS time and date, local, 1980 to 2107.
pub fn dos_time(t: SystemTime) -> (u16, u16) {
    use chrono::{Datelike, Timelike};
    let d: chrono::DateTime<chrono::Local> = t.into();
    let year = d.year();
    if year < 1980 {
        return (0, (1 << 5) | 1);
    }
    let year = year.min(2107) as u16;
    let time = (d.hour() as u16) << 11 | (d.minute() as u16) << 5 | (d.second() as u16 / 2);
    let date = (year - 1980) << 9 | (d.month() as u16) << 5 | d.day() as u16;
    (time, date)
}

/// Beyond what 32 bits hold: ZIP64 for that.
const MAX32: u64 = 0xFFFF_FFFF;

/// What the central directory says of an entry.
struct Entry {
    name: Vec<u8>,
    dos: (u16, u16),
    crc: u32,
    size: u64,
    offset: u64,
    dir: bool,
    /// Its local header carries ZIP64 sizes (and its data descriptor 64 bits).
    big: bool,
}

/// A zip written front to back, never sought in: STORED entries, each one's
/// CRC and size after its data (general purpose bit 3), names in UTF-8
/// (bit 11), ZIP64 where 32 bits do not hold a size, an offset or the count.
/// Each call gives the bytes to write next and counts them.
pub struct Zip {
    offset: u64,
    entries: Vec<Entry>,
    open: Option<Entry>,
    /// Every entry and the end in ZIP64 form (the tests: that form, small).
    all64: bool,
}

fn put16(v: &mut Vec<u8>, n: u16) {
    v.extend_from_slice(&n.to_le_bytes());
}
fn put32(v: &mut Vec<u8>, n: u32) {
    v.extend_from_slice(&n.to_le_bytes());
}
fn put64(v: &mut Vec<u8>, n: u64) {
    v.extend_from_slice(&n.to_le_bytes());
}

impl Zip {
    pub fn new(all64: bool) -> Zip {
        Zip { offset: 0, entries: Vec::new(), open: None, all64 }
    }

    /// A folder's entry (`name` ends in `/`): no data.
    pub fn folder(&mut self, name: &str, dos: (u16, u16)) -> Vec<u8> {
        let e =
            Entry { name: name.as_bytes().to_vec(), dos, crc: 0, size: 0, offset: self.offset, dir: true, big: false };
        let mut v = Vec::new();
        put32(&mut v, 0x0403_4b50);
        put16(&mut v, 20);
        put16(&mut v, 0x0800);
        put16(&mut v, 0);
        put16(&mut v, dos.0);
        put16(&mut v, dos.1);
        put32(&mut v, 0);
        put32(&mut v, 0);
        put32(&mut v, 0);
        put16(&mut v, e.name.len() as u16);
        put16(&mut v, 0);
        v.extend_from_slice(&e.name);
        self.offset += v.len() as u64;
        self.entries.push(e);
        v
    }

    /// A file's local header; `size` is at most what will follow (whether
    /// ZIP64 is needed is decided by it).
    pub fn begin(&mut self, name: &str, dos: (u16, u16), size: u64) -> Vec<u8> {
        let big = self.all64 || size >= MAX32;
        let e = Entry { name: name.as_bytes().to_vec(), dos, crc: 0, size: 0, offset: self.offset, dir: false, big };
        let mut v = Vec::new();
        put32(&mut v, 0x0403_4b50);
        put16(&mut v, if big { 45 } else { 20 });
        put16(&mut v, 0x0808);
        put16(&mut v, 0);
        put16(&mut v, dos.0);
        put16(&mut v, dos.1);
        put32(&mut v, 0);
        let sizes = if big { u32::MAX } else { 0 };
        put32(&mut v, sizes);
        put32(&mut v, sizes);
        put16(&mut v, e.name.len() as u16);
        put16(&mut v, if big { 20 } else { 0 });
        v.extend_from_slice(&e.name);
        if big {
            put16(&mut v, 0x0001);
            put16(&mut v, 16);
            put64(&mut v, 0);
            put64(&mut v, 0);
        }
        self.offset += v.len() as u64;
        self.open = Some(e);
        v
    }

    /// The file's data went out: `size` bytes, this CRC. Its data descriptor.
    pub fn end(&mut self, crc: u32, size: u64) -> Vec<u8> {
        let mut e = self.open.take().expect("begin before end");
        self.offset += size;
        e.crc = crc;
        e.size = size;
        let mut v = Vec::new();
        put32(&mut v, 0x0807_4b50);
        put32(&mut v, crc);
        if e.big {
            put64(&mut v, size);
            put64(&mut v, size);
        } else {
            put32(&mut v, size as u32);
            put32(&mut v, size as u32);
        }
        self.offset += v.len() as u64;
        self.entries.push(e);
        v
    }

    /// The central directory and the end records.
    pub fn finish(&mut self) -> Vec<u8> {
        let start = self.offset;
        let mut v = Vec::new();
        for e in &self.entries {
            let sizes64 = e.big || e.size >= MAX32;
            let offset64 = self.all64 || e.offset >= MAX32;
            let mut extra = Vec::new();
            if sizes64 {
                put64(&mut extra, e.size);
                put64(&mut extra, e.size);
            }
            if offset64 {
                put64(&mut extra, e.offset);
            }
            let need = if sizes64 || offset64 { 45 } else { 20 };
            put32(&mut v, 0x0201_4b50);
            put16(&mut v, 45);
            put16(&mut v, need);
            put16(&mut v, if e.dir { 0x0800 } else { 0x0808 });
            put16(&mut v, 0);
            put16(&mut v, e.dos.0);
            put16(&mut v, e.dos.1);
            put32(&mut v, e.crc);
            let size = if sizes64 { u32::MAX } else { e.size as u32 };
            put32(&mut v, size);
            put32(&mut v, size);
            put16(&mut v, e.name.len() as u16);
            put16(&mut v, if extra.is_empty() { 0 } else { extra.len() as u16 + 4 });
            put16(&mut v, 0);
            put16(&mut v, 0);
            put16(&mut v, 0);
            // MS-DOS attributes: a folder's bit.
            put32(&mut v, if e.dir { 0x10 } else { 0 });
            put32(&mut v, if offset64 { u32::MAX } else { e.offset as u32 });
            v.extend_from_slice(&e.name);
            if !extra.is_empty() {
                put16(&mut v, 0x0001);
                put16(&mut v, extra.len() as u16);
                v.extend_from_slice(&extra);
            }
        }
        let size = v.len() as u64;
        let count = self.entries.len() as u64;
        let big = self.all64 || count >= 0xFFFF || size >= MAX32 || start >= MAX32;
        if big {
            let at = start + size;
            put32(&mut v, 0x0606_4b50);
            put64(&mut v, 44);
            put16(&mut v, 45);
            put16(&mut v, 45);
            put32(&mut v, 0);
            put32(&mut v, 0);
            put64(&mut v, count);
            put64(&mut v, count);
            put64(&mut v, size);
            put64(&mut v, start);
            put32(&mut v, 0x0706_4b50);
            put32(&mut v, 0);
            put64(&mut v, at);
            put32(&mut v, 1);
        }
        put32(&mut v, 0x0605_4b50);
        put16(&mut v, 0);
        put16(&mut v, 0);
        let n = if big { u16::MAX } else { count as u16 };
        put16(&mut v, n);
        put16(&mut v, n);
        put32(&mut v, if big { u32::MAX } else { size as u32 });
        put32(&mut v, if big { u32::MAX } else { start as u32 });
        put16(&mut v, 0);
        self.offset += v.len() as u64;
        v
    }
}

/// What a `Range` header asks of a file `len` bytes long.
#[derive(Debug, PartialEq, Eq)]
pub enum Span {
    /// No range, or one not understood (several, a wrong form): all of it.
    Whole,
    /// From the first byte to the last, both included.
    Part(u64, u64),
    /// Past the end: 416.
    Outside,
}

pub fn span(header: Option<&str>, len: u64) -> Span {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else { return Span::Whole };
    if spec.contains(',') {
        return Span::Whole;
    }
    let Some((a, b)) = spec.split_once('-') else { return Span::Whole };
    let (a, b) = (a.trim(), b.trim());
    let num = |s: &str| s.parse::<u64>().ok().filter(|_| s.bytes().all(|c| c.is_ascii_digit()));
    match (a.is_empty(), b.is_empty()) {
        // The last n bytes.
        (true, false) => match num(b) {
            Some(0) => Span::Outside,
            Some(_) if len == 0 => Span::Outside,
            Some(n) => Span::Part(len.saturating_sub(n), len - 1),
            None => Span::Whole,
        },
        (false, _) => {
            let Some(first) = num(a) else { return Span::Whole };
            let last = if b.is_empty() {
                len.saturating_sub(1)
            } else {
                match num(b) {
                    Some(l) if l >= first => l.min(len.saturating_sub(1)),
                    _ => return Span::Whole,
                }
            };
            if first >= len { Span::Outside } else { Span::Part(first, last) }
        }
        (true, true) => Span::Whole,
    }
}

/// `Content-Disposition` for a download named `name`: a plain-ASCII name
/// for an old browser, the real one in UTF-8 (`filename*`). Nothing of the
/// name can end the header line.
pub fn disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| if (c.is_ascii_graphic() || c == ' ') && c != '"' && c != '\\' { c } else { '_' })
        .collect();
    let utf8: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{utf8}")
}

/// What `web-share-open` answers: what to send.
#[derive(Debug, serde::Deserialize)]
struct Opened {
    path: PathBuf,
    dir: bool,
    name: String,
    /// It ends after one whole download or one view.
    #[serde(default)]
    once: bool,
    /// When it ends (Unix ms), if it does.
    #[serde(default)]
    until: Option<u64>,
}

/// The largest picture a link for once shows (inline, in the page itself:
/// the page is all of what one view gets).
const ONCE_PICTURE_MOST: u64 = 10 * 1024 * 1024;
/// The most entries a folder's page lists.
const FOLDER_MOST: usize = 2000;

/// What a request to a share's link asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Want {
    /// The page: the file shown, a download button (a browser's request).
    Page,
    /// The file or folder as a download (`?dl=1`, or a program: `curl`).
    Download,
    /// The file itself, shown inline, for the page's picture or frame
    /// (`?raw=1`).
    Raw,
}

/// What a request asks for: `?dl=1` a download, `?raw=1` the file inline;
/// otherwise a browser (its `Accept` names HTML) gets the page and any other
/// client (`curl`, `wget`, a script) the download, as before the page was.
fn want(req: &crate::web::Request) -> Want {
    let has = |k: &str| req.query.iter().any(|(n, _)| n == k);
    let browser = req.headers.iter().any(|(n, v)| n == "accept" && v.contains("text/html"));
    match () {
        _ if has("dl") => Want::Download,
        _ if has("raw") => Want::Raw,
        _ if browser => Want::Page,
        _ => Want::Download,
    }
}

/// `rel` (`a/b.txt`) under the shared folder `dir`: each part a plain name,
/// and no link on the way (a folder's zip leaves links out too); none else.
pub fn inside(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut p = dir.to_path_buf();
    for part in rel.split('/') {
        let plain = !part.is_empty()
            && part != "."
            && part != ".."
            && !part.contains(['\\', ':', '\0'])
            && !part.chars().any(char::is_control);
        if !plain {
            return None;
        }
        p.push(part);
        if std::fs::symlink_metadata(&p).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    Some(p)
}

/// `s` for a query value: everything but letters, digits and `-._~/`
/// written `%XX`.
fn query_value(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

async fn head(
    stream: &mut impl crate::web::Conn,
    status: u16,
    headers: &[(&str, String)],
    policy: Option<&str>,
) -> Result<()> {
    let reason = match status {
        200 => "OK",
        206 => "Partial Content",
        404 => "Not Found",
        405 => "Method Not Allowed",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        _ => "Error",
    };
    let mut h = format!(
        "HTTP/1.1 {status} {reason}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
         Referrer-Policy: no-referrer\r\nConnection: close\r\n"
    );
    if let Some(p) = policy {
        h.push_str(&format!("Content-Security-Policy: {p}\r\n"));
    }
    for (k, v) in headers {
        h.push_str(&format!("{k}: {v}\r\n"));
    }
    h.push_str("\r\n");
    stream.write_all(h.as_bytes()).await?;
    Ok(())
}

async fn plain(stream: &mut impl crate::web::Conn, status: u16, text: &str, head_only: bool) -> Result<()> {
    let headers =
        [("Content-Type", "text/plain; charset=utf-8".to_string()), ("Content-Length", text.len().to_string())];
    head(stream, status, &headers, Some("sandbox")).await?;
    if !head_only {
        stream.write_all(text.as_bytes()).await?;
    }
    stream.shutdown().await.ok();
    Ok(())
}

/// A page of HTML from `share_page`, under its policy.
async fn html(stream: &mut impl crate::web::Conn, status: u16, page: &str, head_only: bool) -> Result<()> {
    let headers =
        [("Content-Type", "text/html; charset=utf-8".to_string()), ("Content-Length", page.len().to_string())];
    head(stream, status, &headers, Some(crate::share_page::POLICY)).await?;
    if !head_only {
        stream.write_all(page.as_bytes()).await?;
    }
    stream.shutdown().await.ok();
    Ok(())
}

/// A link that shares nothing now: a page saying so to a browser (ended, or
/// never was; else its file is away and it comes back with it), the text to
/// anything else.
async fn ended(stream: &mut impl crate::web::Conn, want: Want, why: &str, head_only: bool) -> Result<()> {
    if want == Want::Page {
        let page = if why == ENDED { crate::share_page::ended_page(why) } else { crate::share_page::away_page(why) };
        return html(stream, 404, &page, head_only).await;
    }
    plain(stream, 404, why, head_only).await
}

/// `GET` or `HEAD /s/<token>`: a browser gets a page showing what it shares
/// (docs/design/share-preview.md); `?dl=1`, or any other client, the
/// download (a file as it is, a range of it for a download carried on; a
/// folder as a zip written while it is read); `?raw=1` the file inline for
/// the page. `?f=a/b` is a file or folder in a shared folder. The server is
/// told when all of a download went (`web-share-sent`), and a view
/// (`web-share-open … view`); a link for once ends on either.
pub async fn serve(
    stream: &mut impl crate::web::Conn,
    req: &crate::web::Request,
    peer: IpAddr,
    socket: &str,
) -> Result<()> {
    let head_only = req.method == "HEAD";
    if req.method != "GET" && !head_only {
        return plain(stream, 405, "GET", false).await;
    }
    let want = want(req);
    let token = req.path.strip_prefix("/s/").unwrap_or("");
    if !valid_token(token) {
        return ended(stream, want, ENDED, head_only).await;
    }
    let q = |k: &str| req.query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    let once_view = q("view") == Some("1");
    // How the server notes it: a download, a view, or nothing (the page's
    // picture or frame, a link for once not opened yet).
    let mode = match want {
        Want::Download => "download",
        Want::Page if !once_view => "view",
        _ => "quiet",
    };
    let peer = peer.to_string();
    let opened = match crate::client::query(socket, &["web-share-open", token, &peer, mode]).await {
        Ok((0, out, _)) => serde_json::from_str::<Opened>(&out).map_err(|e| e.to_string()),
        Ok((_, _, err)) => Err(err.trim().to_string()),
        Err(e) => Err(e.to_string()),
    };
    let o = match opened {
        Ok(o) => o,
        Err(why) => return ended(stream, want, if why.is_empty() { ENDED } else { &why }, head_only).await,
    };
    // A file or folder in a shared folder.
    let f = q("f").filter(|_| o.dir);
    let (path, name) = match f {
        Some(rel) => match inside(&o.path, rel) {
            Some(p) => {
                let name = rel.rsplit('/').next().unwrap_or(rel).to_string();
                (p, name)
            }
            None => {
                let why = "no such file in what this link shares";
                if want == Want::Page {
                    return html(stream, 404, &crate::share_page::missing_page(why), head_only).await;
                }
                return plain(stream, 404, why, head_only).await;
            }
        },
        None => (o.path.clone(), o.name.clone()),
    };
    let is_dir = path.is_dir();
    match want {
        Want::Download => {
            let sent = if is_dir {
                send_folder(stream, &path, &name, head_only).await?
            } else {
                send_file(stream, &path, &name, req.range.as_deref(), head_only, Disposition::Attachment).await?
            };
            if let Some(mut note) = sent {
                if let Some(rel) = f {
                    note = if note.is_empty() { rel.to_string() } else { format!("{rel}: {note}") };
                }
                let _ = crate::client::query(socket, &["web-share-sent", token, &peer, &note]).await;
            }
            Ok(())
        }
        // A link for once has no picture or frame of its own: its one view
        // is the page, whole.
        Want::Raw if o.once => ended(stream, want, "a link for once is shown on its page only", head_only).await,
        Want::Raw if is_dir => plain(stream, 415, "a folder: open its page", head_only).await,
        Want::Raw => send_raw(stream, &path, &name, req.range.as_deref(), head_only).await,
        Want::Page => {
            let page = page_for(&o, &path, &name, is_dir, f, q("view"), once_view).await;
            html(stream, 200, &page, head_only).await?;
            if o.once && once_view && !head_only {
                let _ = crate::client::query(socket, &["web-share-sent", token, &peer, "viewed"]).await;
            }
            Ok(())
        }
    }
}

/// How long until `until` (Unix ms), as the page's `… left`.
fn left_text(until: Option<u64>) -> String {
    let Some(u) = until else { return String::new() };
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let secs = u.saturating_sub(now) / 1000;
    let text = match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        3600..172_800 => format!("{} h", secs / 3600),
        _ => format!("{} d", secs / 86_400),
    };
    format!("{text} left")
}

/// The page for what `path` is (a file, or a folder of a shared folder).
async fn page_for(
    o: &Opened,
    path: &Path,
    name: &str,
    is_dir: bool,
    f: Option<&str>,
    view: Option<&str>,
    once_view: bool,
) -> String {
    use crate::share_page::{Meta, Preview, page};
    use crate::web::preview::{Kind, TEXT_MOST, kind};
    let at = |extra: &str| {
        let mut parts: Vec<String> = Vec::new();
        if let Some(rel) = f {
            parts.push(format!("f={}", query_value(rel)));
        }
        if !extra.is_empty() {
            parts.push(extra.to_string());
        }
        format!("?{}", parts.join("&"))
    };
    let mut meta = Meta {
        name: name.to_string(),
        kind: String::new(),
        size: String::new(),
        left: left_text(o.until),
        once: o.once,
        download: at("dl=1"),
        tabs: Vec::new(),
        banner: None,
    };
    if is_dir {
        meta.kind = "Folder".into();
        let mut entries: Vec<crate::share_page::Entry> = Vec::new();
        if let Ok(mut rd) = tokio::fs::read_dir(path).await {
            while let Ok(Some(e)) = rd.next_entry().await {
                let Ok(ft) = e.file_type().await else { continue };
                if ft.is_symlink() {
                    continue;
                }
                let entry_name = e.file_name().to_string_lossy().into_owned();
                let rel = match f {
                    Some(base) => format!("{base}/{entry_name}"),
                    None => entry_name.clone(),
                };
                let size = if ft.is_dir() { 0 } else { e.metadata().await.map(|m| m.len()).unwrap_or(0) };
                entries.push(crate::share_page::Entry {
                    name: entry_name,
                    dir: ft.is_dir(),
                    size,
                    href: format!("?f={}", query_value(&rel)),
                });
            }
        }
        entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        entries.truncate(FOLDER_MOST);
        meta.size = format!("{} item{}", entries.len(), if entries.len() == 1 { "" } else { "s" });
        // A folder on a link for once: its download only (a view would
        // show its names and end it).
        let preview =
            if o.once { Preview::Once { view: at("view=1"), can_view: false } } else { Preview::Folder { entries } };
        return page(&meta, &preview);
    }
    let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
    meta.size = crate::share_page::size_text(size);
    let mut head = Vec::new();
    if let Ok(file) = tokio::fs::File::open(path).await {
        let _ = file.take(TEXT_MOST as u64).read_to_end(&mut head).await;
    }
    let whole = head.len() as u64 >= size;
    let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let found = kind(&head, whole);
    let (is_md, is_html) = (matches!(ext.as_str(), "md" | "markdown"), matches!(ext.as_str(), "html" | "htm"));
    meta.kind = match found {
        Some(Kind::Text) if is_md => "Markdown".into(),
        Some(Kind::Text) if is_html => "HTML page".into(),
        Some(Kind::Text) => "Text".into(),
        Some(Kind::Picture(mime)) => format!("{} picture", mime.trim_start_matches("image/").to_uppercase()),
        Some(Kind::Pdf) => "PDF".into(),
        Some(Kind::Audio(mime) | Kind::Video(mime)) => crate::share_page::media_label(mime).into(),
        None => "File".into(),
    };
    let text = || {
        let ok = match std::str::from_utf8(&head) {
            Ok(_) => head.len(),
            Err(e) => e.valid_up_to(),
        };
        String::from_utf8_lossy(&head[..ok]).into_owned()
    };
    let cut = (!whole).then_some(size);
    let source = view == Some("source");
    // An HTML page laid out as wide as the room itself (`?view=full`), not
    // laid out for a computer and made smaller to fit.
    let full = view == Some("full");
    let raw = at("raw=1");
    if o.once && !once_view {
        let can_view = match found {
            Some(Kind::Text) => true,
            Some(Kind::Picture(_)) => size <= ONCE_PICTURE_MOST,
            _ => false,
        };
        return page(&meta, &Preview::Once { view: at("view=1"), can_view });
    }
    let preview = match found {
        Some(Kind::Text) if size == 0 => Preview::None { why: "This file is empty.".into() },
        Some(Kind::Text) if (is_md || is_html) && !o.once => {
            let shown: Vec<(String, String, bool)> = if is_md {
                vec![("Rendered".into(), at(""), !source)]
            } else {
                vec![("Fit".into(), at(""), !source && !full), ("100%".into(), at("view=full"), !source && full)]
            };
            meta.tabs = shown.into_iter().chain([("Source".into(), at("view=source"), source)]).collect();
            match () {
                _ if source => Preview::Text { text: text(), cut },
                _ if is_md => Preview::Markdown { html: crate::share_page::markdown(&text()), cut },
                _ => {
                    meta.banner = Some(
                        "Shown in a sandbox: its scripts run on their own, away from this site; \
                         what it links to (styles, pictures) is not loaded."
                            .into(),
                    );
                    Preview::Html { src: raw, fit: !full }
                }
            }
        }
        // A link for once: Markdown rendered, any other text (HTML too) as
        // it is, in the page itself.
        Some(Kind::Text) if is_md => Preview::Markdown { html: crate::share_page::markdown(&text()), cut },
        Some(Kind::Text) => Preview::Text { text: text(), cut },
        Some(Kind::Picture(mime)) if o.once => {
            let mut all = Vec::new();
            if size <= ONCE_PICTURE_MOST
                && let Ok(mut file) = tokio::fs::File::open(path).await
            {
                let _ = file.read_to_end(&mut all).await;
            }
            if all.is_empty() {
                Preview::None { why: "Too large to show on a link for once: download it.".into() }
            } else {
                Preview::Picture { src: format!("data:{mime};base64,{}", crate::link::b64_std(&all)) }
            }
        }
        Some(Kind::Picture(_)) => Preview::Picture { src: raw },
        Some(Kind::Pdf) if !o.once => Preview::Pdf { src: raw },
        // Played by the browser's own player, which asks for parts of it as
        // it goes (a range each): not on a link for once, which one asking ends.
        Some(Kind::Audio(_)) if !o.once => Preview::Audio { src: raw },
        Some(Kind::Video(_)) if !o.once => Preview::Video { src: raw },
        Some(Kind::Audio(_) | Kind::Video(_)) => {
            Preview::None { why: "Played only on a link that is not for once: download it to play it.".into() }
        }
        _ => Preview::None { why: "No preview for this kind of file. Download it to open it.".into() },
    };
    page(&meta, &preview)
}

/// How a file is sent: to be saved, or shown where it is opened.
#[derive(Clone, Copy, PartialEq)]
enum Disposition {
    Attachment,
    Inline,
}

/// The file itself for the page to show (`?raw=1`), by what its first bytes
/// say it is: a picture, a sound, a video or a PDF as it is (a range of it
/// when asked, as a player seeks), an `.html` page under a sandbox
/// that is not this site (`share_page::HTML_POLICY`), other text as text;
/// nothing else.
async fn send_raw(
    stream: &mut impl crate::web::Conn,
    path: &Path,
    name: &str,
    range: Option<&str>,
    head_only: bool,
) -> Result<()> {
    use crate::web::preview::{Kind, kind};
    let mut head = vec![0u8; 8 * 1024];
    let n = match tokio::fs::File::open(path).await {
        Ok(mut f) => f.read(&mut head).await.unwrap_or(0),
        Err(e) => return plain(stream, 404, &format!("{ENDED}: {e}"), head_only).await,
    };
    head.truncate(n);
    let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
    let ext = Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let (mime, policy): (&str, Option<&str>) = match kind(&head, n as u64 >= size) {
        Some(Kind::Picture(m) | Kind::Audio(m) | Kind::Video(m)) => (m, Some("sandbox; default-src 'none'")),
        // A PDF opens in the browser's own viewer, which a sandbox stops.
        Some(Kind::Pdf) => ("application/pdf", Some("default-src 'none'; object-src 'self'")),
        Some(Kind::Text) if matches!(ext.as_str(), "html" | "htm") => {
            ("text/html; charset=utf-8", Some(crate::share_page::HTML_POLICY))
        }
        Some(Kind::Text) => ("text/plain; charset=utf-8", Some("sandbox; default-src 'none'")),
        None => return plain(stream, 415, "no preview for this kind of file", head_only).await,
    };
    send_typed(stream, path, name, range, head_only, Disposition::Inline, mime, policy).await.map(|_| ())
}

/// A file, or the range of it asked for, as a download. Some(note) when the
/// end of the file went out.
async fn send_file(
    stream: &mut impl crate::web::Conn,
    path: &Path,
    name: &str,
    range: Option<&str>,
    head_only: bool,
    how: Disposition,
) -> Result<Option<String>> {
    send_typed(stream, path, name, range, head_only, how, "application/octet-stream", Some("sandbox")).await
}

#[allow(clippy::too_many_arguments)]
async fn send_typed(
    stream: &mut impl crate::web::Conn,
    path: &Path,
    name: &str,
    range: Option<&str>,
    head_only: bool,
    how: Disposition,
    mime: &str,
    policy: Option<&str>,
) -> Result<Option<String>> {
    let mut f = match tokio::fs::File::open(path).await {
        Ok(f) => f,
        Err(e) => return plain(stream, 404, &format!("{ENDED}: {e}"), head_only).await.map(|_| None),
    };
    let len = f.metadata().await?.len();
    let (status, first, count) = match span(range, len) {
        Span::Whole => (200, 0, len),
        Span::Part(a, b) => (206, a, b - a + 1),
        Span::Outside => {
            head(stream, 416, &[("Content-Range", format!("bytes */{len}")), ("Content-Length", "0".into())], policy)
                .await?;
            stream.shutdown().await.ok();
            return Ok(None);
        }
    };
    let disposition = match how {
        Disposition::Attachment => disposition(name),
        Disposition::Inline => disposition(name).replacen("attachment", "inline", 1),
    };
    let mut headers = vec![
        ("Content-Type", mime.to_string()),
        ("Content-Disposition", disposition),
        ("Content-Length", count.to_string()),
        ("Accept-Ranges", "bytes".to_string()),
    ];
    if status == 206 {
        headers.push(("Content-Range", format!("bytes {first}-{}/{len}", first + count - 1)));
    }
    head(stream, status, &headers, policy).await?;
    if head_only {
        stream.shutdown().await.ok();
        return Ok(None);
    }
    f.seek(std::io::SeekFrom::Start(first)).await?;
    let mut left = count;
    let mut buf = vec![0u8; CHUNK];
    while left > 0 {
        let n = f.read(&mut buf[..CHUNK.min(left as usize)]).await?;
        if n == 0 {
            break; // shorter now than it was a moment ago
        }
        stream.write_all(&buf[..n]).await?;
        left -= n as u64;
    }
    stream.shutdown().await.ok();
    Ok((left == 0 && first + count == len).then(String::new))
}

/// A folder as a zip. Some(note) once all of it went: how many files, and
/// what was left out.
async fn send_folder(
    stream: &mut impl crate::web::Conn,
    path: &Path,
    name: &str,
    head_only: bool,
) -> Result<Option<String>> {
    let zip_name = format!("{name}.zip");
    let headers =
        [("Content-Type", "application/octet-stream".to_string()), ("Content-Disposition", disposition(&zip_name))];
    head(stream, 200, &headers, Some("sandbox")).await?;
    if head_only {
        stream.shutdown().await.ok();
        return Ok(None);
    }
    let mut out = tokio::io::BufWriter::with_capacity(CHUNK, &mut *stream);
    let (files, left_out) = write_zip(&mut out, path, name, false).await?;
    out.flush().await?;
    drop(out);
    stream.shutdown().await.ok();
    let mut note = format!("{files} file(s)");
    if left_out > 0 {
        note.push_str(&format!(", {left_out} left out or cut short (links, or not readable)"));
    }
    Ok(Some(note))
}

/// `dir` as a zip whose paths start with `root/`, onto `out`: the files
/// found, and what was left out or cut short (links, what could not be
/// read, all or part of the way). Each
/// folder's entries in name order; a file is read up to the size it had
/// when its folder was listed.
pub async fn write_zip<W: AsyncWrite + Unpin>(out: &mut W, dir: &Path, root: &str, all64: bool) -> Result<(u64, u64)> {
    let mut zip = Zip::new(all64);
    let (mut files, mut left_out) = (0u64, 0u64);
    let when = |m: &std::fs::Metadata| dos_time(m.modified().unwrap_or(SystemTime::UNIX_EPOCH));
    let top = tokio::fs::metadata(dir).await?;
    out.write_all(&zip.folder(&format!("{root}/"), when(&top))).await?;
    let mut todo = vec![(dir.to_path_buf(), format!("{root}/"))];
    let mut buf = vec![0u8; CHUNK];
    while let Some((at, name)) = todo.pop() {
        let Ok(mut list) = tokio::fs::read_dir(&at).await else {
            left_out += 1;
            continue;
        };
        let mut here = Vec::new();
        while let Ok(Some(e)) = list.next_entry().await {
            here.push(e);
        }
        here.sort_by_key(|e| e.file_name());
        let mut folders = Vec::new();
        for e in here {
            let Ok(kind) = e.file_type().await else {
                left_out += 1;
                continue;
            };
            let entry = format!("{name}{}", e.file_name().to_string_lossy());
            // A link (a Windows junction too) is a kind of its own here, not
            // followed: neither a folder nor a file, so left out below.
            // Its size and time from the thing itself, not from the folder's
            // list: Windows keeps a copy of them in the list and brings it up
            // to date later, so a file just written read short and its time
            // came out otherwise the next time (2026-11-22).
            if kind.is_dir() {
                let Ok(m) = tokio::fs::metadata(e.path()).await else {
                    left_out += 1;
                    continue;
                };
                out.write_all(&zip.folder(&format!("{entry}/"), when(&m))).await?;
                folders.push((e.path(), format!("{entry}/")));
            } else if kind.is_file() {
                let Ok(f) = tokio::fs::File::open(e.path()).await else {
                    left_out += 1;
                    continue;
                };
                let Ok(m) = f.metadata().await else {
                    left_out += 1;
                    continue;
                };
                let size = m.len();
                out.write_all(&zip.begin(&entry, when(&m), size)).await?;
                let (mut crc, mut sent) = (Crc::default(), 0u64);
                let mut f = f.take(size);
                loop {
                    // Not readable part of the way (a region another
                    // program locked): the entry ends where the reading did.
                    let n = match f.read(&mut buf).await {
                        Ok(n) => n,
                        Err(_) => {
                            left_out += 1;
                            0
                        }
                    };
                    if n == 0 {
                        break;
                    }
                    crc.update(&buf[..n]);
                    out.write_all(&buf[..n]).await?;
                    sent += n as u64;
                }
                out.write_all(&zip.end(crc.value(), sent)).await?;
                files += 1;
            } else {
                left_out += 1;
            }
        }
        // Depth first, in name order.
        todo.extend(folders.into_iter().rev());
    }
    out.write_all(&zip.finish()).await?;
    Ok((files, left_out))
}

#[cfg(test)]
mod tests;
