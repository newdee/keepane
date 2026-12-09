//! Speaking into a pane from the terminal (docs/design/voice-terminal.md).
//! Right Ctrl held: this machine's microphone records (`crate::mic`); let
//! go, the speech to text (`crate::asr`, as the phone page's) turns it into
//! words, pasted into the pane that had the keys when it began, not sent.
//! Tapped, it records until tapped again; `voice` (a command, for a key of
//! one's own: terminals on macOS and Linux never report Right Ctrl alone)
//! does the same. While it records, a box over that pane shows the sound
//! as a waveform and the status line says for how long; Esc cancels.
//!
//! Right Ctrl with another key is a chord (Right Ctrl+C), not speech: what
//! it began is dropped without a word. The box shows only after
//! `SHOW_AFTER`, so a chord typed briskly draws nothing; the microphone
//! starts at once, so the first words are not lost.

use super::layout::Rect;
use super::render::{self, Cell, Grid, Style};
use super::{ClientId, Event, PaneId, Server};
use crate::format::Segment;
use crate::ipc::KeyRecord;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use vt100::Color;

/// Held longer than this, Right Ctrl is talking while held; shorter, a tap.
pub(super) const HOLD: Duration = Duration::from_millis(300);
/// Held, but less than this recorded: a slip, not sent.
pub(super) const SHORTEST: Duration = Duration::from_millis(500);
/// Drawn only once it has gone on this long (a chord shows nothing).
pub(super) const SHOW_AFTER: Duration = Duration::from_millis(150);
/// A frame this often while it records or is heard (the waveform moves).
pub(super) const FRAME: Duration = Duration::from_millis(50);
/// A microphone that has given no sound by then is given up on (one that
/// opens but never delivers would leave the box up for good).
const OPEN_WAIT: Duration = Duration::from_secs(5);
/// Stopped and sent a little before the speech to text's limit.
const LONGEST: Duration = Duration::from_secs(crate::asr::MAX_SECONDS as u64 - 2);
/// Levels kept for the waveform: more than the widest box shows.
const KEPT: usize = 120;
/// The box: at most this wide, at least this wide to be drawn at all.
const BOX_W: u16 = 60;
const BOX_MIN_W: u16 = 26;
const BOX_H: u16 = 5;

const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_CAPITAL: u16 = 0x14;
const VK_ESCAPE: u16 = 0x1B;
const VK_LWIN: u16 = 0x5B;
const VK_RWIN: u16 = 0x5C;
/// dwControlKeyState: the key is one of the right-hand (enhanced) ones.
const ENHANCED_KEY: u32 = 0x0100;

/// Right Ctrl, alone: the console names it Ctrl, marked as the enhanced one.
pub(super) fn is_right_ctrl(rec: &KeyRecord) -> bool {
    rec.vk == VK_CONTROL && rec.ctrl & ENHANCED_KEY != 0
}

/// A modifier, which held with Right Ctrl is no chord yet.
fn is_modifier(vk: u16) -> bool {
    matches!(vk, VK_SHIFT | VK_CONTROL | VK_MENU | VK_CAPITAL | VK_LWIN | VK_RWIN | 0xA0..=0xA5 | 0x90 | 0x91)
}

/// How a recording ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum End {
    Send,
    /// Held, but let go before `SHORTEST` was recorded.
    Short,
    Cancel,
}

/// Right Ctrl down on a client: since when, whether this press began the
/// recording (else it ends one tapped on), whether another key came with
/// it, and whether there was nothing to begin (speech to text not
/// installed).
pub(super) struct Press {
    at: Instant,
    began: bool,
    chord: bool,
    missing: bool,
}

/// A recording, or one being turned into text.
pub(super) struct Voice {
    pub(super) client: ClientId,
    pub(super) pane: PaneId,
    began: Instant,
    rec: Option<crate::mic::Recording>,
    /// When the microphone gave its first sound.
    opened: Option<Instant>,
    /// Being turned into text since, and how long it was.
    hearing: Option<(Instant, Duration)>,
    levels: VecDeque<f32>,
    level_at: Instant,
    /// Let go before the microphone opened: what to do once it has.
    pending: Option<End>,
    /// Begun by a tap or `voice`: ends at the next.
    tapped: bool,
    generation: u64,
}

impl Voice {
    fn shown(&self) -> bool {
        self.tapped || self.hearing.is_some() || self.began.elapsed() >= SHOW_AFTER
    }

    /// How long it has recorded (or recorded, once heard).
    fn length(&self) -> Duration {
        match (self.hearing, self.opened) {
            (Some((_, len)), _) => len,
            (None, Some(at)) => at.elapsed(),
            (None, None) => Duration::ZERO,
        }
    }

    /// What ends it: a key let go, or the next tap.
    fn how_to_end(&self) -> &'static str {
        if self.hearing.is_some() {
            "Esc drops it"
        } else if self.tapped {
            "Right Ctrl again: to text · Esc cancels"
        } else {
            "let go: to text · Esc cancels"
        }
    }
}

/// What was heard as one line of text: line breaks, tabs and runs of
/// spaces become one space, other control characters go. It is typed
/// into the pane unseen, so nothing in it may act as a key (a line break
/// is Enter where the pane asked for no bracketed paste: cmd never does).
fn one_line(heard: &str) -> String {
    heard
        .split_whitespace()
        .map(|w| w.chars().filter(|c| !c.is_control()).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `m:ss`.
fn clock(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// The spinner's frame now.
fn spin(since: Instant) -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[(since.elapsed().as_millis() / 80) as usize % FRAMES.len()]
}

const RED: Color = Color::Rgb(224, 96, 94);
const RED_DEEP: Color = Color::Rgb(58, 26, 26);
const GREY: Color = Color::Rgb(125, 125, 120);

/// A level's colour: brighter for louder and for newer (`age` 0, the
/// oldest shown, to 1, now); grey once it is being heard.
fn wave_colour(level: f32, age: f32, grey: bool) -> Color {
    if grey {
        let v = (90.0 + level * 40.0) as u8;
        return Color::Rgb(v, v, v.saturating_sub(4));
    }
    let k = 0.45 + 0.55 * age;
    let mix = |hi: f32, lo: f32| (hi * k + lo * (1.0 - k)) as u8;
    Color::Rgb(mix(150.0 + 105.0 * level, 40.0), mix(60.0 + 50.0 * level, 30.0), mix(70.0 + 80.0 * level, 30.0))
}

/// A level as eighths of a cell, never less than one (the line it rests on).
fn eighths(level: f32) -> u8 {
    ((level * 8.0).round() as u8).clamp(1, 8)
}

const LOWER: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

/// The waveform in two rows, mirrored about the line between them: the top
/// row rises from its foot in lower blocks; the bottom row hangs from its
/// head, a lower block drawn inverse (the block in the background's colour,
/// the rest of the cell in the wave's): what a terminal can draw.
fn draw_wave(g: &mut Grid, x: u16, y: u16, w: u16, levels: &VecDeque<f32>, grey: bool) {
    let n = usize::from(w);
    let shown: Vec<f32> = std::iter::repeat_n(0.0, n.saturating_sub(levels.len()))
        .chain(levels.iter().rev().take(n).rev().copied())
        .collect();
    for (i, &level) in shown.iter().enumerate() {
        let k = usize::from(eighths(level));
        let colour = wave_colour(level, i as f32 / (n.max(2) - 1) as f32, grey);
        let cx = x + i as u16;
        g.set(cx, y, Cell::new(LOWER[k], false, Style::colors(colour, Color::Default)));
        let hang = Style { inverse: true, ..Style::colors(colour, Color::Default) };
        g.set(cx, y + 1, Cell::new(LOWER[8 - k], false, hang));
    }
}

/// Where the box goes over pane `p` (at `r`, its cursor on row `cy` of
/// the screen): just above the cursor's line and the row above it (an
/// agent's input box keeps its top edge), else below them, else at the
/// pane's top. None when the pane is too small for it.
fn box_rect(r: Rect, cy: u16) -> Option<Rect> {
    if r.w < BOX_MIN_W + 2 || r.h < BOX_H {
        return None;
    }
    let w = (r.w - 2).min(BOX_W);
    let x = r.x + 1;
    let bottom = r.y + r.h;
    let y = if cy > r.y + BOX_H {
        cy - BOX_H - 1
    } else if cy + 2 + BOX_H <= bottom {
        cy + 2
    } else {
        r.y
    };
    Some(Rect { x, y, w, h: BOX_H })
}

impl Server {
    /// A key for speech, before anything else sees it. True when it was
    /// taken (Esc while recording); Right Ctrl and the keys of a chord go on
    /// as before.
    pub(super) fn voice_key(&mut self, cid: ClientId, rec: &KeyRecord) -> bool {
        if is_right_ctrl(rec) {
            if rec.down {
                // Held, the console repeats it.
                if self.voice_press.contains_key(&cid) {
                    return false;
                }
                let began = self.voice.is_none();
                let missing = began && !self.voice_begin(cid, false);
                self.voice_press.insert(cid, Press { at: Instant::now(), began, chord: false, missing });
            } else if let Some(p) = self.voice_press.remove(&cid)
                && !p.chord
            {
                self.voice_release(cid, p);
            }
            return false;
        }
        if !rec.down || is_modifier(rec.vk) {
            return false;
        }
        // Esc cancels, Right Ctrl held or not (what the box says): no chord.
        if rec.vk == VK_ESCAPE && self.voice.as_ref().is_some_and(|v| v.client == cid) {
            self.voice_end(End::Cancel, false);
            if let Some(c) = self.clients.get_mut(&cid) {
                c.swallow_up.insert(VK_ESCAPE);
            }
            return true;
        }
        if let Some(p) = self.voice_press.get_mut(&cid).filter(|p| !p.chord) {
            p.chord = true;
            if p.began && self.voice.as_ref().is_some_and(|v| v.client == cid) {
                self.voice_end(End::Cancel, true);
            }
        }
        false
    }

    /// `voice`: begins recording into the pane with the keys, or ends the
    /// recording under way (as a tap of Right Ctrl).
    /// Only from a client looking at a session: a key bound to it, or its
    /// command prompt (from a shell, there is no pane on a screen to speak
    /// into, nor a screen to show the recording on).
    pub(super) fn voice_toggle(&mut self, cid: ClientId) -> Result<(), String> {
        if self.clients.get(&cid).and_then(|c| c.session).is_none() {
            return Err("voice: bind it to a key (bind-key F8 voice), or run it from the command prompt".into());
        }
        match &self.voice {
            None => {
                self.voice_begin(cid, true);
            }
            Some(v) if v.client != cid => self.message(cid, "another client is recording"),
            Some(v) if v.hearing.is_none() => self.voice_end(End::Send, false),
            Some(_) => self.message(cid, "still turning the last recording into text"),
        }
        Ok(())
    }

    /// Begins recording into the pane with `cid`'s keys. False when speech
    /// to text is not installed (said now when `tapped`: a key's press says
    /// it once let go alone, not in a chord).
    fn voice_begin(&mut self, cid: ClientId, tapped: bool) -> bool {
        if crate::asr::paths(&self.opts.web_asr_bin, &self.opts.web_asr_model).is_none() {
            if tapped {
                self.voice_missing(cid);
            }
            return false;
        }
        let Some(pane) = self
            .clients
            .get(&cid)
            .and_then(|c| c.session)
            .and_then(|sid| self.session(sid))
            .and_then(|s| s.window())
            .map(|w| w.active)
        else {
            return true;
        };
        match crate::mic::Recording::start() {
            Ok(rec) => {
                // A message left on the status line (the last one's "✓ into")
                // would cover what the status line says of this one.
                if let Some(c) = self.clients.get_mut(&cid) {
                    c.message = None;
                }
                self.voice_generation += 1;
                let now = Instant::now();
                self.voice = Some(Voice {
                    client: cid,
                    pane,
                    began: now,
                    rec: Some(rec),
                    opened: None,
                    hearing: None,
                    levels: VecDeque::new(),
                    level_at: now,
                    pending: None,
                    tapped,
                    generation: self.voice_generation,
                });
            }
            Err(e) => self.message(cid, &format!("cannot record: {e:#}")),
        }
        true
    }

    fn voice_missing(&mut self, cid: ClientId) {
        self.message(cid, "speech to text is not installed: `keepane web voice` installs it (about 515 MB)");
    }

    /// Right Ctrl let go, alone: a tap goes on recording (or ends one tapped
    /// on); held, it is sent, unless it was a slip.
    fn voice_release(&mut self, cid: ClientId, p: Press) {
        if p.missing {
            self.voice_missing(cid);
            return;
        }
        let Some(v) = self.voice.as_mut().filter(|v| v.client == cid) else { return };
        if v.hearing.is_some() {
            return;
        }
        if !p.began {
            self.voice_end(End::Send, false);
        } else if p.at.elapsed() < HOLD {
            v.tapped = true;
        } else {
            match v.opened {
                Some(at) if at.elapsed() >= SHORTEST => self.voice_end(End::Send, false),
                Some(_) => self.voice_end(End::Short, false),
                None => v.pending = Some(End::Short),
            }
        }
    }

    /// Before a frame: the waveform moved on, the microphone's news taken
    /// (open, failed), the longest recording ended. Whether a frame is due
    /// again soon.
    pub(super) fn voice_step(&mut self) -> Option<Duration> {
        let v = self.voice.as_mut()?;
        let mut end = None;
        if let Some(rec) = &v.rec {
            let failed = rec.failed().or_else(|| {
                (v.opened.is_none() && !rec.open() && v.began.elapsed() >= OPEN_WAIT)
                    .then(|| format!("the microphone gave no sound in {} s", OPEN_WAIT.as_secs()))
            });
            if let Some(why) = failed {
                let cid = v.client;
                self.voice = None;
                self.message(cid, &format!("cannot record: {why}"));
                return None;
            }
            if v.opened.is_none() && rec.open() {
                v.opened = Some(Instant::now());
                end = v.pending.take();
            }
            if v.level_at.elapsed() >= FRAME {
                v.level_at = Instant::now();
                v.levels.push_back(if v.opened.is_some() { rec.level() } else { 0.0 });
                if v.levels.len() > KEPT {
                    v.levels.pop_front();
                }
            }
            if v.opened.is_some_and(|at| at.elapsed() >= LONGEST) {
                end = end.or(Some(End::Send));
            }
        }
        if let Some(end) = end {
            self.voice_end(end, false);
        }
        self.voice.is_some().then_some(FRAME)
    }

    /// Ends the recording: dropped (`quiet`: without a word), or sent to the
    /// speech to text, whose words come back as `Event::VoiceHeard`.
    pub(super) fn voice_end(&mut self, end: End, quiet: bool) {
        let Some(mut v) = self.voice.take() else { return };
        let cid = v.client;
        match end {
            End::Cancel if !quiet => self.message(cid, "cancelled"),
            End::Cancel => {}
            End::Short => self.message(cid, "too short: hold Right Ctrl while you speak, let go after"),
            End::Send => {
                let Some(rec) = v.rec.take() else { return };
                let length = v.length();
                let samples = rec.stop();
                let Some(paths) = crate::asr::paths(&self.opts.web_asr_bin, &self.opts.web_asr_model) else {
                    self.voice_missing(cid);
                    return;
                };
                if samples.is_empty() {
                    self.message(cid, "heard nothing: the microphone gave no sound");
                    return;
                }
                let wav = crate::mic::wav_of(&samples);
                let generation = v.generation;
                v.hearing = Some((Instant::now(), length));
                self.voice = Some(v);
                let events = self.events.clone();
                tokio::spawn(async move {
                    // The language is CrispASR's guess: it tells Chinese
                    // from English well (2026-12-09, a sentence of each).
                    let said = crate::asr::global().transcribe(paths, wav, None).await;
                    let _ = events.send(Event::VoiceHeard(generation, said.map_err(|(_, e)| e)));
                });
            }
        }
    }

    /// The words came back: pasted into the pane it began in (kept in the
    /// paste buffer if that pane is gone). A recording cancelled meanwhile
    /// is not pasted.
    pub(super) fn voice_heard(&mut self, generation: u64, said: Result<String, String>) {
        let Some(v) = self.voice.take_if(|v| v.generation == generation) else { return };
        let cid = v.client;
        match said.map(|t| one_line(&t)) {
            Ok(text) if !text.is_empty() => match self.live_pane_mut(v.pane) {
                Some(p) => {
                    let bracketed = p.screen().bracketed_paste();
                    p.type_input(&super::input::encode_paste(&text, bracketed));
                    self.message(cid, &format!("✓ into %{} (Enter sends it)", v.pane));
                }
                None => {
                    self.set_buffer(None, &text, false);
                    self.message(cid, "its pane is gone: the words are in the paste buffer");
                }
            },
            Ok(_) => self.message(cid, "heard no words"),
            Err(e) => self.message(cid, &format!("speech to text: {e}")),
        }
    }

    /// A client gone while it recorded: the recording goes with it.
    pub(super) fn voice_client_gone(&mut self, cid: ClientId) {
        if self.voice.as_ref().is_some_and(|v| v.client == cid) {
            self.voice = None;
        }
        self.voice_press.remove(&cid);
    }

    /// The status line's right side while `cid` records or is heard.
    pub(super) fn voice_status(&self, cid: ClientId) -> Option<Vec<Segment>> {
        let v = self.voice.as_ref().filter(|v| v.client == cid && v.shown())?;
        let (text, fg) = match (v.hearing, v.opened) {
            (Some((since, _)), _) => (format!(" {} to text… ", spin(since)), GREY),
            (None, None) => (" ◌ opening the microphone… ".to_string(), RED),
            (None, Some(_)) => (format!(" ● {} → %{} ", clock(v.length()), v.pane), RED),
        };
        Some(vec![Segment { text, style: Style { bold: true, ..Style::colors(fg, RED_DEEP) } }])
    }

    /// The box over the pane it goes into, when that pane is on `cid`'s
    /// screen (its rectangle `r`, its cursor's row `cy`).
    pub(super) fn voice_draw(&self, cid: ClientId, g: &mut Grid, panes: &[(PaneId, Rect)]) {
        let Some(v) = self.voice.as_ref().filter(|v| v.client == cid && v.shown()) else { return };
        let Some(&(_, r)) = panes.iter().find(|(id, _)| *id == v.pane) else { return };
        let cy = self.find_pane(v.pane).map_or(r.y + r.h, |p| r.y + p.screen().cursor_position().0);
        let Some(b) = box_rect(r, cy) else { return };
        let grey = v.hearing.is_some();
        let edge = Style::colors(if grey { GREY } else { RED }, Color::Default);
        g.fill(b, Style::default());
        render::draw_frame(g, b, edge);
        let title = match (v.hearing, v.opened) {
            (Some((since, len)), _) => format!(" {} turning into text… {} ", spin(since), clock(len)),
            (None, None) => " ◌ opening the microphone… ".to_string(),
            (None, Some(_)) => format!(" ● recording {} ", clock(v.length())),
        };
        let inner = b.w.saturating_sub(4);
        g.put_str(b.x + 2, b.y, &title, Style { bold: true, ..edge }, inner);
        let target = format!(" → %{} ", v.pane);
        let tw = target.chars().count() as u16;
        if inner > tw + title.chars().count() as u16 {
            g.put_str(b.x + b.w - 2 - tw, b.y, &target, edge, tw);
        }
        draw_wave(g, b.x + 2, b.y + 1, inner, &v.levels, grey);
        let foot =
            if v.opened.is_none() && v.hearing.is_none() { "a moment: speak once it opens" } else { v.how_to_end() };
        g.put_str(b.x + 2, b.y + 3, foot, Style { dim: true, ..Style::default() }, inner);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(vk: u16, down: bool, ctrl: u32) -> KeyRecord {
        KeyRecord { down, repeat: 1, vk, sc: 0, ch: 0, ctrl }
    }

    /// Right Ctrl is Ctrl marked enhanced; Left Ctrl is not; modifiers are
    /// no chord.
    #[test]
    fn right_ctrl_is_told_from_left() {
        assert!(is_right_ctrl(&rec(VK_CONTROL, true, ENHANCED_KEY | 0x04)));
        assert!(!is_right_ctrl(&rec(VK_CONTROL, true, 0x08)), "Left Ctrl");
        assert!(!is_right_ctrl(&rec(0x43, true, ENHANCED_KEY)), "another enhanced key");
        assert!(is_modifier(VK_SHIFT) && is_modifier(0xA3) && !is_modifier(0x43) && !is_modifier(VK_ESCAPE));
    }

    /// The box sits above the cursor's line and the row over it, below
    /// when there is no room above, at the top when neither fits; a pane
    /// too small has none.
    #[test]
    fn the_box_finds_room_by_the_cursor() {
        let r = Rect { x: 10, y: 2, w: 80, h: 30 };
        assert_eq!(box_rect(r, 28), Some(Rect { x: 11, y: 22, w: BOX_W, h: BOX_H }));
        assert_eq!(box_rect(r, 4), Some(Rect { x: 11, y: 6, w: BOX_W, h: BOX_H }), "below");
        let low = Rect { x: 0, y: 0, w: 40, h: 8 };
        assert_eq!(box_rect(low, 4), Some(Rect { x: 1, y: 0, w: 38, h: BOX_H }), "neither: the top");
        assert_eq!(box_rect(Rect { x: 0, y: 0, w: 27, h: 30 }, 20), None, "too narrow");
        assert_eq!(box_rect(Rect { x: 0, y: 0, w: 80, h: 4 }, 2), None, "too low");
    }

    /// Two rows mirrored: the top a lower block of the level's eighths, the
    /// bottom the rest of the cell inverse; silence a thin line; the newest
    /// at the right.
    #[test]
    fn the_wave_is_drawn_in_cells() {
        let mut g = Grid::new(6, 2);
        let levels: VecDeque<f32> = [0.0, 0.5, 1.0].into_iter().collect();
        draw_wave(&mut g, 0, 0, 4, &levels, false);
        let top: Vec<&str> = (0..4).map(|x| g.get(x, 0).text()).collect();
        let bottom: Vec<&str> = (0..4).map(|x| g.get(x, 1).text()).collect();
        assert_eq!(top, ["▁", "▁", "▄", "█"], "padded with silence on the left");
        assert_eq!(bottom, ["▇", "▇", "▄", " "]);
        assert!(g.get(3, 1).style.inverse && !g.get(3, 0).style.inverse);
        assert_eq!(g.get(4, 0).text(), " ", "nothing past its width");
        // Newer is brighter; heard, grey.
        let (Color::Rgb(old, ..), Color::Rgb(new, ..)) = (wave_colour(0.5, 0.0, false), wave_colour(0.5, 1.0, false))
        else {
            panic!("rgb")
        };
        assert!(new > old);
        assert!(matches!(wave_colour(1.0, 1.0, true), Color::Rgb(r, g, _) if r == g));
    }

    /// Nothing heard may act as a key: line breaks (Enter), tabs, Esc and
    /// the rest go; words and their spacing stay, Chinese included.
    #[test]
    fn what_was_heard_is_typed_as_one_line() {
        assert_eq!(one_line(" 帮我看一下,然后补一个测试。 "), "帮我看一下,然后补一个测试。");
        assert_eq!(one_line("first line\nsecond\r\nthird\rfourth"), "first line second third fourth");
        assert_eq!(one_line("a\tb   c"), "a b c");
        assert_eq!(one_line("x\x1b[2Jy \x03z\x7f"), "x[2Jy z");
        assert_eq!(one_line("\n\r\t \x1b"), "");
        assert!(!one_line("rm -rf x\n").contains(['\r', '\n']));
    }

    #[test]
    fn clock_and_eighths() {
        assert_eq!(clock(Duration::from_millis(3_900)), "0:03");
        assert_eq!(clock(Duration::from_secs(118)), "1:58");
        assert_eq!((eighths(0.0), eighths(0.5), eighths(1.0), eighths(2.0)), (1, 4, 8, 8));
    }
}
