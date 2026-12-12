//! How `clock-mode` draws the time (`clock-mode-face`): big digits in solid
//! blocks (`blocks`, the default), rounded thin-and-thick digits (`smooth`),
//! a seven-segment display with its unlit segments faint (`segments`), or a
//! dial with hands (`analog`).
//!
//! The digital faces share one grid: each character is 6 by 10 dots drawn
//! in 3 by 5 cells, a quarter of a cell to a dot (`▘` `▄` `▟` ...), so all
//! three take the room the blocks always took. When the minute turns, a
//! digit that changes rolls up to the next one (`roll`).
//!
//! The dial is drawn in braille, 2 by 4 dots to a cell, 18 by 9 cells.

use super::layout::Rect;
use super::render::{Cell, Grid, Style};
use chrono::Timelike;
use std::time::Duration;
use vt100::Color;

/// How the time is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Face {
    #[default]
    Blocks,
    Smooth,
    Segments,
    Analog,
}

impl Face {
    pub const ALL: [Face; 4] = [Face::Blocks, Face::Smooth, Face::Segments, Face::Analog];

    /// Its name, as `clock-mode-face` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Face::Blocks => "blocks",
            Face::Smooth => "smooth",
            Face::Segments => "segments",
            Face::Analog => "analog",
        }
    }

    /// The face of that name; any other is the blocks.
    pub fn named(name: &str) -> Face {
        Face::ALL.into_iter().find(|f| f.name() == name).unwrap_or_default()
    }

    /// The cells it takes for `time` ("12:34"): columns, rows.
    pub fn size(self, time: &str) -> (u16, u16) {
        match self {
            Face::Analog => (DIAL_W, DIAL_H),
            _ => (time.chars().count() as u16 * PITCH, ROWS),
        }
    }
}

/// A character's cells, and the columns from one character to the next.
const COLS: u16 = 3;
const ROWS: u16 = 5;
const PITCH: u16 = 4;

/// A character in dots: 10 rows of 6, the leftmost the highest bit.
type Dots = [u8; 10];

/// How long the digits roll when the minute turns, and the time between
/// two frames while they do.
pub const ROLL: Duration = Duration::from_millis(300);
const ROLL_FRAME: Duration = Duration::from_millis(40);

/// The blocks' digits, 3 by 5, each dot a whole cell.
const BLOCKS: [[u8; 5]; 10] = [
    [0b111, 0b101, 0b101, 0b101, 0b111], // 0
    [0b010, 0b110, 0b010, 0b010, 0b111], // 1
    [0b111, 0b001, 0b111, 0b100, 0b111], // 2
    [0b111, 0b001, 0b111, 0b001, 0b111], // 3
    [0b101, 0b101, 0b111, 0b001, 0b001], // 4
    [0b111, 0b100, 0b111, 0b001, 0b111], // 5
    [0b111, 0b100, 0b111, 0b101, 0b111], // 6
    [0b111, 0b001, 0b001, 0b001, 0b001], // 7
    [0b111, 0b101, 0b111, 0b101, 0b111], // 8
    [0b111, 0b101, 0b111, 0b001, 0b111], // 9
];
/// A colon is two dots, narrower than a digit.
const BLOCKS_COLON: [u8; 5] = [0b000, 0b010, 0b000, 0b010, 0b000];

/// `smooth`: strokes up and down a cell wide, across half a cell high,
/// corners rounded off.
const SMOOTH: [[&str; 10]; 10] = [
    [".####.", "##..##", "##..##", "##..##", "##..##", "##..##", "##..##", "##..##", "##..##", ".####."],
    ["..##..", ".###..", "..##..", "..##..", "..##..", "..##..", "..##..", "..##..", "..##..", ".####."],
    [".####.", "##..##", "....##", "...##.", "..##..", ".##...", "##....", "##....", "##....", "######"],
    [".####.", "##..##", "....##", "....##", "..###.", "....##", "....##", "....##", "##..##", ".####."],
    ["##..##", "##..##", "##..##", "##..##", "##..##", "######", "....##", "....##", "....##", "....##"],
    ["######", "##....", "##....", "##....", "#####.", "....##", "....##", "....##", "##..##", ".####."],
    [".####.", "##..##", "##....", "##....", "#####.", "##..##", "##..##", "##..##", "##..##", ".####."],
    ["######", "....##", "....##", "....##", "...##.", "..##..", "..##..", "..##..", "..##..", "..##.."],
    [".####.", "##..##", "##..##", "##..##", ".####.", "##..##", "##..##", "##..##", "##..##", ".####."],
    [".####.", "##..##", "##..##", "##..##", "##..##", ".#####", "....##", "....##", "##..##", ".####."],
];
/// The colon of `smooth` and `segments`: two dots half a cell high.
const THIN_COLON: [&str; 10] =
    ["......", "......", "......", "..##..", "......", "......", "..##..", "......", "......", "......"];

/// `segments`: the seven segments, a (top) to g (middle), each in dots.
/// The corners stay open, as on a display.
const SEGMENTS: [[&str; 10]; 7] = {
    const E: &str = "......";
    const L: &str = "##....";
    const R: &str = "....##";
    const M: &str = "..##..";
    [
        [M, E, E, E, E, E, E, E, E, E], // a
        [E, R, R, R, E, E, E, E, E, E], // b
        [E, E, E, E, E, R, R, R, R, E], // c
        [E, E, E, E, E, E, E, E, E, M], // d
        [E, E, E, E, E, L, L, L, L, E], // e
        [E, L, L, L, E, E, E, E, E, E], // f
        [E, E, E, E, M, E, E, E, E, E], // g
    ]
};
/// The colour of the segments not lit: grey, the 16 colours' 8 (not dim:
/// a terminal without dim would draw an 8 for every digit).
const GHOST: Color = Color::Idx(8);

/// The segments each digit lights, a the lowest bit.
const LIT: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];

fn parse(rows: &[&str; 10]) -> Dots {
    rows.map(|r| r.bytes().fold(0u8, |acc, b| (acc << 1) | u8::from(b == b'#')))
}

fn or(a: Dots, b: Dots) -> Dots {
    std::array::from_fn(|i| a[i] | b[i])
}

/// The segments in `mask` (a the lowest bit), in dots.
fn segments(mask: u8) -> Dots {
    (0..7).filter(|s| mask & (1 << s) != 0).fold([0; 10], |acc, s| or(acc, parse(&SEGMENTS[s])))
}

/// `c` in `face`'s dots; anything not a digit or `:` is a 0.
fn dots(face: Face, c: char) -> Dots {
    let digit = c.to_digit(10).unwrap_or(0) as usize;
    match face {
        Face::Smooth | Face::Segments if c == ':' => parse(&THIN_COLON),
        Face::Smooth => parse(&SMOOTH[digit]),
        Face::Segments => segments(LIT[digit]),
        Face::Blocks | Face::Analog => {
            // Each dot of 3 by 5 four of 6 by 10.
            let small = if c == ':' { BLOCKS_COLON } else { BLOCKS[digit] };
            std::array::from_fn(|i| {
                let row = small[i / 2];
                (0..3).fold(0u8, |acc, col| acc | if row & (1 << (2 - col)) != 0 { 0b11 << (4 - 2 * col) } else { 0 })
            })
        }
    }
}

/// The dots of `from` rolled up `share` (0 to 1) of the way to `to`: the
/// rows of `from` leave at the top as `to`'s come in at the bottom, fast at
/// first, slowing to a stop.
pub fn roll(from: Dots, to: Dots, share: f32) -> Dots {
    let share = share.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - share) * (1.0 - share);
    let s = (eased * 10.0).round() as usize;
    std::array::from_fn(|i| if i + s < 10 { from[i + s] } else { to[i + s - 10] })
}

/// The quarter-cell characters, by which quarters are inked: top left 1,
/// top right 2, bottom left 4, bottom right 8.
const QUARTERS: [&str; 16] = [" ", "▘", "▝", "▀", "▖", "▌", "▞", "▛", "▗", "▚", "▐", "▜", "▄", "▙", "▟", "█"];

/// The quarters inked of cell `col`, `row` of `d`.
fn quarters(d: &Dots, col: u16, row: u16) -> usize {
    let bit = |r: u16, c: u16| usize::from(d[usize::from(r)] & (1 << (5 - c)) != 0);
    let (r, c) = (row * 2, col * 2);
    bit(r, c) | bit(r, c + 1) << 1 | bit(r + 1, c) << 2 | bit(r + 1, c + 1) << 3
}

/// Draw `text` (digits and `:`) in a digital face from `x`, `y`, each
/// character in its own style (`style_of`, by its place). `from`: the text
/// the minute before and how far (0 to 1) its digits have rolled to these;
/// a digit that is the same, or a text of another length, does not roll.
/// A cell with no dot inked is not touched.
pub fn digits(
    g: &mut Grid,
    x: u16,
    y: u16,
    face: Face,
    text: &str,
    from: Option<(&str, f32)>,
    style_of: impl Fn(usize) -> Style,
) {
    let before: Vec<char> = from.map(|(f, _)| f.chars().collect()).unwrap_or_default();
    let rolling = from.filter(|_| before.len() == text.chars().count()).map(|(_, share)| share);
    for (i, ch) in text.chars().enumerate() {
        let now = dots(face, ch);
        let shown = match (rolling, before.get(i)) {
            (Some(share), Some(&old)) if old != ch => roll(dots(face, old), now, share),
            _ => now,
        };
        // `segments`: the segments not lit, grey, where no lit one is.
        let ghost = (face == Face::Segments && ch != ':').then(|| segments(0x7f));
        let style = style_of(i);
        let x0 = x + i as u16 * PITCH;
        for row in 0..ROWS {
            for col in 0..COLS {
                let lit = quarters(&shown, col, row);
                let (q, style) = match ghost {
                    _ if lit != 0 => (lit, style),
                    Some(ref gh) => (quarters(gh, col, row), Style { fg: GHOST, ..style }),
                    None => (0, style),
                };
                if q != 0 {
                    g.set(x0 + col, y + row, Cell::new(QUARTERS[q], false, style));
                }
            }
        }
    }
}

/// The text the clock showed the minute before `now`, and how far its
/// digits have rolled to now's (0 to 1), while they roll: the first `ROLL`
/// of a minute.
pub fn rolling(now: chrono::DateTime<chrono::Local>, format: &str) -> Option<(String, f32)> {
    let into = Duration::from_nanos(u64::from(now.nanosecond().min(999_999_999)));
    (now.second() == 0 && into < ROLL).then(|| {
        ((now - chrono::Duration::minutes(1)).format(format).to_string(), into.as_secs_f32() / ROLL.as_secs_f32())
    })
}

/// How soon a frame is due for the face to move on its own at `now`: the
/// next second for the dial's hand; with `motion`, the next minute for the
/// digits to roll, a frame each 40 ms while they do; else none.
pub fn next_frame(face: Face, motion: bool, now: chrono::DateTime<chrono::Local>) -> Option<Duration> {
    // A little past the turn, so the frame sees the new second.
    const PAST: Duration = Duration::from_millis(5);
    let into = Duration::from_nanos(u64::from(now.nanosecond().min(999_999_999)));
    let to_second = Duration::from_secs(1).saturating_sub(into) + PAST;
    match face {
        Face::Analog => Some(to_second),
        _ if !motion => None,
        _ if now.second() == 0 && into < ROLL => Some(ROLL_FRAME),
        _ => Some(Duration::from_secs(u64::from(59 - now.second().min(59))) + to_second),
    }
}

/// The dial's cells.
const DIAL_W: u16 = 18;
const DIAL_H: u16 = 9;

/// The dial's inks: the hours' marks and the hands, the second hand, the
/// other marks.
#[derive(Clone, Copy, Debug)]
pub struct DialInk {
    pub hands: Style,
    pub second: Style,
    pub marks: Style,
}

/// Draw the dial for `now` in `at` (`DIAL_W` by `DIAL_H` cells from its
/// top left): a mark each hour, longer at 12, 3, 6 and 9, and the hour,
/// minute and second hands. A cell takes the colour of the topmost thing
/// in it: the second hand, then the other hands, then the marks.
pub fn dial(g: &mut Grid, at: Rect, now: chrono::DateTime<chrono::Local>, ink: DialInk) {
    let (w, h) = (usize::from(DIAL_W) * 2, usize::from(DIAL_H) * 4);
    // Each dot's layer: 0 none, 1 a mark, 2 a quarter's mark, 3 a hand,
    // 4 the second hand.
    let mut layer = vec![0u8; w * h];
    // The middle on a dot, so a hand straight up or across is one line of
    // dots (the last row and column are left for the rim's other side).
    let (cx, cy) = (((w - 1) / 2) as f64, ((h - 1) / 2) as f64);
    let radius = cx.min(cy);
    // A line out from the middle at `turn` (0 to 1, from 12 clockwise),
    // `from` to `to` dots out, `thick` dots across.
    let mut stroke = |turn: f64, from: f64, to: f64, thick: f64, l: u8| {
        let (s, c) = (turn * std::f64::consts::TAU).sin_cos();
        let mut r = from;
        while r <= to {
            let mut across = -thick / 2.0;
            while across <= thick / 2.0 {
                let (x, y) = ((cx + s * r + c * across).round(), (cy - c * r + s * across).round());
                if x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h {
                    let i = y as usize * w + x as usize;
                    layer[i] = layer[i].max(l);
                }
                across += 0.5;
            }
            r += 0.4;
        }
    };
    // A dot each minute on the rim; each hour a mark, longer and in the
    // hands' colour at the quarters.
    for minute in 0..60 {
        let (turn, quarter, hour) = (f64::from(minute) / 60.0, minute % 15 == 0, minute % 5 == 0);
        let length = if quarter {
            2.5
        } else if hour {
            1.0
        } else {
            0.0
        };
        stroke(turn, radius - length, radius, 0.0, if quarter { 2 } else { 1 });
    }
    let secs = f64::from(now.num_seconds_from_midnight());
    stroke((secs / 43_200.0).fract(), 0.0, radius * 0.5, 1.0, 3);
    stroke((secs / 3_600.0).fract(), 0.0, radius * 0.8, 0.0, 3);
    // The second hand, a short tail past the middle; a hub round the middle.
    let second = f64::from(now.second()) / 60.0;
    stroke(second, 0.0, radius * 0.9, 0.0, 4);
    stroke(second + 0.5, 0.0, radius * 0.2, 0.0, 4);
    for turn in 0..8 {
        stroke(f64::from(turn) / 8.0, 0.0, 1.0, 0.0, 3);
    }
    // Braille's dots, by column and row within the cell.
    const BIT: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
    for row in 0..usize::from(DIAL_H) {
        for col in 0..usize::from(DIAL_W) {
            let (mut bits, mut top) = (0u32, 0u8);
            for (dx, column) in BIT.iter().enumerate() {
                for (dy, bit) in column.iter().enumerate() {
                    let l = layer[(row * 4 + dy) * w + col * 2 + dx];
                    if l > 0 {
                        bits |= bit;
                        top = top.max(l);
                    }
                }
            }
            let style = match top {
                0 => continue,
                1 => ink.marks,
                2 | 3 => ink.hands,
                _ => ink.second,
            };
            let ch = char::from_u32(0x2800 + bits).unwrap_or(' ');
            g.set(at.x + col as u16, at.y + row as u16, Cell::new(&ch.to_string(), false, style));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32, s: u32, ms: u32) -> chrono::DateTime<chrono::Local> {
        chrono::Local.with_ymd_and_hms(2026, 12, 12, h, m, s).unwrap() + chrono::Duration::milliseconds(i64::from(ms))
    }

    fn drawn(face: Face, text: &str, from: Option<(&str, f32)>) -> Vec<String> {
        let (w, h) = face.size(text);
        let mut g = Grid::new(w, h);
        digits(&mut g, 0, 0, face, text, from, |_| Style::default());
        (0..h)
            .map(|y| (0..w).map(|x| g.get(x, y).text().to_string()).collect::<String>().trim_end().to_string())
            .collect()
    }

    /// Every face has a name of its own, and an unknown name is the blocks.
    #[test]
    fn faces_by_name() {
        for f in Face::ALL {
            assert_eq!(Face::named(f.name()), f);
        }
        assert_eq!(Face::named("sundial"), Face::Blocks);
        assert_eq!(Face::default(), Face::Blocks);
    }

    /// The blocks in quarters are the blocks as they always were: a whole
    /// cell for each dot of 3 by 5, nothing else.
    #[test]
    fn blocks_are_whole_cells() {
        assert_eq!(drawn(Face::Blocks, "0", None), ["███", "█ █", "█ █", "█ █", "███"]);
        assert_eq!(drawn(Face::Blocks, ":", None), ["", " █", "", " █", ""]);
        // Each digit cell for cell as the table says.
        for (d, rows) in BLOCKS.iter().enumerate() {
            let want: Vec<String> = rows
                .iter()
                .map(|r| {
                    (0..3)
                        .map(|c| if r & (1 << (2 - c)) != 0 { '█' } else { ' ' })
                        .collect::<String>()
                        .trim_end()
                        .to_string()
                })
                .collect();
            assert_eq!(drawn(Face::Blocks, &d.to_string(), None), want, "{d}");
        }
        for c in "0123456789:".chars() {
            for row in drawn(Face::Blocks, &c.to_string(), None) {
                assert!(row.chars().all(|ch| ch == '█' || ch == ' '), "{c}: {row}");
            }
        }
    }

    #[test]
    fn smooth_digits_are_rounded() {
        assert_eq!(drawn(Face::Smooth, "0", None), ["▟▀▙", "█ █", "█ █", "█ █", "▜▄▛"]);
        assert_eq!(drawn(Face::Smooth, "2", None), ["▟▀▙", " ▗▛", "▗▛", "█", "█▄▄"]);
        assert_eq!(drawn(Face::Smooth, ":", None), ["", " ▄", "", " ▀", ""]);
    }

    /// An unlit segment is drawn grey, a lit one in the digit's style.
    #[test]
    fn segments_show_the_unlit_ones_faint() {
        assert_eq!(drawn(Face::Segments, "8", None), ["▄▀▄", "█ █", "▄▀▄", "█ █", "▀▄▀"]);
        let mut g = Grid::new(3, 5);
        let ink = Style::colors(Color::Idx(4), Color::Default);
        digits(&mut g, 0, 0, Face::Segments, "1", None, |_| ink);
        // b and c lit, the rest faint: the 8 in all.
        let all: Vec<String> = (0..5).map(|y| (0..3).map(|x| g.get(x, y).text().to_string()).collect()).collect();
        assert_eq!(all, ["▄▀▄", "█ █", "▄▀▄", "█ █", "▀▄▀"]);
        assert_eq!(g.get(2, 1).style.fg, Color::Idx(4), "b lit");
        assert_eq!(g.get(0, 1).style.fg, GHOST, "f grey");
        assert_eq!(g.get(1, 0).style.fg, GHOST, "a grey");
    }

    /// A digit that changes rolls up: at the start the old one, at the end
    /// the new; one that stays, and a text of another length, do not.
    #[test]
    fn a_changed_digit_rolls() {
        let (from, to) = (dots(Face::Smooth, '4'), dots(Face::Smooth, '5'));
        assert_eq!(roll(from, to, 0.0), from);
        assert_eq!(roll(from, to, 1.0), to);
        let half = roll(from, to, 0.5);
        assert!(half != from && half != to);
        // The top of the old digit is gone, the top of the new one is in.
        assert_eq!(half[9], to[(9 + (0.75f32 * 10.0).round() as usize) - 10]);
        let rolled = drawn(Face::Smooth, "12:35", Some(("12:34", 0.5)));
        let still = drawn(Face::Smooth, "12:35", None);
        let cut = |rows: &[String], from: usize| {
            rows.iter().map(|r| r.chars().take(from).collect::<String>()).collect::<Vec<_>>()
        };
        assert_eq!(cut(&rolled, 16), cut(&still, 16), "the digits that stay");
        assert_ne!(rolled, still, "the last digit rolls");
        assert_eq!(drawn(Face::Smooth, "10:00", Some(("9:59", 0.5))), drawn(Face::Smooth, "10:00", None));
    }

    #[test]
    fn rolling_is_the_first_part_of_a_minute() {
        assert_eq!(rolling(at(12, 35, 0, 150), "%H:%M"), Some(("12:34".into(), 0.5)));
        assert_eq!(rolling(at(0, 0, 0, 0), "%H:%M"), Some(("23:59".into(), 0.0)));
        assert_eq!(rolling(at(12, 35, 0, 300), "%H:%M"), None);
        assert_eq!(rolling(at(12, 35, 1, 0), "%H:%M"), None);
    }

    #[test]
    fn frames_come_when_the_face_moves() {
        let ms = |d: Option<Duration>| d.map(|d| d.as_millis());
        assert_eq!(ms(next_frame(Face::Analog, false, at(9, 0, 7, 250))), Some(755));
        assert_eq!(ms(next_frame(Face::Blocks, false, at(9, 0, 7, 250))), None);
        assert_eq!(ms(next_frame(Face::Smooth, true, at(9, 0, 58, 500))), Some(1505));
        assert_eq!(ms(next_frame(Face::Smooth, true, at(9, 1, 0, 100))), Some(40));
        assert_eq!(ms(next_frame(Face::Segments, true, at(9, 1, 0, 300))), Some(59_705));
    }

    /// The hands point where the time says: at 3:00 the minute hand up and
    /// the hour hand right; the second hand in its own style.
    #[test]
    fn the_dial_points_at_the_time() {
        let ink = DialInk {
            hands: Style::colors(Color::Idx(4), Color::Default),
            second: Style::colors(Color::Idx(3), Color::Default),
            marks: Style::colors(Color::Idx(8), Color::Default),
        };
        let mut g = Grid::new(DIAL_W, DIAL_H);
        dial(&mut g, Rect { x: 0, y: 0, w: DIAL_W, h: DIAL_H }, at(3, 0, 30, 0), ink);
        let fg = |x: u16, y: u16| (g.get(x, y).text() != " ").then_some(g.get(x, y).style.fg);
        // Up from the middle: the minute hand; right: the hour hand.
        assert_eq!(fg(8, 2), Some(Color::Idx(4)), "minute hand up");
        assert_eq!(fg(11, 4), Some(Color::Idx(4)), "hour hand right");
        // Down: the second hand at 30.
        assert_eq!(fg(8, 7), Some(Color::Idx(3)), "second hand down");
        // Left of the middle, inside the marks: nothing.
        assert_eq!(fg(4, 4), None);
        // The marks at the rim.
        assert_eq!(fg(0, 4), Some(Color::Idx(4)), "9 o'clock, a quarter");
        let every: Vec<&str> =
            (0..DIAL_H).flat_map(|y| (0..DIAL_W).map(move |x| (x, y))).map(|(x, y)| g.get(x, y).text()).collect();
        assert!(every.iter().all(|t| *t == " " || ('\u{2800}'..='\u{28ff}').contains(&t.chars().next().unwrap())));
    }
}
