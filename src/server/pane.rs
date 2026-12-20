//! A pane: a ConPTY-backed process plus an in-memory terminal (vt100).

use super::layout::PaneId;
use anyhow::{Context, Result};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::mpsc::Sender;

/// Events a pane reports back to the server loop. The generation tells a
/// respawned pane's output and exit apart from its predecessor's, whose
/// threads may still be finishing.
pub enum PaneEvent {
    Output(PaneId, u32, Vec<u8>),
    Exit(PaneId, u32, u32),
    /// What a `pipe-pane -I` command printed: input for the pane.
    Input(PaneId, Vec<u8>),
}

/// What the printer of a resumed pane's saved output (`keepane __replay`)
/// writes after the text: a private OSC that ConPTY passes through and the
/// screen model turns into `replay_done`, the cue to start the pane's own
/// program in that console while the printer still holds it open.
pub const REPLAY_MARKER: &str = "\x1b]7777;keepane-replayed\x1b\\";

/// The generation tag of the printer's exit event, which is never the
/// pane's own: its exit is not the pane's program exiting.
pub const HELPER_GEN: u32 = u32::MAX;

/// A message typed into an agent, its Enter waited on: when it was typed;
/// when the Enter went, and how many times the pane had printed then;
/// whether it went a second time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Enter {
    pub typed: std::time::Instant,
    pub sent: Option<(std::time::Instant, u64)>,
    pub again: bool,
}

/// Whether keys going in hold an Enter that sends what was typed: one
/// outside a bracketed paste (inside, it is a line break of the paste).
pub fn typed_enter(bytes: &[u8]) -> bool {
    const START: &[u8] = b"\x1b[200~";
    const END: &[u8] = b"\x1b[201~";
    let (mut i, mut pasting) = (0, false);
    while i < bytes.len() {
        if bytes[i..].starts_with(START) {
            (pasting, i) = (true, i + START.len());
        } else if bytes[i..].starts_with(END) {
            (pasting, i) = (false, i + END.len());
        } else {
            if bytes[i] == b'\r' && !pasting {
                return true;
            }
            i += 1;
        }
    }
    false
}

/// What to do about an `Enter` now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EnterNext {
    Press,
    Wait(std::time::Duration),
    /// The pane answered it: done.
    Taken,
    /// Pressed twice and never answered: left to the person.
    GiveUp,
}

impl Enter {
    /// How long after the paste the Enter comes at the soonest (Codex let
    /// one through 100 ms after and dropped one 30 ms after), how long the
    /// pane must have been quiet by then, and the latest it comes however
    /// busy the pane is.
    pub const AFTER: std::time::Duration = std::time::Duration::from_millis(300);
    pub const QUIET: std::time::Duration = std::time::Duration::from_millis(150);
    pub const LATEST: std::time::Duration = std::time::Duration::from_secs(2);
    /// How long the pane has to answer an Enter (anything at all printed):
    /// when it prints nothing, its screen did not change, so nothing (a
    /// question, a choice) came up that a second Enter could answer.
    pub const ANSWER: std::time::Duration = std::time::Duration::from_millis(2500);
    /// How often the pane is looked at for that answer meanwhile.
    pub const LOOK: std::time::Duration = std::time::Duration::from_millis(200);

    pub fn next(&self, now: std::time::Instant, last_output: std::time::Instant, output_count: u64) -> EnterNext {
        match self.sent {
            None => {
                let since = now.saturating_duration_since(self.typed);
                let quiet = now.saturating_duration_since(last_output);
                if since >= Self::LATEST || (since >= Self::AFTER && quiet >= Self::QUIET) {
                    EnterNext::Press
                } else {
                    let wait = Self::AFTER.saturating_sub(since).max(Self::QUIET.saturating_sub(quiet));
                    EnterNext::Wait(wait.min(Self::LATEST - since))
                }
            }
            Some((_, count)) if output_count != count => EnterNext::Taken,
            Some((at, _)) if now.saturating_duration_since(at) < Self::ANSWER => {
                EnterNext::Wait(Self::LOOK.min(Self::ANSWER - now.saturating_duration_since(at)))
            }
            Some(_) if !self.again => EnterNext::Press,
            Some(_) => EnterNext::GiveUp,
        }
    }
}

/// A pane of another machine kept here (`Pane::remote`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemotePane {
    /// Its id there.
    pub id: u32,
    /// The bytes of its output its model here has been fed: where the next
    /// output starts.
    pub at: u64,
}

/// What a pane of another machine is as that machine says it (its shape,
/// `link_proto::PaneShape`): shown here (`list-panes`, the board, `C-b v`)
/// in place of this machine's own, which a copy keeps empty (a work mode
/// here would have messages delivered into it from here). None: a keepane
/// before 1.7.0 does not say it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct There {
    pub mode: String,
    pub index: Option<u32>,
    pub inbox: Option<u32>,
    pub idle: Option<bool>,
    pub state: Option<String>,
    pub message: Option<u64>,
    pub status: Option<String>,
    pub unheard: Option<bool>,
    /// Its agent's figures there (`#{agent_cost}`, `#{agent_context}`…).
    pub agent: Option<crate::link_proto::AgentShape>,
}

/// vt100 callbacks: collects terminal replies ConPTY expects from a real
/// terminal, the window title and bells.
#[derive(Default)]
pub struct Callbacks {
    pub responses: Vec<u8>,
    pub title: Option<String>,
    pub bell: bool,
    /// Working directory the shell announced (OSC 7 / OSC 9;9), as a Windows path.
    pub cwd: Option<String>,
    /// The `REPLAY_MARKER` arrived: a resumed pane's saved output is all in.
    pub replayed: bool,
    /// What the shell said about its prompts and commands, in order.
    pub marks: Vec<MarkEvent>,
    /// keepane's own prompt hook said the shell is at its prompt (`OSC
    /// 7777;keepane-prompt`): the one signal a `shell` pane trusts. With the
    /// language that shell takes commands in.
    pub prompted: Option<super::actor::Syntax>,
    /// The colours a program that asks is told (OSC 10, 11, 4).
    pub colours: QueryColours,
}

/// The pane's colours as a program asking the terminal hears them (OSC 10
/// the text, 11 the background, 4;n the palette's first 16): the theme's,
/// when it draws the panes (`window-style`, `pane-colours`), since the
/// terminal under keepane may be dark while the panes are light paper.
/// None for a colour left to the terminal: no answer, as before (the
/// program takes its own default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryColours {
    pub fg: Option<(u8, u8, u8)>,
    pub bg: Option<(u8, u8, u8)>,
    pub palette: [Option<(u8, u8, u8)>; 16],
}

impl QueryColours {
    /// `OSC n;rgb:rrrr/gggg/bbbb ST`, as xterm answers.
    fn answer(out: &mut Vec<u8>, what: &str, (r, g, b): (u8, u8, u8)) {
        let w = |v: u8| u16::from(v) * 0x101;
        out.extend_from_slice(format!("\x1b]{what};rgb:{:04x}/{:04x}/{:04x}\x1b\\", w(r), w(g), w(b)).as_bytes());
    }

    /// The answers to an OSC 10 / 11 / 4 query in `params`, if it is one:
    /// `10;?`, `11;?`, xterm's run `10;?;?` (10 then 11), `4;n;?` (more
    /// pairs after it too). A colour not known is not answered.
    fn answers(&self, params: &[&[u8]], out: &mut Vec<u8>) {
        let num = |p: &[u8]| std::str::from_utf8(p).ok()?.parse::<usize>().ok();
        match params {
            [first, rest @ ..] if matches!(*first, b"10" | b"11") => {
                let start = if *first == b"10" { 10 } else { 11 };
                for (i, q) in rest.iter().enumerate() {
                    let colour = match (start + i, *q) {
                        (10, b"?") => self.fg,
                        (11, b"?") => self.bg,
                        _ => None,
                    };
                    if let Some(c) = colour {
                        Self::answer(out, &(start + i).to_string(), c);
                    }
                }
            }
            [b"4", pairs @ ..] => {
                for pair in pairs.chunks(2) {
                    if let [n, b"?"] = pair
                        && let Some(n) = num(n)
                        && let Some(Some(c)) = self.palette.get(n)
                    {
                        Self::answer(out, &format!("4;{n}"), *c);
                    }
                }
            }
            _ => {}
        }
    }
}

/// A shell's word about its prompt and its commands: FTCS (OSC 133, and
/// VS Code's OSC 633, which reads the same) from bash, zsh, fish and
/// profiles that print it, stamped on arrival; and the PowerShell prompt
/// hook's own report, whose times come from the shell's history.
#[derive(Clone, Debug, PartialEq)]
pub enum MarkEvent {
    /// A prompt is on the line `line` (`scrolled_total() + row`), what is
    /// typed at it starting in column `col`. `starts`: where it starts (OSC
    /// 133;A, before it is drawn), not where it ends (133;B): a prompt can
    /// take more than one line.
    Prompt { line: u64, col: u16, starts: bool },
    /// The command typed at it started.
    Start(chrono::DateTime<chrono::Local>),
    /// It finished, with this exit code when the shell gave one.
    End(chrono::DateTime<chrono::Local>, Option<i32>),
    /// PowerShell: the last command ran from `start` to `end`, and did or
    /// did not succeed.
    Ran { start: chrono::DateTime<chrono::Local>, end: chrono::DateTime<chrono::Local>, ok: bool },
}

/// A command that ended: what was typed (the prompt left out), how long it
/// ran, whether it failed, and its exit code when the shell gave the code
/// itself (PowerShell says only whether it failed).
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub command: String,
    pub secs: u64,
    pub failed: bool,
    pub exit: Option<i32>,
    /// What the shell said of how it ended: its code, 0 or 1 from
    /// PowerShell's word, none when it said nothing (`OSC 133;D` alone).
    pub code: Option<i32>,
    /// How long it ran, in milliseconds.
    pub ms: u64,
}

/// Each screen column of a row's text (as `Pane::line_text` gives it), as
/// the range of characters drawn there: a wide character (Chinese, two
/// columns) in both its columns, a zero-width one (a combining accent) with
/// the column before it. Copy mode's cursor counts columns and a row's
/// text counts characters: this is where the two meet.
pub fn column_spans(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut spans: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, ch) in text.chars().enumerate() {
        match unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0) {
            0 => match spans.last().map(|s| s.start) {
                // Every column of the character before takes it too.
                Some(start) => {
                    for s in spans.iter_mut().rev().take_while(|s| s.start == start) {
                        s.end = i + 1;
                    }
                }
                None => spans.push(i..i + 1),
            },
            w => spans.extend(std::iter::repeat_n(i..i + 1, w)),
        }
    }
    spans
}

/// What was typed at a prompt: the line from column `col` on, a cell a
/// column (a wide character takes two), blanks trimmed; nothing when the
/// line ends before that column (the prompt and nothing after it).
pub fn command_of(line: &str, col: u16) -> String {
    let mut width = 0;
    for (i, c) in line.char_indices() {
        if width >= usize::from(col) {
            return line[i..].trim().to_string();
        }
        width += unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
    }
    String::new()
}

/// Whether a row reading `text` goes on in the next: the terminal wrapped
/// it, and it does not end in a blank (ConPTY pads a line to the width and
/// so marks it wrapped). The one rule for a line over several rows.
pub fn continues(text: &str, wrapped: bool) -> bool {
    wrapped && !text.ends_with(' ')
}

/// The prompt on a line: the part before column `col`, blanks trimmed.
pub fn prompt_of(line: &str, col: u16) -> String {
    let mut width = 0;
    let end = line
        .char_indices()
        .find(|(_, c)| {
            let fits = width < usize::from(col);
            width += unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
            !fits
        })
        .map_or(line.len(), |(i, _)| i);
    line[..end].trim().to_string()
}

/// One command a shell ran, pinned to the line it was typed on.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The prompt's line, as `scrolled_total() + row`: it keeps naming the
    /// same line however far it scrolls. The prompt's last line, where the
    /// command is typed.
    pub line: u64,
    /// The prompt's first line: `line`, or above it for a prompt of more
    /// than one line (a long path, two lines of its own). What the command
    /// before it printed ends above this.
    pub top: u64,
    /// The prompt's start was told and its end not yet: `top` stays.
    pub drawing: bool,
    /// The column its command starts in: where the prompt ends.
    pub col: u16,
    /// When Enter first went into the pane at this prompt: the command's
    /// start for a shell that does not say it (bash before 4.4, macOS's
    /// own, has no `PS0`). For `done-events` only; the stamps want the
    /// shell's word.
    pub entered: Option<chrono::DateTime<chrono::Local>>,
    pub start: Option<chrono::DateTime<chrono::Local>>,
    pub end: Option<chrono::DateTime<chrono::Local>>,
    /// The exit code, when the shell said; PowerShell says only whether it
    /// failed (1) or not (0).
    pub exit: Option<i32>,
    /// What the line read when the command finished. A line that no longer
    /// reads so was cleared or written over, and the mark is no longer shown.
    /// Its first row only: the command may go on in rows below.
    pub text: String,
    /// What was typed, all of it (the rows it wrapped onto joined), taken
    /// when it finished: what is told of it and shown for it.
    pub command: String,
}

/// Whether a line reading `now` is still the line a mark saw as `then`:
/// the same text or, in a pane narrowed since, the part of it that fits in
/// `cols` columns (both without trailing blanks).
pub fn still_reads(now: &str, then: &str, cols: u16) -> bool {
    if now == then {
        return true;
    }
    let mut width = 0;
    let end = then
        .char_indices()
        .find(|(_, c)| {
            width += unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
            width > usize::from(cols)
        })
        .map_or(then.len(), |(i, _)| i);
    end < then.len() && !now.is_empty() && now == then[..end].trim_end()
}

/// A shell's word that a command started (OSC 133;C, 633;C).
const COMMAND_STARTS: [&[u8]; 2] = [b"\x1b]133;C", b"\x1b]633;C"];
/// A shell's word that one ended: OSC 133;D, 633;D, and the PowerShell
/// hook's report (`OSC 7777;keepane-cmd`).
const COMMAND_ENDS: [&[u8]; 3] = [b"\x1b]133;D", b"\x1b]633;D", b"\x1b]7777;keepane-cmd;"];

/// `bytes` cut right after each shell word that a command starts, so what
/// was typed is read off the screen as it was then (the program may take
/// the screen in the same read: `vim`); and right before each word that one
/// ended, so where its output ends is known (`Pane::output_end`). What the
/// end's word says is still read after the rest of the read: ConPTY may
/// blank a line and draw it again within one (measured: reading it right
/// after the PowerShell hook's report lost 2 commands in 10). A word cut
/// across two reads stays whole: the terminal model keeps its place between
/// them, it is just not cut there.
pub fn split_at_marks(bytes: &[u8]) -> Vec<&[u8]> {
    let at = |i: usize, words: &[&[u8]]| bytes[i] == 0x1b && words.iter().any(|w| bytes[i..].starts_with(w));
    let mut pieces = Vec::new();
    let (mut from, mut i) = (0, 0);
    while i < bytes.len() {
        if at(i, &COMMAND_ENDS) && i > from {
            pieces.push(&bytes[from..i]);
            from = i;
        } else if at(i, &COMMAND_STARTS) {
            // Its end: BEL, or ST (ESC \).
            let end = (i + 2..bytes.len()).find_map(|j| match bytes[j] {
                0x07 => Some(j + 1),
                0x1b if bytes.get(j + 1) == Some(&b'\\') => Some(j + 2),
                _ => None,
            });
            let Some(end) = end else { break };
            pieces.push(&bytes[from..end]);
            (from, i) = (end, end);
            continue;
        }
        i += 1;
    }
    if from < bytes.len() {
        pieces.push(&bytes[from..]);
    }
    pieces
}

/// Whether a piece (`split_at_marks`) starts with a shell's word that a
/// command ended.
fn starts_with_end(piece: &[u8]) -> bool {
    COMMAND_ENDS.iter().any(|w| piece.starts_with(w))
}

/// Log text a pane gathers before handing it to the writer.
const LOG_BATCH: usize = 32 * 1024;

/// Most lines of a running command's output held back for its times, and
/// for how long, before they go to the history log without them.
const HOLD_LINES: usize = 5000;
const HOLD_FOR: std::time::Duration = std::time::Duration::from_secs(600);

/// The line the history log puts before a command: when it started (with
/// the date when not today), how long it took, how it ended.
fn log_header(m: &Mark, end: chrono::DateTime<chrono::Local>, now: chrono::DateTime<chrono::Local>) -> String {
    let at = m.start.unwrap_or(end);
    let fmt = if at.date_naive() == now.date_naive() { "%H:%M:%S" } else { "%Y-%m-%d %H:%M:%S" };
    let mut h = format!("── {}", at.format(fmt));
    if let Some(start) = m.start {
        h.push_str(&format!(" · {}", crate::format::command_duration((end - start).num_milliseconds())));
    }
    match m.exit {
        Some(0) => h.push_str(" · ✓"),
        Some(code) => h.push_str(&format!(" · ✗ {code}")),
        None => {}
    }
    h.push_str(" ──\n");
    h
}

/// Most marks a pane keeps; older ones have long scrolled out of reach.
const MAX_MARKS: usize = 2000;

fn local_ms(ms: &[u8]) -> Option<chrono::DateTime<chrono::Local>> {
    use chrono::TimeZone;
    let ms: i64 = std::str::from_utf8(ms).ok()?.parse().ok()?;
    chrono::Local.timestamp_millis_opt(ms).single()
}

/// Turn a shell-announced directory (OSC 7 `file://host/path`, OSC 9;9
/// `path`) into a path usable as a process working directory here, or None.
pub fn path_from_announced(raw: &str) -> Option<String> {
    // Windows Terminal's own PowerShell snippet quotes the path
    // (`ESC]9;9;"C:\x"ESC\`); the quotes are not part of it.
    let mut s = raw.trim().trim_matches('"').trim().to_string();
    if let Some(rest) = s.strip_prefix("file://") {
        // file://host/C:/x or file:///C:/x
        let path = &rest[rest.find('/')?..];
        s = percent_decode(path);
    }
    native_path(s)
}

/// An absolute path that is a directory on this machine (a shell on another
/// one, over SSH, announces its own).
#[cfg(unix)]
fn native_path(s: String) -> Option<String> {
    (s.starts_with('/') && std::path::Path::new(&s).is_dir()).then_some(s)
}

/// `file:///C:/x`, `file://host/C:/x`, `C:\x`, `/mnt/c/x` (WSL) all become
/// `C:\x`; other Linux paths are not usable and yield None.
#[cfg(windows)]
fn native_path(mut s: String) -> Option<String> {
    // /C:/x  or  /c/x (some shells) -> C:/x
    if s.len() >= 3 && s.as_bytes()[0] == b'/' && s.as_bytes()[2] == b':' {
        s = s[1..].to_string();
    }
    if let Some(rest) = s.strip_prefix("/mnt/")
        && !rest.is_empty()
        && rest.as_bytes()[0].is_ascii_alphabetic()
        && (rest.len() == 1 || rest.as_bytes()[1] == b'/')
    {
        let drive = rest.as_bytes()[0].to_ascii_uppercase() as char;
        s = format!("{drive}:{}", &rest[1..]);
    }
    if s.len() >= 2 && s.as_bytes()[1] == b':' && s.as_bytes()[0].is_ascii_alphabetic() {
        let mut p = s.replace('/', "\\");
        if p.len() == 2 {
            p.push('\\');
        }
        return Some(p);
    }
    None
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl vt100::Callbacks for Callbacks {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.bell = true;
    }
    fn visual_bell(&mut self, _: &mut vt100::Screen) {
        self.bell = true;
    }
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = Some(String::from_utf8_lossy(title).into_owned());
    }
    fn set_window_icon_name(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        if self.title.is_none() {
            self.title = Some(String::from_utf8_lossy(title).into_owned());
        }
    }
    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        match (i1, c) {
            // DSR: cursor position report. ConPTY (with INHERIT_CURSOR) asks
            // for this at startup and waits for the answer.
            (None, 'n') if params.first().is_some_and(|p| p.first() == Some(&6)) => {
                let (row, col) = screen.cursor_position();
                self.responses.extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            (None, 'n') if params.first().is_some_and(|p| p.first() == Some(&5)) => {
                self.responses.extend_from_slice(b"\x1b[0n");
            }
            // Primary device attributes: claim a VT220-class terminal.
            (None, 'c') => self.responses.extend_from_slice(b"\x1b[?62;22c"),
            (Some(b'>'), 'c') => self.responses.extend_from_slice(b"\x1b[>0;10;1c"),
            _ => {}
        }
    }
    fn unhandled_osc(&mut self, screen: &mut vt100::Screen, params: &[&[u8]]) {
        // Asked its colours: the theme's (the panes' paper, not the
        // terminal's under keepane), so a program picks the right one of
        // its light and dark looks.
        self.colours.answers(params, &mut self.responses);
        // A full-screen program's screen is not the shell's: nothing there
        // is a prompt.
        let shell = !screen.alternate_screen();
        let now = chrono::Local::now;
        // OSC 7 ; file://host/path   (bash/zsh/fish shell integration)
        // OSC 9 ; 9 ; path           (ConEmu / Windows Terminal "current directory")
        let raw = match params {
            [b"7", p] => Some(*p),
            [b"9", b"9", p] => Some(*p),
            [b"7777", b"keepane-replayed"] => {
                self.replayed = true;
                None
            }
            // OSC 7777 ; keepane-cmd ; start ; end ; ok   (the PowerShell hook,
            // times in Unix milliseconds)
            // OSC 7777 ; keepane-prompt [; sh]   (keepane's hook, every prompt:
            // PowerShell's, or bash's and zsh's; a remote shell's OSC 133 is
            // not keepane's word)
            [b"7777", b"keepane-prompt"] if shell => {
                self.prompted = Some(super::actor::Syntax::PowerShell);
                None
            }
            [b"7777", b"keepane-prompt", b"sh"] if shell => {
                self.prompted = Some(super::actor::Syntax::Posix);
                None
            }
            [b"7777", b"keepane-prompt", b"fish"] if shell => {
                self.prompted = Some(super::actor::Syntax::Fish);
                None
            }
            [b"7777", b"keepane-cmd", start, end, ok] if shell => {
                if let (Some(start), Some(end)) = (local_ms(start), local_ms(end)) {
                    self.marks.push(MarkEvent::Ran { start, end, ok: *ok != b"0" });
                }
                None
            }
            // OSC 133 ; A|B|C|D[;code]
            [b"133" | b"633", kind, rest @ ..] if shell => {
                match *kind {
                    b"A" | b"B" => {
                        let (row, col) = screen.cursor_position();
                        let line = screen.scrolled_total() + u64::from(row);
                        self.marks.push(MarkEvent::Prompt { line, col, starts: *kind == b"A" });
                    }
                    b"C" => self.marks.push(MarkEvent::Start(now())),
                    b"D" => {
                        let code = rest.first().and_then(|c| std::str::from_utf8(c).ok()?.trim().parse().ok());
                        self.marks.push(MarkEvent::End(now(), code));
                    }
                    _ => {}
                }
                None
            }
            _ => None,
        };
        if let Some(raw) = raw
            && let Some(p) = path_from_announced(&String::from_utf8_lossy(raw))
        {
            self.cwd = Some(p);
        }
    }
}

pub struct CopyMode {
    /// Lines of scrollback shown above the top of the screen.
    pub offset: usize,
    pub cx: u16,
    pub cy: u16,
    /// Selection anchor as (absolute line, column).
    pub anchor: Option<(usize, u16)>,
    /// A mouse drag selection is in progress.
    pub dragging: bool,
    /// Last `/` or `?` pattern, repeated by `n` and `N`.
    pub search: Option<String>,
    /// Direction of that search: `/` is towards older lines.
    pub search_back: bool,
    /// Digits typed before a motion (`3j`), vi style.
    pub count: Option<usize>,
    /// `C-v`: the selection is a rectangle, not a run of lines.
    pub rect: bool,
    /// `V`: the selection is whole lines, whatever the columns.
    pub lines: bool,
    /// `f` `F` `t` `T` typed, with its count: the next character typed is
    /// what it looks for.
    pub jump: Option<(char, usize)>,
    /// The last of those, with what it looked for: `;` and `,` repeat it.
    pub last_jump: Option<(char, char)>,
}

/// The lines under a pane's clock, worked out at `at` for a pane `width`
/// columns wide.
pub struct ClockLines {
    pub at: std::time::Instant,
    pub width: usize,
    pub lines: Vec<(String, Option<vt100::Color>)>,
}

pub struct Pane {
    pub id: PaneId,
    /// Bumped by `respawn`; events from an older generation are ignored.
    pub generation: u32,
    /// What its console's reader has read, for the exit to wait on (`Drain`).
    drain: std::sync::Arc<Drain>,
    pub parser: vt100::Parser<Callbacks>,
    /// kitty's graphics protocol (kitty.rs): the pictures its program sent,
    /// and the sequences being taken out of its output.
    pub graphics: super::kitty::PaneGraphics,
    /// `kitty-graphics`, as the server last said (`set_kitty`).
    kitty: bool,
    /// None for a pane of another machine (`remote`): no console here.
    master: Option<Box<dyn MasterPty + Send>>,
    writer: Box<dyn Write + Send>,
    killer: Option<Box<dyn ChildKiller + Send + Sync>>,
    /// Kill-on-close job holding the shell and everything it started, so a
    /// dead pane never leaves orphans (tmux's SIGHUP-the-process-group).
    job: Option<crate::platform::process::Tree>,
    pub title: String,
    /// The last title the program itself sent. Sending the same one again
    /// (prompts that set the title on every prompt do) is not a new title
    /// and does not undo a `select-pane -T`; a different one does, as in tmux.
    program_title: Option<String>,
    pub command: String,
    /// The command line this pane was started with (for save/restore).
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    /// `cwd` came from the shell itself (OSC 7 / 9;9), not from where the
    /// pane was started; from then on the shell's word is final.
    pub announced: bool,
    /// A resumed pane's saved output has all been printed (the printer's
    /// marker came through); the pane's program can start.
    pub replay_done: bool,
    pub exit_code: Option<u32>,
    /// `clock-mode`: a clock is drawn over this pane until `q`.
    pub clock: bool,
    /// `passthrough`: keys typed here, the prefix too, go to the program.
    pub passthrough: bool,
    /// How many times a clock was put here (`clock-mode-animation cycle`
    /// takes the next kind each time), the kind picked at random for it
    /// (`random`: never the one before), what moves under it (and when it
    /// last moved), and the lines under it as last worked out.
    pub clock_turns: u32,
    pub clock_pick: Option<super::clockanim::Kind>,
    pub clock_anim: Option<(super::clockanim::Anim, std::time::Instant)>,
    pub clock_lines: Option<ClockLines>,
    /// The kind `/` or `?` turned this clock to, and when: it stands in for
    /// `clock-mode-animation` while this clock is up (the next clock starts
    /// without it), and its name shows for a second.
    pub clock_over: Option<(super::clockanim::Kind, std::time::Instant)>,
    /// Since when `p` under the clock shows the phone page's QR code over it:
    /// until `QR_FOR` has passed or another key is pressed (the code carries
    /// the page's key, so it is not left on a screen nobody watches).
    pub clock_qr: Option<std::time::Instant>,
    /// The commit its repository was at when its agent began the work in
    /// hand (a message delivered, or someone typing to it while it was
    /// free): what that work did is measured from here (`crate::git::work`).
    pub git_base: Option<String>,
    /// Bytes it has printed (the clock's `OUT`).
    pub output_bytes: u64,
    pub copy: Option<CopyMode>,
    pub bell: bool,
    /// It rang the bell since the server last looked, for `done-events`
    /// `bell` (`bell` itself is taken by whoever shows it, or never, with
    /// nobody attached).
    pub rang: bool,
    pub cols: u16,
    pub rows: u16,
    /// `pipe-pane`: everything this pane writes is copied here as well.
    pub pipe: Option<Pipe>,
    /// `record`: an asciinema file being written from this pane's output.
    pub recorder: Option<Recorder>,
    /// Process id of the pane's program (`#{pane_pid}`).
    pub pid: Option<u32>,
    /// When the current program was started (`jobs`, uptime).
    pub spawned_at: std::time::Instant,
    /// When it last printed anything (`jobs`, idle time).
    pub last_output: std::time::Instant,
    /// How many times it has printed (`#{pane_output_count}`): unlike a
    /// time, it changes with every output, so a watcher can tell whether
    /// the screen may have changed without reading it.
    pub output_count: u64,
    /// The commands its shell ran, oldest first (`pane-timestamps`,
    /// `list-marks`); empty for a shell that does not report them.
    pub marks: std::collections::VecDeque<Mark>,
    /// Commands that ended since the server last looked, for `done-events`.
    pub finished: Vec<Finished>,
    /// `log-history`: the file this pane writes to now (set by the server,
    /// which knows where the pane is), and so where what is left on its
    /// screen goes when it closes. None while logging is off.
    pub log_to: Option<std::path::PathBuf>,
    /// The first line (`scrolled_total() + row`) not yet taken for the log.
    pub logged: u64,
    /// Lines taken but not yet written: the command they follow is still
    /// running, and its times go before it once it is done.
    log_hold: std::collections::VecDeque<(u64, String)>,
    log_hold_since: Option<std::time::Instant>,
    /// Log text not yet handed to the writer: it goes in batches (a pane
    /// prints a line or two at a time), at `LOG_BATCH` bytes or each second.
    log_buf: String,
    /// When its program exited, while `remain-on-exit` keeps the pane
    /// (`#{pane_dead_time}`; `jobs` stops the clock there).
    pub died_at: Option<std::time::Instant>,
    /// Its name, work mode and inbox (docs/design/mailbox.md).
    pub actor: super::actor::Actor,
    /// keepane's prompt came through since the server last looked; the
    /// server takes it and tells the actor.
    pub prompted: bool,
    /// The language of the shell whose prompt came last: a shell message
    /// is typed in it.
    pub syntax: super::actor::Syntax,
    /// Where the message delivered last was typed, and the first line after
    /// it as typed (both `scrolled_total() + row`): what the shell printed
    /// from there to its next prompt is the command's output.
    pub delivered_line: Option<(u64, u64)>,
    /// What was typed, when on one line: its end is looked for on the
    /// screen when the command is over (`command_end`).
    pub delivered_text: Option<String>,
    /// keepane's prompt came and the server waits a moment before taking
    /// the command as done (`PROMPT_SETTLE`); nothing is typed in meanwhile.
    pub settle: bool,
    /// A message typed into an agent, its Enter still to come
    /// (`Server::enter_step`): an agent's input box can drop an Enter that
    /// comes right on the heels of a paste (Codex does), so it comes on its
    /// own once the paste has settled, and once more if nothing at all
    /// answered it.
    pub enter: Option<Enter>,
    /// The file its PowerShell keeps command history in (`KEEPANE_SHELL_HISTORY`),
    /// by name under the sessions directory: its own, so Up in a resumed pane
    /// gives what that pane ran. None for a pane that is not an interactive
    /// PowerShell.
    pub shell_history: Option<String>,
    /// Its own environment (`set-environment -t`, `-e` where it was made),
    /// over `set-environment`'s table; a none takes the name away in it.
    /// It lives as long as the pane: killed, it goes; resumed, it comes back.
    pub own_env: Vec<EnvVar>,
    /// What changed in its terminal since the server last looked: for the
    /// journal (`super::journal`), which another machine copies it from.
    pub changes: super::journal::PaneChanges,
    /// A pane of another machine, kept here as a copy (docs/design/link.md,
    /// decision 17): its id there. No program runs here; what it prints
    /// comes over the link stream (`link_mirror`), and keys typed into it
    /// go there.
    pub remote: Option<RemotePane>,
    /// For a pane of another machine: what it is as that machine says it
    /// (`There`).
    pub there: There,
    /// For a pane of another machine: where keys typed into it go, as
    /// typed (`press`).
    keys_to: Option<super::mirrored::RemoteKeys>,
    /// Where the output of a command that ends in the piece being taken
    /// ends (`split_at_marks`): the byte the shell's word of it starts at.
    output_end: Option<u64>,
    /// The pty's slave side, kept only while a program is still to be
    /// started in it (a resumed pane printing its saved output first).
    slave: Option<Box<dyn portable_pty::SlavePty + Send>>,
    /// That program, started by `start_pending` when the printer exits.
    pending: Option<PendingStart>,
    tx: Sender<PaneEvent>,
}

/// An asciinema v2 recording in progress: a header line, then one JSON
/// event per output chunk or resize, stamped with seconds since the start.
/// Writing goes through a thread like `Pipe`, so a slow disk never stalls
/// the server; dropping the recorder closes the file.
pub struct Recorder {
    pub path: String,
    started: std::time::Instant,
    tx: std::sync::mpsc::SyncSender<String>,
}

impl Recorder {
    fn event(&mut self, kind: &str, data: &str) {
        let t = self.started.elapsed().as_secs_f64();
        let line =
            format!("[{t:.6}, {}, {}]\n", serde_json::to_string(kind).unwrap(), serde_json::to_string(data).unwrap());
        // A recording that cannot keep up loses events rather than output.
        let _ = self.tx.try_send(line);
    }
}

/// A running `pipe-pane` command. The bytes go through a bounded channel to a
/// writer thread, so a command that stops reading can never wedge the server;
/// dropping the `Pipe` closes the command's standard input.
pub struct Pipe {
    pub command: String,
    tx: std::sync::mpsc::SyncSender<Vec<u8>>,
    /// Output dropped because the command was not keeping up.
    pub dropped: u64,
    /// `-O`: the pane's output is sent to the command at all.
    pub output: bool,
}

/// The keepane.exe that runs `__replay` and `view`: this executable when it is keepane,
/// `KEEPANE_EXE` when set (the tests, whose own binary is not keepane), else the
/// keepane executable in a folder above a test binary (`keepane_above`).
pub fn helper_exe() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("KEEPANE_EXE").map(std::path::PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let me = std::env::current_exe().ok()?;
    if me.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("keepane")) {
        return Some(me);
    }
    keepane_above(&me)
}

/// The keepane executable in a folder above `me` (a test's binary): cargo
/// puts that in `target/debug`, the test somewhere under it, at a depth
/// that changed (`deps/`; `build/keepane/<hash>/out/` in the newer cargo the
/// CI took up on 2026-11-13).
fn keepane_above(me: &std::path::Path) -> Option<std::path::PathBuf> {
    let name = format!("keepane{}", std::env::consts::EXE_SUFFIX);
    me.ancestors().skip(1).take(6).map(|d| d.join(&name)).find(|p| p.is_file())
}

/// The command that prints `text` into the pane's console: `keepane __replay
/// file`, which writes the file's text to the console and removes it.
fn replay_argv(id: PaneId, text: &str) -> Result<(Vec<String>, std::path::PathBuf)> {
    let exe = helper_exe().context("no keepane.exe to print the saved output with")?;
    // Unique per file, not per pane: several servers in one process (the
    // tests) hand out the same pane ids.
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("keepane-replay-{}-{id}-{n}.txt", std::process::id()));
    std::fs::write(&path, text).with_context(|| format!("write {}", path.display()))?;
    Ok((vec![exe.to_string_lossy().into_owned(), "__replay".into(), path.to_string_lossy().into_owned()], path))
}

/// The program a resumed pane starts once its saved output has been
/// printed: kept with the pty's slave side until then.
struct PendingStart {
    argv: Vec<String>,
    dir: Option<String>,
    env: Vec<EnvVar>,
    /// The printer's file; removing it is what tells the printer to exit.
    path: std::path::PathBuf,
}

type Child = Box<dyn portable_pty::Child + Send + Sync>;
type Killer = Box<dyn ChildKiller + Send + Sync>;

/// A variable for a process keepane starts (a pane, `pipe-pane`,
/// `run-shell`): its value, or None, taken away (`set-environment -u`),
/// even one the server's own environment holds, which a new process
/// starts from. Applied in order: the last word on a name wins.
pub type EnvVar = (String, Option<String>);

/// `env` onto a pane's command.
fn env_onto_pty(cmd: &mut CommandBuilder, env: &[EnvVar]) {
    for (k, v) in env {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        }
    }
}

/// `env` onto a command run outside a pane.
pub fn env_onto(cmd: &mut std::process::Command, env: &[EnvVar]) {
    for (k, v) in env {
        match v {
            Some(v) => {
                cmd.env(k, v);
            }
            None => {
                cmd.env_remove(k);
            }
        }
    }
}

/// Start `run` in the pane's console: the process, its id, a way to kill
/// it, and the job object that takes its process tree down with it.
fn launch(
    slave: &(dyn portable_pty::SlavePty + Send),
    id: PaneId,
    run: &[String],
    dir: Option<&str>,
    env: &[EnvVar],
) -> Result<(Child, Option<u32>, Killer, Option<crate::platform::process::Tree>)> {
    let mut cmd = CommandBuilder::new(&run[0]);
    cmd.args(&run[1..]);
    if let Some(d) = dir {
        cmd.cwd(d);
    }
    env_onto_pty(&mut cmd, env);
    let child = slave.spawn_command(cmd).with_context(|| format!("spawn {:?}", run))?;
    let pid = child.process_id();
    let killer = child.clone_killer();
    let job = match crate::platform::process::Tree::of_pty(child.as_ref()) {
        Ok(t) => Some(t),
        Err(e) => {
            log::warn!("pane {id}: its process tree is not held: {e}");
            None
        }
    };
    Ok((child, pid, killer, job))
}

/// After a program exits, how long its console must stay quiet before the
/// exit is told (where the console does not end with it), and the most that
/// is waited for that.
const EXIT_QUIET: std::time::Duration = std::time::Duration::from_millis(50);
const EXIT_DRAIN_MOST: std::time::Duration = std::time::Duration::from_millis(500);

/// What a pane's reader has read, for its waiter: when it last read
/// something, and whether its console has ended. The exit and the output
/// come from two threads; without this the exit could be told before the
/// last of what the program printed (an `ssh` that could not connect said
/// why after its window was gone).
#[derive(Debug)]
pub(super) struct Drain {
    since: std::time::Instant,
    last_ms: std::sync::atomic::AtomicU64,
    ended: std::sync::atomic::AtomicBool,
}

impl Drain {
    fn new() -> std::sync::Arc<Drain> {
        std::sync::Arc::new(Drain {
            since: std::time::Instant::now(),
            last_ms: std::sync::atomic::AtomicU64::new(0),
            ended: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// Something was read (told before it is passed on).
    fn read(&self) {
        let ms = self.since.elapsed().as_millis() as u64;
        self.last_ms.store(ms, std::sync::atomic::Ordering::SeqCst);
    }

    fn end(&self) {
        self.ended.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Called when the program has exited: wait until what it printed last
    /// has been read, at most `EXIT_DRAIN_MOST`, so that it is passed on
    /// before the exit. A console that ends with its program (`ends`, a
    /// Unix pty) says so by its end; one that does not (ConPTY) only by
    /// staying quiet for `EXIT_QUIET`, counted from the exit or the last
    /// read after it. Counted from the last read alone, a program that had
    /// been quiet a while was told gone at once, its last words still on
    /// their way (an `ssh` that could not connect, on a busy machine).
    fn settle(&self, ends: bool) {
        let exited = self.since.elapsed();
        let started = std::time::Instant::now();
        while !self.ended.load(std::sync::atomic::Ordering::SeqCst) && started.elapsed() < EXIT_DRAIN_MOST {
            let last = std::time::Duration::from_millis(self.last_ms.load(std::sync::atomic::Ordering::SeqCst));
            if !ends && self.since.elapsed().saturating_sub(last.max(exited)) >= EXIT_QUIET {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

/// Report the process's exit as an event, from its own thread, once what it
/// printed has been read (`Drain::settle`).
fn watch(
    mut child: Child,
    id: PaneId,
    generation: u32,
    tx: Sender<PaneEvent>,
    drain: std::sync::Arc<Drain>,
) -> Result<()> {
    std::thread::Builder::new()
        .name(format!("pane-{id}-wait"))
        .spawn(move || {
            let code = child.wait().map(|s| s.exit_code()).unwrap_or(1);
            drain.settle(crate::platform::console::PTY_ENDS_WITH_PROGRAM);
            let _ = tx.send(PaneEvent::Exit(id, generation, code));
        })
        .context("spawn waiter thread")?;
    Ok(())
}

impl Pane {
    /// Its work mode as shown: for a pane of another machine, that
    /// machine's (`There`), never this one's empty copy.
    pub fn mode_said(&self) -> &str {
        match &self.remote {
            Some(_) if !self.there.mode.is_empty() => &self.there.mode,
            _ => self.actor.mode.as_str(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        id: PaneId,
        argv: &[String],
        cwd: Option<&str>,
        cols: u16,
        rows: u16,
        history: usize,
        env: &[EnvVar],
        tx: Sender<PaneEvent>,
    ) -> Result<Pane> {
        Pane::spawn_gen(id, 0, argv, cwd, cols, rows, history, env, tx, None)
    }

    /// As `spawn`, with `replay` (a resumed pane's saved output) printed
    /// into the console before the program starts.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_replaying(
        id: PaneId,
        argv: &[String],
        cwd: Option<&str>,
        cols: u16,
        rows: u16,
        history: usize,
        env: &[EnvVar],
        tx: Sender<PaneEvent>,
        replay: Option<String>,
    ) -> Result<Pane> {
        Pane::spawn_gen(id, 0, argv, cwd, cols, rows, history, env, tx, replay)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_gen(
        id: PaneId,
        generation: u32,
        argv: &[String],
        cwd: Option<&str>,
        cols: u16,
        rows: u16,
        history: usize,
        env: &[EnvVar],
        tx: Sender<PaneEvent>,
        replay: Option<String>,
    ) -> Result<Pane> {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let pty = native_pty_system();
        let pair =
            pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).context("CreatePseudoConsole")?;
        // The reader goes first: what is printed below must be drained
        // while it is printed, or a long replay fills the pipe and the
        // printer never finishes.
        let mut reader = pair.master.try_clone_reader().context("pty reader")?;
        let tx_out = tx.clone();
        let drain = Drain::new();
        let read_drain = drain.clone();
        std::thread::Builder::new()
            .name(format!("pane-{id}-read"))
            .spawn(move || {
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            read_drain.read();
                            if tx_out.send(PaneEvent::Output(id, generation, buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                    }
                }
                read_drain.end();
            })
            .context("spawn reader thread")?;
        let dir = cwd.filter(|d| std::path::Path::new(d).is_dir()).map(str::to_string);
        // A resumed pane's saved output is printed into the console by a
        // helper process first, so it sits in the console's own buffer and
        // survives every later repaint and resize (ConPTY reflows it), as
        // text fed to our screen model alone did not. The program itself
        // starts when the helper exits (`start_pending`, from the exit
        // event): waiting here would block the server, and with it the
        // answers ConPTY expects to its own queries while a process starts.
        //
        // A pty with no screen of its own (Unix) leaves keepane's screen model
        // the only one: the saved output goes straight into it instead.
        //
        // What runs is the command plus keepane's shell integration (a prompt
        // hook that reports the directory); what is remembered and shown
        // is the command as given.
        let (replay, direct) = match replay.filter(|t| !t.is_empty()) {
            Some(t) if !crate::platform::console::PTY_HAS_SCREEN => (None, Some(t)),
            r => (r, None),
        };
        let (run, pending) = match replay.map(|t| replay_argv(id, &t)) {
            Some(Ok((helper, path))) => {
                (helper, Some(PendingStart { argv: argv.to_vec(), dir: dir.clone(), env: env.to_vec(), path }))
            }
            Some(Err(e)) => {
                log::warn!("pane {id}: replay skipped: {e:#}");
                (crate::config::with_shell_integration(argv), None)
            }
            None => (crate::config::with_shell_integration(argv), None),
        };
        let (child, pid, killer, job) = launch(pair.slave.as_ref(), id, &run, dir.as_deref(), env)?;
        // The printer's exit is tagged apart: it is not the pane's program.
        watch(child, id, if pending.is_some() { HELPER_GEN } else { generation }, tx.clone(), drain.clone())?;
        // The slave side stays open while a program is still to be started in it.
        let slave = pending.is_some().then_some(pair.slave);
        let writer = pair.master.take_writer().context("pty writer")?;

        let mut pane = Pane {
            drain,
            slave,
            pending,
            tx,
            id,
            generation,
            parser: vt100::Parser::new_with_callbacks(rows, cols, history, Callbacks::default()),
            graphics: Default::default(),
            kitty: false,
            master: Some(pair.master),
            writer,
            killer: Some(killer),
            job,
            title: String::new(),
            program_title: None,
            command: std::path::Path::new(&argv[0])
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| argv[0].clone()),
            argv: argv.to_vec(),
            cwd: cwd.map(str::to_string),
            announced: false,
            replay_done: false,
            exit_code: None,
            clock: false,
            passthrough: false,
            clock_turns: 0,
            clock_pick: None,
            git_base: None,
            enter: None,
            clock_anim: None,
            clock_lines: None,
            clock_over: None,
            clock_qr: None,
            output_bytes: 0,
            copy: None,
            bell: false,
            rang: false,
            cols,
            rows,
            pipe: None,
            recorder: None,
            pid,
            spawned_at: std::time::Instant::now(),
            last_output: std::time::Instant::now(),
            output_count: 0,
            marks: std::collections::VecDeque::new(),
            finished: Vec::new(),
            log_to: None,
            logged: 0,
            log_hold: std::collections::VecDeque::new(),
            log_hold_since: None,
            log_buf: String::new(),
            died_at: None,
            actor: Default::default(),
            prompted: false,
            syntax: Default::default(),
            delivered_line: None,
            delivered_text: None,
            settle: false,
            shell_history: None,
            own_env: Vec::new(),
            changes: super::journal::PaneChanges::new(cols, rows),
            output_end: None,
            remote: None,
            there: There::default(),
            keys_to: None,
        };
        // Before anything the program prints: the server reads that only
        // after this returns.
        if let Some(text) = direct {
            pane.process_output(text.as_bytes());
        }
        Ok(pane)
    }

    /// A pane of another machine (`remote`): `parser` its terminal model, a
    /// copy of the one there; `writer` takes what is typed into it there.
    /// What it is told about itself (`command`, `title`, `cwd`) comes from
    /// that machine's shape.
    pub(super) fn remote(
        id: PaneId,
        remote: RemotePane,
        parser: vt100::Parser<Callbacks>,
        writer: Box<dyn Write + Send>,
        keys_to: super::mirrored::RemoteKeys,
        tx: Sender<PaneEvent>,
    ) -> Pane {
        let (rows, cols) = parser.screen().size();
        Pane {
            drain: Drain::new(),
            slave: None,
            pending: None,
            tx,
            id,
            generation: 0,
            parser,
            graphics: Default::default(),
            kitty: false,
            master: None,
            writer,
            killer: None,
            job: None,
            title: String::new(),
            program_title: None,
            command: String::new(),
            argv: Vec::new(),
            cwd: None,
            announced: false,
            replay_done: false,
            exit_code: None,
            clock: false,
            passthrough: false,
            clock_turns: 0,
            clock_pick: None,
            git_base: None,
            enter: None,
            clock_anim: None,
            clock_lines: None,
            clock_over: None,
            clock_qr: None,
            output_bytes: 0,
            copy: None,
            bell: false,
            rang: false,
            cols,
            rows,
            pipe: None,
            recorder: None,
            pid: None,
            spawned_at: std::time::Instant::now(),
            last_output: std::time::Instant::now(),
            output_count: 0,
            marks: std::collections::VecDeque::new(),
            finished: Vec::new(),
            log_to: None,
            logged: 0,
            log_hold: std::collections::VecDeque::new(),
            log_hold_since: None,
            log_buf: String::new(),
            died_at: None,
            actor: Default::default(),
            prompted: false,
            syntax: Default::default(),
            delivered_line: None,
            delivered_text: None,
            settle: false,
            shell_history: None,
            own_env: Vec::new(),
            changes: super::journal::PaneChanges::new(cols, rows),
            output_end: None,
            remote: Some(remote),
            there: There::default(),
            keys_to: Some(keys_to),
        }
    }

    /// Output of a pane of another machine (`remote`), from where its model
    /// here was: into the model. What the model answers (a cursor report) is
    /// the program there's, which had its own answer: dropped. Its title and
    /// directory come with that machine's shape.
    pub fn feed_remote(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
        if let Some(r) = self.remote.as_mut() {
            r.at += bytes.len() as u64;
        }
        let cb = self.parser.callbacks_mut();
        let bell = std::mem::take(&mut cb.bell);
        *cb = Callbacks { colours: cb.colours, ..Default::default() };
        if bell {
            self.bell = true;
            self.rang = true;
        }
        if !bytes.is_empty() {
            self.last_output = std::time::Instant::now();
        }
    }

    /// A new model for a pane of another machine (a reset there, a screen
    /// sent whole), fed `at` bytes of output.
    pub fn set_remote_model(&mut self, parser: vt100::Parser<Callbacks>, at: u64) {
        self.parser = parser;
        let (rows, cols) = self.parser.screen().size();
        (self.cols, self.rows) = (cols, rows);
        if let Some(r) = self.remote.as_mut() {
            r.at = at;
        }
        if let Some(c) = &mut self.copy {
            c.cx = c.cx.min(cols - 1);
            c.cy = c.cy.min(rows - 1);
        }
    }

    /// Where the next output of a pane of another machine starts.
    pub fn set_remote_at(&mut self, at: u64) {
        if let Some(r) = self.remote.as_mut() {
            r.at = at;
        }
    }

    /// The size a pane of another machine is there.
    pub fn set_remote_size(&mut self, cols: u16, rows: u16) {
        // At least 1 by 1, as the model is (what another machine says is
        // not trusted to be).
        let (cols, rows) = (cols.max(1), rows.max(1));
        (self.cols, self.rows) = (cols, rows);
        self.parser.screen_mut().set_size(rows, cols);
        if let Some(c) = &mut self.copy {
            c.cx = c.cx.min(cols - 1);
            c.cy = c.cy.min(rows - 1);
        }
    }

    /// Whether the process that just ran was the printer of a resumed pane's
    /// saved output, with the pane's own program still to start.
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Start the pane's program in the same console the printer just
    /// filled. Same generation: the reader thread tags output with the one
    /// it was started with, and the printer, having exited, has no more.
    /// Its program ended with `code` and the pane stays (`remain-on-exit`,
    /// or a system shutdown's grace): the code and when, together, as
    /// `#{pane_dead}` and `#{pane_dead_time}` read them.
    pub fn mark_exited(&mut self, code: u32) {
        self.exit_code = Some(code);
        self.died_at = Some(std::time::Instant::now());
    }

    pub fn start_pending(&mut self) -> Result<()> {
        let Some(p) = self.pending.take() else { anyhow::bail!("nothing pending") };
        let Some(slave) = self.slave.take() else { anyhow::bail!("no console to start in") };
        let run = crate::config::with_shell_integration(&p.argv);
        let (child, pid, killer, job) = launch(slave.as_ref(), self.id, &run, p.dir.as_deref(), &p.env)?;
        watch(child, self.id, self.generation, self.tx.clone(), self.drain.clone())?;
        // The program is in; the printer may go (it waits for this).
        let _ = std::fs::remove_file(&p.path);
        self.pid = pid;
        self.killer = Some(killer);
        self.job = job;
        self.exit_code = None;
        self.died_at = None;
        self.spawned_at = std::time::Instant::now();
        Ok(())
    }

    /// Start recording this pane's output to `path` as asciinema v2,
    /// replacing any recording in progress.
    pub fn record_to(&mut self, path: &str) -> Result<()> {
        use std::io::Write as _;
        self.recorder = None;
        let mut file = std::io::BufWriter::new(
            std::fs::File::create(path).with_context(|| format!("record: cannot create {path}"))?,
        );
        let header = serde_json::json!({
            "version": 2,
            "width": self.cols,
            "height": self.rows,
            "timestamp": chrono::Local::now().timestamp(),
            "env": { "TERM": "xterm-256color", "SHELL": self.command },
            "title": self.display_title(),
        });
        writeln!(file, "{header}").context("record: write header")?;
        let (tx, rx) = std::sync::mpsc::sync_channel::<String>(1024);
        std::thread::Builder::new()
            .name(format!("pane-{}-record", self.id))
            .spawn(move || {
                for line in rx {
                    if file.write_all(line.as_bytes()).is_err() {
                        break;
                    }
                }
                let _ = file.flush();
            })
            .context("record: spawn writer thread")?;
        self.recorder = Some(Recorder { path: path.to_string(), started: std::time::Instant::now(), tx });
        Ok(())
    }

    /// Output for the recording, if one is running.
    pub fn record_write(&mut self, bytes: &[u8]) {
        if let Some(r) = self.recorder.as_mut() {
            r.event("o", &String::from_utf8_lossy(bytes));
        }
    }

    /// Start a `pipe-pane` command for this pane, replacing any running one.
    /// The old pipe stops first, so a failed start never leaves the previous
    /// command quietly running instead of the one that was asked for.
    ///
    /// `output` feeds the pane's output to the command (`-O`); `input`
    /// feeds what the command prints to the pane as if typed (`-I`).
    pub fn pipe_to(&mut self, command: &str, env: &[EnvVar], input: bool, output: bool) -> Result<()> {
        use std::process::Stdio;
        self.pipe = None;
        let (mut c, exe) = crate::platform::process::pipe_command(command);
        c.stdin(if output { Stdio::piped() } else { Stdio::null() })
            .stdout(if input { Stdio::piped() } else { Stdio::null() })
            .stderr(Stdio::null());
        env_onto(&mut c, env);
        let mut child = c.spawn().with_context(|| format!("pipe-pane: {exe}"))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        let id = self.id;
        if let Some(mut out) = stdout {
            // `-I`: the command's output arrives as pane input through the
            // event channel, on the server thread like every other write.
            let events = self.tx.clone();
            std::thread::Builder::new()
                .name(format!("pane-{id}-pipe-in"))
                .spawn(move || {
                    let mut buf = [0u8; 4096];
                    loop {
                        match out.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if events.send(PaneEvent::Input(id, buf[..n].to_vec())).is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    // Nothing more to come: an empty chunk says so, and an
                    // input-only pipe ends with it.
                    let _ = events.send(PaneEvent::Input(id, Vec::new()));
                })
                .context("pipe-pane: spawn reader thread")?;
        }
        // Bounded: a command that stops reading costs at most this much
        // memory (each chunk is one read from the pty, up to 64 KiB) before
        // output starts being dropped, which is reported. Without `-O` the
        // channel only holds the command's lifetime.
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(64);
        std::thread::Builder::new()
            .name(format!("pane-{id}-pipe"))
            .spawn(move || {
                let mut stdin = stdin;
                for b in rx {
                    if let Some(s) = stdin.as_mut()
                        && s.write_all(&b).is_err()
                    {
                        break;
                    }
                }
                drop(stdin); // the command sees end of input and can finish
                let _ = child.wait();
            })
            .context("pipe-pane: spawn writer thread")?;
        self.pipe = Some(Pipe { command: command.to_string(), tx, dropped: 0, output });
        Ok(())
    }

    /// Copy pane output into the `pipe-pane` command, if one is running.
    /// A command that has stopped reading loses bytes instead of blocking the
    /// server, and one that has exited ends the pipe. Returns the command the
    /// first time output is lost, so the loss is reported rather than silent.
    pub fn pipe_write(&mut self, bytes: &[u8]) -> Option<String> {
        let p = self.pipe.as_mut()?;
        if !p.output {
            return None; // `-I` only: nothing goes to the command
        }
        match p.tx.try_send(bytes.to_vec()) {
            Ok(()) => None,
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                let first = p.dropped == 0;
                p.dropped += bytes.len() as u64;
                first.then(|| p.command.clone())
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                self.pipe = None;
                None
            }
        }
    }

    /// Start the pane's command again in place, keeping the pane id, its
    /// position in the layout and its size (tmux `respawn-pane`), and its
    /// name, work mode and inbox. The old process and its children are
    /// killed first. Returns the message the old program was working on,
    /// which ends with it.
    pub fn respawn(
        &mut self,
        argv: Option<&[String]>,
        history: usize,
        env: &[EnvVar],
        tx: Sender<PaneEvent>,
    ) -> Result<Option<super::actor::Message>> {
        let argv = argv.map(|a| a.to_vec()).unwrap_or_else(|| self.argv.clone());
        if argv.is_empty() {
            anyhow::bail!("pane has no command to respawn");
        }
        let fresh = Pane::spawn_gen(
            self.id,
            self.generation.wrapping_add(1),
            &argv,
            self.cwd.as_deref(),
            self.cols,
            self.rows,
            history,
            env,
            tx,
            None,
        )?;
        // Putting the new pane in place drops the old one, whose Drop closes
        // the job object and takes the old process tree with it.
        let mut old = std::mem::replace(self, fresh);
        // The same shell history file, name, mode, inbox and maker: it is
        // the same pane.
        self.shell_history = old.shell_history.clone();
        self.own_env = std::mem::take(&mut old.own_env);
        self.actor = std::mem::take(&mut old.actor);
        let unfinished = self.actor.restarted();
        drop(old);
        Ok(unfinished)
    }

    /// What the pane tells a program that asks its colours (`QueryColours`).
    pub fn set_query_colours(&mut self, c: QueryColours) {
        self.parser.callbacks_mut().colours = c;
    }

    /// `kitty-graphics`: whether pictures in its output are taken (kitty.rs).
    pub fn set_kitty(&mut self, on: bool) {
        self.kitty = on;
    }

    /// Feed process output into the terminal model; answer any queries.
    /// With `kitty-graphics` on, kitty's graphics commands are taken out
    /// first and what they place goes in as placeholders (kitty.rs): the
    /// model, and the journal after it, see only text.
    pub fn process_output(&mut self, bytes: &[u8]) {
        // Off, the sequences go to the model, which drops them, as before;
        // one already begun is taken to its end first (and dropped), or its
        // rest would show as text.
        if (!self.kitty && self.graphics.idle()) || bytes.is_empty() {
            self.process_text(bytes);
            return;
        }
        for piece in self.graphics.scan(bytes) {
            match piece {
                super::kitty::Piece::Text(text) => self.process_text(&text),
                super::kitty::Piece::Graphics(_) if !self.kitty => {}
                super::kitty::Piece::Graphics(body) => {
                    let (_, col) = self.parser.screen().cursor_position();
                    let (_, width) = self.parser.screen().size();
                    let effects = self.graphics.command(&body, col, width, super::kitty::CELL);
                    // Which pictures there are, for a copy elsewhere: told
                    // before the placeholders that show them.
                    for id in std::mem::take(&mut self.graphics.changed) {
                        if let Some(image) = self.graphics.images.get(&id).cloned() {
                            self.note(super::journal::PaneChange::Image { id, image });
                        }
                    }
                    for effect in effects {
                        match effect {
                            super::kitty::Effect::Reply(answer) => {
                                let _ = self.writer.write_all(&answer);
                            }
                            super::kitty::Effect::Output(placed) => self.process_text(&placed),
                        }
                    }
                }
            }
        }
    }

    fn process_text(&mut self, bytes: &[u8]) {
        // Cut where a command starts and where one ends (`split_at_marks`):
        // what was typed, and where its output ends, are known exactly.
        let pieces = split_at_marks(bytes);
        if pieces.is_empty() {
            // Nothing new: what the model was fed before is still taken.
            self.process_piece(bytes);
        }
        for piece in pieces {
            self.process_piece(piece);
        }
    }

    fn process_piece(&mut self, bytes: &[u8]) {
        // A command that ends in this piece ends where the piece starts.
        self.output_end = starts_with_end(bytes).then_some(self.changes.at);
        let fullscreen = self.parser.screen().alternate_screen();
        self.parser.process(bytes);
        // For the journal: after the bytes went in, so a pane that is told
        // only its screen (too much kept) is told the screen with them.
        if !bytes.is_empty() {
            let at = self.changes.at;
            self.note(super::journal::PaneChange::Output { at, bytes: bytes.to_vec() });
        }
        if self.parser.screen().alternate_screen() != fullscreen {
            self.note(super::journal::PaneChange::Fullscreen { on: !fullscreen });
        }
        let cb = self.parser.callbacks_mut();
        if let Some(t) = cb.title.take()
            && self.program_title.as_deref() != Some(t.as_str())
        {
            self.title = t.clone();
            self.program_title = Some(t);
        }
        if let Some(d) = cb.cwd.take() {
            self.cwd = Some(d);
            self.announced = true;
        }
        let replayed = std::mem::take(&mut cb.replayed);
        if cb.bell {
            cb.bell = false;
            self.bell = true;
            self.rang = true;
        }
        let marks = std::mem::take(&mut cb.marks);
        if let Some(syntax) = cb.prompted.take() {
            self.prompted = true;
            self.syntax = syntax;
        }
        if !cb.responses.is_empty() {
            let resp = std::mem::take(&mut cb.responses);
            let _ = self.writer.write_all(&resp);
        }
        if !marks.is_empty() {
            self.apply_marks(marks);
        }
        if replayed {
            self.replay_done = true;
            // What a resumed pane printed back is in the log already, from
            // before: its log starts where the program does.
            let s = self.parser.screen();
            self.logged = self.logged.max(s.scrolled_total() + u64::from(s.cursor_position().0));
        }
        self.output_end = None;
    }

    /// Keep a change for the journal; its screen instead, when it keeps too
    /// many (`journal::PaneChanges::push`).
    pub fn note(&mut self, change: super::journal::PaneChange) {
        let parser = &self.parser;
        self.changes.push(change, || parser.screen().snapshot());
    }

    /// Fold what the shell said into the pane's marks.
    pub fn apply_marks(&mut self, events: Vec<MarkEvent>) {
        for e in events {
            match e {
                MarkEvent::Prompt { line, col, starts } => {
                    // A prompt with nothing run at it yet is the same prompt
                    // again (133;A then B, an empty Enter): it moves rather
                    // than piling up.
                    let mut mark = match self.marks.back() {
                        Some(m) if m.start.is_none() && m.end.is_none() => self.marks.pop_back().unwrap(),
                        _ => Mark {
                            line,
                            top: line,
                            drawing: false,
                            col,
                            entered: None,
                            start: None,
                            end: None,
                            exit: None,
                            text: String::new(),
                            command: String::new(),
                        },
                    };
                    // Its first line: where it was said to start; else (a
                    // shell that says only where it ends) this line.
                    if starts || !mark.drawing {
                        mark.top = line;
                    }
                    mark.drawing = starts;
                    mark.line = line;
                    mark.col = col;
                    mark.entered = None;
                    // A mark at or below a new prompt's line was cleared or
                    // written over (`cls`): lines only move on otherwise.
                    self.marks.retain(|m| m.line < line);
                    self.marks.push_back(mark);
                }
                MarkEvent::Start(t) => {
                    // Its output starts: what was typed is all there, for
                    // what shows a command still running (the clock).
                    let typed = match self.marks.back() {
                        Some(m) if m.end.is_none() => {
                            let m = m.clone();
                            let end_line = self.line_end(m.line, self.cursor_line() + 1);
                            Some(self.command_at(&m, end_line))
                        }
                        _ => None,
                    };
                    if let (Some(m), Some(typed)) = (self.marks.back_mut(), typed) {
                        m.start = Some(t);
                        m.command = typed.clone();
                        // Not the commands a resumed pane prints back.
                        if !self.is_pending() {
                            let (cwd, at) = (self.cwd.clone(), self.changes.at);
                            self.note(super::journal::PaneChange::CommandStart { command: typed, cwd, at });
                        }
                    }
                }
                MarkEvent::End(t, code) => {
                    // A D with no C before it is an empty Enter or a Ctrl+C
                    // at the prompt: nothing ran.
                    if self.marks.back().is_some_and(|m| m.start.is_some() && m.end.is_none()) {
                        self.finish_mark(None, t, code, true);
                    } else if let Some(m) = self.marks.back_mut().filter(|m| m.start.is_none() && m.end.is_none())
                        && let Some(entered) = m.entered.take()
                    {
                        // No word of its start from the shell: a command was
                        // typed, so it ran from Enter. Closed as one that ran:
                        // left open, the next prompt would take the mark for
                        // itself (the same prompt again), and the command's
                        // line would lose it.
                        let (line, col) = (m.line, m.col);
                        let command = self.text_at(line).map(|text| command_of(&text, col)).unwrap_or_default();
                        if !command.is_empty() {
                            self.finish_mark(Some(entered), t, code, true);
                        }
                    }
                }
                MarkEvent::Ran { start, end, ok } => {
                    if self.marks.back().is_some_and(|m| m.end.is_none()) {
                        // Only whether it failed: 1 stands for any failure.
                        self.finish_mark(Some(start), end, Some(if ok { 0 } else { 1 }), false);
                    }
                }
            }
        }
        // Lines the scrollback no longer holds can never be shown again.
        let s = self.parser.screen();
        let oldest = s.scrolled_total().saturating_sub(s.scrollback_rows() as u64);
        while self.marks.front().is_some_and(|m| m.line < oldest) || self.marks.len() > MAX_MARKS {
            self.marks.pop_front();
        }
    }

    /// Close the newest mark: its times, and its line as it reads now.
    /// `exact`: `exit` is the command's own code, not just 0 or 1 for
    /// success or failure (PowerShell's word).
    fn finish_mark(
        &mut self,
        start: Option<chrono::DateTime<chrono::Local>>,
        end: chrono::DateTime<chrono::Local>,
        exit: Option<i32>,
        exact: bool,
    ) {
        let Some(line) = self.marks.back().map(|m| m.line) else { return };
        match self.text_at(line) {
            Some(text) if !text.is_empty() => {
                let typed = {
                    let m = self.marks.back().unwrap().clone();
                    let end_line = self.line_end(m.line, self.cursor_line() + 1);
                    self.command_at(&m, end_line)
                };
                let m = self.marks.back_mut().unwrap();
                if start.is_some() {
                    m.start = start;
                }
                m.end = Some(end);
                m.exit = exit;
                m.text = text;
                m.command = typed;
                // A command with its start known, told once.
                if let Some(start) = m.start {
                    let ms = (end - start).num_milliseconds().max(0) as u64;
                    let secs = ms / 1000;
                    let command = m.command.clone();
                    let failed = exit.is_some_and(|c| c != 0);
                    self.finished.push(Finished {
                        command: command.clone(),
                        secs,
                        failed,
                        exit: exit.filter(|_| exact),
                        code: exit,
                        ms,
                    });
                    if !self.is_pending() {
                        // Where the shell said it ended; else (its word cut
                        // across two reads) the end of what came so far.
                        let at = self.output_end.unwrap_or(self.changes.at);
                        self.note(super::journal::PaneChange::CommandEnd { command, exit, secs, at });
                    }
                }
            }
            // Gone already (scrolled past the history, or cleared): the
            // command cannot be shown against its line.
            _ => {
                self.marks.pop_back();
            }
        }
    }

    /// `take_log` into the batch for the history file; the batch goes
    /// out when it is big, or at once when `closing`.
    pub fn log_take(&mut self, closing: bool) {
        let text = self.take_log(closing);
        self.log_buf.push_str(&text);
        if closing || self.log_buf.len() >= LOG_BATCH {
            self.flush_log();
        }
    }

    /// Hand the batch to the history file's writer (dropped when logging
    /// is off).
    pub fn flush_log(&mut self) {
        if self.log_buf.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.log_buf);
        if let Some(path) = &self.log_to {
            crate::histlog::append(path.clone(), text);
        }
    }

    /// Whether `take_log` has anything to do.
    pub fn log_pending(&self) -> bool {
        let s = self.parser.screen();
        !self.log_hold.is_empty() || (!s.alternate_screen() && s.scrolled_total() > self.logged)
    }

    /// The text for the history log: the lines that left the screen since
    /// the last call, each reported command after a line of its times.
    /// Lines from a command still running wait for it, so its times can go
    /// first (at most `HOLD_LINES` lines for `HOLD_FOR`). `closing` takes
    /// everything, what is on the screen as well.
    pub fn take_log(&mut self, closing: bool) -> String {
        let rows = u64::from(self.rows);
        let cols = self.cols;
        let s = self.parser.screen_mut();
        if !s.alternate_screen() {
            let top = s.scrolled_total();
            let oldest = top.saturating_sub(s.scrollback_rows() as u64);
            if s.scrollback_rows() == 0 {
                // `history-limit 0`: nothing that scrolls off can be read
                // back (with any other limit, a scroll leaves at least one
                // line behind). Only the screen, at the close, is kept.
                self.logged = self.logged.max(top);
            } else if self.logged < oldest {
                let lost = oldest - self.logged;
                self.log_hold.push_back((
                    u64::MAX,
                    format!(
                        "[keepane: {} scrolled past the history before they were kept]",
                        crate::format::count(lost, "line")
                    ),
                ));
                self.logged = oldest;
            }
            let end = if closing { top + rows } else { top };
            let keep = s.scrollback();
            // A row the terminal wrapped continues on the next one: one
            // line in the log, as the program printed it. A wrapped row
            // whose rest has not scrolled off yet waits for it.
            let mut line = self.logged;
            let mut first = line;
            let mut joined = String::new();
            // A screenful at a time: finding a row in the scrollback walks
            // it from the top, so it is done once per view, not per line.
            'read: while line < end {
                let (offset, row0) = if line < top { ((top - line) as usize, 0) } else { (0, (line - top) as usize) };
                s.set_scrollback(offset);
                let n = (rows - row0 as u64).min(end - line) as usize;
                let view: Vec<(String, bool)> = s.rows_wrapped(0, cols).skip(row0).take(n).collect();
                if view.is_empty() {
                    break;
                }
                for (text, wrapped) in view {
                    joined.push_str(&text);
                    line += 1;
                    if wrapped && line < end {
                        continue;
                    }
                    if wrapped && !closing {
                        line = first;
                        break 'read;
                    }
                    self.log_hold.push_back((first, joined.trim_end().to_string()));
                    joined.clear();
                    first = line;
                }
            }
            s.set_scrollback(keep);
            self.logged = self.logged.max(line);
            if closing {
                // The screen's blank bottom is not output.
                while self.log_hold.back().is_some_and(|(l, t)| *l >= top && t.is_empty()) {
                    self.log_hold.pop_back();
                }
            }
        }
        if self.log_hold.is_empty() {
            self.log_hold_since = None;
            return String::new();
        }
        let since = *self.log_hold_since.get_or_insert_with(std::time::Instant::now);
        let give_up = closing || self.log_hold.len() > HOLD_LINES || since.elapsed() > HOLD_FOR;
        let now = chrono::Local::now();
        let mut out = String::new();
        while let Some((line, _)) = self.log_hold.front() {
            // Marks are in line order (a new prompt drops any at or below
            // its line), so the one for a line is found by halving.
            let at = self.marks.binary_search_by_key(line, |m| m.line).ok();
            if let Some(m) = at.map(|i| &self.marks[i]) {
                match m.end {
                    Some(end) => out.push_str(&log_header(m, end, now)),
                    None if !give_up => break, // still running
                    None => {}
                }
            }
            let (_, text) = self.log_hold.pop_front().unwrap();
            out.push_str(&text);
            out.push('\n');
        }
        if self.log_hold.is_empty() {
            self.log_hold_since = None;
        }
        out
    }

    /// The text of line `line` (`scrolled_total() + row`), trailing blanks
    /// dropped, while the screen or the scrollback still holds it.
    pub fn text_at(&mut self, line: u64) -> Option<String> {
        let (rows, cols) = (self.rows, self.cols);
        let s = self.parser.screen_mut();
        let top = s.scrolled_total();
        let (offset, row) = if line >= top { (0, line - top) } else { (top - line, 0) };
        if row >= u64::from(rows) || offset > s.scrollback_rows() as u64 {
            return None;
        }
        let keep = s.scrollback();
        s.set_scrollback(offset as usize);
        let text = s.rows(0, cols).nth(row as usize);
        s.set_scrollback(keep);
        text.map(|t| t.trim_end().to_string())
    }

    /// The finished commands whose lines the view `offset` lines up into
    /// the scrollback shows, still reading as they did: (row in the view,
    /// the mark). The newest mark wins a line.
    pub fn visible_marks(&mut self, offset: usize) -> Vec<(u16, Mark)> {
        if self.parser.screen().alternate_screen() || self.marks.is_empty() {
            return Vec::new();
        }
        let (rows, cols) = (self.rows, self.cols);
        let s = self.parser.screen_mut();
        let keep = s.scrollback();
        s.set_scrollback(offset);
        let top = s.scrolled_total().saturating_sub(s.scrollback() as u64);
        let bottom = top + u64::from(rows);
        let mut out: Vec<(u16, Mark)> = Vec::new();
        let texts: Vec<String> = if self.marks.iter().any(|m| m.line >= top && m.line < bottom) {
            s.rows(0, cols).collect()
        } else {
            Vec::new()
        };
        s.set_scrollback(keep);
        for m in self.marks.iter().filter(|m| m.end.is_some() && m.line >= top && m.line < bottom) {
            let row = (m.line - top) as u16;
            if texts.get(row as usize).is_some_and(|t| still_reads(t.trim_end(), &m.text, cols)) {
                out.retain(|(r, _)| *r != row);
                out.push((row, m.clone()));
            }
        }
        out
    }

    /// The finished commands whose lines still read as they did (not
    /// cleared, not written over, not scrolled out of the scrollback),
    /// oldest first.
    pub fn readable_marks(&mut self) -> Vec<Mark> {
        let cols = self.cols;
        let marks: Vec<Mark> = self.marks.iter().filter(|m| m.end.is_some()).cloned().collect();
        marks.into_iter().filter(|m| self.text_at(m.line).is_some_and(|now| still_reads(&now, &m.text, cols))).collect()
    }

    /// Line `line` (`scrolled_total() + row`) as copy mode counts lines
    /// (0 = the oldest line kept); None when it has left the scrollback or
    /// is below the screen.
    pub fn abs_of_line(&mut self, line: u64) -> Option<usize> {
        let kept = self.scrollback_len() as u64;
        let oldest = self.parser.screen().scrolled_total().checked_sub(kept)?;
        let abs = line.checked_sub(oldest)?;
        (abs < kept + u64::from(self.rows)).then_some(abs as usize)
    }

    /// Command `m` as typed (all of it, read off the screen now) and
    /// what it printed: the lines after the command up to the next prompt,
    /// or to the cursor for the last one; at most `max` bytes, and whether
    /// that was cut.
    pub fn output_of(&mut self, m: &Mark, max: usize) -> (String, String, bool) {
        let (end, next) = self.span_of(m);
        let command = self.command_at(m, end);
        if end + 1 >= next {
            return (command, String::new(), false);
        }
        let (text, cut) = self.text_between(end + 1, next, max);
        (command, text, cut)
    }

    /// What was typed at `m`'s prompt, all of it (it may wrap onto lines
    /// down to `end`), the prompt left out.
    pub fn command_at(&mut self, m: &Mark, end: u64) -> String {
        let (typed, _) = self.text_between(m.line, end + 1, 64 * 1024);
        command_of(typed.lines().next().unwrap_or(""), m.col)
    }

    /// Where command `m` is on the screen: the last line of what was typed
    /// (it may wrap), and the line its output stops before: the first line
    /// of the next prompt, or the cursor's next line for the last command.
    pub fn span_of(&mut self, m: &Mark) -> (u64, u64) {
        let cursor = self.cursor_line();
        let mut next = self.marks.iter().filter(|n| n.line > m.line).map(|n| n.top).min().unwrap_or(cursor + 1);
        next = next.min(cursor + 1).max(m.line + 1);
        let end = self.line_end(m.line, next);
        // An empty Enter's prompt has no mark (it moved down to the next):
        // it is the same prompt again, as tall, and the output ends where
        // it starts.
        let prompt = prompt_of(&m.text, m.col);
        if !prompt.is_empty()
            && let Some(again) = (end + 1..next).find(|&l| self.text_at(l).is_some_and(|t| t.trim_end() == prompt))
        {
            next = again.saturating_sub(m.line - m.top).max(end + 1);
        }
        (end, next)
    }

    /// The last row of the line that starts at row `line`, before `limit`:
    /// a row the terminal wrapped goes on in the next, as `text_between`
    /// reads them (a row ending in a blank ends its line: ConPTY pads a
    /// line to the width and so marks it wrapped).
    fn line_end(&mut self, line: u64, limit: u64) -> u64 {
        let mut end = line;
        while end + 1 < limit {
            let Some(abs) = self.abs_of_line(end) else { break };
            if !self.goes_on(abs) {
                break;
            }
            end += 1;
        }
        end
    }

    /// Whether row `abs` (as copy mode counts) goes on in the next.
    pub fn goes_on(&mut self, abs: usize) -> bool {
        let (text, wrapped) = self.line_text(abs);
        continues(&text, wrapped)
    }

    /// The last command the shell ran that is still readable and had
    /// something typed (an empty Enter is no command): what was typed, what
    /// it printed (at most `max` bytes), and whether that was cut.
    pub fn last_output(&mut self, max: usize) -> Result<(String, String, bool), String> {
        if self.parser.screen().alternate_screen() {
            return Err("a full-screen program is up in this pane; its last command is under it".into());
        }
        let m = self
            .readable_marks()
            .into_iter()
            .rev()
            .find(|m| !m.command.is_empty())
            .ok_or("no finished command here (or its shell does not report its commands)")?;
        Ok(self.output_of(&m, max))
    }

    /// The text of lines `from..to` (`scrolled_total() + row`), rows the
    /// terminal wrapped joined back into the line the program printed, at
    /// most `max` bytes; and whether it was cut there.
    pub fn text_between(&mut self, from: u64, to: u64, max: usize) -> (String, bool) {
        let (rows, cols) = (u64::from(self.rows), self.cols);
        let s = self.parser.screen_mut();
        let top = s.scrolled_total();
        let from = from.max(top.saturating_sub(s.scrollback_rows() as u64));
        let to = to.min(top + rows);
        let keep = s.scrollback();
        let mut out = String::new();
        let mut line = from;
        // A screenful at a time, as `take_log` reads.
        while line < to {
            let (offset, row0) = if line < top { ((top - line) as usize, 0) } else { (0, (line - top) as usize) };
            s.set_scrollback(offset);
            let n = (rows - row0 as u64).min(to - line) as usize;
            let view: Vec<(String, bool)> = s.rows_wrapped(0, cols).skip(row0).take(n).collect();
            if view.is_empty() {
                break;
            }
            for (text, wrapped) in view {
                // A row the terminal wrapped goes on in the next one; but
                // ConPTY pads a line to the width with blanks, which marks it
                // wrapped too: a row ending in a blank ends its line.
                if wrapped && !text.ends_with(' ') {
                    out.push_str(&text);
                } else {
                    out.push_str(text.trim_end());
                    out.push('\n');
                }
                line += 1;
            }
            if out.len() > max {
                break;
            }
        }
        s.set_scrollback(keep);
        let cut = out.len() > max;
        if cut {
            let mut end = max;
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            out.truncate(end);
        }
        // ConPTY pads a line with blanks to the width (and so wraps it): the
        // blanks at the end of each line are not the program's.
        let out: Vec<&str> = out.lines().map(str::trim_end).collect();
        (out.join("\n").trim_end_matches('\n').to_string(), cut)
    }

    /// Where the cursor is, as a line that keeps its number when it
    /// scrolls (`scrolled_total() + row`).
    /// The last line with something on it above the cursor: what the pane
    /// printed last, not the line being typed at (a shell at its prompt
    /// gives its last command's last line). A prompt's line (its shell
    /// marks it) is not output: a command that printed nothing gives what
    /// came before it, and a shell that printed only its prompt gives
    /// nothing. `#{pane_last_line}`, at most 200 characters.
    pub fn last_line(&self) -> String {
        self.last_lines(1, false).pop().unwrap_or_default()
    }

    /// The last `n` lines with something on them above the cursor, oldest
    /// first, prompts passed over as in `last_line`, each at most 200
    /// characters. `own`: only what the last command printed, stopping at
    /// its prompt's line (what `done-events` shows with a command).
    pub fn last_lines(&self, n: usize, own: bool) -> Vec<String> {
        let s = self.screen();
        let (row, _) = s.cursor_position();
        let top = s.scrolled_total();
        let rows: Vec<String> = s.rows(0, s.size().1).take(usize::from(row) + 1).collect();
        let at = |i: usize| top + i as u64;
        // The prompts' lines on the screen, all of each, and the rows what
        // was typed at them wrapped onto: none of it is output (marks run
        // oldest first; a prompt can take more than one line, a command
        // more than one row).
        let typed_end = |line: u64| {
            let mut last = line;
            while let Some(i) = last.checked_sub(top).map(|i| i as usize).filter(|&i| i < usize::from(row))
                && continues(&rows[i], s.row_wrapped(i as u16))
            {
                last += 1;
            }
            last
        };
        let prompts: Vec<(u64, u64)> =
            self.marks.iter().rev().take_while(|m| m.line >= top).map(|m| (m.top, typed_end(m.line))).collect();
        let marked = |i: usize| prompts.iter().any(|&(first, last)| (first..=last).contains(&at(i)));
        // The first line of the prompt waiting at the cursor: its lines are
        // neither output nor the command's prompt.
        let now = prompts.iter().find(|&&(_, last)| last == at(usize::from(row))).map(|&(first, _)| first);
        // An empty Enter's prompt is left unmarked (its mark moved down to
        // the next): it reads as the prompt waiting at the cursor now, with
        // what was typed at that since after a blank.
        // A prompt of more lines repeats those above its last as they were.
        let waiting = rows.last().filter(|_| marked(usize::from(row))).map(|l| l.trim());
        let above: Vec<&str> = match now {
            Some(first) => rows[(first.saturating_sub(top) as usize).min(usize::from(row))..usize::from(row)]
                .iter()
                .map(|l| l.trim())
                .collect(),
            None => Vec::new(),
        };
        let empty_enter = |l: &str| {
            above.contains(&l.trim())
                || waiting
                    .and_then(|w| w.strip_prefix(l.trim()))
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
        };
        let mut out = Vec::new();
        for (i, l) in rows[..usize::from(row)].iter().enumerate().rev() {
            if now.is_some_and(|first| at(i) >= first) {
                continue;
            }
            if out.len() >= n || (own && marked(i)) {
                break;
            }
            if !l.trim().is_empty() && !marked(i) && !empty_enter(l) {
                out.push(l.trim_end().replace('\t', " ").chars().take(200).collect());
            }
        }
        out.reverse();
        out
    }

    /// The row a command typed from row `from` ended on, found on the screen
    /// (up to row `to`): the first row by which the rows from `from`, read
    /// together, hold all of `text`. Blanks are left out on both sides, so
    /// where the rows broke the text does not matter. None when it is not
    /// there as typed (a shell that drew something in between).
    ///
    /// Counting the rows from the cursor at delivery (`deliver`) is not
    /// enough on Windows: when a command fills a row exactly, ConPTY may send
    /// the row and the shell's newline in two frames, and then keeps one row
    /// more than a terminal does; the next command is drawn a row lower than
    /// the prompt was seen, and its last row was taken for its output.
    pub fn command_end(&mut self, from: u64, to: u64, text: &str) -> Option<u64> {
        let want: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if want.is_empty() {
            return None;
        }
        let mut seen = String::new();
        for row in from..=to {
            let (line, _) = self.text_between(row, row + 1, 64 * 1024);
            seen.extend(line.chars().filter(|c| !c.is_whitespace()));
            if seen.contains(&want) {
                return Some(row);
            }
        }
        None
    }

    /// Where what was printed last stops: the first line of the prompt
    /// waiting at the cursor (it can take more than one line), else the
    /// cursor's line.
    pub fn prompt_start(&self) -> u64 {
        let cursor = self.cursor_line();
        self.marks.back().filter(|m| m.end.is_none() && m.line == cursor).map_or(cursor, |m| m.top.min(cursor))
    }

    pub fn cursor_line(&self) -> u64 {
        let s = self.parser.screen();
        s.scrolled_total() + u64::from(s.cursor_position().0)
    }

    /// Input from a person or a command acting for one (a paste,
    /// `send-keys`): it also makes the pane busy for its messages.
    pub fn type_input(&mut self, bytes: &[u8]) {
        self.typed(typed_enter(bytes));
        self.write_input(bytes);
    }

    /// Someone typed into the pane (`enter`: an Enter that sends the line
    /// was among it): busy for its messages.
    fn typed(&mut self, enter: bool) {
        // Someone is at the keys: the Enter a message waits for is theirs.
        self.enter = None;
        // Someone sets a free agent to work: where its repository stood.
        if self.actor.mode == super::actor::WorkMode::Ai && self.actor.idle() {
            self.git_base = self.git_head();
        }
        self.actor.input(enter);
    }

    /// A key typed into the pane, as the terminal here gave it (`typing`: a
    /// key pressed, not one let go or a modifier alone, which makes the pane
    /// busy). For a pane here, made into bytes by this system's encoding
    /// (`key_bytes`, the record kept whole: every modifier, key-ups, IME).
    /// For a pane of another machine, read into keepane's keys here, once,
    /// and those sent (`press_key`): no system's form goes between machines.
    /// Whether it is the Enter that sends the line is read from the key.
    pub fn press(&mut self, rec: &crate::ipc::KeyRecord, typing: bool) {
        if self.keys_to.is_some() {
            for r in crate::keys::each_press(*rec) {
                if let Some(key) = crate::keys::key_from_record(&r) {
                    self.press_key(&key, typing);
                }
            }
            return;
        }
        if typing {
            let key = crate::keys::key_from_record(rec);
            self.typed(key.is_some_and(|k| k.code == crate::keys::KeyCode::Enter && !k.shift));
        }
        let bytes = self.key_bytes(rec);
        self.write_input(&bytes);
    }

    /// A key pressed in keepane's own terms (`typing` as for `press`): for a
    /// pane of another machine, sent as it is (`link_proto::Keys`); for one
    /// here, made into what its program reads on this system
    /// (`platform::keys::key_to_pane`: win32-input-mode for ConPTY, VT
    /// elsewhere). Enter sends the line; Shift+Enter is a line break.
    pub fn press_key(&mut self, key: &crate::keys::Key, typing: bool) {
        if typing {
            self.typed(key.code == crate::keys::KeyCode::Enter && !key.shift);
        }
        match &self.keys_to {
            Some(keys) if self.exit_code.is_none() => keys.send(key),
            Some(_) => {}
            None => {
                let bytes = crate::platform::keys::key_to_pane(key, self.parser.screen().application_cursor());
                self.write_input(&bytes);
            }
        }
    }
    /// Type a message into the pane and press Enter: as a paste when the
    /// program asked for bracketed paste, so a text of several lines
    /// arrives as one. (A shell's command of several lines comes here as
    /// one line already: `Message::wrapped`.) For an agent (`enter_later`)
    /// the Enter is left for later (`enter`): the server presses it.
    pub fn deliver(&mut self, text: &str, enter_later: bool) {
        // The rows the command takes as typed, from the cursor on: what the
        // shell prints starts after them. Counted, not read back from the
        // screen, where a row's wrap cannot be told from ConPTY's padding.
        let col = usize::from(self.screen().cursor_position().1);
        let width = unicode_width::UnicodeWidthStr::width(text);
        // The rows it fills. One that ends exactly at the right edge fills
        // just those: its Enter then goes to the next row, where the output
        // begins; but PSReadLine sometimes moves down a row of its own
        // first, so the output may begin one lower, after a blank row, which
        // is not the command's and is dropped from the output
        // (`pane_prompted`; seen on CI: the first line of output lost to a
        // row counted for the command).
        let cols = usize::from(self.cols.max(1));
        let rows = (col + width).div_ceil(cols).max(1) as u64;
        self.delivered_line = Some((self.cursor_line(), self.cursor_line() + rows));
        self.delivered_text = (!text.contains('\n')).then(|| text.to_string());
        let mut bytes = super::input::encode_paste(text, self.screen().bracketed_paste());
        if enter_later {
            self.enter = Some(Enter { typed: std::time::Instant::now(), sent: None, again: false });
        } else {
            bytes.push(b'\r');
        }
        self.write_input(&bytes);
    }
    /// The bytes a typed key is to this pane's program, by this system's
    /// encoding: win32-input-mode for ConPTY on Windows (every modifier and
    /// Shift+Enter as typed), VT elsewhere, following the program's
    /// cursor-key mode. Only for a pane whose program runs here: one of
    /// another machine is sent the key itself (`press`).
    fn key_bytes(&self, rec: &crate::ipc::KeyRecord) -> Vec<u8> {
        crate::platform::keys::to_pane(rec, self.parser.screen().application_cursor())
    }

    pub fn write_input(&mut self, bytes: &[u8]) {
        if self.exit_code.is_some() {
            return;
        }
        // Enter at a prompt: when its command started, should the shell not
        // say so itself.
        if bytes.contains(&b'\r')
            && let Some(m) = self.marks.back_mut().filter(|m| m.start.is_none() && m.end.is_none())
        {
            m.entered.get_or_insert_with(chrono::Local::now);
        }
        if let Err(e) = self.writer.write_all(bytes) {
            log::warn!("pane {} write failed: {e}", self.id);
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        // A pane of another machine is the size it is there
        // (`set_remote_size`): looking at it never resizes it.
        if self.remote.is_some() {
            return;
        }
        let cols = cols.max(1);
        let rows = rows.max(1);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.parser.screen_mut().set_size(rows, cols);
        self.note(super::journal::PaneChange::Size { cols, rows });
        if let Some(r) = self.recorder.as_mut() {
            r.event("r", &format!("{cols}x{rows}"));
        }
        if let Some(m) = &self.master
            && let Err(e) = m.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        {
            log::warn!("pane {} resize failed: {e}", self.id);
        }
        if let Some(c) = &mut self.copy {
            c.cx = c.cx.min(cols - 1);
            c.cy = c.cy.min(rows - 1);
        }
    }

    /// Kill the shell and its whole process tree.
    pub fn kill(&mut self) {
        // Dropping the job terminates every process in it; the killer covers
        // the (unlikely) case where the job could not be created.
        self.job = None;
        if let Some(k) = self.killer.as_mut() {
            let _ = k.kill();
        }
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    /// Total lines of scrollback currently available.
    pub fn scrollback_len(&mut self) -> usize {
        let s = self.parser.screen_mut();
        let cur = s.scrollback();
        s.set_scrollback(usize::MAX);
        let max = s.scrollback();
        s.set_scrollback(cur);
        max
    }

    /// Text of the absolute line `abs` (0 = oldest scrollback line), joined
    /// across soft-wrapped rows is *not* done here; one visual row per call.
    /// One character per cell drawn (a wide one, two columns, once): copy
    /// mode, which counts columns, reads it through `column_spans`.
    pub fn line_text(&mut self, abs: usize) -> (String, bool) {
        let max = self.scrollback_len();
        let rows = self.rows as usize;
        let cols = self.cols;
        // Choose an offset so that `abs` is visible: offset = max - (abs - row).
        let (offset, row) = if abs < max { (max - abs, 0usize) } else { (0, abs - max) };
        if row >= rows {
            return (String::new(), false);
        }
        let s = self.parser.screen_mut();
        let cur = s.scrollback();
        s.set_scrollback(offset);
        let text = s.rows(0, cols).nth(row).unwrap_or_default();
        let wrapped = s.row_wrapped(row as u16);
        s.set_scrollback(cur);
        (text, wrapped)
    }

    /// Find `needle` in everything this pane has on screen and in its
    /// scrollback, newest line first, at most `max` hits.
    ///
    /// Written as one pass rather than a loop over `line_text` because that
    /// recomputes the scrollback length for every line, which turns a search
    /// over a few thousand lines into a few thousand full scans.
    pub fn search(&mut self, needle: &str, max: usize, case_sensitive: bool) -> Vec<(usize, String)> {
        let mut hits = Vec::new();
        if needle.is_empty() || max == 0 {
            return hits;
        }
        let want = if case_sensitive { needle.to_string() } else { needle.to_lowercase() };
        let total = self.scrollback_len();
        let rows = self.rows as usize;
        let cols = self.cols;
        let s = self.parser.screen_mut();
        let keep = s.scrollback();
        // `abs` counts from the oldest scrolled-off line; walk from the
        // newest so the first hits reported are the ones just printed.
        for abs in (0..total + rows).rev() {
            let (offset, row) = if abs < total { (total - abs, 0usize) } else { (0, abs - total) };
            s.set_scrollback(offset);
            let Some(text) = s.rows(0, cols).nth(row) else { continue };
            let hay = if case_sensitive { text.clone() } else { text.to_lowercase() };
            if hay.contains(&want) {
                hits.push((abs, text.trim_end().to_string()));
                if hits.len() >= max {
                    break;
                }
            }
        }
        s.set_scrollback(keep);
        hits
    }

    /// Every line from absolute line `start` to the bottom of the screen,
    /// trailing blanks dropped; with `escapes`, colours and attributes are
    /// kept as escape sequences (`capture-pane -e`, `save-history`). One
    /// pass, for the same reason as `search`: `capture-pane -S -` and
    /// `save-history all` ask for thousands of lines. A picture's cells
    /// (kitty.rs) are blanks unless `pictures` (`save-history`: they come
    /// back with the output on a resume).
    pub fn lines_from(&mut self, start: usize, escapes: bool, join: bool, pictures: bool) -> Vec<String> {
        let total = self.scrollback_len();
        let rows = self.rows as usize;
        let cols = self.cols;
        let s = self.parser.screen_mut();
        let keep = s.scrollback();
        let mut out: Vec<String> = Vec::with_capacity((total + rows).saturating_sub(start));
        // With `join`, a row the terminal wrapped continues the row above
        // it (`capture-pane -J`): one line, as the program printed it.
        let mut continues = false;
        for abs in start..total + rows {
            let (offset, row) = if abs < total { (total - abs, 0usize) } else { (0, abs - total) };
            s.set_scrollback(offset);
            let mut text = if escapes {
                let row = forward_as_spaces(&String::from_utf8_lossy(
                    &s.rows_formatted(0, cols).nth(row).unwrap_or_default(),
                ));
                if pictures { row } else { super::kitty::blank_placeholders(&row) }
            } else {
                s.rows(0, cols).nth(row).unwrap_or_default()
            };
            let wrapped = join && s.row_wrapped(row as u16);
            if !wrapped {
                text.truncate(text.trim_end().len());
            }
            if text.contains('\x1b') && !wrapped {
                text.push_str("\x1b[0m"); // never leak a colour into the next line
            }
            if continues && let Some(last) = out.last_mut() {
                last.push_str(&text);
            } else {
                out.push(text);
            }
            continues = wrapped;
        }
        s.set_scrollback(keep);
        // Trailing blank lines are noise; a line that is only a reset is blank too.
        while out.last().is_some_and(|l| l.is_empty() || l == "\x1b[0m") {
            out.pop();
        }
        out
    }

    /// The directory the pane is in: what its shell announced (the
    /// PowerShell prompt hook, a profile's OSC 7 / 9;9), else the
    /// program's own current directory read from the process, else where
    /// it was started.
    pub fn current_path(&self) -> Option<String> {
        if self.announced {
            return self.cwd.clone();
        }
        self.pid.filter(|_| self.exit_code.is_none()).and_then(crate::proccwd::process_cwd).or_else(|| self.cwd.clone())
    }

    /// The commit the repository its directory is in is at, if any.
    pub fn git_head(&self) -> Option<String> {
        crate::git::find(&self.current_path()?)?.head()
    }

    /// Display name for the status line.
    pub fn display_title(&self) -> &str {
        if self.title.is_empty() { &self.command } else { &self.title }
    }
}

/// A captured line's cursor-forwards (`ESC[nC`: cells never written, as
/// vt100 gives them) as the blanks they stand for. A captured line is text
/// to read, as the plain capture has it: without this, whatever strips the
/// colours (the page, its marks, a copy) loses those columns.
fn forward_as_spaces(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("\x1b[") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        if after.as_bytes().get(digits) == Some(&b'C') {
            let n = after[..digits].parse::<usize>().unwrap_or(1).max(1);
            out.extend(std::iter::repeat_n(' ', n));
            rest = &after[digits + 1..];
        } else {
            out.push_str("\x1b[");
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

impl Drop for Pane {
    fn drop(&mut self) {
        // What it still shows goes to its history log, with anything held.
        if self.log_to.is_some() {
            self.log_take(true);
            self.log_to = None;
        }
        // Field drop order would close the ConPTY before the job; kill first so
        // ClosePseudoConsole never waits on a live process tree.
        self.job = None;
        if self.exit_code.is_none()
            && let Some(k) = self.killer.as_mut()
        {
            let _ = k.kill();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another machine's pane says its mode as that machine does (`There`),
    /// whatever this one's empty copy is; one that said none yet (an older
    /// keepane) the copy's; this machine's pane its own.
    #[test]
    fn another_machines_pane_says_its_mode_as_that_machine_does() {
        let parser = vt100::Parser::new_with_callbacks(24, 80, 0, Callbacks::default());
        let (tx, _rx) = std::sync::mpsc::channel();
        let (keys_tx, _sent) = tokio::sync::mpsc::unbounded_channel();
        let keys = super::super::mirrored::RemoteKeys { pane: 3, tx: keys_tx };
        let mut p = Pane::remote(7, RemotePane { id: 3, at: 0 }, parser, Box::new(std::io::sink()), keys, tx);
        assert_eq!(p.mode_said(), "normal", "nothing said yet: the copy's");
        p.there.mode = "ai".into();
        assert_eq!((p.mode_said(), p.actor.mode.as_str()), ("ai", "normal"), "the copy itself stays as it was");
        p.remote = None;
        assert_eq!(p.mode_said(), "normal", "this machine's: its own");
    }
    /// A key typed into a pane of another machine goes as keepane's key, read
    /// here once from the terminal's record: no system's form crosses (a
    /// Mac's record of Enter, no key code in it, reached PSReadLine as `m`,
    /// 2026-11-29). A key let go or a modifier alone is no key: nothing goes;
    /// a key held (repeat 3) goes three times; nothing once its program ended.
    /// Whether the line was sent is read from the key: Enter sends it, also
    /// as a byte with no key code; Shift+Enter and a letter do not.
    #[test]
    fn a_key_into_a_pane_of_another_machine_goes_as_keepanes_key() {
        use crate::keys::Key as K;
        use crate::link_proto::to_server::Kind;
        let parser = vt100::Parser::new_with_callbacks(24, 80, 0, Callbacks::default());
        let (tx, _rx) = std::sync::mpsc::channel();
        let (keys_tx, mut sent) = tokio::sync::mpsc::unbounded_channel();
        let keys = super::super::mirrored::RemoteKeys { pane: 3, tx: keys_tx };
        let mut p = Pane::remote(7, RemotePane { id: 3, at: 0 }, parser, Box::new(std::io::sink()), keys, tx);
        let rec =
            |vk: u16, ch: u16, down: bool, ctrl: u32| crate::ipc::KeyRecord { down, repeat: 1, vk, sc: 0, ch, ctrl };
        let mut next = || {
            let mut out = Vec::new();
            while let Ok(m) = sent.try_recv() {
                let Some(Kind::Keys(k)) = m.kind else { panic!("{m:?}") };
                assert_eq!(k.pane, 3);
                out.extend(k.keys.iter().filter_map(crate::link_proto::Key::key));
            }
            out
        };
        let name = |n: &str| K::parse(n).unwrap();
        p.press(&rec(0x4C, 'l' as u16, true, 0), true);
        assert_eq!(next(), [name("l")]);
        assert!(p.actor.typing(), "a letter: someone is at the line");
        p.press(&rec(0x4C, 'l' as u16, false, 0), false);
        p.press(&rec(0x10, 0, true, crate::keys::SHIFT_PRESSED), false);
        assert_eq!(next(), [], "a key let go, Shift alone: no key");
        p.press(&crate::ipc::KeyRecord { repeat: 3, ..rec(0x25, 0, true, 0) }, true);
        assert_eq!(next(), [name("Left"), name("Left"), name("Left")], "held: each press");
        p.press(&rec(0x0D, 13, true, crate::keys::SHIFT_PRESSED), true);
        assert_eq!(next(), [name("S-Enter")]);
        assert!(p.actor.typing(), "Shift+Enter is a line break, not the line sent");
        p.press(&rec(0, 13, true, 0), true);
        assert_eq!(next(), [name("Enter")], "a byte 13 with no key code is Enter");
        assert!(!p.actor.typing(), "Enter sent the line");
        p.press(&rec(0, 3, true, 0), true);
        assert_eq!(next(), [name("C-c")], "a byte 3 is C-c");
        p.exit_code = Some(0);
        p.press(&rec(0x4C, 'l' as u16, true, 0), true);
        assert_eq!(next(), [], "its program ended: nothing goes");
    }
    /// The exit waits for the output: the console ended, or (a console that
    /// does not end with its program) quiet for `EXIT_QUIET` from the exit
    /// or the last read after it; at most `EXIT_DRAIN_MOST`.
    #[test]
    fn an_exit_waits_until_the_output_is_read() {
        use std::time::{Duration, Instant};
        // Nothing read for a while before the exit: the quiet is counted from
        // the exit, so it still waits it (before, it returned at once and an
        // `ssh`'s last words, still on their way, were lost).
        let d = Drain::new();
        std::thread::sleep(Duration::from_millis(60));
        let t = Instant::now();
        d.settle(false);
        let took = t.elapsed();
        assert!(took >= EXIT_QUIET && took < EXIT_DRAIN_MOST, "{took:?}");
        // The last words read 30 ms after the exit: the quiet counts from them.
        let d = Drain::new();
        std::thread::sleep(Duration::from_millis(60));
        let reader = d.clone();
        let t = Instant::now();
        let late = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            reader.read();
            t.elapsed()
        });
        d.settle(false);
        let took = t.elapsed();
        let read_at = late.join().unwrap();
        assert!(took >= EXIT_QUIET, "{took:?}");
        if read_at < took {
            // `read` stores whole milliseconds and settle looks every 10 ms.
            assert!(took + Duration::from_millis(3) >= read_at + EXIT_QUIET, "returned {took:?}, read at {read_at:?}");
        }
        // A console that ends with its program waits for its end, quiet or
        // not: here it ends 40 ms after the exit.
        let d = Drain::new();
        std::thread::sleep(Duration::from_millis(60));
        let ender = d.clone();
        let t = Instant::now();
        let end = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            let at = t.elapsed();
            ender.end();
            at
        });
        d.settle(true);
        let took = t.elapsed();
        let ended_at = end.join().unwrap();
        assert!(
            took >= ended_at.min(EXIT_DRAIN_MOST) && took < EXIT_DRAIN_MOST + Duration::from_millis(150),
            "returned {took:?}, ended at {ended_at:?}"
        );
        // Never ending: the most, however quiet.
        let d = Drain::new();
        let t = Instant::now();
        d.settle(true);
        let took = t.elapsed();
        assert!(took >= EXIT_DRAIN_MOST && took < EXIT_DRAIN_MOST + Duration::from_millis(200), "{took:?}");
        // Still reading (15 reads, about 10 ms apart): it returns only once
        // the reads have been quiet for `EXIT_QUIET` (or at the most), never
        // while they come. Checked against when each read really came: a
        // busy runner stretches the sleeps, a gap past `EXIT_QUIET` is quiet
        // by the rule, and the reads can outlast the most (macOS CI,
        // 2026-11-29: 519 ms; then a return at 85 ms after a long gap).
        let d = Drain::new();
        let reader = d.clone();
        let t = Instant::now();
        let feed = std::thread::spawn(move || {
            let mut at = Vec::new();
            for _ in 0..15 {
                reader.read();
                at.push(t.elapsed());
                std::thread::sleep(Duration::from_millis(10));
            }
            at
        });
        std::thread::sleep(Duration::from_millis(5));
        d.settle(false);
        let took = t.elapsed();
        let reads = feed.join().unwrap();
        let last_before = reads.iter().copied().filter(|r| *r <= took).max().unwrap_or_default();
        // `read` stores whole milliseconds and settle looks every 10 ms.
        let leeway = Duration::from_millis(3);
        let quiet = took.saturating_sub(last_before) + leeway >= EXIT_QUIET;
        assert!(quiet || took >= EXIT_DRAIN_MOST, "returned {took:?}, {:?} after a read", took - last_before);
        assert!(took >= Duration::from_millis(50), "waited out the reads: {took:?}");
        assert!(took <= EXIT_DRAIN_MOST + Duration::from_millis(150), "past the most: {took:?}"); // The console ended: at once, even with output still coming in
        // (without the end, that waits the most). Measured against the most,
        // not a few milliseconds: a busy runner can hold the thread 30 ms
        // with nothing to wait for (macOS CI, 2026-11-29: 34 ms).
        let d = Drain::new();
        let reader = d.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        let feed = std::thread::spawn(move || {
            while !stopped.load(std::sync::atomic::Ordering::SeqCst) {
                reader.read();
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        d.end();
        let t = Instant::now();
        d.settle(false);
        let took = t.elapsed();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        feed.join().unwrap();
        assert!(took < EXIT_DRAIN_MOST / 2, "{took:?}");
        // Output that never stops: no longer than the most.
        let d = Drain::new();
        let reader = d.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        let feed = std::thread::spawn(move || {
            while !stopped.load(std::sync::atomic::Ordering::SeqCst) {
                reader.read();
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let t = Instant::now();
        d.settle(false);
        let took = t.elapsed();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        feed.join().unwrap();
        assert!(took >= EXIT_DRAIN_MOST && took < EXIT_DRAIN_MOST + Duration::from_millis(200), "{took:?}");
    }

    /// A message's Enter for an agent: never sooner than 300 ms after the
    /// paste, and only once the pane has been quiet 150 ms, but at 2 s
    /// however busy it is; taken once the pane prints anything; pressed
    /// again only after 2.5 s of nothing at all, then left.
    #[test]
    fn an_agents_enter_waits_for_the_paste_to_settle() {
        use std::time::{Duration, Instant};
        let ms = Duration::from_millis;
        let t0 = Instant::now();
        let e = Enter { typed: t0, sent: None, again: false };
        // The paste's own output 50 ms in: 250 ms to go, then quiet.
        assert_eq!(e.next(t0 + ms(50), t0 + ms(50), 1), EnterNext::Wait(ms(250)));
        // At 300 ms, the pane printed 100 ms ago: 50 ms more of quiet.
        assert_eq!(e.next(t0 + ms(300), t0 + ms(200), 1), EnterNext::Wait(ms(50)));
        assert_eq!(e.next(t0 + ms(350), t0 + ms(200), 1), EnterNext::Press);
        // Never sooner than 300 ms, quiet or not.
        assert_eq!(e.next(t0 + ms(100), t0, 1), EnterNext::Wait(ms(200)));
        assert_eq!(e.next(t0 + ms(200), t0, 1), EnterNext::Wait(ms(100)), "quiet 200 ms, but only 200 ms on");
        // Printing all along: at 2 s all the same, never a wait past it.
        assert_eq!(e.next(t0 + ms(1990), t0 + ms(1980), 1), EnterNext::Wait(ms(10)));
        assert_eq!(e.next(t0 + ms(2000), t0 + ms(1999), 1), EnterNext::Press);
        // Sent at 400 ms with 1 print so far.
        let sent = Enter { sent: Some((t0 + ms(400), 1)), ..e };
        assert_eq!(sent.next(t0 + ms(500), t0 + ms(400), 2), EnterNext::Taken, "anything printed: taken");
        assert_eq!(sent.next(t0 + ms(1400), t0 + ms(400), 1), EnterNext::Wait(ms(200)), "looked at again soon");
        assert_eq!(sent.next(t0 + ms(2850), t0 + ms(400), 1), EnterNext::Wait(ms(50)));
        assert_eq!(sent.next(t0 + ms(2900), t0 + ms(400), 1), EnterNext::Press, "nothing at all: once more");
        let again = Enter { again: true, ..sent };
        assert_eq!(again.next(t0 + ms(2900), t0 + ms(400), 1), EnterNext::GiveUp);
        assert_eq!(again.next(t0 + ms(2900), t0 + ms(400), 3), EnterNext::Taken);
    }

    /// An Enter sends what was typed; one inside a bracketed paste is the
    /// paste's line break.
    #[test]
    fn an_enter_inside_a_paste_sends_nothing() {
        assert!(typed_enter(b"ls\r"));
        assert!(!typed_enter(b"ls"));
        assert!(!typed_enter(b"\x1b[200~one\rtwo\x1b[201~"), "a pasted line break");
        assert!(typed_enter(b"\x1b[200~one\rtwo\x1b[201~\r"), "an Enter after the paste");
        assert!(!typed_enter(b"\x1b[200~one\r"), "a paste not over yet");
        assert!(!typed_enter(b""));
    }

    #[test]
    fn a_captured_line_has_blanks_not_cursor_moves() {
        assert_eq!(forward_as_spaces("\x1b[C\x1b[32m<# x\x1b[0m"), " \x1b[32m<# x\x1b[0m");
        assert_eq!(forward_as_spaces("a\x1b[3Cb"), "a   b");
        assert_eq!(forward_as_spaces("a\x1b[0Cb"), "a b", "0 is 1, as a terminal reads it");
        // Anything else stays as it was.
        for s in ["\x1b[93mx\x1b[0m", "\x1b[12;3H", "\x1b[?25l", "\x1b[", "plain", "\x1b[3", "\x1b[3;4C"] {
            assert_eq!(forward_as_spaces(s), s);
        }
    }

    /// A shell whose prompt is `>`: cmd, or sh.
    fn prompt_shell() -> Vec<String> {
        if cfg!(windows) {
            vec!["cmd.exe".into(), "/q".into(), "/k".into(), "prompt $g".into()]
        } else {
            vec!["/bin/sh".into(), "-c".into(), "PS1='> ' exec /bin/sh -i".into()]
        }
    }

    /// A program that prints a line and exits at once (an `ssh` that could
    /// not connect): its exit comes after that line, every time of 20. The
    /// race it guards against is rare here (an exit told without waiting
    /// failed 1 run of 3 on Linux); `an_exit_waits_until_the_output_is_read`
    /// holds the waiting itself.
    #[test]
    fn the_last_line_comes_before_the_exit() {
        let argv: Vec<String> = if cfg!(windows) {
            vec!["cmd.exe".into(), "/c".into(), "echo last-line-printed".into()]
        } else {
            vec!["/bin/sh".into(), "-c".into(), "echo last-line-printed".into()]
        };
        for round in 0..20 {
            let (tx, rx) = channel();
            let _pane = Pane::spawn(40 + round, &argv, None, 80, 5, 10, &[], tx).unwrap();
            let mut seen = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                assert!(Instant::now() < deadline, "round {round}: no exit");
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(PaneEvent::Output(_, _, b)) => seen.extend_from_slice(&b),
                    Ok(PaneEvent::Exit(..)) => break,
                    _ => {}
                }
            }
            let text = String::from_utf8_lossy(&seen);
            assert!(text.contains("last-line-printed"), "round {round}: the exit came first; read: {text:?}");
        }
    }

    /// A program that exits at once.
    fn exits_at_once() -> Vec<String> {
        if cfg!(windows) {
            vec!["cmd.exe".into(), "/c".into(), "exit".into()]
        } else {
            vec!["/bin/sh".into(), "-c".into(), "exit".into()]
        }
    }
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    fn pump(
        pane: &mut Pane,
        rx: &std::sync::mpsc::Receiver<PaneEvent>,
        until: impl Fn(&Pane) -> bool,
        timeout: Duration,
    ) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if until(pane) {
                return true;
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(PaneEvent::Output(_, _, b)) => pane.process_output(&b),
                Ok(PaneEvent::Exit(_, _, c)) => pane.exit_code = Some(c),
                Ok(PaneEvent::Input(_, b)) => pane.write_input(&b),
                Err(_) => {}
            }
        }
        until(pane)
    }

    /// Two processes one after the other in one ConPTY: the first (a
    /// printer) exits and the second sees a console with its text in it.
    /// ConPTY asks the terminal where the cursor is (`ESC[6n`) while a
    /// process starts and holds it until answered: that answer is what the
    /// server's screen model gives while it keeps running, and what this
    /// test gives by hand. (Waiting for the printer on the server thread
    /// deadlocked exactly there.)
    #[cfg(windows)]
    #[test]
    fn a_first_process_can_exit_and_a_second_can_follow() {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};
        use std::io::{Read as _, Write as _};
        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let sink = got.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let mut first = CommandBuilder::new("cmd.exe");
        first.args(["/d", "/c", "echo hello-from-first"]);
        let mut child = pair.slave.spawn_command(first).unwrap();
        let started = std::time::Instant::now();
        let mut exited = None;
        let mut answered = false;
        while started.elapsed() < Duration::from_secs(5) {
            if !answered && got.lock().unwrap().windows(4).any(|w| w == b"\x1b[6n") {
                writer.write_all(b"\x1b[1;1R").unwrap();
                answered = true;
            }
            match child.try_wait() {
                Ok(Some(s)) => {
                    exited = Some(s.exit_code());
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => panic!("try_wait: {e}"),
            }
        }
        assert!(answered, "ConPTY asked for the cursor position");
        assert_eq!(
            exited,
            Some(0),
            "the first process exits ({:?} so far)",
            String::from_utf8_lossy(&got.lock().unwrap())
        );
        let mut second = CommandBuilder::new("cmd.exe");
        second.args(["/d", "/c", "echo hello-from-second"]);
        let mut child2 = pair.slave.spawn_command(second).unwrap();
        let _ = child2.wait();
        std::thread::sleep(Duration::from_millis(300));
        let text = String::from_utf8_lossy(&got.lock().unwrap()).to_string();
        assert!(text.contains("hello-from-first") && text.contains("hello-from-second"), "{text:?}");
    }

    /// A test's binary finds keepane in `target/debug` wherever cargo put
    /// the test under it: `deps/`, or `build/keepane/<hash>/out/`.
    #[test]
    fn the_keepane_a_test_runs_is_found_above_it_at_any_depth() {
        let root = std::env::temp_dir().join(format!("keepane-above-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let debug = root.join("debug");
        let name = format!("keepane{}", std::env::consts::EXE_SUFFIX);
        let old = debug.join("deps").join("keepane-1234");
        let new = debug.join("build").join("keepane").join("1234").join("out").join("keepane-1234");
        std::fs::create_dir_all(new.parent().unwrap()).unwrap();
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        assert_eq!(keepane_above(&new), None, "none there yet");
        std::fs::write(debug.join(&name), b"").unwrap();
        assert_eq!(keepane_above(&old), Some(debug.join(&name)));
        assert_eq!(keepane_above(&new), Some(debug.join(&name)));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// What ConPTY passes through of what a process prints: the marker a
    /// resumed pane's printer ends with must come out the other side.
    #[cfg(windows)]
    #[test]
    fn conpty_passes_the_replay_marker_through() {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};
        use std::io::{Read as _, Write as _};
        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows: 24, cols: 80, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut reader = pair.master.try_clone_reader().unwrap();
        let mut writer = pair.master.take_writer().unwrap();
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let sink = got.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });
        let text = format!("before{REPLAY_MARKER}after\r\n");
        let path = std::env::temp_dir().join(format!("keepane-marker-test-{}.txt", std::process::id()));
        std::fs::write(&path, &text).unwrap();
        let mut cmd = CommandBuilder::new(helper_exe().expect("keepane.exe (KEEPANE_EXE or beside the tests)"));
        cmd.arg("__replay");
        cmd.arg(&path);
        cmd.env("KEEPANE_REPLAY_NO_WAIT", "1");
        let mut child = pair.slave.spawn_command(cmd).unwrap();
        let started = std::time::Instant::now();
        let mut answered = false;
        while started.elapsed() < Duration::from_secs(10) {
            if !answered && got.lock().unwrap().windows(4).any(|w| w == b"\x1b[6n") {
                writer.write_all(b"\x1b[1;1R").unwrap();
                answered = true;
            }
            if let Ok(Some(_)) = child.try_wait() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(200));
        let out = got.lock().unwrap().clone();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("before") && text.contains("after"), "{text:?}");
        assert!(
            out.windows(REPLAY_MARKER.len()).any(|w| w == REPLAY_MARKER.as_bytes()),
            "marker through ConPTY: {text:?}"
        );
    }

    /// Where the pty keeps no screen, a resumed pane's saved output is on
    /// keepane's screen before the program starts, and the program starts
    /// at once (no printer in between).
    #[cfg(unix)]
    #[test]
    fn saved_output_goes_straight_onto_the_screen() {
        let (tx, _rx) = channel();
        let argv = prompt_shell();
        let replay = Some("saved-one\r\nsaved-two\r\n".to_string());
        let p = Pane::spawn_replaying(14, &argv, None, 30, 6, 10, &[], tx, replay).unwrap();
        assert!(!p.is_pending());
        let text = p.screen().contents();
        assert!(text.starts_with("saved-one\nsaved-two"), "{text:?}");
        assert_eq!(p.screen().cursor_position(), (2, 0));
    }

    /// The screen model keeps what a resize pushes off the screen: shrunk,
    /// the top lines go to the scrollback; grown, they come back.
    #[test]
    fn shrinking_keeps_lines_in_scrollback_and_growing_brings_them_back() {
        let mut p = vt100::Parser::new(10, 40, 100);
        for i in 1..=8 {
            p.process(format!("line-{i}\r\n").as_bytes());
        }
        p.process(b"prompt>");
        assert_eq!(p.screen().cursor_position(), (8, 7));
        // 10 -> 4 rows: the cursor (row 8) needs 5 rows above it gone.
        p.screen_mut().set_size(4, 40);
        assert_eq!(p.screen().cursor_position(), (3, 7));
        assert_eq!(p.screen().contents().lines().filter(|l| !l.trim().is_empty()).count(), 4);
        assert!(p.screen().contents().contains("line-8") && p.screen().contents().contains("prompt>"));
        {
            let s = p.screen_mut();
            s.set_scrollback(usize::MAX);
            assert_eq!(s.scrollback(), 5, "five lines went to the scrollback, none were lost");
            s.set_scrollback(0);
        }
        {
            let s = p.screen_mut();
            s.set_scrollback(5);
            assert_eq!(s.rows(0, 40).next().unwrap().trim_end(), "line-1", "the oldest line is at the top of it");
            s.set_scrollback(0);
            assert_eq!(s.rows(0, 40).next().unwrap().trim_end(), "line-6", "the screen starts where it left off");
        }
        // 4 -> 10 rows: blank rows below, as the console behind a ConPTY
        // does it; nothing is lost, the scrollback keeps the five.
        p.screen_mut().set_size(10, 40);
        assert_eq!(p.screen().cursor_position(), (3, 7));
        assert_eq!(p.screen().rows(0, 40).next().unwrap().trim_end(), "line-6");
        {
            let s = p.screen_mut();
            s.set_scrollback(usize::MAX);
            assert_eq!(s.scrollback(), 5);
            s.set_scrollback(0);
        }
        // Typing goes on where it left off.
        p.process(b" typed");
        assert!(
            p.screen().contents().lines().nth(3).unwrap().starts_with("prompt> typed"),
            "{}",
            p.screen().contents()
        );
    }

    #[cfg(windows)]
    #[test]
    fn announced_paths_may_be_quoted() {
        // Windows Terminal's PowerShell snippet: ESC]9;9;"C:\Users\me"ESC\
        assert_eq!(path_from_announced("\"C:\\Users\\me\"").as_deref(), Some("C:\\Users\\me"));
        assert_eq!(path_from_announced(" \"D:/x\" ").as_deref(), Some("D:\\x"));
        assert_eq!(path_from_announced("C:\\x").as_deref(), Some("C:\\x"));
        assert_eq!(path_from_announced("\"\""), None);
    }

    #[cfg(unix)]
    #[test]
    fn announced_directories_are_taken_when_they_are_here() {
        let tmp = std::env::temp_dir().join(format!("keepane-announced {}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let t = tmp.to_string_lossy().into_owned();
        let url = format!("file://some-host{}", t.replace(' ', "%20"));
        assert_eq!(path_from_announced(&url).as_deref(), Some(t.as_str()));
        assert_eq!(path_from_announced(&format!("\"{t}\"")).as_deref(), Some(t.as_str()));
        // Not a directory here (a remote shell's), not absolute, not a path.
        assert_eq!(path_from_announced("file://far/definitely/not/here/xyz"), None);
        assert_eq!(path_from_announced("C:\\src"), None);
        assert_eq!(path_from_announced(""), None);
        assert_eq!(path_from_announced("file://"), None);
        let _ = std::fs::remove_dir(&tmp);
    }

    /// A pane started with a name taken away has none of it, though the
    /// server's own environment (this test's) holds it.
    #[test]
    fn a_pane_starts_without_a_name_taken_away() {
        unsafe { std::env::set_var("KEEPANE_TEST_INHERITED_PANE", "from-the-server") };
        let (tx, rx) = channel();
        let argv: Vec<String> = if cfg!(windows) {
            ["cmd.exe", "/c", "echo [%KEEPANE_TEST_INHERITED_PANE%] & ping -n 3 127.0.0.1 > nul"]
                .map(String::from)
                .to_vec()
        } else {
            ["/bin/sh", "-c", "echo \"[$KEEPANE_TEST_INHERITED_PANE]\"; sleep 2"].map(String::from).to_vec()
        };
        // On Windows in another case: the same variable there.
        let name = if cfg!(windows) { "keepane_test_inherited_pane" } else { "KEEPANE_TEST_INHERITED_PANE" };
        let env = [(name.to_string(), None)];
        let mut p = Pane::spawn(15, &argv, None, 60, 4, 100, &env, tx).unwrap();
        // cmd.exe leaves an unset %NAME% as it is; sh, empty.
        let gone = if cfg!(windows) { "[%KEEPANE_TEST_INHERITED_PANE%]" } else { "[]" };
        let found = pump(&mut p, &rx, |p| p.screen().contents().contains('['), Duration::from_secs(10));
        let seen = p.screen().contents();
        unsafe { std::env::remove_var("KEEPANE_TEST_INHERITED_PANE") };
        assert!(found && seen.contains(gone) && !seen.contains("from-the-server"), "{seen:?}");
    }

    #[test]
    fn cmd_echo_roundtrip() {
        let (tx, rx) = channel();
        let argv = prompt_shell();
        let mut p = Pane::spawn(1, &argv, None, 80, 24, 100, &[], tx).unwrap();
        assert!(pump(&mut p, &rx, |p| p.screen().contents().contains('>'), Duration::from_secs(10)), "no prompt");
        p.write_input(b"echo hello-keepane\r");
        assert!(
            pump(&mut p, &rx, |p| p.screen().contents().matches("hello-keepane").count() >= 2, Duration::from_secs(10)),
            "no echo: {:?}",
            p.screen().contents()
        );
        p.write_input(b"exit\r");
        assert!(pump(&mut p, &rx, |p| p.exit_code.is_some(), Duration::from_secs(10)), "no exit");
        assert_eq!(p.exit_code, Some(0));
    }

    #[test]
    fn resize_reaches_child() {
        let (tx, rx) = channel();
        let argv = prompt_shell();
        let mut p = Pane::spawn(2, &argv, None, 80, 24, 100, &[], tx).unwrap();
        assert!(pump(&mut p, &rx, |p| p.screen().contents().contains('>'), Duration::from_secs(10)));
        p.resize(100, 30);
        assert_eq!(p.screen().size(), (30, 100));
        // The size the program sees: `mode con` prints it, and `stty size`.
        p.write_input(if cfg!(windows) { b"mode con\r".as_slice() } else { b"stty size\r".as_slice() });
        // `mode con` output is localized; check the numbers at line ends.
        let has = |p: &Pane, n: &str| p.screen().contents().lines().any(|l| l.trim_end().ends_with(n));
        assert!(
            // `mode con`: rows and columns on lines of their own; `stty size`: "30 100".
            pump(
                &mut p,
                &rx,
                |p| if cfg!(windows) { has(p, "100") && has(p, "30") } else { has(p, "30 100") },
                Duration::from_secs(10)
            ),
            "{:?}",
            p.screen().contents()
        );
        p.kill();
        assert!(pump(&mut p, &rx, |p| p.exit_code.is_some(), Duration::from_secs(10)));
    }

    #[test]
    fn kill_takes_grandchildren_down() {
        let (tx, rx) = channel();
        // The shell starts ping (a grandchild of keepane) and waits for it.
        let argv = prompt_shell();
        let mut p = Pane::spawn(9, &argv, None, 80, 24, 100, &[], tx).unwrap();
        assert!(pump(&mut p, &rx, |p| p.screen().contents().contains('>'), Duration::from_secs(10)));
        let marker = std::env::temp_dir().join(format!("keepane-job-marker-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        // A grandchild that writes the marker three seconds from now.
        let wait = if cfg!(windows) { "ping -n 4 127.0.0.1 > nul & echo done >" } else { "sleep 3; echo done >" };
        p.write_input(format!("{wait} \"{}\"\r", marker.display()).as_bytes());
        std::thread::sleep(Duration::from_millis(500));
        p.kill();
        assert!(pump(&mut p, &rx, |p| p.exit_code.is_some(), Duration::from_secs(10)), "shell did not die");
        // ping would finish after ~3s and write the marker; it must not.
        std::thread::sleep(Duration::from_secs(4));
        assert!(!marker.exists(), "grandchild survived the pane kill");
    }

    /// A wide character straddling the new right edge after a shrink used to
    /// leave a half-wide cell in the last column; the next erase then indexed
    /// past the row (vt100 0.16.2 `Row::clear_wide`). Seen live with a CJK
    /// An inline interface (Codex CLI) keeps a box at the bottom and pushes
    /// its output up through a scroll region that starts at the top row:
    /// what leaves the top goes to the scrollback, in order, and the count of
    /// rows that left moves with it; the box stays. A region lower down
    /// scrolls part of the screen and keeps nothing.
    #[test]
    fn a_region_from_the_top_row_keeps_what_scrolls_off() {
        let mut p = quiet_pane(20, 6, 100);
        p.process_output(b"\x1b[6;1Hbox\x1b[1;4r\x1b[4;1H");
        for i in 1..=10 {
            p.process_output(format!("\r\nline-{i}").as_bytes());
        }
        let s = p.parser.screen_mut();
        // Four blank rows went first, then line-1 to line-6.
        assert_eq!(s.scrollback_rows(), 10);
        assert_eq!(s.scrolled_total(), 10, "the count moves with the scrollback");
        s.set_scrollback(6);
        assert_eq!(s.rows(0, 20).next().unwrap().trim_end(), "line-1");
        s.set_scrollback(0);
        let rows: Vec<String> = s.rows(0, 20).map(|r| r.trim_end().to_string()).collect();
        assert_eq!(rows, ["line-7", "line-8", "line-9", "line-10", "", "box"]);
        // A region from row 3: nothing kept.
        p.process_output(b"\x1b[3;5r\x1b[5;1H");
        for _ in 0..5 {
            p.process_output(b"\r\nmiddle");
        }
        assert_eq!(p.parser.screen_mut().scrollback_rows(), 10);
    }

    /// IME in a 50-column pane.
    #[test]
    fn shrink_through_wide_char_then_erase_does_not_panic() {
        let mut p = vt100::Parser::new(5, 100, 0);
        let line = format!("{}中x", "a".repeat(49)); // 中 occupies cols 49-50
        p.process(line.as_bytes());
        p.screen_mut().set_size(5, 50);
        // Cursor to the last column, erase to end of line, then overwrite.
        p.process(b"\x1b[1;50H\x1b[K\x1b[1;49H\x1b[2X\x1b[1;1H\x1b[P");
        let row: String = p.screen().rows(0, 50).next().unwrap();
        assert!(!row.contains('中'), "{row:?}");
        // The same through a Pane resize (what a split does).
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        let mut pane = Pane::spawn(11, &argv, None, 100, 5, 10, &[], tx).unwrap();
        pane.parser.process(line.as_bytes());
        pane.resize(50, 5);
        pane.parser.process(b"\x1b[1;50H\x1b[K");
        assert_eq!(pane.screen().size(), (5, 50));
    }

    /// A wide character fits in no row of a screen one column wide: it is
    /// left out and the narrow ones around it are kept. A
    /// screen one row high scrolls the row it wraps off the top. Neither
    /// panics (the vendored vt100 counted on both, `KEEPANE-PATCH.md`).
    #[test]
    fn a_narrow_or_low_screen_takes_wide_characters_without_panicking() {
        let mut p = vt100::Parser::new(3, 1, 10);
        p.process("中a中\r\nb".as_bytes());
        assert_eq!(p.screen().contents(), "a\nb");
        // One row: each character past the edge wraps by scrolling.
        for cols in [1, 2, 3] {
            let mut p = vt100::Parser::new(1, cols, 10);
            p.process("ab中cd中中".as_bytes());
            let shown = p.screen().contents();
            let want = if cols == 1 { "d" } else { "中" };
            assert_eq!(shown, want, "{cols} columns");
        }
        // Shrunk to one column with wide characters already on the screen.
        let mut p = vt100::Parser::new(2, 10, 0);
        p.process("中中".as_bytes());
        p.screen_mut().set_size(2, 1);
        p.process("中x".as_bytes());
        assert_eq!(p.screen().size(), (2, 1));
    }

    /// A line feed sent ends its row's line: a row wrapped by text that was
    /// then overwritten with spaces (PSReadLine clearing its grey guess, as
    /// recorded from ConPTY) is not joined to the next. A real wrap stays.
    #[test]
    fn a_line_feed_sent_ends_a_wrapped_row() {
        // 10 columns. The command `cmd` and a guess after it that wraps,
        // the guess cleared with spaces, then Enter: CR LF, the output.
        let mut p = vt100::Parser::new(5, 10, 0);
        p.process(b"PS> cmd\x1b[2;3mGUESS-GUESS\x1b[0m");
        assert!(p.screen().row_wrapped(0), "the guess wrapped the row");
        p.process(b"\x1b[1;8H   \x1b[2;1H        \x1b[1;8H\r\nout\r\n");
        assert!(!p.screen().row_wrapped(0), "Enter ended the command's row");
        let lines: Vec<String> = p.screen().contents().lines().map(|l| l.trim_end().to_string()).collect();
        assert_eq!(lines, ["PS> cmd", "out"]);
        // Text that runs past the edge stays one line, the line feed sent
        // from the row it ran onto.
        let mut p = vt100::Parser::new(5, 10, 0);
        p.process(b"abcdefghijKLM\r\nnext");
        assert!(p.screen().row_wrapped(0) && !p.screen().row_wrapped(1));
        assert_eq!(p.screen().contents(), "abcdefghijKLM\nnext");
    }

    /// A size of 0 (another machine's word for one, a model made before its
    /// size is known) is taken as 1: every `rows - 1` in vt100 counts on it.
    #[test]
    fn a_screen_is_one_by_one_at_least() {
        let mut p = vt100::Parser::new(0, 0, 0);
        assert_eq!(p.screen().size(), (1, 1));
        p.process("hello\r\n中".as_bytes());
        p.screen_mut().set_size(0, 5);
        assert_eq!(p.screen().size(), (1, 5));
        p.process(b"ab");
        let mut pane = quiet_pane(20, 5, 10);
        pane.set_remote_size(0, 0);
        assert_eq!(pane.screen().size(), (1, 1));
        assert_eq!((pane.cols, pane.rows), (1, 1));
    }

    /// A row in the scrollback keeps only the cells written to (vt100
    /// `Row::pack`), yet reads as it did on screen: its text, colours, a
    /// background erased to the end, wide characters, wrapping, typed
    /// spaces; drawn over other text too; and so again after a snapshot.
    #[test]
    fn a_row_reads_from_the_scrollback_as_it_did_on_screen() {
        let lines = [
            "plain".to_string(),
            "\x1b[31mred\x1b[0m then plain".to_string(),
            "\x1b[44mblue to the end\x1b[K\x1b[0m".to_string(),
            "typed spaces   ".to_string(),
            format!("{}中", "x".repeat(37)),
            format!("{}中", "x".repeat(38)),
            format!("{}\x1b[7m \x1b[0m", " ".repeat(39)),
            "y".repeat(55),
            String::new(),
            "\x1b[1;32mlast\x1b[0m".to_string(),
        ];
        let text = lines.join("\r\n") + "\r\n";
        // All of it on a screen tall enough: nothing scrolls off.
        let mut tall = vt100::Parser::new(20, 40, 0);
        tall.process(text.as_bytes());
        let want: Vec<Vec<u8>> = tall.screen().rows_formatted(0, 40).collect();
        let wrapped: Vec<bool> = (0..20).map(|r| tall.screen().row_wrapped(r)).collect();
        let plain: String = (0..20).map(|r| tall.screen().contents_between(r, 0, r, 40) + "\n").collect();
        // The same on a screen 3 rows high: all of it in the scrollback.
        let mut low = vt100::Parser::new(3, 40, 100);
        low.process(text.as_bytes());
        low.process(b"\r\n\r\n\r\n");
        let shown = |p: &mut vt100::Parser| -> (Vec<Vec<u8>>, Vec<bool>, String) {
            let n = p.screen().scrollback_rows();
            let (mut rows, mut wraps, mut text) = (Vec::new(), Vec::new(), String::new());
            for back in (1..=n).rev() {
                p.screen_mut().set_scrollback(back);
                rows.push(p.screen().rows_formatted(0, 40).next().unwrap());
                wraps.push(p.screen().row_wrapped(0));
                text.push_str(&p.screen().contents_between(0, 0, 0, 40));
                text.push('\n');
                assert!((0..40).all(|c| p.screen().cell(0, c).is_some()), "every column has a cell");
                // A client's screen redrawn from other text gets the same.
                let mut over = vt100::Parser::new(3, 40, 0);
                over.process("z".repeat(120).as_bytes());
                let diff = p.screen().contents_diff(over.screen());
                over.process(&diff);
                let drawn: Vec<Vec<u8>> = over.screen().rows_formatted(0, 40).collect();
                assert_eq!(drawn, p.screen().rows_formatted(0, 40).collect::<Vec<_>>(), "redrawn {back} back");
            }
            p.screen_mut().set_scrollback(0);
            (rows, wraps, text)
        };
        let (rows, wraps, text) = shown(&mut low);
        let n = rows.len().min(16);
        assert!(n > lines.len(), "{n} rows kept");
        assert_eq!(&rows[..n], &want[..n], "drawn the same");
        assert_eq!(&wraps[..n], &wrapped[..n], "wrapped the same");
        let kept: Vec<&str> = text.lines().take(n).collect();
        let on_screen: Vec<&str> = plain.lines().take(n).collect();
        assert_eq!(kept, on_screen, "the same text, row by row");
        // Only the cells written to are kept: up to the last one not blank.
        let blank = |c: &vt100::Cell| {
            !c.has_contents()
                && !c.is_wide_continuation()
                && c.fgcolor() == vt100::Color::Default
                && c.bgcolor() == vt100::Color::Default
                && !(c.bold() || c.dim() || c.italic() || c.underline() || c.inverse())
        };
        let written = |r: u16| {
            (0..40).rev().find(|&c| !blank(tall.screen().cell(r, c).unwrap())).map_or(0, |c| usize::from(c) + 1)
        };
        let expect: usize = (0..rows.len() as u16).map(written).sum();
        let cells = low.screen().scrollback_cells();
        assert_eq!(cells, expect, "cells kept for {} rows (all: {})", rows.len(), rows.len() * 40);
        // A snapshot holds the same, and the screen it makes reads the same.
        let snap = low.screen().snapshot();
        let mut back = vt100::Parser::new(1, 1, 0);
        assert!(back.screen_mut().restore(&snap));
        assert_eq!(back.screen().snapshot(), snap, "the same bytes again");
        assert_eq!(back.screen().scrollback_cells(), cells, "kept as few");
        assert_eq!(shown(&mut back), (rows, wraps, text));
    }

    /// A pane fed by hand: its own program exits at once and its output is
    /// never read, so only what the test writes reaches the screen.
    fn quiet_pane(cols: u16, rows: u16, history: usize) -> Pane {
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        Pane::spawn(12, &argv, None, cols, rows, history, &[], tx).unwrap()
    }

    /// A message for an agent leaves its Enter to come; one for a shell
    /// takes it along. Someone typing has the waiting Enter left to them.
    #[test]
    fn an_agents_message_leaves_its_enter_to_come() {
        let mut p = quiet_pane(40, 5, 100);
        p.deliver("for a shell", false);
        assert_eq!(p.enter, None);
        p.deliver("for an agent", true);
        let e = p.enter.expect("its Enter waits");
        assert_eq!((e.sent, e.again), (None, false));
        p.type_input(b"y");
        assert_eq!(p.enter, None, "someone at the keys: theirs");
    }

    #[test]
    fn a_delivered_command_takes_the_rows_it_is_typed_over() {
        let mut p = quiet_pane(10, 5, 100);
        p.process_output(b"PS> ");
        // Up to the right edge exactly: the one row it fills; the output
        // begins on the next (a blank row PSReadLine may add before it is
        // dropped from the output, not counted here).
        p.deliver("abcdef", false);
        assert_eq!(p.delivered_line, Some((0, 1)));
        p.process_output(b"\r\n\r\nPS> ");
        p.deliver("ab", false);
        assert_eq!(p.delivered_line, Some((2, 3)), "short of the edge: its own row");
        p.deliver(&"x".repeat(17), false);
        assert_eq!(p.delivered_line, Some((2, 5)), "4 + 17 columns: over three rows");
    }

    /// What a pane printed last, for the phone's list: above the line being
    /// typed at, blank lines passed over; nothing on a blank screen or one
    /// with only the line being typed at.
    #[test]
    fn the_last_line_is_what_was_printed_last() {
        let mut p = quiet_pane(20, 6, 100);
        assert_eq!(p.last_line(), "");
        p.process_output(b"PS> ");
        assert_eq!(p.last_line(), "", "only the prompt");
        p.process_output(b"cargo test\r\ntests: 42 passed\r\n\r\nPS> ");
        assert_eq!(p.last_line(), "tests: 42 passed");
        p.process_output(b"echo a\tb\r\na\tb\r\nPS> x");
        assert_eq!(p.last_line(), "a       b", "a tab as the screen shows it");
    }

    /// Each column of a row, as the characters drawn in it: one each for
    /// plain text (as before), a wide character in both of its columns, an
    /// accent with the letter it sits on.
    #[test]
    fn a_rows_columns_are_its_characters_as_drawn() {
        assert_eq!(column_spans("ab c"), [0..1, 1..2, 2..3, 3..4], "plain text: a column a character");
        assert_eq!(column_spans("a中b"), [0..1, 1..2, 1..2, 2..3], "中 in both its columns");
        assert_eq!(column_spans("e\u{301}x"), [0..2, 2..3], "é as e and its accent: one column");
        assert_eq!(column_spans("中\u{301}"), [0..2, 0..2], "an accent on a wide character: both columns");
        assert_eq!(column_spans("\u{301}a"), [0..1, 1..2], "an accent first: a column of its own");
        assert!(column_spans("").is_empty());
    }

    /// What was typed: the line after the prompt's column, wide characters
    /// two columns each; nothing when the line ends before the column.
    #[test]
    fn the_command_is_what_follows_the_prompt() {
        assert_eq!(command_of("PS C:\\src> cargo test", 11), "cargo test");
        assert_eq!(command_of("中文> ls -l ", 5), "ls -l", "two wide characters, then '> '");
        assert_eq!(command_of("$ make", 0), "$ make", "no column known: the whole line");
        assert_eq!(command_of("$", 2), "", "the prompt and nothing typed after it");
        // Marked by a real prompt: the column comes with it.
        let mut p = quiet_pane(40, 6, 100);
        p.process_output(format!("PS C:\\> {B}echo hi\r\nhi\r\n{}PS C:\\> {B}", ran(1_000, 3_500, true)).as_bytes());
        assert_eq!(
            p.finished,
            [Finished { command: "echo hi".into(), secs: 2, failed: false, exit: None, code: Some(0), ms: 2500 }]
        );
        // PowerShell's failure is a failure with no code; FTCS gives the code.
        p.process_output(format!("bad\r\n{}PS C:\\> {B}", ran(4_000, 5_000, false)).as_bytes());
        assert_eq!(
            p.finished[1],
            Finished { command: "bad".into(), secs: 1, failed: true, exit: None, code: Some(1), ms: 1000 }
        );
        let mut q = quiet_pane(40, 6, 100);
        q.process_output(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\false\x1b]133;C\x1b\\\r\n\x1b]133;D;3\x1b\\");
        assert_eq!((q.finished[0].failed, q.finished[0].exit, q.finished[0].code), (true, Some(3), Some(3)));
        // A D that says nothing of how it ended: no code at all.
        q.process_output(b"\x1b]133;A\x1b\\$ \x1b]133;B\x1b\\sleep 1\x1b]133;C\x1b\\\r\n\x1b]133;D\x1b\\");
        assert_eq!((q.finished[1].failed, q.finished[1].exit, q.finished[1].code), (false, None, None));
    }

    /// What the journal is told of a pane: every byte, in order, with where
    /// it starts; its sizes; and, as labels on the bytes, the commands its
    /// shell ran and the full-screen programs that took the screen. A
    /// terminal model fed the bytes the same way draws the same screen.
    #[test]
    fn the_journal_is_told_every_byte_and_what_the_bytes_were() {
        use super::super::journal::PaneChange as C;
        let (a, b, c) = ("\x1b]133;A\x07", "\x1b]133;B\x07", "\x1b]133;C\x07");
        let mut p = quiet_pane(40, 6, 100);
        p.changes.take();
        let chunks = [
            format!("{a}$ {b}"),
            format!("ls -l{c}\r\nfile-a\r\n"),
            "file-b\r\n\x1b]133;D;2\x07".to_string(),
            format!("{a}$ {b}vim{c}\r\n\x1b[?1049h\x1b[2J\x1b[Hediting"),
            "\x1b[?1049l\x1b]133;D;0\x07".to_string(),
        ];
        for ch in &chunks {
            p.process_output(ch.as_bytes());
        }
        p.resize(30, 6);
        let got = p.changes.take();
        let labels: Vec<String> = got
            .iter()
            .filter_map(|ch| match ch {
                C::Output { .. } => None,
                C::CommandStart { command, .. } => Some(format!("start {command}")),
                C::CommandEnd { command, exit, .. } => Some(format!("end {command} {exit:?}")),
                C::Fullscreen { on } => Some(format!("full {on}")),
                C::Size { cols, rows } => Some(format!("size {cols}x{rows}")),
                C::Reset { .. } => Some("reset".into()),
                C::Screen { .. } => Some("screen".into()),
                C::Image { id, .. } => Some(format!("picture {id}")),
            })
            .collect();
        assert_eq!(
            labels,
            [
                "start ls -l",
                "end ls -l Some(2)",
                "start vim",
                "full true",
                "full false",
                "end vim Some(0)",
                "size 30x6"
            ]
        );
        // The bytes: all of them, in order, each where the one before ended.
        let mut at = 0;
        let mut all = Vec::new();
        for ch in &got {
            if let C::Output { at: from, bytes } = ch {
                assert_eq!(*from, at);
                at += bytes.len() as u64;
                all.extend_from_slice(bytes);
            }
        }
        assert_eq!(all, chunks.concat().into_bytes());
        // A command's output is the bytes between its start and its end.
        let span = |name: &str| {
            let s = got.iter().find_map(|ch| match ch {
                C::CommandStart { command, at, .. } if command == name => Some(*at),
                _ => None,
            });
            let e = got.iter().find_map(|ch| match ch {
                C::CommandEnd { command, at, .. } if command == name => Some(*at),
                _ => None,
            });
            (s.unwrap() as usize, e.unwrap() as usize)
        };
        let (s, e) = span("ls -l");
        assert_eq!(String::from_utf8_lossy(&all[s..e]), "\r\nfile-a\r\nfile-b\r\n", "exactly what it printed");
        let (s, e) = span("vim");
        assert!(String::from_utf8_lossy(&all[s..e]).ends_with("\x1b[?1049l"), "up to the shell's word");
        // A copy fed the same bytes at the same sizes has the same screen.
        let mut copy = vt100::Parser::new(6, 40, 100);
        copy.process(&all);
        copy.screen_mut().set_size(6, 30);
        assert_eq!(copy.screen().contents_formatted(), p.screen().contents_formatted());
    }

    /// A read is cut right after each shell word that a command starts, and
    /// right before each that one ended; nowhere else.
    #[test]
    fn a_read_is_cut_where_a_command_starts_and_ends() {
        let cut = |s: &str| {
            split_at_marks(s.as_bytes()).iter().map(|p| String::from_utf8_lossy(p).into_owned()).collect::<Vec<_>>()
        };
        assert_eq!(cut("plain \x1b]0;title\x07 text"), ["plain \x1b]0;title\x07 text"], "not a shell mark");
        assert_eq!(cut("$ vim\x1b]133;C\x07\x1b[?1049h"), ["$ vim\x1b]133;C\x07", "\x1b[?1049h"]);
        assert_eq!(cut("a\x1b]633;C\x1b\\b"), ["a\x1b]633;C\x1b\\", "b"]);
        let prompt = "\x1b]133;A\x1b\\$ \x1b]133;B\x07x\x1b]7777;keepane-prompt\x1b\\";
        assert_eq!(cut(prompt), [prompt], "a prompt: not cut");
        // Before a word that a command ended, the PowerShell report too.
        assert_eq!(cut("out\x1b]133;D;0\x07$ "), ["out", "\x1b]133;D;0\x07$ "]);
        assert_eq!(cut("\x1b]633;D\x07"), ["\x1b]633;D\x07"], "nothing before it: one piece");
        assert_eq!(
            cut("x\x1b]7777;keepane-cmd;1;2;1\x1b\\\x1b]133;A\x1b\\"),
            ["x", "\x1b]7777;keepane-cmd;1;2;1\x1b\\\x1b]133;A\x1b\\"]
        );
        assert_eq!(cut("ls\x1b]133;C\x07\x1b]133;D;0\x07"), ["ls\x1b]133;C\x07", "\x1b]133;D;0\x07"]);
        assert_eq!(cut("ls\x1b]133;C"), ["ls\x1b]133;C"], "its end in the next read: not cut");
        assert!(cut("").is_empty());
    }

    /// A command whose program takes the screen in the same read as the
    /// shell's word that it started (`vim`) is still told by what was typed:
    /// it was read off the shell's screen, not the program's.
    #[test]
    fn a_command_whose_program_takes_the_screen_at_once_is_still_named() {
        let (a, b, c) = ("\x1b]133;A\x07", "\x1b]133;B\x07", "\x1b]133;C\x07");
        let mut p = quiet_pane(40, 6, 100);
        p.process_output(format!("{a}$ {b}vim notes{c}\r\n\x1b[?1049h\x1b[2J\x1b[Hediting").as_bytes());
        p.process_output(format!("\x1b[?1049l\x1b]133;D;0\x07{a}$ {b}").as_bytes());
        assert_eq!(p.finished.len(), 1, "{:?}", p.marks);
        assert_eq!(p.finished[0].command, "vim notes");
    }

    /// A command that printed nothing, its end in the same read as the next
    /// prompt, printed nothing: the prompt is not its output.
    #[test]
    fn a_command_that_printed_nothing_has_no_output() {
        use super::super::journal::PaneChange as C;
        let (a, b, c) = ("\x1b]133;A\x07", "\x1b]133;B\x07", "\x1b]133;C\x07");
        let mut p = quiet_pane(40, 6, 100);
        // (bash: the Enter is echoed, then PS0 says the command starts.)
        p.process_output(format!("{a}$ {b}true\r\n{c}\x1b]133;D;0\x07{a}me@host:~/a/long/path$ {b}").as_bytes());
        let got = p.changes.take();
        let start = got.iter().find_map(|ch| matches!(ch, C::CommandStart { .. }).then_some(ch.clone()));
        let end = got.iter().find_map(|ch| matches!(ch, C::CommandEnd { .. }).then_some(ch.clone()));
        match (start, end) {
            (Some(C::CommandStart { at: s, .. }), Some(C::CommandEnd { at: e, exit, .. })) => {
                assert_eq!((e - s, exit), (0, Some(0)));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(p.finished[0].command, "true", "named as before");
    }

    /// The commands a resumed pane prints back are not told again as run.
    #[test]
    fn a_resumed_pane_printing_back_tells_no_commands() {
        use super::super::journal::PaneChange as C;
        let (a, b, c) = ("\x1b]133;A\x07", "\x1b]133;B\x07", "\x1b]133;C\x07");
        let mut p = quiet_pane(40, 6, 100);
        p.pending = Some(PendingStart { argv: Vec::new(), dir: None, env: Vec::new(), path: Default::default() });
        p.process_output(format!("{a}$ {b}make{c}\r\nok\r\n\x1b]133;D;0\x07").as_bytes());
        let got = p.changes.take();
        assert!(got.iter().all(|ch| matches!(ch, C::Output { .. } | C::Reset { .. })), "{got:?}");
        assert!(got.iter().any(|ch| matches!(ch, C::Output { .. })), "the bytes still go");
    }

    /// A command wider than the pane (after a long prompt, a long folder or
    /// host name): told and kept whole, the rows it wrapped onto joined,
    /// whichever way the shell says it ran.
    #[test]
    fn a_command_that_wraps_is_kept_whole() {
        let (a, b, c) = ("\x1b]133;A\x07", "\x1b]133;B\x07", "\x1b]133;C\x07");
        let d = |code: u8| format!("\x1b]133;D;{code}\x1b\\");
        // 20 columns: the prompt takes 25 (two rows), the command 22 more.
        let mut p = quiet_pane(20, 8, 100);
        let prompt = "me@a-long-host:/x/y/z/w$ ";
        p.process_output(
            format!("{a}{prompt}{b}echo two-and-more-words{c}\r\nout\r\n{}{a}{prompt}{b}", d(0)).as_bytes(),
        );
        assert_eq!(p.finished.len(), 1, "{:?}", p.marks);
        assert_eq!(p.finished[0].command, "echo two-and-more-words");
        let m = p.marks.iter().find(|m| m.end.is_some()).unwrap().clone();
        assert_eq!(m.command, "echo two-and-more-words", "the mark keeps it whole too");
        assert_eq!(p.last_output(1000).unwrap().0, "echo two-and-more-words");
        assert_eq!(p.last_lines(5, true), ["out"], "the rows it wrapped onto are not its output");
        assert_eq!(p.last_output(1000).unwrap().1, "out");
        // Running: whole from its start on (the clock shows it so).
        p.process_output(format!("sleep 100 && echo a-long-tail{c}\r\n").as_bytes());
        let running = p.marks.back().unwrap();
        assert!(running.start.is_some() && running.end.is_none());
        assert_eq!(running.command, "sleep 100 && echo a-long-tail");
        // The clock's last command: the running one, all of it.
        assert_eq!(
            super::super::clock::last_command(&p).map(|l| l.command).as_deref(),
            Some("sleep 100 && echo a-long-tail")
        );
        // PowerShell says it ran only once it is over.
        let mut q = quiet_pane(20, 8, 100);
        q.process_output(
            format!(
                "PS C:\\a\\long\\path> {B}Write-Output a-long-one\r\na-long-one\r\n{}PS C:\\a\\long\\path> {B}",
                ran(1_000, 2_000, true)
            )
            .as_bytes(),
        );
        assert_eq!(q.finished[0].command, "Write-Output a-long-one");
    }

    /// A row goes on in the next when the terminal wrapped it, unless it
    /// ends in a blank: ConPTY pads a line to the width and so marks it
    /// wrapped.
    #[test]
    fn a_row_goes_on_when_wrapped_and_not_padded() {
        assert!(continues("echo do", true));
        assert!(!continues("echo do", false), "not wrapped: its own line");
        assert!(!continues("echo done   ", true), "padded to the width: its own line");
        // In a pane: 20 columns of text then more wraps; 3 and 17 blanks
        // then more is a padded line.
        let mut p = quiet_pane(20, 4, 10);
        p.process_output(format!("abcdefghijklmnopqrstUVW\r\nabc{}next", " ".repeat(17)).as_bytes());
        assert!(p.goes_on(0) && !p.goes_on(1));
        assert!(!p.goes_on(2), "padded");
    }

    /// The last lines: `own` stops at the last command's prompt, so what
    /// an earlier command printed is not taken for this one's.
    #[test]
    fn the_last_lines_are_the_last_commands_own() {
        let mut p = quiet_pane(40, 10, 100);
        p.process_output(format!("PS> {B}first\r\nold output\r\n{}PS> {B}", ran(1, 2, true)).as_bytes());
        p.process_output(format!("second\r\none\r\n\r\ntwo\r\nthree\r\n{}PS> {B}", ran(3, 4, true)).as_bytes());
        assert_eq!(p.last_lines(2, true), ["two", "three"]);
        assert_eq!(p.last_lines(9, true), ["one", "two", "three"], "not the first command's output");
        assert_eq!(p.last_lines(9, false), ["old output", "one", "two", "three"]);
        p.process_output(format!("cd x\r\n{}PS> {B}", ran(5, 6, true)).as_bytes());
        assert!(p.last_lines(5, true).is_empty(), "a command that printed nothing");
        assert_eq!(p.last_line(), "three");
    }

    /// bash before 4.4 (macOS's own) has no `PS0`, so no word of a
    /// command's start: Enter at its prompt stands in, for `done-events`
    /// only. An empty Enter is nothing; the stamps stay the shell's.
    #[test]
    fn enter_stands_in_for_a_start_the_shell_does_not_give() {
        let (a, b) = ("\x1b]133;A\x07", "\x1b]133;B\x07");
        let d = |code: u8| format!("\x1b]133;D;{code}\x1b\\");
        let mut p = quiet_pane(40, 8, 100);
        p.process_output(format!("{a}$ {b}").as_bytes());
        p.write_input(b"\r");
        p.process_output(format!("\r\n{}{a}$ {b}", d(0)).as_bytes());
        assert!(p.finished.is_empty(), "an empty Enter ran nothing");
        p.write_input(b"make\r");
        p.write_input(b"\r"); // typed ahead: the first Enter is the start
        p.process_output(format!("make\r\nbuilt\r\n{}{a}$ {b}", d(2)).as_bytes());
        let f = &p.finished;
        assert_eq!(
            (f.len(), f[0].command.as_str(), f[0].secs, f[0].failed, f[0].exit, f[0].code),
            (1, "make", 0, true, Some(2), Some(2))
        );
        // The command's line keeps its mark (stamped, from Enter): the next
        // prompt does not take it, and a command's own lines end there.
        let ran: Vec<&Mark> = p.marks.iter().filter(|m| m.end.is_some()).collect();
        assert_eq!(ran.len(), 1, "one stamp, the command's, not the empty Enter's: {:?}", p.marks);
        assert_eq!(p.last_lines(5, true), ["built"], "its own output, not what came before its prompt");
        // A shell that does say (bash 4.4+, zsh): its word, as before.
        p.finished.clear();
        p.write_input(b"ls\r");
        p.process_output(format!("ls\x1b]133;C\x1b\\\r\nx\r\n{}{a}$ {b}", d(0)).as_bytes());
        assert_eq!(p.finished.len(), 1);
        assert!(p.marks.iter().any(|m| m.end.is_some()), "stamped as before");
    }

    /// With the shell marking its prompts, a prompt's line is not output:
    /// a command that printed nothing, an empty Enter, a fresh shell.
    #[test]
    fn a_prompt_is_not_what_was_printed_last() {
        let mut p = quiet_pane(30, 8, 100);
        p.process_output(format!("PS C:\\> {B}").as_bytes());
        assert_eq!(p.last_line(), "", "a fresh shell: only its prompt");
        p.process_output(b"echo hi\r\nhi\r\n");
        p.process_output(format!("{}PS C:\\> {B}", ran(1, 2, true)).as_bytes());
        assert_eq!(p.last_line(), "hi");
        p.process_output(b"cd src\r\n");
        p.process_output(format!("{}PS C:\\src> {B}", ran(3, 4, true)).as_bytes());
        assert_eq!(p.last_line(), "hi", "cd printed nothing: its prompt line is passed over");
        p.process_output(format!("\r\nPS C:\\src> {B}").as_bytes());
        assert_eq!(p.last_line(), "hi", "an empty Enter's prompt too");
        p.process_output(b"ab");
        assert_eq!(p.last_line(), "hi", "typing at the prompt changes nothing");
        // Output that is only the start of the prompt's first word is still
        // output (a prompt `user@host:~$`, a command printing `user`).
        let mut p = quiet_pane(30, 8, 100);
        p.process_output(format!("user@host:~$ {B}whoami\r\nuser\r\n{}user@host:~$ {B}", ran(1, 2, true)).as_bytes());
        assert_eq!(p.last_line(), "user");
    }

    /// A prompt of more than one line (a path wider than the pane, a prompt
    /// of two lines of its own): what a command printed stops where the next
    /// prompt starts (133;A), not where it ends (133;B, where the next command
    /// is typed); the command is all of what was typed, the prompt left out.
    #[test]
    fn output_stops_where_the_next_prompt_starts() {
        const A: &str = "\x1b]133;A\x1b\\";
        // The PowerShell hook's order: the last command's report, the
        // prompt's start, the prompt, its end.
        let long = "PS C:\\Users\\someone\\long\\path> ";
        let mut p = quiet_pane(30, 12, 100);
        p.process_output(format!("{A}{long}{B}").as_bytes());
        p.process_output(b"echo a\r\nout-1\r\nout-2\r\n");
        p.process_output(format!("{}{A}{long}{B}", ran(1, 2, true)).as_bytes());
        let first = p.marks.iter().find(|m| m.end.is_some()).cloned().unwrap();
        assert_eq!(first.line - first.top, 1, "the prompt took two lines");
        assert_eq!(p.last_output(1000).unwrap(), ("echo a".to_string(), "out-1\nout-2".to_string(), false));
        // Not the last any more: it stops at the next prompt's first line too.
        p.process_output(b"echo b\r\nout-3\r\n");
        p.process_output(format!("{}{A}{long}{B}", ran(3, 4, true)).as_bytes());
        let (_, out, _) = p.output_of(&first, 1000);
        assert_eq!(out, "out-1\nout-2");
        assert_eq!(p.last_output(1000).unwrap().1, "out-3");

        // A prompt of two lines of its own; an empty Enter at it repeats it whole.
        let two = "user@host ~/src\r\n> ";
        let mut p = quiet_pane(40, 12, 100);
        p.process_output(format!("{A}{two}{B}").as_bytes());
        p.process_output(b"make\r\nbuilt\r\n");
        p.process_output(format!("{}{A}{two}{B}", ran(1, 2, true)).as_bytes());
        let want = ("make".to_string(), "built".to_string(), false);
        assert_eq!(p.last_output(1000).unwrap(), want);
        p.process_output(format!("\r\n{A}{two}{B}").as_bytes());
        assert_eq!(p.last_output(1000).unwrap(), want, "the repeated prompt's first line is no output");
        // Nor is it what was printed last, nor where a message's reply ends.
        assert_eq!(p.last_line(), "built");
        assert_eq!(p.last_lines(5, true), ["built"], "the command's own, up to its prompt");
        assert_eq!(p.cursor_line() - p.prompt_start(), 1, "the reply stops above the prompt's first line");

        // A shell that says only where its prompt ends: as before, one line.
        let mut p = quiet_pane(30, 8, 100);
        p.process_output(format!("PS C:\\> {B}echo a\r\nout\r\n{}PS C:\\> {B}", ran(1, 2, true)).as_bytes());
        let m = p.marks.front().cloned().unwrap();
        assert_eq!(m.top, m.line);
        assert_eq!(p.last_output(1000).unwrap().1, "out");
    }

    /// `copy-output`: the last command's own lines, between the command as
    /// typed and the next prompt.
    #[test]
    fn the_last_output_is_the_last_commands_own_lines() {
        let mut p = quiet_pane(30, 8, 100);
        let none = p.last_output(1000).unwrap_err();
        assert!(none.contains("no finished command"), "{none}");
        p.process_output(format!("PS C:\\> {B}").as_bytes());
        p.process_output(b"echo a\r\nout-1\r\nout-2\r\n");
        p.process_output(format!("{}PS C:\\> {B}", ran(1, 2, true)).as_bytes());
        let want = ("echo a".to_string(), "out-1\nout-2".to_string(), false);
        assert_eq!(p.last_output(1000).unwrap(), want);
        // An empty Enter is no command: still the one before.
        p.process_output(format!("\r\nPS C:\\> {B}").as_bytes());
        assert_eq!(p.last_output(1000).unwrap(), want);
        // Cut at the most asked for.
        assert_eq!(p.last_output(3).unwrap(), ("echo a".to_string(), "out".to_string(), true));
        // A command that printed nothing has nothing.
        p.process_output(b"cd x\r\n");
        p.process_output(format!("{}PS C:\\x> {B}", ran(3, 4, true)).as_bytes());
        assert_eq!(p.last_output(1000).unwrap(), ("cd x".to_string(), String::new(), false));
        // A command typed over two rows (the terminal wrapped it): its
        // second row is the command's, not output.
        p.process_output(format!("{}\r\nprinted\r\n", "w".repeat(30)).as_bytes());
        p.process_output(format!("{}PS C:\\x> {B}", ran(5, 6, true)).as_bytes());
        assert_eq!(p.last_output(1000).unwrap(), ("w".repeat(30), "printed".to_string(), false));
        // A full-screen program over it: refused, not its screen read.
        p.process_output(b"\x1b[?1049hvim");
        assert!(p.last_output(1000).unwrap_err().contains("full-screen"));
    }

    /// Copy mode's lines (0 = the oldest kept) and the marks' lines (which
    /// keep counting as the screen scrolls) name the same line.
    #[test]
    fn a_marks_line_is_found_in_copy_modes_count() {
        let mut p = quiet_pane(30, 4, 100);
        p.process_output(format!("PS> {B}echo a\r\nout\r\n{}PS> {B}", ran(1, 2, true)).as_bytes());
        for i in 0..10 {
            p.process_output(format!("filler {i}\r\n").as_bytes());
        }
        let m = p.readable_marks().pop().expect("the command is still readable from the scrollback");
        let abs = p.abs_of_line(m.line).unwrap();
        assert_eq!(p.line_text(abs).0.trim_end(), "PS> echo a");
        // A line below the screen, or scrolled out of what is kept, is none.
        assert_eq!(p.abs_of_line(p.cursor_line() + 4), None);
        let mut q = quiet_pane(30, 4, 2);
        q.process_output(format!("PS> {B}echo a\r\n{}PS> {B}", ran(1, 2, true)).as_bytes());
        let line = q.marks[0].line;
        for i in 0..10 {
            q.process_output(format!("filler {i}\r\n").as_bytes());
        }
        assert_eq!(q.abs_of_line(line), None);
        assert!(q.readable_marks().is_empty());
    }

    /// The command's end read off the screen, wherever it was drawn: here a
    /// row lower than the prompt was seen at delivery (ConPTY, after a
    /// command that filled a row exactly), where counting from the cursor
    /// took its last row for the output.
    #[test]
    fn a_command_is_found_where_it_was_drawn() {
        let mut p = quiet_pane(10, 8, 100);
        p.process_output(b"PS> ");
        p.deliver("abcdefghij", false);
        assert_eq!(p.delivered_line, Some((0, 2)), "4 + 10 columns, counted from the cursor");
        // Drawn from row 1, not 0; then its output and the next prompt.
        p.process_output(b"\x1b[2;5Habcdefghij\r\nout1\r\nPS> ");
        let to = p.cursor_line();
        assert_eq!(p.text_between(2, to, 1000).0, "ghij\nout1", "what counting took");
        assert_eq!(p.command_end(0, to, "abcdefghij"), Some(2));
        assert_eq!(p.text_between(3, to, 1000).0, "out1");
        // Broken at a blank between rows, found all the same.
        let mut p = quiet_pane(10, 8, 100);
        p.process_output(b"PS> echo a\r\nbcd\r\nout\r\nPS> ");
        assert_eq!(p.command_end(0, p.cursor_line(), "echo a bcd"), Some(1));
        // Not there as typed: none, and the count stands.
        assert_eq!(p.command_end(0, p.cursor_line(), "something else"), None);
        assert_eq!(p.command_end(0, p.cursor_line(), " "), None);
    }

    #[test]
    fn a_line_padded_to_the_width_ends_where_a_wrapped_one_goes_on() {
        let mut p = quiet_pane(10, 5, 100);
        // ConPTY's way: a short line padded with blanks to the width (the
        // row counts as wrapped), then a line that really wraps.
        p.process_output(b"PS> cmd   22\r\nabcdefghijklmn\r\nend");
        assert_eq!(p.text_between(0, 4, 1000), ("PS> cmd\n22\nabcdefghijklmn".to_string(), false));
        // Cut at the size asked for, on a character boundary.
        let (text, cut) = p.text_between(0, 4, 5);
        assert!(cut && text.len() <= 5, "{text:?}");
    }

    const B: &str = "\x1b]133;B\x1b\\";

    fn ran(start: i64, end: i64, ok: bool) -> String {
        format!("\x1b]7777;keepane-cmd;{start};{end};{}\x1b\\", ok as u8)
    }

    #[test]
    fn a_command_is_marked_on_its_line_and_follows_it_up() {
        let mut p = quiet_pane(40, 5, 100);
        // Prompt, a command typed at it, its output, the next prompt with
        // the report of the one before.
        p.process_output(format!("PS> {B}").as_bytes());
        p.process_output(b"echo hi\r\nhi\r\n");
        p.process_output(format!("{}PS> {B}", ran(1_000, 4_200, true)).as_bytes());
        assert_eq!(p.marks.len(), 2, "{:?}", p.marks);
        let m = &p.marks[0];
        assert_eq!((m.line, m.exit, m.text.as_str()), (0, Some(0), "PS> echo hi"));
        assert_eq!(m.end.unwrap().timestamp_millis() - m.start.unwrap().timestamp_millis(), 3_200);
        assert_eq!(p.marks[1].end, None, "the prompt now waiting has no command yet");
        let rows: Vec<u16> = p.visible_marks(0).iter().map(|(r, _)| *r).collect();
        assert_eq!(rows, [0]);
        // Output pushes the line into the scrollback: off the live view,
        // on the view scrolled back to it, still the same line.
        p.process_output(b"\r\n1\r\n2\r\n3\r\n4\r\n5\r\n6");
        assert!(p.visible_marks(0).is_empty());
        let top = p.screen().scrolled_total();
        let back = p.visible_marks(top as usize);
        assert_eq!(back.len(), 1, "{back:?}");
        assert_eq!(back[0].0, 0);
        assert_eq!(p.text_at(0).as_deref(), Some("PS> echo hi"));
    }

    #[test]
    fn empty_enters_and_shells_saying_less_leave_no_marks() {
        let mut p = quiet_pane(40, 10, 100);
        // An empty Enter: a second prompt with nothing reported. The first
        // prompt moves rather than a second one piling up.
        p.process_output(format!("PS> {B}\r\nPS> {B}").as_bytes());
        assert_eq!(p.marks.len(), 1);
        assert_eq!(p.marks[0].line, 1);
        // FTCS: a D with no C before it ran nothing; with C it did, and the
        // exit code is kept.
        p.process_output(b"\x1b]133;D;0\x1b\\");
        assert_eq!(p.marks[0].end, None);
        p.process_output(b"false\x1b]133;C\x1b\\\r\n\x1b]133;D;2\x1b\\\x1b]133;A\x1b\\$ ");
        assert_eq!(p.marks[0].exit, Some(2));
        assert_eq!(p.marks[0].text, "PS> false");
        assert!(p.marks[0].start.is_some() && p.marks[0].end.is_some());
        // A full-screen program's OSCs are not the shell's.
        let n = p.marks.len();
        p.process_output(format!("\x1b[?1049h{B}{}", ran(1, 2, true)).as_bytes());
        assert_eq!(p.marks.len(), n);
        assert!(p.visible_marks(0).is_empty(), "nothing is stamped over a full-screen program");
        p.process_output(b"\x1b[?1049l");
        assert_eq!(p.visible_marks(0).len(), 1);
    }

    #[test]
    fn a_line_cleared_or_written_over_loses_its_mark() {
        let mut p = quiet_pane(40, 10, 100);
        p.process_output(format!("PS> {B}ls\r\n{}PS> {B}", ran(1, 2, false)).as_bytes());
        assert_eq!(p.visible_marks(0).len(), 1);
        assert_eq!(p.marks[0].exit, Some(1));
        // Written over in place: still in the list, no longer shown.
        p.process_output(b"\x1b[1;1Hsomething else\x1b[K\x1b[2;1H");
        assert!(p.visible_marks(0).is_empty());
        // `cls` and a prompt at the top again: the old mark goes.
        p.process_output(format!("\x1b[2J\x1b[HPS> {B}").as_bytes());
        assert_eq!(p.marks.len(), 1, "{:?}", p.marks);
        assert_eq!(p.marks[0].end, None);
        // Narrowed, a line shows only its start: still the line when the
        // row is full; a shorter row that happens to begin it is not.
        assert!(still_reads("PS> ec", "PS> echo hi", 6));
        assert!(!still_reads("PS>", "PS> echo hi", 6));
        assert!(!still_reads("PS> xx", "PS> echo hi", 6));
        assert!(still_reads("PS> echo", "PS> echo hi", 9), "cut at a blank");
        assert!(still_reads("PS> 中", "PS> 中文", 7), "cut by width, not chars");
        // A line that scrolled past the whole scrollback cannot be marked.
        let mut p = quiet_pane(40, 3, 2);
        p.process_output(format!("PS> {B}x\r\n1\r\n2\r\n3\r\n4\r\n5\r\n{}PS> {B}", ran(1, 2, true)).as_bytes());
        assert!(p.marks.iter().all(|m| m.end.is_none()), "{:?}", p.marks);
    }

    #[test]
    fn the_history_log_takes_what_scrolls_off_with_command_times() {
        let mut p = quiet_pane(20, 4, 100);
        assert!(!p.log_pending());
        // Output of no command: written as it leaves the screen.
        p.process_output(b"a\r\nb\r\nc\r\nd\r\ne");
        assert_eq!(p.take_log(false), "a\n");
        assert!(!p.log_pending());
        // A command whose output scrolls its own line off: held until it
        // is done, then written after a line of its times.
        p.process_output(format!("\r\nPS> {B}run\r\n1\r\n2\r\n3\r\n4").as_bytes());
        assert_eq!(p.take_log(false), "b\nc\nd\ne\n", "the command line waits");
        p.process_output(format!("\r\n{}PS> {B}", ran(0, 1500, false)).as_bytes());
        let text = p.take_log(false);
        assert!(text.starts_with("── ") && text.ends_with(" · 1.5s · ✗ 1 ──\nPS> run\n1\n"), "{text:?}");
        // A long line the terminal wrapped is one line again; a wrapped
        // row whose rest is still on screen waits for it.
        p.process_output(format!("{}\r\n0123456789012345678901234\r\nz\r\ny\r\nx", ran(2000, 2100, true)).as_bytes());
        let text = p.take_log(false);
        assert!(text.ends_with(" · 100ms · ✓ ──\nPS>\n"), "{text:?}");
        p.process_output(b"\r\nw");
        assert_eq!(p.take_log(false), "0123456789012345678901234\n");
        // Closing takes the screen too, without its blank bottom.
        p.process_output(b"\r\nlast\r\n\r\n");
        let text = p.take_log(true);
        assert_eq!(text, "z\ny\nx\nw\nlast\n");
        assert_eq!(p.take_log(true), "", "nothing twice");
        // A full-screen program's screen is not logged.
        p.process_output(b"\x1b[?1049h1\r\n2\r\n3\r\n4\r\n5\r\n6");
        assert!(!p.log_pending());
        // No scrollback at all: nothing can be read back once scrolled,
        // and that is not reported line after line; the screen still is.
        let mut p = quiet_pane(20, 3, 0);
        for i in 0..10 {
            p.process_output(format!("{i}\r\n").as_bytes());
            assert_eq!(p.take_log(false), "");
        }
        assert_eq!(p.take_log(true), "8\n9\n");
    }

    #[cfg(windows)]
    #[test]
    fn announced_directories_become_windows_paths() {
        let w = path_from_announced;
        assert_eq!(w("file:///C:/Users/x").as_deref(), Some("C:\\Users\\x"));
        assert_eq!(w("file://BOX/C:/Users/x%20y").as_deref(), Some("C:\\Users\\x y"));
        assert_eq!(w("C:\\src").as_deref(), Some("C:\\src"));
        assert_eq!(w("C:/src/a").as_deref(), Some("C:\\src\\a"));
        assert_eq!(w("D:").as_deref(), Some("D:\\"));
        assert_eq!(w("/mnt/c/Users/x").as_deref(), Some("C:\\Users\\x"));
        assert_eq!(w("/mnt/d").as_deref(), Some("D:\\"));
        assert_eq!(w("file://HOST/mnt/c/x").as_deref(), Some("C:\\x"));
        assert_eq!(w("/home/user"), None);
        assert_eq!(w("/mnt/wsl/x"), None);
        assert_eq!(w(""), None);
        assert_eq!(w("file://"), None);
    }

    #[cfg(windows)]
    #[test]
    fn osc_cwd_updates_the_pane() {
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        let mut p = Pane::spawn(12, &argv, Some("C:\\"), 20, 5, 10, &[], tx).unwrap();
        assert_eq!(p.cwd.as_deref(), Some("C:\\"));
        p.process_output(b"\x1b]9;9;C:\\Users\x07");
        assert_eq!(p.cwd.as_deref(), Some("C:\\Users"));
        p.process_output(b"\x1b]7;file://HOST/mnt/c/Windows\x1b\\");
        assert_eq!(p.cwd.as_deref(), Some("C:\\Windows"));
        // A Linux-only path cannot be a Windows working directory: keep the last one.
        p.process_output(b"\x1b]7;file://HOST/home/user\x07");
        assert_eq!(p.cwd.as_deref(), Some("C:\\Windows"));
    }

    #[cfg(unix)]
    #[test]
    fn osc_cwd_updates_the_pane() {
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        let mut p = Pane::spawn(12, &argv, Some("/"), 20, 5, 10, &[], tx).unwrap();
        assert_eq!(p.cwd.as_deref(), Some("/"));
        p.process_output(b"\x1b]7;file://HOST/usr\x1b\\");
        assert_eq!(p.cwd.as_deref(), Some("/usr"));
        p.process_output(b"\x1b]9;9;/tmp\x07");
        assert_eq!(p.cwd.as_deref(), Some("/tmp"));
        // Not a directory here: keep the last one.
        p.process_output(b"\x1b]7;file://far/definitely/not/here/xyz\x07");
        assert_eq!(p.cwd.as_deref(), Some("/tmp"));
    }

    #[test]
    fn the_prompt_marker_says_which_syntax_the_shell_takes() {
        use super::super::actor::Syntax;
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        let mut p = Pane::spawn(13, &argv, None, 20, 5, 10, &[], tx).unwrap();
        assert_eq!(p.syntax, Syntax::PowerShell);
        p.process_output(b"$ \x1b]7777;keepane-prompt;sh\x07");
        assert!(std::mem::take(&mut p.prompted));
        assert_eq!(p.syntax, Syntax::Posix);
        p.process_output(b"PS> \x1b]7777;keepane-prompt\x1b\\");
        assert!(std::mem::take(&mut p.prompted));
        assert_eq!(p.syntax, Syntax::PowerShell, "the shell at the prompt now");
        p.process_output(b"> \x1b]7777;keepane-prompt;fish\x07");
        assert!(std::mem::take(&mut p.prompted));
        assert_eq!(p.syntax, Syntax::Fish);
        // Something else after the word is not keepane's marker.
        p.process_output(b"\x1b]7777;keepane-prompt;nu\x07");
        assert!(!p.prompted);
    }

    /// A program asking the colours (to pick its light or dark look) hears
    /// the theme's: the text (OSC 10), the background (11), xterm's run of
    /// both, a palette entry (4;n), several at once; ended by BEL or ST
    /// alike. A colour the theme leaves to the terminal is not answered.
    #[test]
    fn colour_queries_are_answered_with_the_themes() {
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        let mut p = Pane::spawn(14, &argv, None, 20, 5, 10, &[], tx).unwrap();
        let mut palette = [None; 16];
        palette[1] = Some((0xa6, 0x36, 0x3d));
        palette[15] = Some((0x33, 0x30, 0x2a));
        p.set_query_colours(QueryColours { fg: Some((0x33, 0x30, 0x2a)), bg: Some((0xf0, 0xe7, 0xd2)), palette });
        fn ask(p: &mut Pane, q: &[u8]) -> String {
            p.parser.process(q);
            String::from_utf8(std::mem::take(&mut p.parser.callbacks_mut().responses)).unwrap()
        }
        assert_eq!(ask(&mut p, b"\x1b]11;?\x07"), "\x1b]11;rgb:f0f0/e7e7/d2d2\x1b\\", "the background");
        assert_eq!(ask(&mut p, b"\x1b]10;?\x1b\\"), "\x1b]10;rgb:3333/3030/2a2a\x1b\\", "the text, asked with ST");
        assert_eq!(
            ask(&mut p, b"\x1b]10;?;?\x07"),
            "\x1b]10;rgb:3333/3030/2a2a\x1b\\\x1b]11;rgb:f0f0/e7e7/d2d2\x1b\\",
            "both"
        );
        assert_eq!(ask(&mut p, b"\x1b]4;1;?\x07"), "\x1b]4;1;rgb:a6a6/3636/3d3d\x1b\\", "red");
        assert_eq!(
            ask(&mut p, b"\x1b]4;1;?;15;?;3;?\x07"),
            "\x1b]4;1;rgb:a6a6/3636/3d3d\x1b\\\x1b]4;15;rgb:3333/3030/2a2a\x1b\\"
        );
        assert_eq!(ask(&mut p, b"\x1b]4;99;?\x07\x1b]4;x;?\x07\x1b]4;1\x07"), "", "no such entry, no number, no `?`");
        assert_eq!(
            ask(&mut p, b"\x1b]11;#ffffff\x07\x1b]12;?\x07"),
            "",
            "setting is not asking; 12 (the cursor) not answered"
        );
        // Left to the terminal: no answer, as before.
        p.set_query_colours(QueryColours::default());
        assert_eq!(ask(&mut p, b"\x1b]11;?\x07\x1b]10;?\x07\x1b]4;1;?\x07"), "");
        // The title still set alongside.
        p.process_output(b"\x1b]0;asked\x07\x1b]11;?\x07");
        assert_eq!(p.title, "asked");
    }

    #[test]
    fn dsr_is_answered() {
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        let mut p = Pane::spawn(3, &argv, None, 20, 5, 10, &[], tx).unwrap();
        p.parser.process(b"abc\x1b[6n");
        assert_eq!(p.parser.callbacks().responses, b"\x1b[1;4R");
        p.parser.process(b"\x1b[c");
        assert!(p.parser.callbacks().responses.ends_with(b"\x1b[?62;22c"));
        p.parser.process(b"\x1b]0;My Title\x07\x07");
        p.process_output(b"");
        assert_eq!(p.title, "My Title");
        assert!(p.bell);
    }

    /// A title given by hand (`select-pane -T`) stays when the program sends
    /// the same title again (a prompt that sets it every time); a new title
    /// from the program still wins, as in tmux.
    #[test]
    fn a_repeated_program_title_does_not_undo_a_title_given_by_hand() {
        let (tx, _rx) = channel();
        let argv = prompt_shell();
        let mut p = Pane::spawn(13, &argv, None, 20, 5, 10, &[], tx).unwrap();
        p.process_output(b"\x1b]0;program title\x07");
        assert_eq!(p.title, "program title");
        p.title = "logs".into(); // select-pane -T logs
        p.process_output(b"\x1b]0;program title\x07"); // the next prompt's copy
        assert_eq!(p.title, "logs", "the same title again is not a new one");
        p.process_output(b"\x1b]0;something else\x07");
        assert_eq!(p.title, "something else", "the program changing its title still wins");
    }

    #[test]
    fn scrollback_lines() {
        let (tx, _rx) = channel();
        let argv = exits_at_once();
        let mut p = Pane::spawn(4, &argv, None, 10, 3, 100, &[], tx).unwrap();
        for i in 0..10 {
            p.parser.process(format!("line{i}\r\n").as_bytes());
        }
        // 11 rows written (10 lines + empty), 3 visible -> 8 in scrollback.
        assert_eq!(p.scrollback_len(), 8);
        assert_eq!(p.line_text(0).0.trim_end(), "line0");
        assert_eq!(p.line_text(7).0.trim_end(), "line7");
        assert_eq!(p.line_text(8).0.trim_end(), "line8");
        assert_eq!(p.line_text(10).0.trim_end(), "");
        assert_eq!(p.screen().scrollback(), 0);
    }
}
