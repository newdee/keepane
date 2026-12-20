//! Compositing panes, borders and the status line into a cell grid, and
//! diffing grids into a minimal VT byte stream for the client console.

pub use super::clockface::Face;
use super::layout::Rect;
use crate::format::Segment;
use unicode_width::UnicodeWidthStr;
use vt100::Color;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

impl Style {
    pub const fn colors(fg: Color, bg: Color) -> Style {
        Style { fg, bg, bold: false, dim: false, italic: false, underline: false, inverse: false }
    }
    /// The SGR sequence that draws in this style (from plain: it starts with a reset).
    pub(crate) fn sgr(&self) -> String {
        let mut s = String::from("\x1b[0");
        if self.bold {
            s.push_str(";1");
        }
        if self.dim {
            s.push_str(";2");
        }
        if self.italic {
            s.push_str(";3");
        }
        if self.underline {
            s.push_str(";4");
        }
        if self.inverse {
            s.push_str(";7");
        }
        color_sgr(&mut s, self.fg, true);
        color_sgr(&mut s, self.bg, false);
        s.push('m');
        s
    }
}

fn color_sgr(s: &mut String, c: Color, fg: bool) {
    use std::fmt::Write;
    match c {
        Color::Default => {}
        Color::Idx(n @ 0..=7) => write!(s, ";{}", if fg { 30 + n as u16 } else { 40 + n as u16 }).unwrap(),
        Color::Idx(n @ 8..=15) => write!(s, ";{}", if fg { 82 + n as u16 } else { 92 + n as u16 }).unwrap(),
        Color::Idx(n) => write!(s, ";{};5;{n}", if fg { 38 } else { 48 }).unwrap(),
        Color::Rgb(r, g, b) => write!(s, ";{};2;{r};{g};{b}", if fg { 38 } else { 48 }).unwrap(),
    }
}

const TEXT_BYTES: usize = 24;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Cell {
    text: [u8; TEXT_BYTES],
    len: u8,
    pub wide: bool,
    /// Second half of a wide character.
    pub cont: bool,
    pub style: Style,
}

impl Cell {
    pub fn blank(style: Style) -> Cell {
        Cell { text: [0; TEXT_BYTES], len: 0, wide: false, cont: false, style }
    }
    pub fn new(s: &str, wide: bool, style: Style) -> Cell {
        let mut c = Cell::blank(style);
        let n = s.len().min(TEXT_BYTES);
        // Never cut a UTF-8 sequence.
        let n = (0..=n).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
        c.text[..n].copy_from_slice(&s.as_bytes()[..n]);
        c.len = n as u8;
        c.wide = wide;
        c
    }
    fn continuation(style: Style) -> Cell {
        Cell { cont: true, ..Cell::blank(style) }
    }
    /// Cell text; a blank cell reads as a single space.
    pub fn text(&self) -> &str {
        if self.len == 0 {
            return " ";
        }
        std::str::from_utf8(&self.text[..self.len as usize]).unwrap_or(" ")
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Grid {
    pub cols: u16,
    pub rows: u16,
    cells: Vec<Cell>,
    /// keepane's own colours for what it draws over the panes.
    pub ui: Ui,
}

impl Grid {
    pub fn new(cols: u16, rows: u16) -> Grid {
        Grid {
            cols,
            rows,
            cells: vec![Cell::blank(Style::default()); cols as usize * rows as usize],
            ui: Ui::default(),
        }
    }

    pub fn get(&self, x: u16, y: u16) -> &Cell {
        &self.cells[y as usize * self.cols as usize + x as usize]
    }

    pub fn set(&mut self, x: u16, y: u16, cell: Cell) {
        if x < self.cols && y < self.rows {
            let i = y as usize * self.cols as usize + x as usize;
            self.cells[i] = cell;
        }
    }

    /// Write `s` at (x, y) clipped to `max_w` cells; returns cells used.
    pub fn put_str(&mut self, x: u16, y: u16, s: &str, style: Style, max_w: u16) -> u16 {
        let mut cx = x;
        let end = x.saturating_add(max_w).min(self.cols);
        for ch in s.chars() {
            let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0) as u16;
            if w == 0 {
                continue;
            }
            if cx + w > end {
                break;
            }
            let mut buf = [0u8; 4];
            self.set(cx, y, Cell::new(ch.encode_utf8(&mut buf), w == 2, style));
            if w == 2 {
                self.set(cx + 1, y, Cell::continuation(style));
            }
            cx += w;
        }
        cx - x
    }

    pub fn fill(&mut self, r: Rect, style: Style) {
        for y in r.y..r.y.saturating_add(r.h).min(self.rows) {
            for x in r.x..r.x.saturating_add(r.w).min(self.cols) {
                self.set(x, y, Cell::blank(style));
            }
        }
    }

    /// Copy the visible part of a terminal screen into `rect`.
    pub fn blit_screen(&mut self, rect: Rect, screen: &vt100::Screen) {
        let (srows, scols) = screen.size();
        for y in 0..rect.h.min(srows) {
            let mut x = 0u16;
            while x < rect.w.min(scols) {
                let gx = rect.x + x;
                let gy = rect.y + y;
                if gx >= self.cols || gy >= self.rows {
                    break;
                }
                let Some(c) = screen.cell(y, x) else {
                    x += 1;
                    continue;
                };
                let style = Style {
                    fg: c.fgcolor(),
                    bg: c.bgcolor(),
                    bold: c.bold(),
                    dim: c.dim(),
                    italic: c.italic(),
                    underline: c.underline(),
                    inverse: c.inverse(),
                };
                if c.is_wide_continuation() {
                    self.set(gx, gy, Cell::continuation(style));
                    x += 1;
                    continue;
                }
                if c.is_wide() {
                    if x + 1 >= rect.w || gx + 1 >= self.cols {
                        // Wide character does not fit: draw a blank.
                        self.set(gx, gy, Cell::blank(style));
                        x += 1;
                        continue;
                    }
                    self.set(gx, gy, Cell::new(c.contents(), true, style));
                    self.set(gx + 1, gy, Cell::continuation(style));
                    x += 2;
                    continue;
                }
                if c.has_contents() {
                    self.set(gx, gy, Cell::new(c.contents(), false, style));
                } else {
                    self.set(gx, gy, Cell::blank(style));
                }
                x += 1;
            }
        }
    }

    /// Toggle inverse video on a cell (used for copy-mode selection/cursor).
    pub fn invert(&mut self, x: u16, y: u16) {
        if x < self.cols && y < self.rows {
            let i = y as usize * self.cols as usize + x as usize;
            self.cells[i].style.inverse = !self.cells[i].style.inverse;
        }
    }
}

/// A highlight's runs, each with the cells drawn in it.
type PickedRuns = Vec<(crate::trail::Run, Vec<Cell>)>;

/// A list's picked line on one client's screen as last drawn, and the
/// trail of the line the pick left (`crate::trail`): `choose-tree`, the
/// menus, every list keepane draws. Found in what was drawn, by the
/// highlight's colour (`mode-style`), so no list needs to say where its
/// pick is.
#[derive(Clone, Debug, Default)]
pub struct PickTrail {
    /// The item picked, the screen's size and the highlight's runs, with
    /// their cells, last frame.
    last: Option<(usize, (u16, u16), PickedRuns)>,
    fade: Option<crate::trail::Fade<Vec<Cell>>>,
}

impl PickTrail {
    /// After a list is drawn into `g` over `area` with item `sel` picked:
    /// starts a trail when the pick moved since the last frame, and draws
    /// the trail going over the list. `ms`: `animation-time`, 0 with
    /// `animation` off (no trail).
    pub fn step(&mut self, g: &mut Grid, area: Rect, sel: usize, ms: u64, now: std::time::Instant) {
        use crate::trail;
        let mode = g.ui.mode;
        let picked = |c: &Cell| {
            if mode.bg != Color::Default { c.style.bg == mode.bg } else { mode.inverse && c.style.inverse }
        };
        let cols = area.x.min(g.cols)..area.x.saturating_add(area.w).min(g.cols);
        let rows = area.y.min(g.rows)..area.y.saturating_add(area.h).min(g.rows);
        let runs = trail::runs(rows, cols, |x, y| picked(g.get(x, y)));
        let cells_of = |g: &Grid, r: &trail::Run| (r.x..r.x + r.w).map(|x| g.get(x, r.y).clone()).collect::<Vec<_>>();
        let text = |cells: &[Cell]| cells.iter().filter(|c| !c.cont).map(Cell::text).collect::<String>();
        // The last frame's runs and a trail are of a screen of that size:
        // on another (the terminal resized), there is none to go by.
        let size = (g.cols, g.rows);
        if self.last.as_ref().is_some_and(|(_, was, _)| *was != size) {
            self.last = None;
            self.fade = None;
        }
        if ms == 0 {
            self.fade = None;
        } else if let Some((was, _, old)) = &self.last
            && *was != sel
        {
            let left = trail::left_behind(old, &runs, |r| text(&cells_of(g, &r)), |c: &Vec<Cell>| text(c));
            self.fade = trail::Fade::new(left, now);
        }
        self.last = Some((sel, size, runs.iter().map(|r| (*r, cells_of(g, r))).collect()));
        let Some(fade) = &self.fade else { return };
        let Some(t) = fade.at(now, ms) else {
            self.fade = None;
            return;
        };
        for (r, cells) in &fade.runs {
            let mut k = usize::from(trail::kept(r.w, t)).min(cells.len());
            // A wide character is kept whole or not at all.
            if k > 0 && cells[k - 1].wide {
                k -= 1;
            }
            if k == 0 {
                continue;
            }
            // Half of a wide character of the new frame left at either end
            // of what is put back: a blank there instead.
            if r.x > 0 && g.get(r.x, r.y).cont {
                let style = g.get(r.x - 1, r.y).style;
                g.set(r.x - 1, r.y, Cell::blank(style));
            }
            let end = r.x + k as u16;
            if end < g.cols && g.get(end, r.y).cont {
                let style = g.get(end, r.y).style;
                g.set(end, r.y, Cell::blank(style));
            }
            for (i, c) in cells[..k].iter().enumerate() {
                g.set(r.x + i as u16, r.y, c.clone());
            }
        }
    }

    /// Whether a trail is still being drawn at `now`, so another frame is due.
    pub fn going(&self, now: std::time::Instant, ms: u64) -> bool {
        self.fade.as_ref().is_some_and(|f| f.at(now, ms).is_some())
    }
}

/// Produce VT output turning `prev` (None = unknown/cleared) into `cur`, then
/// placing the cursor at `cursor` (None = hidden).
pub fn diff(prev: Option<&Grid>, cur: &Grid, cursor: Option<(u16, u16)>) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let full = prev.is_none_or(|p| p.cols != cur.cols || p.rows != cur.rows);
    out.extend_from_slice(b"\x1b[?25l");
    if full {
        out.extend_from_slice(b"\x1b[0m\x1b[H\x1b[2J");
    }
    let mut style: Option<Style> = None;
    for y in 0..cur.rows {
        let changed = |x: u16| full || prev.unwrap().get(x, y) != cur.get(x, y);
        let mut x = 0u16;
        while x < cur.cols {
            if !changed(x) {
                x += 1;
                continue;
            }
            let mut start = x;
            let mut end = x + 1;
            let mut gap = 0u16;
            let mut xx = x + 1;
            while xx < cur.cols {
                if changed(xx) {
                    end = xx + 1;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > 4 {
                        break;
                    }
                }
                xx += 1;
            }
            if cur.get(start, y).cont && start > 0 {
                start -= 1;
            }
            out.extend_from_slice(format!("\x1b[{};{}H", y + 1, start + 1).as_bytes());
            let mut cx = start;
            while cx < end {
                let c = cur.get(cx, y);
                if c.cont {
                    // Orphan continuation (its head was outside the run): pad.
                    if style != Some(c.style) {
                        out.extend_from_slice(c.style.sgr().as_bytes());
                        style = Some(c.style);
                    }
                    out.push(b' ');
                    cx += 1;
                    continue;
                }
                if style != Some(c.style) {
                    out.extend_from_slice(c.style.sgr().as_bytes());
                    style = Some(c.style);
                }
                out.extend_from_slice(c.text().as_bytes());
                cx += if c.wide { 2 } else { 1 };
            }
            x = end;
        }
    }
    out.extend_from_slice(b"\x1b[0m");
    if let Some((x, y)) = cursor {
        out.extend_from_slice(format!("\x1b[{};{}H\x1b[?25h", y + 1, x + 1).as_bytes());
    }
    out
}

/// One pane to draw.
pub struct PaneView<'a> {
    pub rect: Rect,
    pub screen: &'a vt100::Screen,
    pub active: bool,
    /// Copy-mode cursor and inclusive selection range in screen coordinates.
    pub copy: Option<CopyView>,
    /// `pane-border-status`: text for the border row above (true) or below
    /// (false) the pane, which the layout has left free for it.
    pub border_text: Option<(Vec<Segment>, bool)>,
}

#[derive(Clone, Copy)]
pub struct CopyView {
    pub cx: u16,
    pub cy: u16,
    pub sel: Option<((u16, u16), (u16, u16))>,
    /// The selection is a rectangle (`C-v`), so every line takes the same
    /// columns instead of running to the end.
    pub rect: bool,
    pub offset: usize,
}

/// Where the window list sits between status-left and status-right
/// (tmux `status-justify`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Justify {
    #[default]
    Left,
    /// Centred in the room between the two sides.
    Centre,
    Right,
    /// Centred on the line itself, room permitting.
    AbsoluteCentre,
}

impl Justify {
    pub fn parse(s: &str) -> Justify {
        match s {
            "centre" | "center" => Justify::Centre,
            "right" => Justify::Right,
            "absolute-centre" | "absolute-center" => Justify::AbsoluteCentre,
            _ => Justify::Left,
        }
    }
}

pub struct StatusLine {
    /// Expanded `status-left`.
    pub left: Vec<Segment>,
    /// (expanded window label, is_current)
    pub windows: Vec<(Vec<Segment>, bool)>,
    /// Between window labels (`window-status-separator`).
    pub separator: String,
    pub justify: Justify,
    /// Which windows wait to tell something (activity, bell, silence, a
    /// message): a `<` or `>` standing for left-out windows shows it. Short
    /// of the windows: the rest have none.
    pub alerts: Vec<bool>,
    /// Expanded `status-right`.
    pub right: Vec<Segment>,
    pub message: Option<String>,
    /// (prompt, input, cursor index in chars)
    pub prompt: Option<(String, String, usize)>,
    pub fg: Color,
    pub bg: Color,
}

pub struct Frame<'a> {
    pub cols: u16,
    pub rows: u16,
    pub panes: Vec<PaneView<'a>>,
    pub status: Option<StatusLine>,
    pub status_top: bool,
    pub border_fg: Color,
    pub active_border_fg: Color,
    pub lines: BorderLines,
    /// `pane-frames`: each pane in a rounded frame of its own, in the cells
    /// around it, instead of the lines between panes.
    pub frames: bool,
    /// `mode-style`, `message-style`, `popup-border-style`.
    pub ui: Ui,
}

/// Where a view `len` cells long starts on one axis of a screen `len + max`
/// long, from `at`, so that the cursor at `cursor` shows: moved no more
/// than needed when the cursor is before it; when the cursor is past it,
/// the screen's end is shown if the cursor shows there too (with `to_end`),
/// so what a program draws under its cursor (an agent's status lines below
/// its input box, an editor's status line) is not the part cut off;
/// otherwise moved just far enough. Never past `max`.
pub fn follow_cursor(at: u16, cursor: u16, len: u16, max: u16, to_end: bool) -> u16 {
    let at = if cursor < at {
        cursor
    } else if len > 0 && cursor >= at.saturating_add(len) {
        if to_end && cursor >= max { max } else { cursor - len + 1 }
    } else {
        at
    };
    at.min(max)
}

/// A pane's frame (`pane-frames`): the cells around `r`, its corners
/// rounded, in `fg`; what falls outside `win` is left out.
fn draw_pane_frame(g: &mut Grid, win: Rect, r: Rect, fg: Color) {
    let style = Style::colors(fg, Color::Default);
    let (x0, y0, x1, y1) = (i32::from(r.x) - 1, i32::from(r.y) - 1, i32::from(r.x + r.w), i32::from(r.y + r.h));
    let mut put = |x: i32, y: i32, ch: &str| {
        if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y))
            && win.contains(x, y)
        {
            g.set(x, y, Cell::new(ch, false, style));
        }
    };
    for x in x0 + 1..x1 {
        put(x, y0, "─");
        put(x, y1, "─");
    }
    for y in y0 + 1..y1 {
        put(x0, y, "│");
        put(x1, y, "│");
    }
    put(x0, y0, "╭");
    put(x1, y0, "╮");
    put(x0, y1, "╰");
    put(x1, y1, "╯");
}

/// What the lines between panes are drawn with (`pane-border-lines`, as
/// tmux's): thin, double, heavy (keepane's default), or ASCII.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderLines {
    Single,
    Double,
    #[default]
    Heavy,
    Simple,
}

impl BorderLines {
    /// By its option value; an unknown one is the default.
    pub fn named(name: &str) -> BorderLines {
        match name {
            "single" => BorderLines::Single,
            "double" => BorderLines::Double,
            "simple" => BorderLines::Simple,
            _ => BorderLines::Heavy,
        }
    }

    /// The piece for a border cell joined to the border cells left, right,
    /// up and down of it.
    pub fn piece(self, l: bool, r: bool, u: bool, d: bool) -> &'static str {
        // ┼ ┴ ┬ ┤ ├ ┐ ┌ ┘ └ │ ─
        let set: [&str; 11] = match self {
            BorderLines::Single => ["┼", "┴", "┬", "┤", "├", "┐", "┌", "┘", "└", "│", "─"],
            BorderLines::Double => ["╬", "╩", "╦", "╣", "╠", "╗", "╔", "╝", "╚", "║", "═"],
            BorderLines::Heavy => ["╋", "┻", "┳", "┫", "┣", "┓", "┏", "┛", "┗", "┃", "━"],
            BorderLines::Simple => ["+", "+", "+", "+", "+", "+", "+", "+", "+", "|", "-"],
        };
        set[match (l, r, u, d) {
            (true, true, true, true) => 0,
            (true, true, true, false) => 1,
            (true, true, false, true) => 2,
            (true, false, true, true) => 3,
            (false, true, true, true) => 4,
            (true, false, false, true) => 5,
            (false, true, false, true) => 6,
            (true, false, true, false) => 7,
            (false, true, true, false) => 8,
            (_, _, true, _) | (_, _, _, true) => 9,
            _ => 10,
        }]
    }
}

/// Result of `compose`: the grid, the cursor position (None = hidden) and
/// the status-line column range `[start, end)` of every window label drawn
/// (for mouse clicks).
pub type Composed = (Grid, Option<(u16, u16)>, Vec<(u16, u16)>);

/// Compose a frame.
pub fn compose(f: &Frame) -> Composed {
    let mut g = Grid::new(f.cols, f.rows);
    g.ui = f.ui;
    let mut cursor = None;
    let mut window_hits: Vec<(u16, u16)> = Vec::new();
    let (win_y, win_h, status_y) = if f.status.is_some() && f.rows > 1 {
        if f.status_top { (1, f.rows - 1, Some(0)) } else { (0, f.rows - 1, Some(f.rows - 1)) }
    } else {
        (0, f.rows, None)
    };
    let win = Rect { x: 0, y: win_y, w: f.cols, h: win_h };

    // Borders: any cell of the window area not covered by a pane.
    let covered = |x: u16, y: u16| f.panes.iter().any(|p| p.rect.contains(x, y));
    let is_border = |x: u16, y: u16| win.contains(x, y) && !covered(x, y);
    let active = f.panes.iter().find(|p| p.active).map(|p| p.rect);
    for y in win.y..win.y + win.h {
        for x in win.x..win.x + win.w {
            if f.frames || !is_border(x, y) {
                continue;
            }
            let l = x > 0 && is_border(x - 1, y);
            let r = x + 1 < f.cols && is_border(x + 1, y);
            let u = y > 0 && is_border(x, y - 1);
            let d = y + 1 < f.rows && is_border(x, y + 1);
            let ch = f.lines.piece(l, r, u, d);
            let near_active = active.is_some_and(|a| x + 1 >= a.x && x <= a.x + a.w && y + 1 >= a.y && y <= a.y + a.h);
            let fg = if near_active { f.active_border_fg } else { f.border_fg };
            g.set(x, y, Cell::new(ch, false, Style::colors(fg, Color::Default)));
        }
    }

    if f.frames {
        for p in &f.panes {
            draw_pane_frame(&mut g, win, p.rect, if p.active { f.active_border_fg } else { f.border_fg });
        }
    }
    for p in &f.panes {
        // The pane's border text, on the border row the layout reserved, or
        // on its frame's top (bottom), a column in from the corner.
        if let Some((segs, top)) = &p.border_text {
            let y = if *top { p.rect.y.checked_sub(1) } else { Some(p.rect.y + p.rect.h) };
            let (x, w) = if f.frames { (p.rect.x + 1, p.rect.w.saturating_sub(2)) } else { (p.rect.x, p.rect.w) };
            if let Some(y) = y
                && w > 0
                && win.contains(x, y)
            {
                g.put_segments(x, y, segs, w);
            }
        }
        g.blit_screen(p.rect, p.screen);
        if let Some(c) = p.copy {
            if let Some(((sy, sx), (ey, ex))) = c.sel {
                for y in sy..=ey.min(p.rect.h.saturating_sub(1)) {
                    let (x0, x1) = if c.rect {
                        (sx.min(ex), sx.max(ex))
                    } else {
                        (if y == sy { sx } else { 0 }, if y == ey { ex } else { p.rect.w.saturating_sub(1) })
                    };
                    for x in x0..=x1.min(p.rect.w.saturating_sub(1)) {
                        g.invert(p.rect.x + x, p.rect.y + y);
                    }
                }
            }
            // Position indicator, tmux style, top right of the pane: how far
            // up the view is, of how many lines of history there are.
            let ind = format!("[{}/{}]", c.offset, p.screen.scrollback_rows());
            let ind_w = ind.width() as u16;
            if p.rect.w > ind_w + 1 {
                g.put_str(p.rect.x + p.rect.w - ind_w - 1, p.rect.y, &ind, g.ui.block(), ind_w);
            }
            if p.active {
                g.invert(p.rect.x + c.cx, p.rect.y + c.cy);
                cursor = None;
            }
        } else if p.active && !p.screen.hide_cursor() {
            let (r, col) = p.screen.cursor_position();
            let (cx, cy) = (p.rect.x + col, p.rect.y + r);
            // Inside the pane and inside this client's grid (a smaller client
            // attached to the same session sees a clipped pane).
            if r < p.rect.h && col < p.rect.w && cx < f.cols && cy < f.rows {
                cursor = Some((cx, cy));
            }
        }
    }

    if let (Some(s), Some(sy)) = (&f.status, status_y) {
        let style = Style::colors(s.fg, s.bg);
        g.fill(Rect { x: 0, y: sy, w: f.cols, h: 1 }, style);
        if s.prompt.is_some() || s.message.is_some() {
            cursor = draw_notice(&mut g, sy, s.prompt.as_ref(), s.message.as_deref()).or(cursor);
        } else {
            let mut x = g.put_segments(0, sy, &s.left, f.cols);
            let sep_w = s.separator.width() as u16;
            let widths: Vec<u16> = s.windows.iter().map(|(l, _)| seg_width(l)).collect();
            let cur = s.windows.iter().position(|(_, c)| *c);
            let full = seg_width(&s.right);
            let plan = plan_windows(f.cols, x, &widths, cur, sep_w, full);
            let win_end = f.cols.saturating_sub(plan.right_w + 1);
            let room = win_end.saturating_sub(x);
            let total = span(&widths, sep_w, 0, widths.len());
            // status-justify moves the whole list when it fits; a list cut
            // short starts at the left, its cut ends marked.
            if plan.first == 0 && plan.end == widths.len() && total <= room {
                x = match s.justify {
                    Justify::Left => x,
                    Justify::Centre => x + (room - total) / 2,
                    Justify::Right => win_end - total,
                    Justify::AbsoluteCentre => (f.cols.saturating_sub(total) / 2).clamp(x, win_end - total),
                };
            }
            let base = Style::colors(s.fg, s.bg);
            // A mark stands for the windows left out on its side; one of
            // them waiting to tell something shows it reversed, as tmux
            // shows an alert.
            let waiting = |r: std::ops::Range<usize>| r.into_iter().any(|i| s.alerts.get(i).copied().unwrap_or(false));
            let mark = |alert: bool| if alert { Style { inverse: true, ..base } } else { base };
            if plan.before && x < win_end {
                x += g.put_str(x, sy, "<", mark(waiting(0..plan.first)), win_end - x);
            }
            // Each label as its format draws it: the current window's look is
            // window-status-current-format's (themes/plain.conf reverses it),
            // as the phone's page shows it too.
            for (i, (label, _)) in s.windows.iter().enumerate() {
                if i < plan.first || i >= plan.end {
                    window_hits.push((0, 0)); // left out: never hit
                    continue;
                }
                if i > plan.first {
                    x += g.put_str(x, sy, &s.separator, base, win_end.saturating_sub(x));
                }
                let start = x;
                x += g.put_segments(x, sy, label, win_end - x);
                window_hits.push((start, x));
            }
            if plan.after && x < win_end {
                g.put_str(x, sy, ">", mark(waiting(plan.end..s.windows.len())), win_end - x);
            }
            if plan.right_w < full && plan.right_w > 0 {
                // Given way: its end (the machine, the clock) kept, its
                // start cut and marked.
                let at = f.cols - plan.right_w;
                g.put_str(at, sy, "…", base, 1);
                g.put_segments(at + 1, sy, &tail_segments(&s.right, plan.right_w - 1), plan.right_w - 1);
            } else if plan.right_w < f.cols {
                g.put_segments(f.cols - plan.right_w, sy, &s.right, plan.right_w);
            }
        }
    }
    (g, cursor, window_hits)
}

/// What of the status line's windows is drawn, and how wide its right
/// side is: windows `first..end`, `<` before them when `first > 0`, `>`
/// after them when windows after them are left out (neither when only the
/// current window fits, and that without them).
#[derive(Debug, PartialEq, Eq)]
struct WindowPlan {
    first: usize,
    end: usize,
    before: bool,
    after: bool,
    right_w: u16,
}

impl WindowPlan {
    /// Windows `first..end`, marked where some are left out.
    fn marked(first: usize, end: usize, n: usize, right_w: u16) -> WindowPlan {
        WindowPlan { first, end, before: first > 0, after: end < n, right_w }
    }
}

/// The width of windows `a..b` with the separators between them.
fn span(widths: &[u16], sep_w: u16, a: usize, b: usize) -> u16 {
    if a >= b {
        return 0;
    }
    let labels = widths[a..b].iter().fold(0u16, |s, w| s.saturating_add(*w));
    labels.saturating_add(sep_w.saturating_mul(u16::try_from(b - a - 1).unwrap_or(u16::MAX)))
}

/// Who gets the status line's room (as tmux does): the right side (the
/// machine, the clock) keeps its width while the current window still fits
/// beside it; the windows get the rest, those that do not fit left out
/// around the current one (the ones before it given room first), marked
/// `<` and `>` at the cut ends where a column is left for them. Only when
/// the current window cannot fit does the right side give way, as far as
/// that window and its marks need (it is cut at its start, marked `…`, so
/// the machine and the clock at its end stay); when the window cannot fit
/// even then, the right side keeps its width. A long right side
/// (a long pane title, the default path and load on a narrow terminal)
/// therefore never hides the current window, and many windows never hide
/// the right side. `x` is where the windows start (after status-left); one
/// column stays free between them and the right side.
fn plan_windows(cols: u16, x: u16, widths: &[u16], cur: Option<usize>, sep_w: u16, full: u16) -> WindowPlan {
    let n = widths.len();
    let total = span(widths, sep_w, 0, n);
    let fits = |need: u16, right: u16| u32::from(x) + u32::from(need) + 1 + u32::from(right) <= u32::from(cols);
    if fits(total, full) {
        return WindowPlan::marked(0, n, n, full);
    }
    let room_beside = |right: u16| cols.saturating_sub(x).saturating_sub(right.saturating_add(1));
    let Some(cur) = cur.filter(|&c| c < n) else {
        // No current window to keep: the list as far as it goes.
        let room = room_beside(full);
        let end = (0..=n).rev().find(|&e| span(widths, sep_w, 0, e).saturating_add(u16::from(e < n)) <= room);
        return WindowPlan::marked(0, end.unwrap_or(0), n, full);
    };
    // Giving way, the right side leaves a column for each mark too, when
    // there is room for them.
    let marks = u16::from(cur > 0) + u16::from(cur + 1 < n);
    let right_w = if fits(widths[cur], full) {
        full
    } else if fits(widths[cur].saturating_add(marks), 0) {
        room_beside(widths[cur] + marks)
    } else if fits(widths[cur], 0) {
        room_beside(widths[cur])
    } else {
        full
    };
    let room = room_beside(right_w);
    if total <= room {
        return WindowPlan::marked(0, n, n, right_w);
    }
    // The first window shown: as early as the room allows for it, the
    // windows up to the current one, and a `>` if any come after that one.
    // (When all those after it fit, so does the `>`: it is no wider than
    // a separator and a label.)
    let lead = |f: usize| u16::from(f > 0);
    let upto = |f: usize, e: usize| span(widths, sep_w, f, e).saturating_add(lead(f)).saturating_add(u16::from(e < n));
    let Some(first) = (0..=cur).find(|&f| upto(f, cur + 1) <= room) else {
        // The current window and both marks do not fit: the window alone
        // if it fits (never drawn half), with the marks there is room for.
        let w = widths[cur];
        let before = cur > 0 && w < room;
        let after = cur + 1 < n && w.saturating_add(u16::from(before)) < room;
        let end = if w <= room { cur + 1 } else { cur };
        return WindowPlan { first: cur, end, before: before && end > cur, after: after && end > cur, right_w };
    };
    let mut end = cur + 1;
    while end < n && upto(first, end + 1) <= room {
        end += 1;
    }
    WindowPlan::marked(first, end, n, right_w)
}
/// The last `w` columns of `segs`, styles kept; a wide character cut in
/// two leaves a space in its place.
fn tail_segments(segs: &[Segment], w: u16) -> Vec<Segment> {
    use unicode_width::UnicodeWidthChar;
    let mut left = w;
    let mut out = Vec::new();
    for s in segs.iter().rev() {
        let mut text: Vec<char> = Vec::new();
        for c in s.text.chars().rev() {
            let cw = c.width().unwrap_or(0) as u16;
            if cw > left {
                if left > 0 {
                    text.push(' ');
                    left = 0;
                }
                break;
            }
            text.push(c);
            left -= cw;
        }
        out.push(Segment { text: text.into_iter().rev().collect(), style: s.style });
        if left == 0 {
            break;
        }
    }
    out.reverse();
    out
}

/// Display width of a segment list.
pub fn seg_width(segs: &[Segment]) -> u16 {
    segs.iter().map(|s| s.text.width() as u16).sum()
}

impl Grid {
    /// Write styled segments at (x, y) clipped to `max_w`; returns cells used.
    pub fn put_segments(&mut self, x: u16, y: u16, segs: &[Segment], max_w: u16) -> u16 {
        let mut used = 0u16;
        for s in segs {
            if used >= max_w {
                break;
            }
            used += self.put_str(x + used, y, &s.text, s.style, max_w - used);
        }
        used
    }
}

/// Draw a block of text over `area` (tmux view mode), from line `top` (kept
/// within the lines, so `usize::MAX` shows the end), in the colours of
/// `styled` where it has the line, a search's `hit` (the line, the columns
/// it takes) in inverse. The last row of the area shows a hint: which lines
/// these are and how to move when they do not all fit.
pub fn draw_overlay(
    g: &mut Grid,
    area: Rect,
    lines: &[String],
    styled: &[Vec<Segment>],
    top: usize,
    hit: Option<(usize, u16, u16)>,
) {
    if area.h == 0 || area.w == 0 {
        return;
    }
    let style = Style::colors(Color::Default, Color::Default);
    g.fill(area, style);
    let body_h = area.h.saturating_sub(1) as usize;
    let top = top.min(lines.len().saturating_sub(body_h));
    for (i, line) in lines.iter().enumerate().skip(top).take(body_h) {
        let y = area.y + (i - top) as u16;
        match styled.get(i) {
            Some(segs) => g.put_segments(area.x, y, segs, area.w),
            None => g.put_str(area.x, y, line, style, area.w),
        };
    }
    if let Some((at, col, w)) = hit
        && (top..top + body_h).contains(&at)
    {
        let y = area.y + (at - top) as u16;
        for x in col..col.saturating_add(w).min(area.w) {
            g.invert(area.x + x, y);
        }
    }
    let hint = if lines.len() > body_h && body_h > 0 {
        format!(
            "[{}-{} of {}] ↑ ↓ PgUp PgDn g G / ? n N, any other key closes",
            top + 1,
            top + body_h,
            crate::format::count(lines.len(), "line")
        )
    } else {
        "press any key".to_string()
    };
    g.fill(Rect { x: area.x, y: area.y + area.h - 1, w: area.w, h: 1 }, HINT_BAR);
    g.put_str(area.x, area.y + area.h - 1, &hint, HINT_BAR, area.w);
}

/// The prefix's panel (`prefix-hint`): what the next key does, a column a
/// group, at the bottom of `area` and centred. Groups that do not fit side
/// by side go below; rows that do not fit are left out. `title` goes in the
/// top border (the prefix), `footer` in the bottom one.
pub fn draw_key_hint(
    g: &mut Grid,
    area: Rect,
    title: &str,
    groups: &[(&str, Vec<super::keyhint::Entry>)],
    footer: &str,
) {
    let w = |s: &str| UnicodeWidthStr::width(s) as u16;
    // Each group: its keys' column width, and its own width.
    let cols: Vec<(u16, u16)> = groups
        .iter()
        .map(|(name, entries)| {
            let kw = entries.iter().map(|e| w(&e.keys)).max().unwrap_or(0);
            let lw = entries.iter().map(|e| w(&e.label)).max().unwrap_or(0);
            (kw, w(name).max(kw + 2 + lw))
        })
        .collect();
    const GAP: u16 = 3;
    let room = area.w.saturating_sub(4);
    // A group cut short says less than none: too narrow, no panel.
    if cols.iter().any(|&(_, cw)| cw > room) {
        return;
    }
    // A grid: as many columns as fit across, the groups in order, a column
    // as wide as its widest group, so the rows of groups line up.
    let width_of = |n: usize| -> (Vec<u16>, u16) {
        let mut ws = vec![0u16; n];
        for (i, &(_, cw)) in cols.iter().enumerate() {
            ws[i % n] = ws[i % n].max(cw);
        }
        let total = ws.iter().sum::<u16>() + GAP * (n as u16).saturating_sub(1);
        (ws, total)
    };
    let n = (1..=groups.len().max(1)).rev().find(|&n| width_of(n).1 <= room).unwrap_or(1);
    let (col_w, grid_w) = width_of(n);
    let bands: Vec<Vec<usize>> = (0..groups.len()).collect::<Vec<_>>().chunks(n).map(|c| c.to_vec()).collect();
    let band_h = |b: &Vec<usize>| b.iter().map(|&i| groups[i].1.len() as u16 + 1).max().unwrap_or(0);
    let inner_w = grid_w.max(w(title) + 2).max(w(footer) + 2).min(room);
    let inner_h = bands.iter().map(band_h).sum::<u16>() + (bands.len() as u16).saturating_sub(1);
    let (bw, bh) = (inner_w + 4, (inner_h + 2).min(area.h));
    if bw > area.w || bh < 3 {
        return;
    }
    let rect = Rect { x: area.x + (area.w - bw) / 2, y: area.y + area.h - bh, w: bw, h: bh };
    let border = g.ui.frame(Color::Idx(3));
    let plain = Style::default();
    g.fill(rect, plain);
    let (x0, y0, y1) = (rect.x, rect.y, rect.y + rect.h - 1);
    draw_frame(g, rect, border);
    g.put_str(x0 + 2, y0, &format!(" {title} "), Style { bold: true, ..border }, bw.saturating_sub(4));
    if !footer.is_empty() {
        g.put_str(x0 + 2, y1, &format!(" {footer} "), border, bw.saturating_sub(4));
    }
    // Each group's name in a colour of its own, in the tree's order (blue,
    // purple, green, cyan), so the columns read apart.
    let heads = [Color::Idx(4), Color::Idx(5), Color::Idx(2), Color::Idx(6)];
    let key = Style { bold: true, ..Style::colors(Color::Idx(3), Color::Default) };
    let bottom = y1; // rows from here on are the border's
    let mut y = y0 + 1;
    for b in &bands {
        let mut x = x0 + 2;
        for (pos, &i) in b.iter().enumerate() {
            let (kw, _) = cols[i];
            let cw = col_w[pos];
            let (name, entries) = &groups[i];
            let limit = |row: u16| row < bottom;
            if limit(y) {
                let head = Style { bold: true, ..Style::colors(heads[i % heads.len()], Color::Default) };
                g.put_str(x, y, name, head, cw);
            }
            for (n, e) in entries.iter().enumerate() {
                let row = y + 1 + n as u16;
                if !limit(row) {
                    break;
                }
                g.put_str(x, row, &e.keys, key, kw);
                g.put_str(x + kw + 2, row, &e.label, plain, cw.saturating_sub(kw + 2));
            }
            x += cw + GAP;
        }
        y += band_h(b) + 1;
    }
}

/// `display-popup`: a box with a program inside it, drawn over everything
/// else. Returns where the cursor sits, or None when the popup has no room
/// for one. `hint` replaces the bottom border text once the command is done.
pub fn draw_popup(
    g: &mut Grid,
    rect: Rect,
    screen: &vt100::Screen,
    border: Color,
    hint: Option<&str>,
) -> Option<(u16, u16)> {
    if rect.w < 3 || rect.h < 3 {
        return None;
    }
    let style = g.ui.frame(border);
    let plain = Style::default();
    g.fill(rect, plain);
    let (x0, y0, y1) = (rect.x, rect.y, rect.y + rect.h - 1);
    draw_frame(g, rect, style);
    if let Some(h) = hint {
        g.put_str(x0 + 2, y1, &format!(" {h} "), style, rect.w.saturating_sub(4));
    }
    let inner = Rect { x: x0 + 1, y: y0 + 1, w: rect.w - 2, h: rect.h - 2 };
    g.blit_screen(inner, screen);
    if screen.hide_cursor() {
        return None;
    }
    let (cy, cx) = screen.cursor_position();
    if cx < inner.w && cy < inner.h { Some((inner.x + cx, inner.y + cy)) } else { None }
}

/// `display-panes`: a pane's number, centred in its rectangle, big enough to
/// read at a glance (the active pane in the active colour).
/// Write `parts` at the right end of row `row` of `rect`, but only over
/// cells that are blank and uncoloured, with two more blank ones before it:
/// what a line says is never covered. Returns whether it fit.
pub fn draw_stamp(g: &mut Grid, rect: Rect, row: u16, parts: &[(String, Style)]) -> bool {
    let width: u16 = parts.iter().map(|(s, _)| UnicodeWidthStr::width(s.as_str()) as u16).sum();
    if row >= rect.h || rect.w < width + 2 {
        return false;
    }
    let y = rect.y + row;
    let end = (rect.x + rect.w).min(g.cols);
    let Some(x0) = end.checked_sub(width) else { return false };
    if y >= g.rows || x0 < rect.x + 2 {
        return false;
    }
    let free = (x0 - 2..end).all(|x| {
        let c = g.get(x, y);
        c.text() == " " && !c.cont && c.style.bg == Color::Default && !c.style.inverse
    });
    if !free {
        return false;
    }
    let mut x = x0;
    for (s, style) in parts {
        x += g.put_str(x, y, s, *style, end - x);
    }
    true
}

/// The rectangle a focus frame is at, `t` of the way (0..=1) from `from`
/// to `to`, eased out: quick to leave, gentle to arrive.
pub fn frame_at(from: Rect, to: Rect, t: f32) -> Rect {
    let t = t.clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - t).powi(3);
    let lerp = |a: u16, b: u16| (f32::from(a) + (f32::from(b) - f32::from(a)) * e).round() as u16;
    Rect { x: lerp(from.x, to.x), y: lerp(from.y, to.y), w: lerp(from.w, to.w), h: lerp(from.h, to.h) }
}

/// A focus frame: a rounded outline on the edge of `r`, over whatever is
/// there. A wide character it cuts in half loses the other half too, so no
/// half character is left to shift the row.
pub fn draw_frame(g: &mut Grid, r: Rect, style: Style) {
    if r.w < 2 || r.h < 2 {
        return;
    }
    let (x1, y1) = (r.x + r.w - 1, r.y + r.h - 1);
    let mut put = |x: u16, y: u16, s: &str| {
        if x >= g.cols || y >= g.rows {
            return;
        }
        let c = g.get(x, y);
        if c.wide {
            g.set(x + 1, y, Cell::blank(c.style));
        } else if c.cont && x > 0 {
            let head = g.get(x - 1, y).style;
            g.set(x - 1, y, Cell::blank(head));
        }
        g.set(x, y, Cell::new(s, false, style));
    };
    for x in r.x + 1..x1 {
        put(x, r.y, "─");
        put(x, y1, "─");
    }
    for y in r.y + 1..y1 {
        put(r.x, y, "│");
        put(x1, y, "│");
    }
    put(r.x, r.y, "╭");
    put(x1, r.y, "╮");
    put(r.x, y1, "╰");
    put(x1, y1, "╯");
}

/// Under the number: the pane's name (`rename-pane`) as `%name`, the way
/// `-t %name` finds it, and its work mode (`%build · shell`); a pane
/// without a name shows its mode alone.
pub fn draw_pane_number(g: &mut Grid, rect: Rect, number: usize, colour: Color, name: Option<&str>, mode: &str) {
    // The digits are drawn with `█`, so the colour is the foreground.
    let style = Style::colors(colour, Color::Default);
    let text = number.to_string();
    let label = Some(match name {
        Some(n) => format!("%{n} · {mode}"),
        None => mode.to_string(),
    })
    .filter(|l| !l.is_empty());
    if draw_big_text(g, rect, &text, style) {
        let Some(label) = label else { return };
        // A blank row under the digits, else right under them, else above.
        let top = rect.y + (rect.h - 5) / 2;
        let bottom = rect.y + rect.h;
        let y = [top + 6, top + 5].into_iter().find(|y| *y < bottom).or(top.checked_sub(1).filter(|y| *y >= rect.y));
        if let Some(y) = y {
            // Names are letters, digits, `-` and `_`, the mode a word: a
            // column each (the `·` too).
            let w = (label.chars().count() as u16).min(rect.w);
            g.put_str(rect.x + (rect.w - w) / 2, y, &label, style, w);
        }
    } else if rect.w > 0 && rect.h > 0 {
        // Too small for the block digits: plain text in the corner.
        let text = label.map_or(text.clone(), |l| format!("{text} {l}"));
        g.put_str(rect.x, rect.y, &text, style, rect.w);
    }
}

/// `clock-mode` over a pane: the time in big digits (`12`: the hours as
/// 1 to 12, AM / PM small beside them), and under them `lines`, centred,
/// each with its colour (None: the pane's own). The whole block is centred
/// in `rect`; lines that do not fit go from the last up, so the time stays.
/// Too small for the big digits: the time as text in the corner.
///
/// `calendar`: under the lines, past a blank row, the month (today in the
/// clock's colour, reversed), only when all the lines are shown and all of
/// it fits; the time and the lines come first, and an animation under it
/// keeps `ANIMATION_KEEPS` rows.
///
/// `below`: something is to be drawn under it (an animation): the block
/// sits a third of the free rows down instead of half, and the rows under
/// it, past a blank one, are given back; whatever room the time and the
/// lines take comes first.
/// The rows an animation under the clock keeps before a calendar takes any
/// (the bars need theirs, with their names and figures under them).
pub const ANIMATION_KEEPS: u16 = 10;

/// The clock's colours: the hours (and AM / PM, today in the calendar, the
/// time as text when small), the minutes, and the colon between them. One
/// colour (`clock-mode-colour`) is all three.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClockInk {
    pub hours: Color,
    pub minutes: Color,
    pub colon: Color,
}

impl From<Color> for ClockInk {
    fn from(c: Color) -> Self {
        ClockInk { hours: c, minutes: c, colon: c }
    }
}

/// How the clock is drawn: the hours as 12 or 24 (`clock-mode-style`), the
/// face (`clock-mode-face`), and whether its digits roll when the minute
/// turns (`motion`: `animation`). From the hours alone: the blocks, still.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ClockForm {
    pub hours: u8,
    pub face: Face,
    pub motion: bool,
}

impl From<u8> for ClockForm {
    fn from(hours: u8) -> Self {
        ClockForm { hours, face: Face::Blocks, motion: false }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_clock(
    g: &mut Grid,
    rect: Rect,
    now: chrono::DateTime<chrono::Local>,
    form: impl Into<ClockForm>,
    ink: impl Into<ClockInk>,
    lines: &[(String, Option<Color>)],
    calendar: bool,
    below: bool,
) -> Option<Rect> {
    let (form, ink): (ClockForm, ClockInk) = (form.into(), ink.into());
    let format = if form.hours == 12 { "%-I:%M" } else { "%H:%M" };
    let (time, ampm) =
        (now.format(format).to_string(), if form.hours == 12 { now.format("%p").to_string() } else { String::new() });
    let style = Style::colors(ink.hours, Color::Default);
    let colon = time.find(':').unwrap_or(time.len());
    let digit = |i: usize| match i.cmp(&colon) {
        std::cmp::Ordering::Less => style,
        std::cmp::Ordering::Equal => Style::colors(ink.colon, Color::Default),
        std::cmp::Ordering::Greater => Style::colors(ink.minutes, Color::Default),
    };
    g.fill(rect, Style::default());
    if rect.w == 0 || rect.h == 0 {
        return None;
    }
    // The face asked for, else the blocks where it has no room; neither:
    // the time as text in the corner.
    let fits = |f: &Face| {
        let (w, h) = f.size(&time);
        rect.w >= w && rect.h >= h
    };
    let Some(face) = [form.face, Face::Blocks].into_iter().find(fits) else {
        let text = if ampm.is_empty() { time } else { format!("{time} {ampm}") };
        g.put_str(rect.x, rect.y, &text, style, rect.w);
        return None;
    };
    let (big_w, big_h) = face.size(&time);
    // A blank row between the face and the lines, when there are any.
    let room = usize::from(rect.h.saturating_sub(big_h + 1));
    let shown = &lines[..lines.len().min(room)];
    let mut total = big_h + if shown.is_empty() { 0 } else { 1 + shown.len() as u16 };
    let month = calendar.then(|| super::clock::month(now.date_naive()));
    // With something under it, that keeps its rows first: its band as it
    // would be, the block a third of the free rows down and a blank row.
    let month = month.filter(|(rows, _)| {
        let with = total + 1 + rows.len() as u16;
        let band = |t: u16| rect.h.saturating_sub((rect.h - t) / 3 + t + 1);
        // (A line left out means no row is left: it never fits then.)
        rect.w >= 20 && with <= rect.h && (!below || band(with) >= ANIMATION_KEEPS)
    });
    let month_at = total + 1;
    if let Some((rows, _)) = &month {
        total += 1 + rows.len() as u16;
    }
    let free = rect.h - total;
    let y0 = rect.y + if below { free / 3 } else { free / 2 };
    let x0 = rect.x + (rect.w - big_w) / 2;
    if face == Face::Analog {
        let marks = Style::colors(ink.colon, Color::Default);
        let second = Style::colors(ink.minutes, Color::Default);
        let at = Rect { x: x0, y: y0, w: big_w, h: big_h };
        super::clockface::dial(g, at, now, super::clockface::DialInk { hands: style, second, marks });
    } else {
        let from = super::clockface::rolling(now, format).filter(|_| form.motion);
        super::clockface::digits(g, x0, y0, face, &time, from.as_ref().map(|(t, s)| (t.as_str(), *s)), digit);
        let x_end = x0 + big_w;
        if !ampm.is_empty() && x_end + 2 <= rect.x + rect.w {
            g.put_str(x_end, y0 + big_h - 1, &ampm, style, 2);
        }
    }
    for (i, (text, fg)) in shown.iter().enumerate() {
        let width = unicode_width::UnicodeWidthStr::width(text.as_str()) as u16;
        let x = rect.x + rect.w.saturating_sub(width) / 2;
        let line_style = fg.map_or(Style::default(), |c| Style::colors(c, Color::Default));
        g.put_str(x, y0 + big_h + 1 + i as u16, text, line_style, rect.x + rect.w - x);
    }
    if let Some((rows, (ty, tx))) = &month {
        // The month's name in the hours' colour, the days' names faint, the
        // weekend (the last two columns, from 15) red.
        let x = rect.x + (rect.w - 20) / 2;
        let weekend = Style::colors(Color::Idx(1), Color::Default);
        for (i, r) in rows.iter().enumerate() {
            let y = y0 + month_at + i as u16;
            let (head, end) = match i {
                0 => (Style { bold: true, ..style }, None),
                1 => (Style::colors(Color::Idx(8), Color::Default), Some(weekend)),
                _ => (Style::default(), Some(weekend)),
            };
            g.put_str(x, y, r, head, 20);
            if let (Some(end), Some(tail)) = (end, r.get(15..)) {
                g.put_str(x + 15, y, tail, end, 5);
            }
        }
        let today = Style { inverse: true, ..style };
        let day = &rows[*ty][*tx..*tx + 2];
        g.put_str(x + *tx as u16, y0 + month_at + *ty as u16, day, today, 2);
    }
    let y = y0 + total + 1;
    (below && y < rect.y + rect.h).then(|| Rect { x: rect.x, y, w: rect.w, h: rect.y + rect.h - y })
}

/// Draw digits and `:` as 3x5 blocks centred in `rect`; false when there is
/// no room. Used by `display-panes` and `clock-mode`.
pub fn draw_big_text(g: &mut Grid, rect: Rect, text: &str, style: Style) -> bool {
    draw_big_text_with(g, rect, text, |_| style)
}

/// `draw_big_text` with each character in a style of its own, by its place
/// in `text`.
fn draw_big_text_with(g: &mut Grid, rect: Rect, text: &str, style_of: impl Fn(usize) -> Style) -> bool {
    let (big_w, big_h) = Face::Blocks.size(text);
    if rect.w < big_w || rect.h < big_h {
        return false;
    }
    let x0 = rect.x + (rect.w - big_w) / 2;
    let y0 = rect.y + (rect.h - big_h) / 2;
    // Solid blocks rather than coloured spaces, so they show whatever the
    // pane's background is.
    super::clockface::digits(g, x0, y0, Face::Blocks, text, None, style_of);
    true
}

/// The `choose-tree` picker: `lines` from `top` fill the area, line `sel` is
/// highlighted in `mode-style` (keepane's default: bold yellow on black; tmux's
/// is black on yellow), the last row is the key hint.
/// `actions` is the hint's middle piece: what Enter (and any other action
/// key) does for this kind of list. `status` (the filter, the tag count)
/// sits at the right end of the hint row and wins over the hint when the
/// row is too narrow for both: it is state, the hint is not.
/// Draw in the theme's colours (`pane-colours`, `window-style`): the
/// palette's first 16 as the theme's own everywhere, and the default colours
/// as `fg` / `bg` everywhere but row `bar` (the status line, which has a
/// style of its own). With neither set, the grid is left as it is: the
/// terminal's own colours.
pub fn recolor(g: &mut Grid, bar: Option<u16>, fg: Color, bg: Color, palette: &[Color]) {
    let palette = (palette.len() == 16).then_some(palette);
    if fg == Color::Default && bg == Color::Default && palette.is_none() {
        return;
    }
    let map = |c: Color| match (c, palette) {
        (Color::Idx(n), Some(p)) if n < 16 => p[usize::from(n)],
        _ => c,
    };
    let cols = usize::from(g.cols);
    for (i, cell) in g.cells.iter_mut().enumerate() {
        let s = &mut cell.style;
        let (was_fg, was_bg) = (s.fg, s.bg);
        s.fg = map(s.fg);
        s.bg = map(s.bg);
        if bar != Some((i / cols.max(1)) as u16) {
            if s.fg == Color::Default {
                s.fg = fg;
            }
            if s.bg == Color::Default {
                s.bg = bg;
            }
            // Text whose colour the theme gave (the default, one of the 16)
            // on a background the program painted itself: a program that
            // took the terminal for a dark one paints its own dark box and
            // leaves its text "default" or "white", which a light theme
            // draws as dark ink, and the text is gone. Too close to its
            // background (under 3:1, WCAG's least for large text), it takes the theme's text or paper,
            // whichever reads; a colour the program chose itself is its own.
            let themed = was_fg == Color::Default || matches!(was_fg, Color::Idx(n) if n < 16 && palette.is_some());
            if themed && was_bg != Color::Default && !s.inverse {
                s.fg = legible(s.fg, s.bg, [fg, bg]);
            }
        }
    }
}

/// `pane-dim`: the background the panes the keys are not in take, a shade
/// off the theme's `bg`: darker (35% of the way to black on dark paper,
/// 5% on light), so text keeps reading on it (4.5:1, a test in config.rs
/// checks). None when the panes are in the terminal's own
/// colours: there is no colour to shade.
pub fn dimmed(bg: Color) -> Option<Color> {
    let (r, g, b) = rgb_of(bg)?;
    let dark = contrast((r, g, b), (0, 0, 0)) < contrast((r, g, b), (255, 255, 255));
    let k = if dark { 0.35 } else { 0.05 };
    let shade = |v: u8| (f64::from(v) * (1.0 - k)).round() as u8;
    Some(Color::Rgb(shade(r), shade(g), shade(b)))
}

/// The cells of `rect` on the default background (a pane's own, not one a
/// program painted) put on `bg`.
pub fn dim_rect(g: &mut Grid, rect: Rect, bg: Color) {
    for y in rect.y..rect.y.saturating_add(rect.h).min(g.rows) {
        for x in rect.x..rect.x.saturating_add(rect.w).min(g.cols) {
            let i = usize::from(y) * usize::from(g.cols) + usize::from(x);
            if let Some(cell) = g.cells.get_mut(i)
                && cell.style.bg == Color::Default
            {
                cell.style.bg = bg;
            }
        }
    }
}

/// A colour as RGB: as given, or one of the 256 past the first 16
/// (xterm's cube and greys); None for the first 16 or the default, whose
/// look the terminal decides.
fn rgb_of(c: Color) -> Option<(u8, u8, u8)> {
    match c {
        Color::Rgb(r, g, b) => Some((r, g, b)),
        Color::Idx(n) if n >= 232 => {
            let v = 8 + 10 * (n - 232);
            Some((v, v, v))
        }
        Color::Idx(n) if n >= 16 => {
            let step = |k: u8| if k == 0 { 0 } else { 55 + 40 * k };
            let n = n - 16;
            Some((step(n / 36), step(n / 6 % 6), step(n % 6)))
        }
        _ => None,
    }
}

/// WCAG's contrast between two colours, 1 to 21.
fn contrast((r1, g1, b1): (u8, u8, u8), (r2, g2, b2): (u8, u8, u8)) -> f64 {
    let lum = |r: u8, g: u8, b: u8| {
        let ch = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
    };
    let (x, y) = (lum(r1, g1, b1), lum(r2, g2, b2));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Text `fg` on `bg` as it is when it reads (3:1 or more, or either
/// colour not known as RGB), else the one of `choices` that reads best on
/// `bg`, when that reads better. The page does the same (web/src/ansi.ts).
fn legible(fg: Color, bg: Color, choices: [Color; 2]) -> Color {
    let (Some(f), Some(b)) = (rgb_of(fg), rgb_of(bg)) else { return fg };
    let now = contrast(f, b);
    if now >= 3.0 {
        return fg;
    }
    choices
        .into_iter()
        .filter_map(|c| rgb_of(c).map(|rgb| (c, contrast(rgb, b))))
        .filter(|&(_, r)| r > now)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(fg, |(c, _)| c)
}

/// One `hints` pick: the thing found at `row`, `col` of the pane at `rect`
/// (`width` cells), shown in the theme's accent (`Ui::accent`) and underlined, with what is left of its label over its first cells as a
/// block of it (black on yellow).
pub fn draw_hint(g: &mut Grid, rect: Rect, row: u16, col: u16, width: u16, label: &str) {
    if row >= rect.h || col >= rect.w {
        return;
    }
    let y = rect.y + row;
    for x in rect.x + col..rect.x + col.saturating_add(width).min(rect.w) {
        if x < g.cols && y < g.rows {
            let mut cell = g.get(x, y).clone();
            cell.style.fg = g.ui.accent;
            cell.style.underline = true;
            cell.style.inverse = false;
            g.set(x, y, cell);
        }
    }
    let style = Style { bold: true, ..g.ui.block() };
    g.put_str(rect.x + col, y, label, style, rect.w - col);
}

/// A prompt (with its input) or else a message across row `y`, the way the
/// status line shows them; with `status off` they are drawn over the bottom
/// row instead, so a prompt is never typed blind. Returns where the cursor
/// goes for a prompt.
pub fn draw_notice(
    g: &mut Grid,
    y: u16,
    prompt: Option<&(String, String, usize)>,
    message: Option<&str>,
) -> Option<(u16, u16)> {
    // In `message-style` (bright on the quiet bar): a prompt's label bold,
    // in the theme's accent.
    let style = g.ui.message;
    let label_style = Style { bold: true, ..Style::colors(g.ui.accent, style.bg) };
    let cols = g.cols;
    if let Some((label, input, ci)) = prompt {
        g.fill(Rect { x: 0, y, w: cols, h: 1 }, style);
        let used = g.put_str(0, y, label, label_style, cols);
        let before: String = input.chars().take(*ci).collect();
        let bw = before.width() as u16;
        g.put_str(used, y, input, style, cols.saturating_sub(used));
        return Some(((used + bw).min(cols.saturating_sub(1)), y));
    }
    if let Some(m) = message {
        g.fill(Rect { x: 0, y, w: cols, h: 1 }, style);
        g.put_str(0, y, m, style, cols);
    }
    None
}

/// A menu's line, as the picker holds it: `(k) Name` an item (its name, its
/// key), a line of `-` a rule, anything else a label nobody picks.
enum MenuLine<'a> {
    Item(&'a str, &'a str),
    Rule,
    Label(&'a str),
}

fn menu_line(line: &str) -> MenuLine<'_> {
    if !line.is_empty() && line.chars().all(|c| c == '-') {
        return MenuLine::Rule;
    }
    if let Some(rest) = line.strip_prefix('(')
        && let Some(n) = rest.find(") ").filter(|&n| (1..=6).contains(&n))
    {
        return MenuLine::Item(&rest[n + 2..], &rest[..n]);
    }
    MenuLine::Label(line)
}

/// Whether `area` has room for a menu's box; else the menu is drawn as a
/// list (`draw_chooser`), and its rows are the list's.
pub fn menu_fits(area: Rect) -> bool {
    area.w >= 12 && area.h >= 3
}

/// What a menu says at the bottom of its box.
const MENU_FOOT: &str = "Enter · q";

/// Where a menu goes in `area`: its box, as wide as its widest item (a
/// marker, the name, a gap, the key) and its title, as tall as its items
/// (as many as fit), in the middle; and the rows inside it that hold the
/// items. `lines` are the picker's, its title first when `titled`.
pub fn menu_box(area: Rect, lines: &[String], titled: bool) -> (Rect, Rect) {
    let items = &lines[usize::from(titled).min(lines.len())..];
    let (mut name_w, mut key_w) = (0usize, 0usize);
    for l in items {
        match menu_line(l) {
            MenuLine::Item(n, k) => {
                name_w = name_w.max(n.width());
                key_w = key_w.max(k.width());
            }
            MenuLine::Label(s) => name_w = name_w.max(s.width()),
            MenuLine::Rule => {}
        }
    }
    let title_w = if titled { lines[0].width() + 4 } else { 0 };
    let inner = (2 + name_w + if key_w > 0 { 3 + key_w } else { 0 } + 2).max(title_w).max(MENU_FOOT.width() + 6);
    let w = (inner as u16 + 2).min(area.w);
    let body_h = (items.len() as u16).min(area.h.saturating_sub(2));
    let h = body_h + 2;
    let (x, y) = (area.x + (area.w - w) / 2, area.y + area.h.saturating_sub(h) / 2);
    (Rect { x, y, w, h }, Rect { x: x + 1, y: y + 1, w: w.saturating_sub(2), h: body_h })
}

/// `display-menu`: a box in the middle, rounded, its title on the top
/// edge; each item its name and, at the right, its key; rules across, joined
/// to the edges; the picked item on the quiet bar, marked at the left,
/// its name bright. As many items as fit, from `top`.
pub fn draw_menu(g: &mut Grid, area: Rect, lines: &[String], sel: usize, top: usize, titled: bool) {
    // No room for a box: the list, as much of it as fits.
    if !menu_fits(area) {
        draw_chooser(g, area, lines, sel, top, "Enter select", "");
        return;
    }
    let (outer, body) = menu_box(area, lines, titled);
    let border = g.ui.frame(Color::Idx(3));
    g.fill(outer, Style::default());
    draw_frame(g, outer, border);
    if titled {
        g.put_str(
            outer.x + 2,
            outer.y,
            &format!(" {} ", lines[0]),
            Style { bold: true, ..border },
            outer.w.saturating_sub(4),
        );
    }
    let foot = format!(" {MENU_FOOT} ");
    let fw = foot.width() as u16;
    if outer.w >= fw + 4 {
        let y1 = outer.y + outer.h - 1;
        g.put_str(outer.x + outer.w - fw - 2, y1, &foot, Style::colors(Color::Idx(8), Color::Default), fw);
    }
    let key = Style { bold: true, ..Style::colors(Color::Idx(3), Color::Default) };
    let picked_style = g.ui.mode;
    let bright = Style { bold: true, ..Style::colors(Color::Idx(15), picked_style.bg) };
    let first = usize::from(titled).max(top);
    for (row, i) in (first..lines.len()).take(usize::from(body.h)).enumerate() {
        let y = body.y + row as u16;
        match menu_line(&lines[i]) {
            MenuLine::Rule => {
                for x in body.x..body.x + body.w {
                    g.set(x, y, Cell::new("─", false, border));
                }
                g.set(outer.x, y, Cell::new("├", false, border));
                g.set(outer.x + outer.w - 1, y, Cell::new("┤", false, border));
            }
            MenuLine::Label(s) => {
                g.put_str(body.x + 2, y, s, Style::colors(Color::Idx(8), Color::Default), body.w.saturating_sub(3));
            }
            MenuLine::Item(name, k) => {
                let picked = i == sel;
                if picked {
                    g.fill(Rect { x: body.x, y, w: body.w, h: 1 }, Style::colors(Color::Default, picked_style.bg));
                    g.set(body.x, y, Cell::new("▌", false, picked_style));
                }
                let kw = k.width() as u16;
                let room = body.w.saturating_sub(kw + 5);
                g.put_str(body.x + 2, y, name, if picked { bright } else { Style::default() }, room);
                let kx = body.x + body.w.saturating_sub(kw + 2);
                g.put_str(kx, y, k, if picked { picked_style } else { key }, kw);
            }
        }
    }
}
/// The columns of the machines' box (`choose-ssh`) that fit, and how wide
/// each is: the name always; then, as room allows, when it was used, how
/// often, who and where, and the panes connected (or where it was found).
#[derive(Clone, Copy, Debug, PartialEq)]
struct SshCols {
    name: usize,
    when: usize,
    count: usize,
    detail: usize,
    tag: usize,
}

impl SshCols {
    /// Inside the box: the marker and the dot, the columns, a gap of two
    /// before each but the name, a space at the end.
    fn width(&self) -> usize {
        let gap = |w: usize| if w > 0 { w + 2 } else { 0 };
        3 + self.name + gap(self.detail) + gap(self.when) + gap(self.count) + gap(self.tag) + 1
    }
}

fn ssh_tag(r: &super::sshhosts::Row) -> String {
    if r.panes.is_empty() {
        r.source.to_string()
    } else {
        r.panes.iter().map(|(_, a)| a.as_str()).collect::<Vec<_>>().join(" ")
    }
}

fn ssh_count(r: &super::sshhosts::Row) -> String {
    if r.count > 0 { format!("×{}", r.count) } else { String::new() }
}

/// What the machines' box says on its bottom edge, the keys first.
const SSH_KEYS: [(&str, &str); 6] =
    [("Enter", "connect"), ("s", "split"), ("y", "copy"), ("d", "remove"), ("f", "filter"), ("q", "")];

/// One key on the box's lower edge as drawn: ` k what `.
fn ssh_key_width(k: &str, what: &str) -> usize {
    k.width() + if what.is_empty() { 0 } else { 1 + what.width() } + 2
}

/// Every key on the lower edge, a `·` between two.
fn ssh_keys_width() -> usize {
    SSH_KEYS.iter().map(|(k, w)| ssh_key_width(k, w)).sum::<usize>() + SSH_KEYS.len() - 1
}

/// The columns that fit in `room` (inside the box): the least needed go
/// first (the tag, who and where, how often, when), then the name is cut.
fn ssh_cols(rows: &[&super::sshhosts::Row], room: usize) -> SshCols {
    let w = |f: &dyn Fn(&super::sshhosts::Row) -> usize| rows.iter().map(|r| f(r)).max().unwrap_or(0);
    let mut c = SshCols {
        name: w(&|r| r.name.width()).min(32),
        when: w(&|r| r.when.width()),
        count: w(&|r| ssh_count(r).width()),
        detail: w(&|r| r.detail.width()).min(36),
        tag: w(&|r| ssh_tag(r).width()).min(24),
    };
    let drops: [fn(&mut SshCols); 4] = [|c| c.tag = 0, |c| c.detail = 0, |c| c.count = 0, |c| c.when = 0];
    for drop in drops {
        if c.width() <= room {
            break;
        }
        drop(&mut c);
    }
    if c.width() > room {
        c.name = c.name.saturating_sub(c.width() - room).max(1);
    }
    c
}

/// Where the machines' box goes in `area`: its outline, in the middle, as
/// wide as its columns (and its title and keys) and as tall as its rows
/// (as many as fit; two for the word when there are none); and the rows
/// inside it that hold the machines.
pub fn ssh_box(area: Rect, rows: &[&super::sshhosts::Row]) -> (Rect, Rect) {
    let inner = ssh_cols(rows, usize::from(area.w.saturating_sub(2))).width().max(ssh_keys_width() + 2).max(44);
    let w = (inner as u16 + 2).min(area.w);
    let n = if rows.is_empty() { 2 } else { rows.len() };
    let body_h = (n as u16).min(area.h.saturating_sub(2));
    let h = body_h + 2;
    let (x, y) = (area.x + (area.w - w) / 2, area.y + area.h.saturating_sub(h) / 2);
    (Rect { x, y, w, h }, Rect { x: x + 1, y: y + 1, w: w.saturating_sub(2), h: body_h })
}

/// `choose-ssh`: the machines in a box in the middle, rounded, `ssh` and
/// how many on its top edge, the keys on its bottom one. A row a machine: a
/// dot (green, a pane is connected to it now; hollow, it was connected to
/// before), its name, who and where, when and how often, and the panes on
/// it (or where it was found: the config, `known_hosts`, the history). The
/// picked row on the quiet bar, marked at the left. `total` is how many
/// there are before the filter.
#[allow(clippy::too_many_arguments)]
pub fn draw_ssh(
    g: &mut Grid,
    area: Rect,
    rows: &[&super::sshhosts::Row],
    sel: usize,
    top: usize,
    total: usize,
    filter: &str,
) {
    if !menu_fits(area) {
        let lines: Vec<String> = rows.iter().map(|r| format!("{} {}", r.name, r.detail)).collect();
        draw_chooser(g, area, &lines, sel, top, "Enter connect  s split  y copy  d remove", "");
        return;
    }
    let (outer, body) = ssh_box(area, rows);
    let border = g.ui.frame(Color::Idx(3));
    let faint = Style::colors(Color::Idx(8), Color::Default);
    g.fill(outer, Style::default());
    draw_frame(g, outer, border);
    // The top edge: the title at the left, how many at the right.
    let edge = outer.w.saturating_sub(4);
    let used = g.put_str(outer.x + 2, outer.y, " ssh ", Style { bold: true, ..border }, edge);
    let filter = filter.trim();
    let count = match (filter.is_empty(), total) {
        (true, 1) => " 1 machine ".to_string(),
        (true, n) => format!(" {n} machines "),
        (false, _) => format!(" “{filter}” {} of {total} ", rows.len()),
    };
    let cw = count.width() as u16;
    if used + cw < edge {
        g.put_str(outer.x + outer.w - 2 - cw, outer.y, &count, faint, cw);
    }
    // The bottom edge: the keys.
    let y1 = outer.y + outer.h - 1;
    let key = Style { bold: true, ..Style::colors(Color::Idx(3), Color::Default) };
    let mut x = outer.x + 2;
    let end = outer.x + outer.w.saturating_sub(2);
    for (n, (k, what)) in SSH_KEYS.iter().enumerate() {
        let text_w = ssh_key_width(k, what) as u16 + u16::from(n > 0);
        if x + text_w > end {
            break;
        }
        if n > 0 {
            x += g.put_str(x, y1, "·", faint, 1);
        }
        x += g.put_str(x, y1, " ", faint, 1);
        x += g.put_str(x, y1, k, key, k.width() as u16);
        if !what.is_empty() {
            x += g.put_str(x, y1, &format!(" {what}"), faint, end - x);
        }
        x += g.put_str(x, y1, " ", faint, 1);
    }
    if rows.is_empty() {
        let (head, tail) = if filter.is_empty() {
            ("no machine yet", "ssh from a pane, or name one in ~/.ssh/config")
        } else {
            ("nothing matches", "f changes the filter, Escape clears it")
        };
        for (i, (s, st)) in [(head, Style { bold: true, ..Style::default() }), (tail, faint)].into_iter().enumerate() {
            if (i as u16) < body.h {
                let sw = (s.width() as u16).min(body.w);
                g.put_str(body.x + (body.w - sw) / 2, body.y + i as u16, s, st, sw);
            }
        }
        return;
    }
    let c = ssh_cols(rows, usize::from(body.w));
    let green = Color::Idx(2);
    for (row, i) in (top..rows.len()).take(usize::from(body.h)).enumerate() {
        let r = rows[i];
        let y = body.y + row as u16;
        let picked = i == sel;
        let picked_style = g.ui.mode;
        let bg = if picked { picked_style.bg } else { Color::Default };
        let on = |fg: Color| Style::colors(fg, bg);
        if picked {
            g.fill(Rect { x: body.x, y, w: body.w, h: 1 }, on(Color::Default));
            g.set(body.x, y, Cell::new("▌", false, picked_style));
        }
        let live = !r.panes.is_empty();
        let (dot, dot_style) = match (live, r.count > 0) {
            (true, _) => ("●", on(green)),
            (false, true) => ("○", on(Color::Idx(8))),
            (false, false) => ("·", on(Color::Idx(8))),
        };
        g.set(body.x + 1, y, Cell::new(dot, false, dot_style));
        let name_style = if picked {
            Style { bold: true, ..on(Color::Idx(15)) }
        } else {
            Style { bold: true, ..on(Color::Default) }
        };
        let mut x = body.x + 3;
        x += g.put_str(x, y, &fit(&r.name, c.name), name_style, c.name as u16);
        let mut col = |x: &mut u16, w: usize, text: &str, st: Style, right: bool| {
            if w == 0 {
                return;
            }
            *x += 2;
            let text = if right && text.width() < w {
                format!("{}{text}", " ".repeat(w - text.width()))
            } else {
                fit(text, w)
            };
            *x += g.put_str(*x, y, &text, st, w as u16);
        };
        col(&mut x, c.detail, &r.detail, on(Color::Idx(8)), false);
        let when_style = if live { Style { bold: true, ..on(green) } } else { on(Color::Idx(7)) };
        col(&mut x, c.when, &r.when, when_style, true);
        col(&mut x, c.count, &ssh_count(r), on(Color::Idx(3)), true);
        let tag_style = if live { on(green) } else { on(Color::Idx(8)) };
        col(&mut x, c.tag, &ssh_tag(r), tag_style, false);
    }
    // More than fits: where the window is, on the right edge.
    let n = rows.len();
    let h = usize::from(body.h);
    if n > h && h > 0 {
        let thumb = (h * h).div_ceil(n).max(1);
        let at = (top * (h - thumb)).checked_div(n - h).unwrap_or(0);
        for i in at..(at + thumb).min(h) {
            g.set(outer.x + outer.w - 1, body.y + i as u16, Cell::new("┃", false, border));
        }
    }
}

pub fn draw_chooser(g: &mut Grid, area: Rect, lines: &[String], sel: usize, top: usize, actions: &str, status: &str) {
    draw_chooser_tinted(g, area, lines, &[], sel, top, actions, status);
}

/// `draw_chooser` with line `i` in colour `tints[i]` when it has one (a
/// session in the session list). Either way a line's leading key, `(x)`,
/// is yellow and bold, and a line of only `-` is drawn as a faint rule.
#[allow(clippy::too_many_arguments)]
pub fn draw_chooser_tinted(
    g: &mut Grid,
    area: Rect,
    lines: &[String],
    tints: &[Option<Color>],
    sel: usize,
    top: usize,
    actions: &str,
    status: &str,
) {
    if area.h == 0 || area.w == 0 {
        return;
    }
    let style = Style::colors(Color::Default, Color::Default);
    let hi = g.ui.mode;
    let key = Style { bold: true, ..Style::colors(Color::Idx(3), Color::Default) };
    let rule = Style::colors(Color::Idx(8), Color::Default);
    g.fill(area, style);
    let body_h = area.h.saturating_sub(1) as usize;
    for (row, (i, line)) in lines.iter().enumerate().skip(top).take(body_h).enumerate() {
        let y = area.y + row as u16;
        if i == sel {
            g.fill(Rect { x: area.x, y, w: area.w, h: 1 }, hi);
            g.put_str(area.x, y, line, hi, area.w);
            continue;
        }
        if !line.is_empty() && line.chars().all(|c| c == '-') {
            g.put_str(area.x, y, &"─".repeat(line.chars().count()), rule, area.w);
            continue;
        }
        let st = match tints.get(i).copied().flatten() {
            Some(c) => Style { bold: true, ..Style::colors(c, Color::Default) },
            None => style,
        };
        // `(x) ` first: the key that picks the line.
        let lead = line
            .strip_prefix('(')
            .and_then(|r| r.find(") ").filter(|&n| (1..=6).contains(&n)).map(|n| n + 3))
            .unwrap_or(0);
        let used = g.put_str(area.x, y, &line[..lead], key, area.w);
        g.put_str(area.x + used, y, &line[lead..], st, area.w - used);
    }
    draw_chooser_footer(g, area, lines.len(), sel, "j/k move  g/G top/bottom", actions, status);
}

/// The tree lines in front of each node of a tree, from the nodes' depths
/// in order (0 the root): `├─ ` before a node with a sibling after it, `└─ `
/// before the last, and for each level above, `│  ` where that ancestor has
/// a sibling still to come, else blanks.
pub fn tree_leads(depths: &[usize]) -> Vec<String> {
    let has_next = |i: usize| depths[i + 1..].iter().take_while(|&&d| d >= depths[i]).any(|&d| d == depths[i]);
    let mut out = Vec::with_capacity(depths.len());
    // For each level from 1: whether the ancestor there has a sibling to come.
    let mut open: Vec<bool> = Vec::new();
    for (i, &d) in depths.iter().enumerate() {
        if d == 0 {
            open.clear();
            out.push(String::new());
            continue;
        }
        open.truncate(d - 1);
        let mut lead: String =
            (0..d - 1).map(|k| if open.get(k).copied().unwrap_or(false) { "│  " } else { "   " }).collect();
        let next = has_next(i);
        lead.push_str(if next { "├─ " } else { "└─ " });
        out.push(lead);
        open.resize(d - 1, false);
        open.push(next);
    }
    out
}

/// The session tree as blocks: each line its tree lines, then a block in
/// its level's colour (the root cyan, a session blue, a window purple, a
/// pane green, as in the chart; the selected one a block of `mode-style`,
/// yellow) with its number
/// and what it is.
/// `rows` are (tree lines, block text, depth).
pub fn draw_tree(
    g: &mut Grid,
    area: Rect,
    rows: &[(String, String, usize)],
    sel: usize,
    top: usize,
    actions: &str,
    status: &str,
) {
    if area.h == 0 || area.w == 0 {
        return;
    }
    g.fill(area, Style::colors(Color::Default, Color::Default));
    let line = Style::colors(Color::Idx(8), Color::Default);
    let hi = g.ui.block();
    let block = |depth: usize, selected: bool| {
        let (fg, bg) = if selected { (hi.fg, hi.bg) } else { (Color::Idx(0), chart_colour(depth)) };
        Style { bold: selected || depth < 2, ..Style::colors(fg, bg) }
    };
    let body_h = area.h.saturating_sub(1) as usize;
    for (row, (i, (lead, text, depth))) in rows.iter().enumerate().skip(top).take(body_h).enumerate() {
        let y = area.y + row as u16;
        let x = area.x + g.put_str(area.x, y, lead, line, area.w).saturating_sub(area.x);
        let room = (area.x + area.w).saturating_sub(x);
        g.put_str(x, y, &format!(" {text} "), block(*depth, i == sel), room);
    }
    draw_chooser_footer(g, area, rows.len(), sel, "↑↓←→ move", actions, status);
}

/// One block of the chart view: what it is (`host`, `session`, `window`,
/// `pane`; empty for the root), how deep it is (0 the root), its two lines,
/// and whether it is its parent's current one (a session's current window,
/// a window's active pane).
pub struct ChartNode {
    pub kind: &'static str,
    pub depth: usize,
    pub title: String,
    pub info: String,
    pub active: bool,
}

/// A level's colour in the session tree, by depth (`draw_tree`): the root
/// cyan, a session blue, a window purple, a pane green.
fn chart_colour(depth: usize) -> Color {
    match depth {
        0 => Color::Idx(6),
        1 => Color::Idx(4),
        2 => Color::Idx(5),
        _ => Color::Idx(2),
    }
}

/// The same colours by what a chart block is (a machine, the root: cyan).
fn kind_colour(kind: &str) -> Color {
    match kind {
        "session" => Color::Idx(4),
        "window" => Color::Idx(5),
        "pane" => Color::Idx(2),
        _ => Color::Idx(6),
    }
}

/// Columns between two blocks of a chart row.
const CHART_GAP: usize = 2;
/// The widest a chart block gets; longer text is cut with `…`.
const CHART_BLOCK: usize = 30;

/// The parent of each node of a tree given in order by depths: the
/// nearest node before it one level up.
fn chart_parents(depths: &[usize]) -> Vec<Option<usize>> {
    let mut last: Vec<Option<usize>> = Vec::new();
    depths
        .iter()
        .enumerate()
        .map(|(i, &d)| {
            last.resize(d, None);
            let parent = d.checked_sub(1).and_then(|k| last.get(k).copied().flatten());
            last.push(Some(i));
            parent
        })
        .collect()
}

/// The branch the chart shows for the node `sel`: its ancestors from the
/// root, itself, then below it each level's current child (else its first).
pub fn chart_path(depths: &[usize], active: &[bool], sel: usize) -> Vec<usize> {
    if sel >= depths.len() {
        return Vec::new();
    }
    let parents = chart_parents(depths);
    let mut path = vec![sel];
    let mut at = sel;
    while let Some(p) = parents[at] {
        path.push(p);
        at = p;
    }
    path.reverse();
    let mut at = sel;
    loop {
        let kids: Vec<usize> = (at + 1..depths.len()).filter(|&i| parents[i] == Some(at)).collect();
        let Some(&next) = kids.iter().find(|&&i| active.get(i).copied().unwrap_or(false)).or(kids.first()) else {
            break;
        };
        path.push(next);
        at = next;
    }
    path
}

/// `s` cut or padded to exactly `w` columns, with `…` where it was cut.
fn fit(s: &str, w: usize) -> String {
    let sw = s.width();
    if sw <= w {
        return format!("{s}{}", " ".repeat(w - sw));
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + cw > w - 1 {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out + &" ".repeat(w - used - 1)
}

/// `s` without its first `n` columns; half of a wide character becomes a space.
fn skip_cols(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut out = String::new();
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used >= n {
            out.push(ch);
        } else if used + cw > n {
            out.push_str(&" ".repeat(used + cw - n));
        }
        used += cw;
    }
    out
}

/// How much of a block the chart draws: its box, one line (each at most
/// so many columns wide), or its number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ChartLevel {
    Box(usize),
    Line(usize),
    Number,
}

/// The label in a box's top border, when there is room for it.
fn chart_label(n: &ChartNode, w: usize) -> String {
    if n.kind.is_empty() || n.kind.width() + 4 > w { String::new() } else { format!(" {} ", n.kind) }
}

/// A block's number: its title's first word (after a tag's `*`).
fn chart_number(title: &str) -> &str {
    title.trim_start_matches("* ").split_whitespace().next().unwrap_or("")
}

fn chart_width(n: &ChartNode, level: ChartLevel, aw: usize) -> usize {
    let w = match level {
        ChartLevel::Box(cap) => (n.title.width().max(n.info.width()) + 4).max(n.kind.width() + 5).min(cap),
        ChartLevel::Line(cap) => (n.title.width() + 2).min(cap),
        ChartLevel::Number => chart_number(&n.title).width() + 2,
    };
    w.min(aw).max(1)
}

/// Where a block is joined to the rows above and below: a box's middle,
/// or just past its label when the label reaches that far; a line's middle.
fn chart_join_at(n: &ChartNode, w: usize, level: ChartLevel) -> usize {
    match level {
        ChartLevel::Box(_) => (w / 2).max(chart_label(n, w).width() + 1).min(w.saturating_sub(2)),
        _ => w / 2,
    }
}

/// A block's lines, each `w` columns. A box: what it is in the top border
/// (`up` puts a join there), its title, its info (not for the root), the
/// bottom border (`down` puts a join there). One line: `[title]`; a number:
/// `[n]`.
fn chart_lines(n: &ChartNode, w: usize, level: ChartLevel, root: bool, up: bool, down: bool) -> Vec<String> {
    if !matches!(level, ChartLevel::Box(_)) {
        let text = if level == ChartLevel::Number { chart_number(&n.title) } else { n.title.as_str() };
        return vec![if w >= 2 { format!("[{}]", fit(text, w - 2)) } else { fit(text, w) }];
    }
    let at = chart_join_at(n, w, level);
    let edge = |l: &str, r: &str, label: &str, join: Option<char>| -> String {
        if w < 2 {
            return fit("", w);
        }
        let mut cs: Vec<char> = format!("{l}{label}{}{r}", "─".repeat(w - 2 - label.width())).chars().collect();
        if let Some(j) = join
            && cs.get(at) == Some(&'─')
        {
            cs[at] = j;
        }
        cs.into_iter().collect()
    };
    let mid = |text: &str| if w >= 4 { format!("│ {} │", fit(text, w - 4)) } else { fit(text, w) };
    let mut out = vec![edge("╭", "╮", &chart_label(n, w), up.then_some('┴')), mid(&n.title)];
    if !root {
        out.push(mid(&n.info));
    }
    out.push(edge("╰", "╯", "", down.then_some('┬')));
    out
}

/// The line from a parent at `parent` across to its children at `mids`,
/// on row `y`.
fn chart_bar(g: &mut Grid, area: Rect, y: u16, parent: i32, mids: &[i32], style: Style) {
    let aw = area.w as i32;
    let lo = mids.iter().copied().chain([parent]).min().unwrap_or(parent);
    let hi = mids.iter().copied().chain([parent]).max().unwrap_or(parent);
    for x in lo.max(0)..=hi.min(aw - 1) {
        let (up, down, left, right) = (x == parent, mids.contains(&x), x > lo, x < hi);
        let ch = match (up, down, left, right) {
            (true, true, true, true) => "┼",
            (true, true, true, false) => "┤",
            (true, true, false, true) => "├",
            (true, true, false, false) | (true, false, false, false) | (false, true, false, false) => "│",
            (true, false, true, true) => "┴",
            (false, true, true, true) => "┬",
            (true, false, true, false) => "┘",
            (true, false, false, true) => "└",
            (false, true, true, false) => "┐",
            (false, true, false, true) => "┌",
            _ => "─",
        };
        g.put_str(area.x + x as u16, y, ch, style, 1);
    }
}

/// The session tree as a chart (`choose-tree-style chart`): the `keepane`
/// root on the first row; then the machines when this one is paired; the
/// sessions; the windows; the panes. Each row is spread across and joined
/// to its parents by lines (faint). Every block is an open box in its
/// kind's colour (`kind_colour`) with what it is in its top border, its
/// name in the text's colour and its info faint, the selected one all in
/// the highlight colour; the names on the selected branch are bold.
///
/// `all` off, only the selected branch is open: the sessions of the
/// machine on it, the windows of its session, that window's panes; a row
/// wider than the screen scrolls to keep its block on the branch in view.
/// `all` on (`a`), every node is drawn, each parent centred over what is
/// under it; when that does not fit, the blocks shrink to one line, then to
/// their numbers, and what is still too wide scrolls to the selection.
/// `‹` `›` say a row goes on past the edge.
pub fn draw_chart(g: &mut Grid, area: Rect, nodes: &[ChartNode], sel: usize, all: bool, actions: &str, status: &str) {
    if area.h == 0 || area.w == 0 {
        return;
    }
    g.fill(area, Style::colors(Color::Default, Color::Default));
    let line = Style::colors(Color::Idx(8), Color::Default);
    let depths: Vec<usize> = nodes.iter().map(|n| n.depth).collect();
    let active: Vec<bool> = nodes.iter().map(|n| n.active).collect();
    let path = chart_path(&depths, &active, sel);
    let parents = chart_parents(&depths);
    let kids = |p: usize| -> Vec<usize> { (p + 1..nodes.len()).filter(|&i| parents[i] == Some(p)).collect() };
    let aw = area.w as i32;
    let body_h = area.h.saturating_sub(1) as usize;
    // The rows of blocks, top down, and for each how deep it is.
    let rows: Vec<Vec<usize>> = if all {
        let deepest = depths.iter().copied().max().unwrap_or(0);
        (0..=deepest).map(|d| (0..nodes.len()).filter(|&i| depths[i] == d).collect::<Vec<_>>()).collect()
    } else {
        let mut rows = Vec::new();
        if let Some(&root) = path.first() {
            rows.push(vec![root]);
        }
        for &p in &path {
            let k = kids(p);
            if k.is_empty() {
                break;
            }
            rows.push(k);
        }
        rows
    };
    let rows: Vec<Vec<usize>> = rows.into_iter().filter(|r| !r.is_empty()).collect();
    if rows.is_empty() {
        draw_chooser_footer(g, area, nodes.len(), sel, "hjkl move", actions, status);
        return;
    }
    // How tall it is: the root's box three lines (one when short of room),
    // the others' four; one line each smaller; between rows, two lines of
    // joins, else one, else none. Counted for the whole tree's depth, not the
    // branch shown: a shorter branch takes the same size and place, so the
    // chart does not jump as the cursor moves.
    let depth = depths.iter().copied().max().unwrap_or(0) + 1;
    let need = |level: ChartLevel, root: usize, links: usize| {
        let h = if matches!(level, ChartLevel::Box(_)) { 4 } else { 1 };
        root + (depth - 1) * (h + links)
    };
    let gap = |level: ChartLevel| if matches!(level, ChartLevel::Box(_)) { CHART_GAP } else { 1 };
    // The whole tree, laid out at a size: each block's x and width.
    let lay_all = |level: ChartLevel| -> (Vec<i32>, Vec<usize>, i32) {
        let ws: Vec<usize> = nodes.iter().map(|n| chart_width(n, level, area.w as usize)).collect();
        let gp = gap(level);
        // Each subtree's width, children first (they come after their parent).
        let mut span = ws.clone();
        for i in (0..nodes.len()).rev() {
            let k = kids(i);
            if !k.is_empty() {
                let under = k.iter().map(|&c| span[c]).sum::<usize>() + gp * (k.len() - 1);
                span[i] = span[i].max(under);
            }
        }
        let mut left = vec![0i32; nodes.len()];
        let mut next = 0i32;
        for (i, p) in parents.iter().enumerate() {
            if p.is_none() {
                left[i] = next;
                next += (span[i] + gp) as i32;
            }
        }
        let total = (next - gp as i32).max(0);
        for i in 0..nodes.len() {
            let k = kids(i);
            let under = (k.iter().map(|&c| span[c]).sum::<usize>() + gp * k.len().saturating_sub(1)) as i32;
            let mut x = left[i] + (span[i] as i32 - under) / 2;
            for c in k {
                left[c] = x;
                x += (span[c] + gp) as i32;
            }
        }
        // A leaf in the middle of its span; a parent over the middle of its
        // first and last child (children first: they come after it).
        let mut xs: Vec<i32> = (0..nodes.len()).map(|i| left[i] + (span[i] - ws[i]) as i32 / 2).collect();
        for i in (0..nodes.len()).rev() {
            let k = kids(i);
            if let (Some(&a), Some(&b)) = (k.first(), k.last()) {
                let centre = (xs[a] + ws[a] as i32 / 2 + xs[b] + ws[b] as i32 / 2) / 2;
                xs[i] = (centre - ws[i] as i32 / 2).clamp(left[i], left[i] + (span[i] - ws[i]) as i32);
            }
        }
        (xs, ws, total)
    };
    // The size: branch mode keeps its boxes; the whole tree takes the first
    // that fits, else the numbers, scrolled.
    let (level, root_h, links) = if all {
        // Boxes, narrower and narrower; then one line each; then numbers.
        let mut tries = Vec::new();
        for cap in [CHART_BLOCK + 2, 20, 14] {
            tries.extend([(ChartLevel::Box(cap), 3, 2), (ChartLevel::Box(cap), 3, 1), (ChartLevel::Box(cap), 1, 1)]);
        }
        for cap in [20, 12] {
            tries.extend([(ChartLevel::Line(cap), 1, 2), (ChartLevel::Line(cap), 1, 1)]);
        }
        tries.extend([(ChartLevel::Number, 1, 2), (ChartLevel::Number, 1, 1)]);
        tries
            .into_iter()
            .find(|&(l, r, k)| need(l, r, k) <= body_h && lay_all(l).2 <= aw)
            .or_else(|| {
                [(ChartLevel::Number, 1, 2), (ChartLevel::Number, 1, 1)]
                    .into_iter()
                    .find(|&(l, r, k)| need(l, r, k) <= body_h)
            })
            .unwrap_or((ChartLevel::Number, 1, 0))
    } else {
        [(3, 2), (3, 1), (1, 1), (3, 0), (1, 0)]
            .into_iter()
            .find(|&(r, k)| need(ChartLevel::Box(CHART_BLOCK + 2), r, k) <= body_h)
            .map(|(r, k)| (ChartLevel::Box(CHART_BLOCK + 2), r, k))
            .unwrap_or((ChartLevel::Box(CHART_BLOCK + 2), 1, 0))
    };
    // Each block's x and width.
    let mut xs = vec![0i32; nodes.len()];
    let mut ws = vec![0usize; nodes.len()];
    if all {
        let (x, w, total) = lay_all(level);
        // Centred when it fits; else scrolled so that the selection is in
        // the middle, no blank past either end.
        let shift = if total <= aw {
            (aw - total) / 2
        } else {
            let mid = x.get(sel).copied().unwrap_or(0) + w.get(sel).copied().unwrap_or(0) as i32 / 2;
            (aw / 2 - mid).clamp(aw - total, 0)
        };
        xs = x.iter().map(|x| x + shift).collect();
        ws = w;
    } else {
        let mut parent_mid = aw / 2;
        for row in &rows {
            let rw: Vec<usize> = row.iter().map(|&i| chart_width(&nodes[i], level, area.w as usize)).collect();
            let total = (rw.iter().sum::<usize>() + CHART_GAP * (rw.len() - 1)) as i32;
            let on = row.iter().position(|i| path.contains(i)).unwrap_or(0);
            let before = (rw[..on].iter().sum::<usize>() + CHART_GAP * on) as i32;
            // Centred under its parent when it fits; else scrolled so that
            // the block on the branch is in the middle.
            let mut x = if total <= aw {
                (parent_mid - total / 2).clamp(0, aw - total)
            } else {
                -(before + rw[on] as i32 / 2 - aw / 2).clamp(0, total - aw)
            };
            for (&i, &w) in row.iter().zip(&rw) {
                xs[i] = x;
                ws[i] = w;
                x += (w + CHART_GAP) as i32;
            }
            let i = row[on];
            parent_mid = xs[i] + chart_join_at(&nodes[i], ws[i], level) as i32;
        }
    }
    let mid = |i: usize| xs[i] + chart_join_at(&nodes[i], ws[i], level) as i32;
    // A block's box in its kind's colour, its name in the text's (bold on the
    // selected branch), its info faint; the selected block solid: filled with
    // the highlight (`mode-style`: its text on its tint, bold), its edge in
    // the theme's accent. Drawn in the highlight's text colour alone, as
    // before, it was the theme's plain text colour and the least seen block.
    let (mode, accent) = (g.ui.mode, g.ui.accent);
    let edge_of = |i: usize| {
        if i == sel {
            Style { bold: true, ..Style::colors(accent, mode.bg) }
        } else {
            Style::colors(kind_colour(nodes[i].kind), Color::Default)
        }
    };
    let text_of = |i: usize, name: bool| {
        if i == sel {
            Style { bold: true, ..mode }
        } else if name {
            Style { bold: path.contains(&i), ..Style::colors(Color::Default, Color::Default) }
        } else {
            Style::colors(Color::Idx(8), Color::Default)
        }
    };
    // `s` from column `x` of the chart, cut at both edges.
    let put = |g: &mut Grid, x: i32, y: usize, s: &str, style: Style| {
        let w = s.width() as i32;
        if x >= aw || x + w <= 0 {
            return;
        }
        let (sx, s) = if x < 0 { (0, skip_cols(s, (-x) as usize)) } else { (x, s.to_string()) };
        g.put_str(area.x + sx as u16, y as u16, &s, style, (aw - sx) as u16);
    };
    // Each row's height, and where it starts below the chart's top.
    let height_of = |r: usize| match (level, r) {
        (ChartLevel::Box(_), 0) => root_h,
        (ChartLevel::Box(_), _) => 4,
        _ => 1,
    };
    let row_top = |r: usize| (0..r).map(|k| height_of(k) + links).sum::<usize>();
    // Up and down in the middle too, when it fits; else scrolled so that the
    // selection's row is in the middle, no blank past either end (as across).
    let (top, bottom) = (area.y as isize, (area.y as usize + body_h) as isize);
    let total = need(level, root_h, links);
    let mut y = if total <= body_h {
        top + ((body_h - total) / 2) as isize
    } else {
        let on = rows.iter().position(|r| r.contains(&sel)).unwrap_or(0);
        let mid = row_top(on) + height_of(on) / 2;
        top - mid.saturating_sub(body_h / 2).min(total - body_h) as isize
    };
    let shown_at = |y: isize| y >= top && y < bottom;
    for (r, row) in rows.iter().enumerate() {
        // The joins from the row above: down from each parent, then across.
        let shown: Vec<usize> = if r + 1 < rows.len() { rows[r + 1].clone() } else { Vec::new() };
        if r > 0 && links > 0 {
            for &p in &rows[r - 1] {
                let under: Vec<i32> = row.iter().filter(|&&c| parents[c] == Some(p)).map(|&c| mid(c)).collect();
                if under.is_empty() {
                    continue;
                }
                if links == 2 && shown_at(y) && (0..aw).contains(&mid(p)) {
                    g.put_str(area.x + mid(p) as u16, y as u16, "│", line, 1);
                }
                let bar = y + links as isize - 1;
                if shown_at(bar) {
                    chart_bar(g, area, bar as u16, mid(p), &under, line);
                }
            }
            y += links as isize;
        }
        let height = height_of(r);
        for &i in row {
            let (x, w) = (xs[i], ws[i]);
            if x >= aw || x + w as i32 <= 0 {
                continue;
            }
            let joined = links > 0 && matches!(level, ChartLevel::Box(_));
            let down = joined && shown.iter().any(|&c| parents[c] == Some(i));
            let lines = if r == 0 && height == 1 {
                vec![fit(&format!("  {}", nodes[i].title), w)]
            } else {
                chart_lines(&nodes[i], w, level, r == 0, joined && r > 0, down)
            };
            let last = lines.len().saturating_sub(1);
            for (dy, s) in lines.iter().enumerate() {
                let yy = y + dy as isize;
                if yy >= bottom {
                    break;
                }
                if yy < top {
                    continue;
                }
                let yy = yy as usize;
                let text = text_of(i, dy == 1 || height == 1);
                // How many characters at each end are the block's edge: a
                // box's `│ ` and ` │`, a line's `[` and `]`; its top and
                // bottom borders are all edge; the root's one line none.
                let ends = match level {
                    _ if r == 0 && height == 1 => 0,
                    ChartLevel::Box(_) if dy == 0 || dy == last => usize::MAX,
                    ChartLevel::Box(_) if w >= 4 => 2,
                    _ if w >= 2 && !matches!(level, ChartLevel::Box(_)) => 1,
                    _ => 0,
                };
                let cs: Vec<char> = s.chars().collect();
                if ends == usize::MAX || ends * 2 >= cs.len() {
                    put(g, x, yy, s, if ends == 0 { text } else { edge_of(i) });
                    continue;
                }
                let (a, rest) = cs.split_at(ends);
                let (mid, b) = rest.split_at(rest.len() - ends);
                let (a, mid, b): (String, String, String) =
                    (a.iter().collect(), mid.iter().collect(), b.iter().collect());
                put(g, x, yy, &a, edge_of(i));
                put(g, x + a.width() as i32, yy, &mid, text);
                put(g, x + (a.width() + mid.width()) as i32, yy, &b, edge_of(i));
            }
        }
        // More of the row than the screen shows: a mark at that end, on
        // the line of the names.
        let names = y + isize::from(height > 1);
        if shown_at(names) && row.iter().any(|&i| xs[i] < 0) {
            g.put_str(area.x, names as u16, "‹", line, 1);
        }
        if shown_at(names) && row.iter().any(|&i| xs[i] + ws[i] as i32 > aw) {
            g.put_str(area.x + area.w - 1, names as u16, "›", line, 1);
        }
        y += height as isize;
    }
    draw_chooser_footer(g, area, nodes.len(), sel, "hjkl move", actions, status);
}
/// A picker's last line: where the cursor is of how many, the keys, and a
/// note (tags, the filter) at the right end.
fn draw_chooser_footer(g: &mut Grid, area: Rect, count: usize, sel: usize, moves: &str, actions: &str, status: &str) {
    let hint = format!("[{}/{count}] {moves}  {actions}  q quit", if count == 0 { 0 } else { sel + 1 });
    let y = area.y + area.h - 1;
    draw_hint_bar(g, Rect { x: area.x, y, w: area.w, h: 1 }, &hint);
    if !status.is_empty() {
        let w = (status.width() as u16).min(area.w);
        let x = area.x + area.w - w;
        // A space before it so it never runs into a clipped hint.
        if x > area.x {
            g.put_str(x - 1, y, " ", HINT_BAR, 1);
        }
        g.put_str(x, y, status, Style { bold: true, ..Style::colors(Color::Idx(15), Color::Idx(0)) }, w);
    }
}

/// A picked line in a list: on the quiet bar (`HINT_BAR`'s ground), its
/// text bold yellow, as the keys there are: it stands out without a bar of
/// colour across the screen.
pub const SELECTED: Style = Style { bold: true, ..Style::colors(Color::Idx(3), Color::Idx(0)) };

/// keepane's own colours, apart from the 16 a program draws in (P2):
/// `mode-style` (a picked line, the highlight; as a block, its colours
/// swapped), `message-style` (a prompt, a message), `popup-border-style`
/// (the frame of a popup, a menu, a panel; None: each its own, the active
/// border's colour for a popup, yellow for keepane's panels). The default is
/// what keepane drew before they were options.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Ui {
    pub mode: Style,
    pub message: Style,
    pub border: Option<Style>,
    /// The theme's colour that stands out (`pane-border-active-style`'s):
    /// what a highlight's edge or a picked word is drawn in. Not
    /// `mode-style`'s foreground, which a theme makes its text colour (on
    /// a quiet tint, `@pick`), so drawn alone it did not stand out.
    pub accent: Color,
}

impl Default for Ui {
    fn default() -> Ui {
        Ui {
            mode: SELECTED,
            message: Style::colors(Color::Idx(15), Color::Idx(0)),
            border: None,
            accent: Color::Idx(3),
        }
    }
}

impl Ui {
    /// The highlight as a block of colour: its colours swapped, not bold.
    pub fn block(&self) -> Style {
        Style::colors(self.mode.bg, self.mode.fg)
    }

    /// A frame's style: `popup-border-style`, else `own` on the default.
    pub fn frame(&self, own: Color) -> Style {
        self.border.unwrap_or(Style::colors(own, Color::Default))
    }
}

/// A hint row's own colours: white on black, which the theme's 16 make its
/// quiet bar (the light paper's darker edge, the dark paper's lighter one),
/// and which read on any terminal's own.
const HINT_BAR: Style = Style::colors(Color::Idx(7), Color::Idx(0));

/// A row of key hints across `r` (its first row): groups apart by two
/// spaces, each a key then what it does (`x kill`); the keys yellow and
/// bold, the rest in the bar's text. A `[…] ` first (where the cursor is)
/// is text too.
fn draw_hint_bar(g: &mut Grid, r: Rect, hint: &str) {
    let key = Style { bold: true, ..Style::colors(Color::Idx(3), Color::Idx(0)) };
    g.fill(Rect { h: 1, ..r }, HINT_BAR);
    let mut x = 0u16;
    // `[2/8] ` first: text, then the groups.
    let (count, hint) = match hint.strip_prefix('[').and_then(|h| h.split_once("] ")) {
        Some((n, rest)) => (format!("[{n}] "), rest),
        None => (String::new(), hint),
    };
    x += g.put_str(r.x, r.y, &count, HINT_BAR, r.w);
    for (n, group) in hint.split("  ").enumerate() {
        let lead = if n == 0 { "" } else { "  " };
        let (k, rest) = group.split_once(' ').unwrap_or((group, ""));
        let gap = if k.is_empty() || rest.is_empty() { "" } else { " " };
        for (s, st) in [(lead, HINT_BAR), (k, key), (gap, HINT_BAR), (rest, HINT_BAR)] {
            if x >= r.w {
                return;
            }
            x += g.put_str(r.x + x, r.y, s, st, r.w - x);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The columns of row `y` in the highlight (`mode-style`'s ground).
    fn picked_cols(g: &Grid, y: u16) -> Vec<u16> {
        (0..g.cols).filter(|&x| g.get(x, y).style.bg == g.ui.mode.bg).collect()
    }

    /// No half of a wide character alone: a second half after its first,
    /// a first half before its second.
    fn wide_whole(g: &Grid) -> bool {
        (0..g.rows).all(|y| {
            (0..g.cols).all(|x| {
                let c = g.get(x, y);
                let second_ok = !c.cont || (x > 0 && g.get(x - 1, y).wide);
                let first_ok = !c.wide || (x + 1 < g.cols && g.get(x + 1, y).cont);
                second_ok && first_ok
            })
        })
    }

    /// The pick moves: the new line is picked whole at once, the line it
    /// left keeps the highlight drawn back from its right end over
    /// `animation-time`, then plain; another frame is due till then.
    #[test]
    fn the_line_a_pick_left_is_drawn_back_over_the_animation_time() {
        let lines: Vec<String> = ["alpha", "beta", "gamma", "delta"].iter().map(|s| s.to_string()).collect();
        let area = Rect { x: 0, y: 0, w: 20, h: 5 };
        let t0 = std::time::Instant::now();
        let frame = |trail: &mut PickTrail, sel: usize, at: u64| {
            let mut g = Grid::new(20, 5);
            draw_chooser(&mut g, area, &lines, sel, 0, "Enter select", "");
            trail.step(&mut g, area, sel, 160, t0 + Duration::from_millis(at));
            g
        };
        let mut trail = PickTrail::default();
        let g = frame(&mut trail, 1, 0);
        assert_eq!(picked_cols(&g, 1).len(), 20, "beta picked");
        assert!(!trail.going(t0, 160), "nothing moved yet");
        let g = frame(&mut trail, 2, 0);
        assert_eq!(picked_cols(&g, 2).len(), 20, "gamma picked whole at once");
        assert_eq!(picked_cols(&g, 1).len(), 20, "beta still lit at the start");
        assert!(trail.going(t0, 160));
        let g = frame(&mut trail, 2, 80);
        assert_eq!(picked_cols(&g, 1), (0..10).collect::<Vec<_>>(), "half way: the left half");
        assert_eq!(picked_cols(&g, 2).len(), 20);
        let g = frame(&mut trail, 2, 160);
        assert!(picked_cols(&g, 1).is_empty(), "over: plain");
        assert!(!trail.going(t0 + Duration::from_millis(160), 160));
        // The text under the trail is the line's own.
        let g = frame(&mut trail, 3, 200);
        let row: String = (0..5).map(|x| g.get(x, 2).text().to_string()).collect();
        assert_eq!(row, "gamma");
    }

    /// Degenerate: a `mode-style` with no ground (a colour for the text
    /// only), a list one row high, an area with no columns or past the
    /// screen: no trail, nothing drawn outside, no panic.
    #[test]
    fn no_trail_where_nothing_tells_the_pick() {
        let lines: Vec<String> = (0..4).map(|i| format!("line {i}")).collect();
        let t0 = std::time::Instant::now();
        let mut fg_only = PickTrail::default();
        for sel in [0, 1] {
            let mut g = Grid::new(20, 5);
            g.ui.mode = Style { fg: Color::Idx(1), ..Style::default() };
            let area = Rect { x: 0, y: 0, w: 20, h: 5 };
            draw_chooser(&mut g, area, &lines, sel, 0, "Enter select", "");
            fg_only.step(&mut g, area, sel, 160, t0);
        }
        assert!(!fg_only.going(t0, 160), "no ground: no trail");
        for area in
            [Rect { x: 0, y: 0, w: 20, h: 1 }, Rect { x: 5, y: 0, w: 0, h: 5 }, Rect { x: 30, y: 9, w: 9, h: 9 }]
        {
            let mut trail = PickTrail::default();
            for sel in [0, 1, 2] {
                let mut g = Grid::new(20, 5);
                draw_chooser(&mut g, area, &lines, sel, 0, "Enter select", "");
                trail.step(&mut g, area, sel, 160, t0);
            }
        }
    }

    /// The terminal made smaller, then the pick moved: the last frame's
    /// line (on a row the screen no longer has) is not read, and there is
    /// no trail; at the same size again, there is.
    #[test]
    fn no_trail_from_a_screen_of_another_size() {
        let lines: Vec<String> = (0..6).map(|i| format!("line {i}")).collect();
        let t0 = std::time::Instant::now();
        let frame = |trail: &mut PickTrail, sel: usize, w: u16, h: u16| {
            let mut g = Grid::new(w, h);
            let area = Rect { x: 0, y: 0, w, h };
            draw_chooser(&mut g, area, &lines, sel, 0, "Enter select", "");
            trail.step(&mut g, area, sel, 160, t0);
            g
        };
        let mut trail = PickTrail::default();
        frame(&mut trail, 4, 30, 7);
        let g = frame(&mut trail, 0, 12, 3);
        assert!(!trail.going(t0, 160), "resized: no trail");
        assert_eq!(picked_cols(&g, 0).len(), 12, "the new pick drawn");
        frame(&mut trail, 1, 12, 3);
        assert!(trail.going(t0, 160), "same size again: a trail");
    }

    /// No trail with `animation` off (`ms` 0), nor where the list scrolled
    /// and another line stands on the row the pick left.
    #[test]
    fn no_trail_when_off_or_when_the_list_scrolled() {
        let lines: Vec<String> = (0..10).map(|i| format!("line {i}")).collect();
        let area = Rect { x: 0, y: 0, w: 20, h: 4 };
        let t0 = std::time::Instant::now();
        let frame = |trail: &mut PickTrail, sel: usize, top: usize, ms: u64| {
            let mut g = Grid::new(20, 4);
            draw_chooser(&mut g, area, &lines, sel, top, "Enter select", "");
            trail.step(&mut g, area, sel, ms, t0);
            g
        };
        let mut off = PickTrail::default();
        frame(&mut off, 0, 0, 0);
        let g = frame(&mut off, 1, 0, 0);
        assert!(picked_cols(&g, 0).is_empty() && !off.going(t0, 0), "off: no trail");
        let mut scrolled = PickTrail::default();
        frame(&mut scrolled, 2, 0, 160);
        // Down past the last row shown: the list moves up one line.
        let g = frame(&mut scrolled, 3, 1, 160);
        assert_eq!(picked_cols(&g, 2).len(), 20, "line 3 picked, on row 2");
        assert!(picked_cols(&g, 1).is_empty(), "row 1 is line 2 now, not where the pick was: {:?}", g.get(0, 1));
        assert!(!scrolled.going(t0, 160));
    }

    /// A menu's trail too (its bar has `▌` at the left); a trail cut in a
    /// wide character keeps no half of one.
    #[test]
    fn a_menus_trail_and_wide_characters_are_kept_whole() {
        let lines: Vec<String> =
            ["选择", "(a) 窗口一二三四五六", "(b) 面板七八九十", "(c) 关闭"].iter().map(|s| s.to_string()).collect();
        let area = Rect { x: 0, y: 0, w: 40, h: 12 };
        let t0 = std::time::Instant::now();
        let mut trail = PickTrail::default();
        let frame = |trail: &mut PickTrail, sel: usize, at: u64| {
            let mut g = Grid::new(40, 12);
            draw_menu(&mut g, area, &lines, sel, 0, true);
            trail.step(&mut g, area, sel, 160, t0 + Duration::from_millis(at));
            g
        };
        let first = frame(&mut trail, 1, 0);
        let from_row = (0..12).find(|&y| !picked_cols(&first, y).is_empty()).unwrap();
        for at in (0..=160).step_by(7) {
            let g = frame(&mut trail, 2, at);
            assert!(wide_whole(&g), "at {at} ms");
            let left = picked_cols(&g, from_row).len();
            if at == 0 {
                assert!(left > 10, "the menu line it left still lit: {left}");
            }
            if at >= 160 {
                assert_eq!(left, 0);
            }
        }
    }

    /// Four panes around a cross, in each `pane-border-lines`: every join
    /// drawn with that set's piece, an unknown name the default (heavy).
    #[test]
    fn the_lines_between_panes_are_drawn_in_the_set_asked() {
        let screen = vt100::Parser::new(5, 4, 0);
        let view = |x, y| PaneView {
            rect: Rect { x, y, w: 4, h: 2 },
            screen: screen.screen(),
            active: false,
            copy: None,
            border_text: None,
        };
        let draw = |lines| {
            let f = Frame {
                cols: 9,
                rows: 5,
                panes: vec![view(0, 0), view(5, 0), view(0, 3), view(5, 3)],
                status: None,
                status_top: false,
                border_fg: Color::Default,
                active_border_fg: Color::Default,
                lines,
                frames: false,
                ui: Ui::default(),
            };
            let g = compose(&f).0;
            [(4, 0), (4, 2), (0, 2), (8, 2), (4, 4)].map(|(x, y)| g.get(x, y).text().to_string())
        };
        assert_eq!(draw(BorderLines::Single), ["│", "┼", "─", "─", "│"]);
        assert_eq!(draw(BorderLines::Heavy), ["┃", "╋", "━", "━", "┃"]);
        assert_eq!(draw(BorderLines::Double), ["║", "╬", "═", "═", "║"]);
        assert_eq!(draw(BorderLines::Simple), ["|", "+", "-", "-", "|"]);
        for name in crate::config::PANE_BORDER_LINES {
            assert_eq!(BorderLines::named(name) == BorderLines::Heavy, *name == "heavy", "{name}");
        }
        assert_eq!(BorderLines::named("number"), BorderLines::Heavy);
        // Every join of the heavy set.
        let h = BorderLines::Heavy;
        let joins = [
            (h.piece(false, true, false, true), "┏"),
            (h.piece(true, false, false, true), "┓"),
            (h.piece(false, true, true, false), "┗"),
            (h.piece(true, false, true, false), "┛"),
            (h.piece(true, true, false, true), "┳"),
            (h.piece(true, true, true, false), "┻"),
            (h.piece(false, true, true, true), "┣"),
            (h.piece(true, false, true, true), "┫"),
        ];
        for (got, want) in joins {
            assert_eq!(got, want);
        }
    }

    /// A menu: a rounded box in the middle, as wide as its items, its
    /// title on the top edge, `Enter · q` on the bottom; each item's name
    /// and its key at the right; rules joined to the edges; the picked item
    /// on the quiet bar, marked; a label faint. Where its rows are is what
    /// a click goes by.
    #[test]
    fn a_menu_is_a_box_in_the_middle() {
        let rows = |g: &Grid, w: u16, h: u16| -> Vec<String> {
            (0..h).map(|y| (0..w).map(|x| g.get(x, y).text()).collect::<String>().trim_end().to_string()).collect()
        };
        let lines: Vec<String> = [
            "pane 2",
            "(h) Split horizontally",
            "(v) Split vertically",
            "--------",
            "(z) Zoom",
            "(x) Kill",
            "not a pick",
        ]
        .map(String::from)
        .to_vec();
        let area = Rect { x: 0, y: 0, w: 50, h: 12 };
        let mut g = Grid::new(50, 12);
        draw_menu(&mut g, area, &lines, 2, 0, true);
        let r = rows(&g, 50, 12);
        assert_eq!(
            r[2..10],
            [
                "           ╭─ pane 2 ─────────────────╮",
                "           │  Split horizontally   h  │",
                "           │▌ Split vertically     v  │",
                "           ├──────────────────────────┤",
                "           │  Zoom                 z  │",
                "           │  Kill                 x  │",
                "           │  not a pick              │",
                "           ╰────────────── Enter · q ─╯",
            ],
            "{r:#?}"
        );
        assert_eq!(g.get(14, 4).style.bg, Color::Idx(0), "the picked item on the quiet bar");
        assert_eq!(g.get(35, 4).style, SELECTED, "its key bold yellow");
        assert_eq!(g.get(14, 8).style.fg, Color::Idx(8), "a label faint");
        let (outer, body) = menu_box(area, &lines, true);
        assert_eq!((outer, body), (Rect { x: 11, y: 2, w: 28, h: 8 }, Rect { x: 12, y: 3, w: 26, h: 6 }));
        // Taller than the window: as many as fit, from the top given.
        let small = Rect { x: 0, y: 0, w: 50, h: 5 };
        let mut g = Grid::new(50, 5);
        draw_menu(&mut g, small, &lines, 4, 3, true);
        let r = rows(&g, 50, 5);
        assert!(r[1].contains("────") && r[2].contains("Zoom") && r[3].contains("Kill"), "{r:#?}");
        // No room for a box: the list, clipped.
        let mut g = Grid::new(8, 2);
        draw_menu(&mut g, Rect { x: 0, y: 0, w: 8, h: 2 }, &lines, 1, 0, true);
        assert_eq!(rows(&g, 8, 2)[0], "pane 2");
    }

    fn ssh_row(
        i: usize,
        name: &str,
        detail: &str,
        when: &str,
        count: u64,
        source: &'static str,
    ) -> super::super::sshhosts::Row {
        super::super::sshhosts::Row {
            index: i,
            name: name.into(),
            detail: detail.into(),
            when: when.into(),
            count,
            panes: Vec::new(),
            source,
            argv: vec!["ssh".into(), name.into()],
        }
    }

    /// `choose-ssh`: a box in the middle, a row a machine (a dot, the name,
    /// who and where, when, how often, the pane or where it was found), the
    /// keys on its lower edge; narrower, the least needed columns go first.
    #[test]
    fn the_machines_box() {
        let rows = |g: &Grid, w: u16, h: u16| -> Vec<String> {
            (0..h).map(|y| (0..w).map(|x| g.get(x, y).text()).collect::<String>().trim_end().to_string()).collect()
        };
        let mut live = ssh_row(0, "web-1", "deploy@web-1", "now", 15, "");
        live.panes = vec![(3, "ops:1.0".into())];
        let rows_ = [live, ssh_row(1, "db", "pg@10.0.4.12", "1d ago", 6, ""), ssh_row(2, "gh", "", "", 0, "seen")];
        let shown: Vec<&super::super::sshhosts::Row> = rows_.iter().collect();
        let area = Rect { x: 0, y: 0, w: 80, h: 9 };
        let mut g = Grid::new(80, 9);
        draw_ssh(&mut g, area, &shown, 1, 0, 3, "");
        let r = rows(&g, 80, 9);
        assert_eq!(
            r[2..7],
            [
                "        ╭─ ssh ─────────────────────────────────────────── 3 machines ─╮",
                "        │ ● web-1  deploy@web-1     now  ×15  ops:1.0                  │",
                "        │▌○ db     pg@10.0.4.12  1d ago   ×6                           │",
                "        │ · gh                                seen                     │",
                "        ╰─ Enter connect · s split · y copy · d remove · f filter · q ─╯",
            ],
            "{r:#?}"
        );
        assert_eq!(g.get(10, 3).style.fg, Color::Idx(2), "connected now: a green dot");
        assert_eq!(g.get(9, 4).style, SELECTED, "the picked row marked");
        assert_eq!(g.get(30, 4).style.bg, Color::Idx(0), "on the quiet bar");
        let (outer, body) = ssh_box(area, &shown);
        assert_eq!((outer.h, body.h, body.y), (5, 3, 3));
        // Narrow: the tag, then who and where, go; the keys that fit stay.
        let mut g = Grid::new(40, 9);
        draw_ssh(&mut g, Rect { x: 0, y: 0, w: 40, h: 9 }, &shown, 0, 0, 3, "");
        let r = rows(&g, 40, 9);
        assert!(r[3].contains("● web-1") && r[3].contains("now") && !r[3].contains("ops:1.0"), "{r:#?}");
        assert!(r[4].contains("10.0.4.12") && !r[5].contains("seen"), "{r:#?}");
        assert_eq!(r[6], "╰─ Enter connect · s split · y copy ───╯", "the keys that fit");
        let mut g = Grid::new(30, 9);
        draw_ssh(&mut g, Rect { x: 0, y: 0, w: 30, h: 9 }, &shown, 0, 0, 3, "");
        let r = rows(&g, 30, 9);
        assert!(r[3].contains("● web-1") && !r[4].contains("10.0.4.12") && r[4].contains("1d ago"), "{r:#?}");
        // A filter: what it is and how many of all; nothing left says so.
        let mut g = Grid::new(80, 9);
        draw_ssh(&mut g, area, &shown[..1], 0, 0, 3, "web");
        assert!(rows(&g, 80, 9)[3].contains("“web” 1 of 3"), "{:#?}", rows(&g, 80, 9));
        let mut g = Grid::new(80, 9);
        draw_ssh(&mut g, area, &[], 0, 0, 3, "zzz");
        let r = rows(&g, 80, 9).join("\n");
        assert!(r.contains("nothing matches") && r.contains("“zzz” 0 of 3"), "{r}");
        let mut g = Grid::new(80, 9);
        draw_ssh(&mut g, area, &[], 0, 0, 0, "");
        let r = rows(&g, 80, 9).join("\n");
        assert!(r.contains("no machine yet") && r.contains("0 machines"), "{r}");
        // More than fit: from `top`, and where the window is on the right edge.
        let many: Vec<_> = (0..20).map(|i| ssh_row(i, &format!("h{i}"), "", "", 1, "")).collect();
        let shown: Vec<_> = many.iter().collect();
        let mut g = Grid::new(80, 8);
        draw_ssh(&mut g, Rect { x: 0, y: 0, w: 80, h: 8 }, &shown, 19, 14, 20, "");
        let r = rows(&g, 80, 8);
        assert!(r[1].contains("h14") && r[6].contains("h19"), "{r:#?}");
        assert!(r[6].trim_end().ends_with('┃'), "the thumb at the bottom: {r:#?}");
        assert!(!r[1].trim_end().ends_with('┃'), "{r:#?}");
        // No room for a box: the list.
        let mut g = Grid::new(10, 2);
        draw_ssh(&mut g, Rect { x: 0, y: 0, w: 10, h: 2 }, &shown, 0, 0, 20, "");
        assert!(rows(&g, 10, 2)[0].starts_with("h0"));
    }

    /// `pane-frames`: each pane in a frame of its own in the cells around
    /// it, corners rounded, the active one's in the active colour, its text
    /// on the top a column in from the corner; no lines between panes.
    #[test]
    fn each_pane_in_a_frame_of_its_own() {
        // As `framed` lays out a window of 30x10 (a pane on the left, two
        // on the right): each cell, the line before it included, less a
        // column or row on each side.
        let screen = vt100::Parser::new(8, 13, 0);
        let title = |s: &str| (vec![crate::format::Segment { text: s.into(), style: Style::default() }], true);
        let view = |x, y, w, h, active, text: Option<&str>| PaneView {
            rect: Rect { x, y, w, h },
            screen: screen.screen(),
            active,
            copy: None,
            border_text: text.map(title),
        };
        let f = Frame {
            cols: 30,
            rows: 10,
            panes: vec![
                view(1, 1, 12, 8, false, Some(" build ")),
                view(15, 1, 14, 2, true, Some(" claude ")),
                view(15, 5, 14, 4, false, None),
            ],
            status: None,
            status_top: false,
            border_fg: Color::Idx(8),
            active_border_fg: Color::Idx(2),
            lines: BorderLines::Heavy,
            frames: true,
            ui: Ui::default(),
        };
        let g = compose(&f).0;
        let rows: Vec<String> = (0..10).map(|y| (0..30).map(|x| g.get(x, y).text().to_string()).collect()).collect();
        assert_eq!(
            rows,
            [
                "╭─ build ────╮╭─ claude ─────╮",
                "│            ││              │",
                "│            ││              │",
                "│            │╰──────────────╯",
                "│            │╭──────────────╮",
                "│            ││              │",
                "│            ││              │",
                "│            ││              │",
                "│            ││              │",
                "╰────────────╯╰──────────────╯",
            ]
        );
        assert!(!rows.concat().contains(['┃', '━', '╋']), "no lines between panes: {rows:#?}");
        // The active pane's frame in the active colour, the others in theirs.
        assert_eq!(g.get(14, 0).style.fg, Color::Idx(2));
        assert_eq!(g.get(0, 0).style.fg, Color::Idx(8));
        assert_eq!(g.get(14, 4).style.fg, Color::Idx(8));
    }

    #[test]
    fn a_pane_number_is_drawn_in_its_colour() {
        // `█` shows its foreground: a black foreground made the digits
        // invisible on a dark background.
        let mut g = Grid::new(20, 7);
        draw_pane_number(&mut g, Rect { x: 0, y: 0, w: 20, h: 7 }, 1, Color::Idx(1), None, "normal");
        let blocks: Vec<&Cell> = (0..7)
            .flat_map(|y| (0..20).map(move |x| (x, y)))
            .map(|(x, y)| g.get(x, y))
            .filter(|c| c.text() == "█")
            .collect();
        assert!(!blocks.is_empty(), "the digit is drawn");
        assert!(blocks.iter().all(|c| c.style.fg == Color::Idx(1)), "every block in the colour");
    }

    /// The clock: its digits in the clock's colour, AM / PM beside them at
    /// 12 hours, the lines under it centred in theirs; in a short pane the
    /// lines go from the last up and the time stays; too small for the
    /// digits, the time as text.
    #[test]
    fn the_clock_keeps_the_time_and_fits_what_it_can_under_it() {
        use chrono::TimeZone;
        let row = |g: &Grid, y: u16| (0..g.cols).map(|x| g.get(x, y).text().to_string()).collect::<String>();
        let now = chrono::Local.with_ymd_and_hms(2026, 10, 10, 14, 25, 0).unwrap();
        let lines =
            vec![("first".to_string(), None), ("second".to_string(), Some(Color::Idx(1))), ("third".to_string(), None)];
        let blocks = |g: &Grid| {
            (0..g.rows)
                .flat_map(|y| (0..g.cols).map(move |x| (x, y)))
                .filter(|(x, y)| g.get(*x, *y).text() == "█")
                .map(|(x, y)| g.get(x, y).style.fg)
                .collect::<Vec<_>>()
        };
        // Room for all: digits, a blank row, the three lines, centred.
        let mut g = Grid::new(30, 12);
        assert_eq!(
            draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 12 }, now, 24, Color::Idx(4), &lines, false, false),
            None
        );
        let b = blocks(&g);
        assert!(!b.is_empty() && b.iter().all(|c| *c == Color::Idx(4)), "the digits in the clock's colour");
        let text: Vec<String> = (0..12).map(|y| row(&g, y).trim().to_string()).collect();
        let at = text.iter().position(|t| t == "first").expect("the first line");
        assert_eq!((&text[at + 1], &text[at + 2]), (&"second".to_string(), &"third".to_string()));
        assert_eq!(text[at - 1], "", "a blank row over the lines");
        let x = row(&g, at as u16 + 1).find("second").unwrap() as u16;
        assert_eq!(g.get(x, at as u16 + 1).style.fg, Color::Idx(1), "a line in its own colour");
        // Short: the last lines go, the time stays.
        let mut g = Grid::new(30, 7);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 7 }, now, 24, Color::Idx(4), &lines, false, false);
        let text: Vec<String> = (0..7).map(|y| row(&g, y).trim().to_string()).collect();
        assert!(!blocks(&g).is_empty() && text.contains(&"first".to_string()), "{text:?}");
        assert!(!text.contains(&"second".to_string()) && !text.contains(&"third".to_string()), "{text:?}");
        // 12 hours: 2:25, PM beside it.
        let mut g = Grid::new(30, 6);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 6 }, now, 12, Color::Idx(4), &[], false, false);
        assert!((0..6).any(|y| row(&g, y).contains("PM")), "AM / PM beside the digits");
        // Too small for the digits: the time as text.
        let mut g = Grid::new(12, 3);
        assert_eq!(
            draw_clock(&mut g, Rect { x: 0, y: 0, w: 12, h: 3 }, now, 12, Color::Idx(4), &lines, false, true),
            None
        );
        assert_eq!(row(&g, 0).trim_end(), "2:25 PM");
    }

    /// The face set: the digits roll in the first moment of a minute only
    /// with motion; the dial where it fits, its lines under it, else the
    /// blocks; a smooth face in the room the blocks take.
    #[test]
    fn the_clock_draws_its_face() {
        use chrono::TimeZone;
        let screen = |g: &Grid| {
            (0..g.rows)
                .map(|y| (0..g.cols).map(|x| g.get(x, y).text().to_string()).collect::<String>())
                .collect::<Vec<_>>()
        };
        let draw = |w: u16, h: u16, now, form: ClockForm, lines: &[(String, Option<Color>)]| {
            let mut g = Grid::new(w, h);
            draw_clock(&mut g, Rect { x: 0, y: 0, w, h }, now, form, Color::Idx(4), lines, false, false);
            screen(&g)
        };
        let turning =
            chrono::Local.with_ymd_and_hms(2026, 10, 10, 14, 25, 0).unwrap() + chrono::Duration::milliseconds(150);
        let later = turning + chrono::Duration::milliseconds(400);
        let form = |face, motion| ClockForm { hours: 24, face, motion };
        for face in [Face::Blocks, Face::Smooth, Face::Segments] {
            let still = draw(30, 7, turning, form(face, false), &[]);
            assert_ne!(draw(30, 7, turning, form(face, true), &[]), still, "{face:?} rolls with motion");
            assert_eq!(
                draw(30, 7, later, form(face, true), &[]),
                draw(30, 7, later, form(face, false), &[]),
                "{face:?}"
            );
        }
        // From the hours alone: the blocks, still.
        assert_eq!(
            draw(30, 7, turning, form(Face::Blocks, false), &[]),
            draw(30, 7, turning, ClockForm::from(24), &[])
        );
        let lines = vec![("first".to_string(), None)];
        let braille =
            |s: &[String]| s.iter().flat_map(|r| r.chars()).filter(|c| ('\u{2801}'..='\u{28ff}').contains(c)).count();
        // The dial: 9 rows, a blank one, the line.
        let dial = draw(30, 11, later, form(Face::Analog, true), &lines);
        assert!(braille(&dial) > 40, "{dial:#?}");
        assert_eq!(dial[10].trim(), "first");
        // No room for it: the blocks, and the line under them.
        let small = draw(30, 8, later, form(Face::Analog, true), &lines);
        assert_eq!(braille(&small), 0);
        assert_eq!(small, draw(30, 8, later, form(Face::Blocks, true), &lines));
        assert!(small.iter().any(|r| r.contains("███")));
        // The smooth digits where the blocks fit, no wider.
        let smooth = draw(20, 5, later, form(Face::Smooth, false), &[]);
        assert!(smooth.iter().any(|r| r.contains('▟')), "{smooth:#?}");
    }

    /// The month under the lines when all of it fits, today reversed in the
    /// clock's colour; not when a line had to go, nor in a narrow pane.
    #[test]
    fn the_month_goes_under_the_lines_when_it_fits() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 10, 16, 14, 25, 0).unwrap();
        let lines = vec![("first".to_string(), None), ("second".to_string(), None)];
        let row = |g: &Grid, y: u16| (0..g.cols).map(|x| g.get(x, y).text().to_string()).collect::<String>();
        // 5 digits + blank + 2 lines + blank + 7 calendar rows = 16.
        let mut g = Grid::new(30, 16);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 16 }, now, 24, Color::Idx(4), &lines, true, false);
        let text: Vec<String> = (0..16).map(|y| row(&g, y)).collect();
        let head = text.iter().position(|t| t.contains("Mo Tu We Th Fr Sa Su")).expect("the calendar");
        assert_eq!(text[head - 1].trim(), "October 2026");
        assert_eq!(text[head - 2].trim(), "", "a blank row between the lines and it");
        assert!(text[head - 3].contains("second"));
        let y = head as u16 + 3;
        let x = row(&g, y).find("16").unwrap() as u16;
        let today = &g.get(x, y).style;
        assert!(today.inverse && today.fg == Color::Idx(4), "today reversed in the clock's colour");
        assert!(!g.get(x + 3, y).style.inverse, "only today");
        // A row short: no calendar, every line still there.
        let mut g = Grid::new(30, 15);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 15 }, now, 24, Color::Idx(4), &lines, true, false);
        let all: String = (0..15).map(|y| row(&g, y)).collect();
        assert!(!all.contains("Mo Tu") && all.contains("second"));
        // Narrower than 20 columns, or off: none.
        let mut g = Grid::new(19, 30);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 19, h: 30 }, now, 24, Color::Idx(4), &lines, true, false);
        assert!(!(0..30).any(|y| row(&g, y).contains("Mo Tu")));
        let mut g = Grid::new(30, 30);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 30 }, now, 24, Color::Idx(4), &lines, false, false);
        assert!(!(0..30).any(|y| row(&g, y).contains("Mo Tu")));
        // With an animation under it, room for both: the band starts past
        // the calendar, and keeps its rows.
        let mut g = Grid::new(30, 34);
        let band =
            draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 34 }, now, 24, Color::Idx(4), &lines, true, true).unwrap();
        let last = (0..34).rev().find(|&y| !row(&g, y).trim().is_empty()).unwrap();
        assert!(row(&g, last).contains("31") && band.y == last + 2, "band at {}, calendar ends {last}", band.y);
        assert!(band.h >= ANIMATION_KEEPS, "{band:?}");
        // Less room than that: the animation keeps its rows, no calendar.
        let mut g = Grid::new(30, 24);
        let band =
            draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 24 }, now, 24, Color::Idx(4), &lines, true, true).unwrap();
        assert!(!(0..24).any(|y| row(&g, y).contains("Mo Tu")) && band.h >= ANIMATION_KEEPS, "{band:?}");
        // The same room with nothing under it: the calendar.
        let mut g = Grid::new(30, 24);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 24 }, now, 24, Color::Idx(4), &lines, true, false);
        assert!((0..24).any(|y| row(&g, y).contains("Mo Tu")));
    }

    /// Something to draw under the clock: the block goes a third of the
    /// free rows down, not half, and the rows under it (past a blank one)
    /// are given back; the time and every line that fits come first, and
    /// with nothing under it the clock is where it always was.
    #[test]
    fn the_clock_leaves_the_rows_under_it_for_an_animation() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 10, 10, 14, 25, 0).unwrap();
        let lines = vec![("first".to_string(), None), ("second".to_string(), None)];
        let digits_at = |g: &Grid| (0..g.rows).find(|&y| (0..g.cols).any(|x| g.get(x, y).text() == "█")).unwrap();
        let rect = Rect { x: 1, y: 2, w: 40, h: 30 };
        let (mut plain, mut room) = (Grid::new(42, 34), Grid::new(42, 34));
        assert_eq!(draw_clock(&mut plain, rect, now, 24, Color::Idx(4), &lines, false, false), None);
        let band = draw_clock(&mut room, rect, now, 24, Color::Idx(4), &lines, false, true).unwrap();
        // 30 rows, 8 taken (digits, a blank, two lines): 22 free, 7 above.
        assert_eq!((digits_at(&plain), digits_at(&room)), (2 + 11, 2 + 7));
        assert_eq!(band, Rect { x: 1, y: 2 + 7 + 8 + 1, w: 40, h: 30 - 7 - 8 - 1 });
        let line_y = (0..room.rows)
            .find(|&y| (0..room.cols).map(|x| room.get(x, y).text()).collect::<String>().contains("second"))
            .unwrap();
        assert_eq!(line_y + 2, band.y, "a blank row between the last line and the band");
        // A pane just tall enough for the time and the lines: no rows left.
        let mut g = Grid::new(42, 10);
        assert_eq!(
            draw_clock(&mut g, Rect { x: 0, y: 0, w: 40, h: 8 }, now, 24, Color::Idx(4), &lines, false, true),
            None
        );
    }

    /// A pane's name and mode go under its number, centred, in the same
    /// colour; a pane too small for block digits gets them as text; no name,
    /// the mode alone.
    #[test]
    fn a_named_pane_shows_its_name_under_its_number() {
        let row = |g: &Grid, y: u16, w: u16| (0..w).map(|x| g.get(x, y).text().to_string()).collect::<String>();
        let mut g = Grid::new(20, 9);
        draw_pane_number(&mut g, Rect { x: 0, y: 0, w: 20, h: 9 }, 3, Color::Idx(2), Some("builder"), "shell");
        // Digits on rows 2..7 (centred in 9), a blank row, the name on row 8.
        assert_eq!(row(&g, 8, 20).trim(), "%builder · shell");
        assert_eq!(row(&g, 7, 20).trim(), "", "a blank row between");
        assert_eq!(g.get(6, 8).style.fg, Color::Idx(2));
        // Room for the digits and nothing below: right under them.
        let mut g = Grid::new(20, 6);
        draw_pane_number(&mut g, Rect { x: 0, y: 0, w: 20, h: 6 }, 3, Color::Idx(2), Some("b"), "ai");
        assert_eq!(row(&g, 5, 20).trim(), "%b · ai");
        // Too small for block digits: `3 %builder` in the corner, cut to fit.
        let mut g = Grid::new(8, 3);
        draw_pane_number(&mut g, Rect { x: 0, y: 0, w: 8, h: 3 }, 3, Color::Idx(2), Some("builder"), "shell");
        assert_eq!(row(&g, 0, 8), "3 %build");
        // No name: the mode alone; a wide label is cut to the pane.
        let mut g = Grid::new(20, 9);
        draw_pane_number(&mut g, Rect { x: 0, y: 0, w: 20, h: 9 }, 3, Color::Idx(2), None, "normal");
        assert_eq!(row(&g, 8, 20).trim(), "normal");
        let mut g = Grid::new(10, 9);
        draw_pane_number(&mut g, Rect { x: 0, y: 0, w: 10, h: 9 }, 3, Color::Idx(2), Some("builder"), "shell");
        assert_eq!(row(&g, 8, 10), "%builder ·");
    }

    #[test]
    fn the_focus_frame_moves_and_stays_whole() {
        let a = Rect { x: 0, y: 0, w: 10, h: 4 };
        let b = Rect { x: 20, y: 10, w: 40, h: 12 };
        assert_eq!(frame_at(a, b, 0.0), a);
        assert_eq!(frame_at(a, b, 1.0), b);
        assert_eq!(frame_at(a, b, 7.0), b, "past the end stays at the end");
        // Eased out: more than half way at half time, and never back.
        let mid = frame_at(a, b, 0.5);
        assert!(mid.x > 10 && mid.w > 25, "{mid:?}");
        let xs: Vec<u16> = (0..=10).map(|i| frame_at(a, b, i as f32 / 10.0).x).collect();
        assert!(xs.windows(2).all(|p| p[0] <= p[1]), "{xs:?}");
        // Too small to draw, or off the grid: nothing, no panic.
        let mut g = Grid::new(8, 4);
        let before = g.clone();
        for r in [Rect { x: 0, y: 0, w: 1, h: 3 }, Rect { x: 0, y: 0, w: 3, h: 1 }, Rect { x: 0, y: 0, w: 0, h: 0 }] {
            draw_frame(&mut g, r, Style::default());
        }
        assert_eq!(g, before);
        draw_frame(&mut g, Rect { x: 6, y: 2, w: 10, h: 10 }, Style::default());
        assert_eq!(g.get(6, 2).text(), "╭");
        // Over a wide character: its other half goes too, none is left
        // half drawn.
        let mut g = Grid::new(8, 3);
        g.put_str(0, 0, "中文字", Style::default(), 8);
        draw_frame(&mut g, Rect { x: 1, y: 0, w: 4, h: 3 }, Style::default());
        let row: Vec<(String, bool, bool)> =
            (0..8).map(|x| (g.get(x, 0).text().to_string(), g.get(x, 0).wide, g.get(x, 0).cont)).collect();
        for (x, (_, wide, _)) in row.iter().enumerate() {
            if *wide {
                assert!(row.get(x + 1).is_some_and(|c| c.2), "a wide cell keeps its second half: {row:?}");
            }
        }
        for (x, (_, _, cont)) in row.iter().enumerate() {
            if *cont {
                assert!(x > 0 && row[x - 1].1, "a second half keeps its first: {row:?}");
            }
        }
    }

    #[test]
    fn a_stamp_goes_only_into_blank_cells_that_fit_it() {
        let parts = vec![("12:00:00".to_string(), Style::default()), (" ✓".to_string(), Style::default())];
        let row = |g: &Grid, y: u16| (0..g.cols).map(|x| g.get(x, y).text().to_string()).collect::<String>();
        let mut g = Grid::new(30, 3);
        g.put_str(0, 0, "PS> ls", Style::default(), 30);
        let r = Rect { x: 0, y: 0, w: 30, h: 3 };
        assert!(draw_stamp(&mut g, r, 0, &parts));
        assert_eq!(row(&g, 0), "PS> ls              12:00:00 ✓");
        // A line that reaches the end, a row past the rectangle, a
        // rectangle narrower than the stamp: nothing drawn, no panic.
        g.put_str(0, 1, &"x".repeat(25), Style::default(), 30);
        assert!(!draw_stamp(&mut g, r, 1, &parts));
        assert!(!draw_stamp(&mut g, r, 3, &parts));
        for w in 0..12 {
            assert!(!draw_stamp(&mut g, Rect { x: 0, y: 2, w, h: 1 }, 0, &parts), "width {w}");
        }
        assert_eq!(row(&g, 2).trim(), "");
        // A coloured blank (a bar the program drew) is not blank enough.
        let bar = Style::colors(Color::Default, Color::Idx(4));
        g.fill(Rect { x: 20, y: 2, w: 10, h: 1 }, bar);
        assert!(!draw_stamp(&mut g, Rect { x: 0, y: 2, w: 30, h: 1 }, 0, &parts));
    }

    #[test]
    fn keepanes_own_colours_draw_the_picked_line_the_prompt_and_the_frames() {
        let mode = Style { bold: true, ..Style::colors(Color::Rgb(1, 1, 1), Color::Rgb(9, 9, 9)) };
        let message = Style::colors(Color::Rgb(2, 2, 2), Color::Rgb(8, 8, 8));
        let frame = Style::colors(Color::Rgb(5, 5, 5), Color::Default);
        let accent = Color::Rgb(7, 7, 7);
        let ui = Ui { mode, message, border: Some(frame), accent };
        let area = Rect { x: 0, y: 0, w: 40, h: 10 };
        let lines: Vec<String> = (0..4).map(|i| format!("item{i}")).collect();
        // A picked line in the highlight.
        let mut g = Grid::new(40, 10);
        g.ui = ui;
        draw_chooser(&mut g, area, &lines, 1, 0, "Enter select", "");
        assert_eq!((g.get(0, 1).style, g.get(39, 1).style.bg), (mode, mode.bg));
        // A menu: its frame in popup-border-style, its picked key in the highlight.
        let menu: Vec<String> = vec!["Title".into(), "(a) Alpha".into(), "(b) Beta".into()];
        let mut g = Grid::new(40, 10);
        g.ui = ui;
        draw_menu(&mut g, area, &menu, 1, 0, true);
        let corner =
            (0..10).flat_map(|y| (0..40).map(move |x| (x, y))).find(|&(x, y)| g.get(x, y).text() == "╭").unwrap();
        assert_eq!(g.get(corner.0, corner.1).style, frame);
        let marker =
            (0..10).flat_map(|y| (0..40).map(move |x| (x, y))).find(|&(x, y)| g.get(x, y).text() == "▌").unwrap();
        assert_eq!(g.get(marker.0, marker.1).style, mode);
        // A prompt: the line in message-style, its label bold in the theme's accent.
        let mut g = Grid::new(40, 2);
        g.ui = ui;
        draw_notice(&mut g, 1, Some(&("(go) ".into(), "x".into(), 1)), None);
        assert_eq!(g.get(0, 1).style, Style { bold: true, ..Style::colors(accent, message.bg) });
        assert_eq!((g.get(5, 1).style, g.get(39, 1).style), (message, message));
        // The selected block of the tree: the highlight's colours swapped.
        let rows = vec![("".to_string(), "s".to_string(), 0), ("".to_string(), "w".to_string(), 1)];
        let mut g = Grid::new(40, 4);
        g.ui = ui;
        draw_tree(&mut g, Rect { x: 0, y: 0, w: 40, h: 4 }, &rows, 1, 0, "", "");
        let swapped = (0..40).find(|&x| g.get(x, 1).style.bg == mode.fg);
        assert!(swapped.is_some_and(|x| g.get(x, 1).style.fg == mode.bg), "the selected block swapped");
    }

    /// In every built-in theme the selected block of `C-b w` stands out and
    /// reads: its text on its tint (`mode-style`) 4.5:1 or more, its edge in
    /// the accent on the tint 3:1 or more (WCAG's text and graphics floors).
    /// A theme of the first 16 colours only (`terminal`) is the terminal's
    /// to colour and is not measured.
    #[test]
    fn every_theme_makes_the_selected_block_stand_out() {
        let mut measured = 0;
        let mut weak = Vec::new();
        for (name, _) in crate::config::THEMES {
            let mut o = crate::config::Options::default();
            o.set("theme", name).unwrap();
            let ui = o.ui();
            let (Some(ink), Some(tint), Some(accent)) = (rgb_of(ui.mode.fg), rgb_of(ui.mode.bg), rgb_of(ui.accent))
            else {
                continue;
            };
            measured += 1;
            let (text, edge) = (contrast(ink, tint), contrast(accent, tint));
            if text < 4.5 || edge < 3.0 {
                weak.push(format!("{name}: text {text:.1}, edge {edge:.1}"));
            }
        }
        assert!(measured >= 8, "themes measured: {measured}");
        assert!(weak.is_empty(), "{}", weak.join("\n"));
    }
    /// The other places keepane's own colours reach: a popup's frame, the
    /// chart's selected block, a hint's label, the machines box's picked
    /// row, copy mode's position indicator.
    #[test]
    fn keepanes_own_colours_reach_the_popup_chart_hints_machines_and_copy_mode() {
        let mode = Style { bold: true, ..Style::colors(Color::Rgb(1, 1, 1), Color::Rgb(9, 9, 9)) };
        let frame = Style::colors(Color::Rgb(5, 5, 5), Color::Default);
        let accent = Color::Rgb(7, 7, 7);
        let ui = Ui { mode, message: Style::default(), border: Some(frame), accent };
        let cells = |g: &Grid| {
            let (w, h) = (g.cols, g.rows);
            (0..h).flat_map(move |y| (0..w).map(move |x| (x, y))).collect::<Vec<_>>()
        };
        let s = screen(10, 3, b"hi");
        let mut g = Grid::new(20, 6);
        g.ui = ui;
        draw_popup(&mut g, Rect { x: 1, y: 1, w: 12, h: 5 }, s.screen(), Color::Idx(2), None);
        assert_eq!(g.get(1, 1).style, frame, "the popup's frame");
        let nodes = chart_nodes();
        let mut g = Grid::new(80, 24);
        g.ui = ui;
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 24 }, &nodes, 4, false, "", "");
        // The selected block solid: its text in the highlight, its edge in the
        // accent on the highlight's tint; no other block on the tint.
        let on_tint: Vec<(u16, u16)> =
            cells(&g).into_iter().filter(|&(x, y)| g.get(x, y).style.bg == mode.bg).collect();
        assert!(on_tint.iter().any(|&(x, y)| g.get(x, y).style == Style { bold: true, ..mode }), "its text");
        assert!(on_tint.iter().any(|&(x, y)| g.get(x, y).style.fg == accent), "its edge in the accent");
        let rows_on_tint: std::collections::BTreeSet<u16> = on_tint.iter().map(|&(_, y)| y).collect();
        assert!(rows_on_tint.len() <= 4, "one block's rows: {rows_on_tint:?}");
        let mut g = Grid::new(20, 2);
        g.ui = ui;
        draw_hint(&mut g, Rect { x: 0, y: 0, w: 20, h: 2 }, 0, 2, 6, "ab");
        assert_eq!(g.get(2, 0).style, Style { bold: true, ..ui.block() }, "the hint's label");
        assert_eq!(g.get(5, 0).style.fg, accent, "what the hint found, in the accent");
        let rows_ = [ssh_row(0, "web-1", "deploy@web-1", "now", 15, ""), ssh_row(1, "db", "pg@db", "1d ago", 6, "")];
        let shown: Vec<&super::super::sshhosts::Row> = rows_.iter().collect();
        let mut g = Grid::new(80, 9);
        g.ui = ui;
        draw_ssh(&mut g, Rect { x: 0, y: 0, w: 80, h: 9 }, &shown, 1, 0, 2, "");
        let marker = cells(&g).into_iter().find(|&(x, y)| g.get(x, y).text() == "▌").unwrap();
        assert_eq!(g.get(marker.0, marker.1).style, mode, "the picked machine");
        let a = screen(10, 2, b"abc");
        let f = Frame {
            cols: 10,
            rows: 2,
            panes: vec![PaneView {
                rect: Rect { x: 0, y: 0, w: 10, h: 2 },
                screen: a.screen(),
                active: true,
                copy: Some(CopyView { cx: 0, cy: 0, sel: None, rect: false, offset: 0 }),
                border_text: None,
            }],
            status: None,
            status_top: false,
            border_fg: Color::Default,
            active_border_fg: Color::Default,
            lines: BorderLines::Single,
            frames: false,
            ui,
        };
        let (g, _, _) = compose(&f);
        assert_eq!(g.get(8, 0).style, ui.block(), "copy mode's position, top right");
    }

    #[test]
    fn chooser_highlights_selection_and_scrolls() {
        let mut g = Grid::new(40, 4);
        let lines: Vec<String> = (0..6).map(|i| format!("item{i}")).collect();
        let row = |g: &Grid, y: u16| (0..40).map(|x| g.get(x, y).text()).collect::<String>();
        draw_chooser(&mut g, Rect { x: 0, y: 0, w: 40, h: 4 }, &lines, 1, 0, "Enter select", "");
        assert_eq!(row(&g, 0).trim_end(), "item0");
        assert_eq!(row(&g, 1).trim_end(), "item1");
        assert_eq!(row(&g, 2).trim_end(), "item2");
        assert_eq!(
            (g.get(0, 1).style.fg, g.get(0, 1).style.bg),
            (Color::Idx(3), Color::Idx(0)),
            "selected line on the quiet bar"
        );
        assert_eq!(g.get(39, 1).style.bg, Color::Idx(0), "highlight spans the row");
        assert_eq!(g.get(0, 0).style.bg, Color::Default);
        assert!(row(&g, 3).starts_with("[2/6] j/k move"), "{}", row(&g, 3));
        // Scrolled: top=3 shows items 3..5, selection 5 on the last body row.
        draw_chooser(&mut g, Rect { x: 0, y: 0, w: 40, h: 4 }, &lines, 5, 3, "Enter select", "");
        assert_eq!(row(&g, 0).trim_end(), "item3");
        assert_eq!(row(&g, 2).trim_end(), "item5");
        assert_eq!(g.get(0, 2).style, SELECTED);
        assert!(row(&g, 3).starts_with("[6/6]"));
        // Empty list and degenerate areas never panic.
        draw_chooser(&mut g, Rect { x: 0, y: 0, w: 40, h: 4 }, &[], 0, 0, "Enter select", "");
        assert!(row(&g, 3).starts_with("[0/0]"));
        draw_chooser(&mut g, Rect { x: 0, y: 0, w: 0, h: 0 }, &lines, 0, 0, "Enter select", "");
        draw_chooser(&mut g, Rect { x: 0, y: 0, w: 40, h: 1 }, &lines, 0, 0, "Enter select", "");
    }

    #[test]
    fn overlay_draws_lines_and_hint() {
        let mut g = Grid::new(40, 4);
        g.put_str(0, 0, "underneath", Style::default(), 40);
        let lines: Vec<String> = (0..5).map(|i| format!("line{i}")).collect();
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 40, h: 3 }, &lines, &[], 0, None);
        let row = |g: &Grid, y: u16| (0..40).map(|x| g.get(x, y).text()).collect::<String>();
        assert_eq!(row(&g, 0).trim_end(), "line0");
        assert_eq!(row(&g, 1).trim_end(), "line1");
        assert_eq!(row(&g, 2).trim_end(), "[1-2 of 5 lines] ↑ ↓ PgUp PgDn g G / ? n");
        // From a line further down; past the end, the last that fill it.
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 80, h: 3 }, &lines, &[], 2, None);
        assert_eq!((row(&g, 0).trim_end(), row(&g, 1).trim_end()), ("line2", "line3"));
        assert!(row(&g, 2).starts_with("[3-4 of 5 lines]"));
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 80, h: 3 }, &lines, &[], usize::MAX, None);
        assert_eq!((row(&g, 0).trim_end(), row(&g, 1).trim_end()), ("line3", "line4"));
        assert!(row(&g, 2).starts_with("[4-5 of 5 lines]"));
        // A search's hit in inverse, on its row, its columns only; one out
        // of view marks nothing.
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 80, h: 3 }, &lines, &[], usize::MAX, Some((4, 2, 3)));
        let inverse = |g: &Grid, y: u16| (0..g.cols).filter(|&x| g.get(x, y).style.inverse).collect::<Vec<u16>>();
        assert_eq!((inverse(&g, 0), inverse(&g, 1)), (vec![], vec![2, 3, 4]));
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 80, h: 3 }, &lines, &[], usize::MAX, Some((0, 2, 3)));
        assert_eq!((inverse(&g, 0), inverse(&g, 1)), (vec![], vec![]));
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 4, h: 3 }, &lines, &[], usize::MAX, Some((4, 2, 3)));
        assert_eq!(inverse(&g, 1).len(), 2, "cut at the area's edge");
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 40, h: 3 }, &lines, &[], 0, None);
        // The hint on the quiet bar: white on black, which a theme makes its own.
        assert_eq!((g.get(0, 2).style.fg, g.get(0, 2).style.bg), (Color::Idx(7), Color::Idx(0)));
        assert_eq!(g.get(39, 2).style.bg, Color::Idx(0), "across the whole row");
        // Row 3 is outside the area and untouched.
        assert_eq!(row(&g, 3).trim_end(), "");
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 40, h: 3 }, &lines[..1], &[], usize::MAX, None);
        assert_eq!(row(&g, 2).trim_end(), "press any key");
        assert_eq!(row(&g, 1).trim_end(), "");
    }

    /// Lines in colour are drawn in their colours, scrolled as plain ones
    /// are; a hit is inverse over them too.
    #[test]
    fn an_overlay_in_colour() {
        let cyan = Style { bold: true, ..Style::colors(Color::Idx(6), Color::Default) };
        let lines: Vec<String> = (0..4).map(|i| format!("  N{i}=v")).collect();
        let styled: Vec<Vec<Segment>> = (0..4)
            .map(|i| {
                vec![
                    Segment { text: "  ".into(), style: Style::default() },
                    Segment { text: format!("N{i}"), style: cyan },
                    Segment { text: "=v".into(), style: Style::default() },
                ]
            })
            .collect();
        let mut g = Grid::new(20, 3);
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 20, h: 3 }, &lines, &styled, usize::MAX, Some((3, 2, 2)));
        let row = |y: u16| (0..20).map(|x| g.get(x, y).text()).collect::<String>();
        assert_eq!((row(0).trim_end(), row(1).trim_end()), ("  N2=v", "  N3=v"));
        assert_eq!(g.get(2, 0).style, cyan, "the name in its colour");
        assert_eq!(g.get(4, 0).style, Style::default());
        assert!(g.get(2, 1).style.inverse && g.get(3, 1).style.inverse && !g.get(4, 1).style.inverse);
    }

    #[test]
    fn the_prefix_panel_sits_at_the_bottom_a_column_a_group() {
        use super::super::keyhint::Entry;
        let e = |k: &str, l: &str| Entry { keys: k.into(), label: l.into() };
        let groups = vec![
            ("Panes", vec![e("%", "split side by side"), e("hjkl", "go to a pane")]),
            ("Windows", vec![e("c", "new window")]),
        ];
        let rows = |g: &Grid, w: u16, h: u16| -> Vec<String> {
            (0..h).map(|y| (0..w).map(|x| g.get(x, y).text()).collect::<String>().trim_end().to_string()).collect()
        };
        // Wide enough: side by side, at the bottom, centred, in a box.
        let mut g = Grid::new(80, 10);
        g.put_str(0, 0, "the pane", Style::default(), 80);
        draw_key_hint(&mut g, Rect { x: 0, y: 0, w: 80, h: 10 }, "C-b", &groups, "? every key");
        let r = rows(&g, 80, 10);
        assert_eq!(r[0], "the pane", "above the box, the pane as it was");
        assert!(r[5].trim_start().starts_with("╭─ C-b ─"), "{r:?}");
        assert!(r[6].contains("│ Panes") && r[6].contains("Windows"), "{r:?}");
        assert!(r[7].contains("%     split side by side") && r[7].contains("c  new window"), "{r:?}");
        assert!(r[8].contains("hjkl  go to a pane"), "{r:?}");
        assert!(r[9].trim_start().starts_with("╰─ ? every key ─"), "{r:?}");
        let left = r[6].find('│').unwrap();
        assert_eq!(left, 80 - r[6].trim_start().chars().count() - left, "centred");
        assert_eq!(g.get(left as u16 + 2, 7).style.fg, Color::Idx(3), "the keys stand out");
        // Each group's name in a colour of its own: blue, then purple.
        let win = r[6].find("Windows").unwrap() as u16;
        let names = (g.get(left as u16 + 2, 6).style, g.get(win, 6).style);
        assert_eq!((names.0.fg, names.1.fg), (Color::Idx(4), Color::Idx(5)), "{names:?}");
        assert!(names.0.bold && names.1.bold);
        // Narrow: the second group below the first.
        let mut g = Grid::new(30, 12);
        draw_key_hint(&mut g, Rect { x: 0, y: 0, w: 30, h: 12 }, "C-b", &groups, "? every key");
        let r = rows(&g, 30, 12);
        let at = |s: &str| r.iter().position(|l| l.contains(s)).unwrap();
        assert!(at("Windows") > at("hjkl"), "{r:?}");
        // Too low for all of it: the rows that fit; too narrow: nothing.
        let mut g = Grid::new(80, 4);
        draw_key_hint(&mut g, Rect { x: 0, y: 0, w: 80, h: 4 }, "C-b", &groups, "? every key");
        let r = rows(&g, 80, 4);
        assert!(r[0].contains("╭") && r[3].contains("╰") && r[2].contains("split side by side"), "{r:?}");
        let mut g = Grid::new(8, 6);
        draw_key_hint(&mut g, Rect { x: 0, y: 0, w: 8, h: 6 }, "C-b", &groups, "? every key");
        assert!(rows(&g, 8, 6).iter().all(|l| l.is_empty()));
        // No groups (every key unbound), and an area of nothing: no box, no panic.
        let mut g = Grid::new(80, 10);
        draw_key_hint(&mut g, Rect { x: 0, y: 0, w: 80, h: 10 }, "C-b", &[], "? every key");
        assert!(rows(&g, 80, 10).iter().all(|l| l.is_empty()));
        draw_key_hint(&mut g, Rect { x: 0, y: 0, w: 0, h: 0 }, "C-b", &groups, "? every key");
    }

    fn screen(cols: u16, rows: u16, input: &[u8]) -> vt100::Parser {
        let mut p = vt100::Parser::new(rows, cols, 0);
        p.process(input);
        p
    }

    #[test]
    fn diff_identical_is_cursor_only() {
        let g = Grid::new(10, 3);
        let out = diff(Some(&g), &g, Some((1, 1)));
        assert_eq!(out, b"\x1b[?25l\x1b[0m\x1b[2;2H\x1b[?25h");
        let out = diff(Some(&g), &g, None);
        assert_eq!(out, b"\x1b[?25l\x1b[0m");
    }

    #[test]
    fn diff_full_redraw_clears() {
        let mut g = Grid::new(4, 1);
        g.put_str(0, 0, "ab", Style::default(), 4);
        let out = String::from_utf8(diff(None, &g, None)).unwrap();
        assert!(out.contains("\x1b[2J"));
        assert!(out.contains("\x1b[1;1H"));
        assert!(out.contains("ab  "));
    }

    #[test]
    fn diff_single_change_and_style() {
        let a = Grid::new(10, 2);
        let mut b = a.clone();
        b.put_str(3, 1, "X", Style::colors(Color::Idx(1), Color::Idx(4)), 1);
        let out = String::from_utf8(diff(Some(&a), &b, None)).unwrap();
        assert_eq!(out, "\x1b[?25l\x1b[2;4H\x1b[0;31;44mX\x1b[0m");
    }

    #[test]
    fn diff_merges_small_gaps_and_splits_big_ones() {
        let a = Grid::new(30, 1);
        let mut b = a.clone();
        b.put_str(0, 0, "A", Style::default(), 1);
        b.put_str(3, 0, "B", Style::default(), 1); // gap 2 -> merged
        b.put_str(20, 0, "C", Style::default(), 1); // gap 16 -> new run
        let out = String::from_utf8(diff(Some(&a), &b, None)).unwrap();
        assert_eq!(out.matches("\x1b[1;").count(), 2, "{out:?}");
        assert!(out.contains("A  B"));
        assert!(out.contains("\x1b[1;21HC"));
    }

    #[test]
    fn wide_chars_written_once() {
        let s = screen(6, 1, "中b".as_bytes());
        let mut g = Grid::new(6, 1);
        g.blit_screen(Rect { x: 0, y: 0, w: 6, h: 1 }, s.screen());
        assert!(g.get(0, 0).wide);
        assert!(g.get(1, 0).cont);
        assert_eq!(g.get(2, 0).text(), "b");
        let out = String::from_utf8(diff(None, &g, None)).unwrap();
        assert!(out.contains("中b   "), "{out:?}");
        assert_eq!(out.matches('中').count(), 1);
        // Changing the continuation half only still rewrites from the head.
        let mut h = g.clone();
        h.invert(1, 0);
        let out = String::from_utf8(diff(Some(&g), &h, None)).unwrap();
        assert!(out.starts_with("\x1b[?25l\x1b[1;1H"), "{out:?}");
    }

    #[test]
    fn a_view_follows_its_cursor_and_down_to_the_end_shows_what_is_under_it() {
        // A view of 48 rows over 69 (max 21), as a terminal of 49 rows sees
        // another machine's 69-row window.
        for to_end in [false, true] {
            assert_eq!(follow_cursor(5, 20, 48, 21, to_end), 5, "in view: stays");
            assert_eq!(follow_cursor(10, 3, 48, 21, to_end), 3, "before it: up to the cursor, no further");
            assert_eq!(follow_cursor(30, 40, 48, 21, to_end), 21, "a view past max is held to it");
            assert_eq!(follow_cursor(0, 68, 48, 21, to_end), 21, "the last row: the end either way");
            assert_eq!(follow_cursor(0, 99, 48, 21, to_end), 21, "a cursor off the screen: never past max");
            assert_eq!(follow_cursor(0, 9, 0, 21, to_end), 0, "no room: stays, as before");
        }
        // Past it: just far enough leaves the 10 rows under Claude's input
        // (its status lines) cut; to the end shows them, the cursor too.
        assert_eq!(follow_cursor(0, 58, 48, 21, false), 11);
        assert_eq!(follow_cursor(0, 58, 48, 21, true), 21);
        // A screen much taller than the view: the end would lose the
        // cursor, so just far enough.
        assert_eq!(follow_cursor(0, 60, 48, 100, true), 13);
        assert_eq!(follow_cursor(0, 100, 48, 100, true), 100, "the cursor shows at the end: there");
        // Every small case: never past max; a cursor on the screen always
        // shows; across (and up) it is the old rule, moved just enough;
        // down, the end whenever the cursor shows there.
        for len in 1..12u16 {
            for max in 0..12u16 {
                for at in 0..=max {
                    for cursor in 0..len + max {
                        let old = if cursor < at {
                            cursor
                        } else if cursor >= at + len {
                            cursor + 1 - len
                        } else {
                            at
                        }
                        .min(max);
                        let (across, down) =
                            (follow_cursor(at, cursor, len, max, false), follow_cursor(at, cursor, len, max, true));
                        assert_eq!(across, old, "len {len} max {max} at {at} cursor {cursor}");
                        for v in [across, down] {
                            assert!(
                                v <= max && cursor >= v && cursor < v + len,
                                "len {len} max {max} at {at} cursor {cursor}: {v}"
                            );
                        }
                        let past = cursor >= at + len;
                        assert_eq!(
                            down,
                            if past && cursor >= max { max } else { old },
                            "len {len} max {max} at {at} cursor {cursor}"
                        );
                    }
                }
            }
        }
        // The far end of u16 neither overflows nor goes past max.
        assert_eq!(follow_cursor(0, u16::MAX, 48, 100, false), 100);
        assert_eq!(follow_cursor(u16::MAX, u16::MAX, u16::MAX, u16::MAX, true), u16::MAX);
    }

    #[test]
    fn wide_char_at_pane_edge_is_blanked() {
        let s = screen(4, 1, "ab中".as_bytes());
        let mut g = Grid::new(3, 1);
        g.blit_screen(Rect { x: 0, y: 0, w: 3, h: 1 }, s.screen());
        assert_eq!(g.get(2, 0).text(), " ");
        assert!(!g.get(2, 0).wide);
    }

    fn seg(text: &str, style: Style) -> Vec<Segment> {
        vec![Segment { text: text.into(), style }]
    }

    #[test]
    fn compose_borders_and_status() {
        let st = Style::colors(Color::Idx(0), Color::Idx(2));
        let left = screen(4, 3, b"L");
        let right = screen(15, 3, b"R");
        let f = Frame {
            cols: 20,
            rows: 4,
            panes: vec![
                PaneView {
                    rect: Rect { x: 0, y: 0, w: 4, h: 3 },
                    screen: left.screen(),
                    active: true,
                    copy: None,
                    border_text: None,
                },
                PaneView {
                    rect: Rect { x: 5, y: 0, w: 15, h: 3 },
                    screen: right.screen(),
                    active: false,
                    copy: None,
                    border_text: None,
                },
            ],
            status: Some(StatusLine {
                left: seg("[s] ", Style { bold: true, ..st }),
                windows: vec![(seg("0:a", st), true), (seg("1:b", st), false)],
                alerts: Vec::new(),
                separator: " ".into(),
                justify: Justify::Left,
                right: seg("12:00", st),
                message: None,
                prompt: None,
                fg: Color::Idx(0),
                bg: Color::Idx(2),
            }),
            status_top: false,
            border_fg: Color::Idx(8),
            active_border_fg: Color::Idx(2),
            lines: BorderLines::Single,
            frames: false,
            ui: Ui::default(),
        };
        let (g, cursor, hits) = compose(&f);
        assert_eq!(g.get(0, 0).text(), "L");
        assert_eq!(g.get(5, 0).text(), "R");
        for y in 0..3 {
            assert_eq!(g.get(4, y).text(), "│");
            assert_eq!(g.get(4, y).style.fg, Color::Idx(2));
        }
        // Cursor after 'L' in the active pane.
        assert_eq!(cursor, Some((1, 0)));
        let row: String = (0..20).map(|x| g.get(x, 3).text()).collect();
        assert_eq!(row, "[s] 0:a 1:b    12:00");
        // The current window as its format draws it, nothing added.
        assert!(!g.get(4, 3).style.inverse);
        assert!(!g.get(8, 3).style.inverse);
        assert_eq!(g.get(0, 3).style.bg, Color::Idx(2));
        assert!(g.get(0, 3).style.bold);
        // Window labels are reported for mouse hit-testing.
        assert_eq!(hits, vec![(4, 7), (8, 11)]);
    }

    #[test]
    fn status_justify_moves_the_window_list_and_the_separator_sits_between() {
        let st = Style::colors(Color::Idx(0), Color::Idx(2));
        let frame = |cols: u16, justify: Justify, sep: &str| {
            let a = screen(cols, 1, b"");
            let f = Frame {
                cols,
                rows: 2,
                panes: vec![PaneView {
                    rect: Rect { x: 0, y: 0, w: cols, h: 1 },
                    screen: a.screen(),
                    active: true,
                    copy: None,
                    border_text: None,
                }],
                status: Some(StatusLine {
                    left: seg("[s] ", st),
                    windows: vec![(seg("0:a", st), true), (seg("1:b", st), false)],
                    alerts: Vec::new(),
                    separator: sep.into(),
                    justify,
                    right: seg("R", st),
                    message: None,
                    prompt: None,
                    fg: Color::Idx(0),
                    bg: Color::Idx(2),
                }),
                status_top: false,
                border_fg: Color::Idx(8),
                active_border_fg: Color::Idx(2),
                lines: BorderLines::Single,
                frames: false,
                ui: Ui::default(),
            };
            let (g, _, hits) = compose(&f);
            let row: String = (0..cols).map(|x| g.get(x, 1).text()).collect();
            (row, hits)
        };
        // 30 columns: left takes 4, the right side 1 plus a gap, so the
        // list (3 + 1 + 3 = 7 cells) has 24 cells of room, from 4 to 28.
        let (row, hits) = frame(30, Justify::Left, "|");
        assert_eq!(row, "[s] 0:a|1:b                  R");
        assert_eq!(hits, vec![(4, 7), (8, 11)], "the separator is not part of a label");
        let (row, hits) = frame(30, Justify::Centre, "|");
        assert_eq!(row, "[s]         0:a|1:b          R", "centred in the room between the sides");
        assert_eq!(hits, vec![(12, 15), (16, 19)]);
        let (row, hits) = frame(30, Justify::Right, "|");
        assert_eq!(row, "[s]                  0:a|1:b R", "flush against the right side");
        assert_eq!(hits, vec![(21, 24), (25, 28)]);
        let (row, hits) = frame(30, Justify::AbsoluteCentre, "|");
        assert_eq!(row, "[s]        0:a|1:b           R", "centred on the line: (30 - 7) / 2 = 11");
        assert_eq!(hits, vec![(11, 14), (15, 18)]);
        // A wider separator, and one with a double-width character, count
        // by display width.
        let (row, _) = frame(30, Justify::Right, " · ");
        assert_eq!(row, "[s]                0:a · 1:b R");
        let (row, hits) = frame(30, Justify::Right, "│");
        assert_eq!(row, "[s]                  0:a│1:b R");
        assert_eq!(hits, vec![(21, 24), (25, 28)]);
        // Tight: the right side keeps its width, since the current window
        // fits beside it; the window after it is left out (never squeezed),
        // marked `>`; a cut list starts at the left whatever the justify.
        let (row, hits) = frame(12, Justify::Right, "|");
        assert_eq!(row, "[s] 0:a>   R");
        assert_eq!(hits, vec![(4, 7), (0, 0)]);
        let (row, hits) = frame(10, Justify::Right, "|");
        assert_eq!(row, "[s] 0:a> R");
        assert_eq!(hits, vec![(4, 7), (0, 0)]);
        assert_eq!(Justify::parse("center"), Justify::Centre);
        assert_eq!(Justify::parse("nonsense"), Justify::Left);
    }

    #[test]
    fn status_segments_keep_their_styles_and_clip() {
        let a = screen(3, 1, b"");
        let st = Style::colors(Color::Idx(7), Color::Idx(0));
        let mut left = seg("ab", st);
        left.extend(seg("cd", Style { fg: Color::Idx(1), ..st }));
        let mut f = Frame {
            cols: 12,
            rows: 2,
            panes: vec![PaneView {
                rect: Rect { x: 0, y: 0, w: 3, h: 1 },
                screen: a.screen(),
                active: true,
                copy: None,
                border_text: None,
            }],
            status: Some(StatusLine {
                left,
                windows: vec![(seg("0:long-name", st), true), (seg("1:x", st), false)],
                alerts: Vec::new(),
                separator: " ".into(),
                justify: Justify::Left,
                right: seg("RR", Style { bold: true, ..st }),
                message: None,
                prompt: None,
                fg: Color::Idx(7),
                bg: Color::Idx(0),
            }),
            status_top: false,
            border_fg: Color::Default,
            active_border_fg: Color::Default,
            lines: BorderLines::Single,
            frames: false,
            ui: Ui::default(),
        };
        let (g, _, hits) = compose(&f);
        let row: String = (0..12).map(|x| g.get(x, 1).text()).collect();
        // Left and right keep their styles; a label that does not fit
        // between them is skipped entirely (never drawn half).
        assert_eq!(row, "abcd      RR");
        assert_eq!(g.get(2, 1).style.fg, Color::Idx(1));
        assert!(g.get(10, 1).style.bold);
        assert_eq!(hits, vec![(0, 0), (0, 0)], "nothing drawn, nothing hit");
        // The right side keeps its width while the current window fits
        // beside it: the window after it is left out, marked `>`; the
        // current one is drawn in its format's style (reversed here, as
        // themes/plain.conf has it).
        let rev = Style { inverse: true, ..st };
        f.status.as_mut().unwrap().windows = vec![(seg("0:x", rev), true), (seg("1:y", st), false)];
        let (g, _, hits) = compose(&f);
        let row: String = (0..12).map(|x| g.get(x, 1).text()).collect();
        assert_eq!(row, "abcd0:x>  RR");
        assert!(g.get(4, 1).style.inverse);
        assert!(!g.get(7, 1).style.inverse, "the mark is not part of the label");
        assert_eq!(hits, vec![(4, 7), (0, 0)]);
        // A right side too long for the current window gives way, only as
        // far as that window and its mark need: cut at its start, marked
        // `…`, its end (the clock) kept, its styles too.
        f.status.as_mut().unwrap().right = seg("0123456789ab", Style { bold: true, ..st });
        let (g, _, hits) = compose(&f);
        let row: String = (0..12).map(|x| g.get(x, 1).text()).collect();
        assert_eq!(row, "abcd0:x> …ab");
        assert!(!g.get(9, 1).style.bold, "the mark is the line's own");
        assert!(g.get(10, 1).style.bold && g.get(11, 1).style.bold);
        assert_eq!(hits, vec![(4, 7), (0, 0)]);
        // A window left out that waits to tell something: its mark shows
        // it reversed; one with nothing to tell, plain.
        f.status.as_mut().unwrap().alerts = vec![false, true];
        let (g, _, _) = compose(&f);
        assert!(g.get(7, 1).style.inverse, "> for a window with an alert");
        f.status.as_mut().unwrap().alerts = vec![true, false];
        let (g, _, _) = compose(&f);
        assert!(!g.get(7, 1).style.inverse, "the alert is the shown window's, not the left-out one's");
        f.status.as_mut().unwrap().alerts = Vec::new();
        // The list does not fit at all: windows before the current one are
        // left out (and never hit), the current one is always shown, and
        // the right side keeps its width; no column is left for a `<`.
        // (CI caught this once: a long default right side and the current
        // window last hid the current window.)
        let status = f.status.as_mut().unwrap();
        status.right = seg("RR", st);
        status.windows = vec![(seg("0:aaa", st), false), (seg("1:bbb", st), false), (seg("2:ccc", rev), true)];
        let (g, _, hits) = compose(&f);
        let row: String = (0..12).map(|x| g.get(x, 1).text()).collect();
        assert_eq!(row, "abcd2:ccc RR");
        assert!(g.get(4, 1).style.inverse);
        assert_eq!(hits, vec![(0, 0), (0, 0), (4, 9)], "left-out windows keep their index, empty");
        // The current window in the middle: those after it follow if room.
        let status = f.status.as_mut().unwrap();
        status.right = seg("", st);
        status.windows = vec![(seg("0:a", st), false), (seg("1:bb", st), true), (seg("2:c", st), false)];
        f.cols = 10;
        let (g, _, hits) = compose(&f);
        let row: String = (0..10).map(|x| g.get(x, 1).text()).collect();
        assert_eq!(row, "abcd<1:bb ", "0:a left out so 1:bb fits; 2:c does not; `<` where a column is left");
        assert_eq!(hits, vec![(0, 0), (5, 9), (0, 0)]);
    }

    /// The end of a right side, as many columns as asked: styles kept, a
    /// wide character cut in two a space.
    #[test]
    fn the_end_of_a_right_side_keeps_its_styles() {
        let st = Style::colors(Color::Idx(7), Color::Idx(0));
        let mut segs = seg("中文ab", st);
        segs.extend(seg("12:34", Style { bold: true, ..st }));
        let text = |v: Vec<Segment>| v.iter().map(|s| s.text.clone()).collect::<String>();
        assert_eq!(text(tail_segments(&segs, 5)), "12:34");
        assert_eq!(text(tail_segments(&segs, 7)), "ab12:34");
        assert_eq!(text(tail_segments(&segs, 8)), " ab12:34", "half of 文 is a space");
        assert_eq!(text(tail_segments(&segs, 9)), "文ab12:34");
        assert_eq!(text(tail_segments(&segs, 40)), "中文ab12:34");
        assert_eq!(text(tail_segments(&segs, 0)), "");
        assert!(tail_segments(&segs, 5).iter().all(|s| s.text.is_empty() || s.style.bold));
        assert_eq!(seg_width(&tail_segments(&segs, 8)), 8);
    }

    /// Many windows: the right side (the machine, the clock) stays whole;
    /// the windows around the current one fill the rest, `<` and `>` where
    /// some are left out; the windows before the current one go first.
    #[test]
    fn many_windows_leave_the_right_side_whole_and_mark_the_cut() {
        let plan = |cols, widths: &[u16], cur, full| plan_windows(cols, 4, widths, Some(cur), 1, full);
        let ten = [3u16; 10]; // "0:a" … "9:j": 10 × 3 + 9 separators = 39
        // Everything fits: as before, nothing marked.
        assert_eq!(plan(60, &ten, 5, 10), WindowPlan { first: 0, end: 10, before: false, after: false, right_w: 10 });
        // 40 columns, a right side of 20: 15 columns for windows.
        // The current one first: the windows after it fill the rest.
        assert_eq!(plan(40, &ten, 0, 20), WindowPlan { first: 0, end: 3, before: false, after: true, right_w: 20 });
        // In the middle: the ones before it as far as they go, then `>`.
        assert_eq!(plan(40, &ten, 5, 20), WindowPlan { first: 3, end: 6, before: true, after: true, right_w: 20 });
        // Last: no `>`, the ones before it marked `<` (`<` and four
        // windows would take 16).
        assert_eq!(plan(40, &ten, 9, 20), WindowPlan { first: 7, end: 10, before: true, after: false, right_w: 20 });
        // Whatever the room, the current window is in what is drawn, the
        // right side is whole while that window fits beside it, and what
        // is drawn fits.
        for cols in 0..80u16 {
            for cur in 0..10 {
                for full in [0u16, 5, 30, 100] {
                    let p = plan(cols, &ten, cur, full);
                    let fits_beside = u32::from(4u16 + 3 + 1 + full) <= u32::from(cols);
                    if fits_beside {
                        assert_eq!(p.right_w, full, "{cols} {cur} {full}");
                        assert!(p.first <= cur && cur < p.end, "{cols} {cur} {full}: {p:?}");
                    }
                    let drawn = span(&ten, 1, p.first, p.end) + u16::from(p.before) + u16::from(p.after);
                    if p.end > p.first {
                        assert!(u32::from(4 + drawn + 1 + p.right_w) <= u32::from(cols), "{cols} {cur} {full}: {p:?}");
                    }
                    // Giving way is for the current window alone, and no
                    // more than it and its marks need.
                    if p.right_w < full {
                        assert!(p.first <= cur && cur < p.end, "{cols} {cur} {full}: {p:?}");
                        let marks = u16::from(cur > 0) + u16::from(cur < 9);
                        assert!(
                            u32::from(4 + 3 + marks + 1 + p.right_w) >= u32::from(cols),
                            "{cols} {cur} {full}: {p:?}"
                        );
                    }
                    assert!(!p.before || p.first > 0, "{p:?}");
                    assert!(!p.after || p.end < 10, "{p:?}");
                }
            }
        }
        // No current window (none in the list): as far as it goes.
        assert_eq!(
            plan_windows(20, 4, &ten, None, 1, 5),
            WindowPlan { first: 0, end: 2, before: false, after: true, right_w: 5 }
        );
        // A list too long to sum in 16 bits does not overflow.
        let wide = vec![u16::MAX / 2; 8];
        assert_eq!(plan_windows(200, 4, &wide, Some(7), 1, 20).right_w, 20);
    }

    #[test]
    fn compose_degenerate_sizes() {
        let a = screen(5, 2, b"ab");
        for (cols, rows) in [(1u16, 1u16), (1, 2), (2, 1), (3, 2)] {
            let f = Frame {
                cols,
                rows,
                panes: vec![
                    // Rects that are larger than, empty, or outside the client grid.
                    PaneView {
                        rect: Rect { x: 0, y: 0, w: 5, h: 2 },
                        screen: a.screen(),
                        active: true,
                        copy: None,
                        border_text: None,
                    },
                    PaneView {
                        rect: Rect { x: 1, y: 0, w: 0, h: 2 },
                        screen: a.screen(),
                        active: false,
                        copy: None,
                        border_text: None,
                    },
                    PaneView {
                        rect: Rect { x: 40, y: 40, w: 5, h: 2 },
                        screen: a.screen(),
                        active: false,
                        copy: None,
                        border_text: None,
                    },
                ],
                status: Some(StatusLine {
                    left: seg("[a-very-long-session-name] ", Style::default()),
                    windows: vec![(seg("0:x", Style::default()), true)],
                    alerts: Vec::new(),
                    separator: " ".into(),
                    justify: Justify::Left,
                    right: seg("right", Style::default()),
                    message: None,
                    prompt: Some(("(p) ".into(), "typed".into(), 3)),
                    fg: Color::Default,
                    bg: Color::Default,
                }),
                status_top: false,
                border_fg: Color::Default,
                active_border_fg: Color::Default,
                lines: BorderLines::Single,
                frames: false,
                ui: Ui::default(),
            };
            let (g, cursor, _) = compose(&f);
            assert_eq!((g.cols, g.rows), (cols, rows));
            if let Some((x, y)) = cursor {
                assert!(x < cols && y < rows, "{cols}x{rows}: cursor {cursor:?}");
            }
            // Diffing against a differently sized previous grid is a full redraw.
            let prev = Grid::new(cols + 1, rows);
            let out = diff(Some(&prev), &g, cursor);
            assert!(out.windows(4).any(|w| w == b"\x1b[2J"));
        }
        // An overlay on a 1-row area draws only the hint, with no lines to
        // move through (any key puts it away).
        let mut g = Grid::new(5, 1);
        draw_overlay(&mut g, Rect { x: 0, y: 0, w: 5, h: 1 }, &["x".into()], &[], usize::MAX, None);
        assert_eq!((0..5).map(|x| g.get(x, 0).text()).collect::<String>(), "press");
    }

    #[test]
    fn compose_junctions() {
        // Three panes: left column full height; right column split in two.
        let a = screen(3, 5, b"");
        let f = Frame {
            cols: 7,
            rows: 5,
            panes: vec![
                PaneView {
                    rect: Rect { x: 0, y: 0, w: 3, h: 5 },
                    screen: a.screen(),
                    active: false,
                    copy: None,
                    border_text: None,
                },
                PaneView {
                    rect: Rect { x: 4, y: 0, w: 3, h: 2 },
                    screen: a.screen(),
                    active: true,
                    copy: None,
                    border_text: None,
                },
                PaneView {
                    rect: Rect { x: 4, y: 3, w: 3, h: 2 },
                    screen: a.screen(),
                    active: false,
                    copy: None,
                    border_text: None,
                },
            ],
            status: None,
            status_top: false,
            border_fg: Color::Default,
            active_border_fg: Color::Default,
            lines: BorderLines::Single,
            frames: false,
            ui: Ui::default(),
        };
        let (g, _, _) = compose(&f);
        assert_eq!(g.get(3, 2).text(), "├");
        assert_eq!(g.get(5, 2).text(), "─");
        assert_eq!(g.get(3, 0).text(), "│");
    }

    #[test]
    fn compose_prompt_and_message() {
        let a = screen(5, 1, b"");
        let mut f = Frame {
            cols: 12,
            rows: 2,
            panes: vec![PaneView {
                rect: Rect { x: 0, y: 0, w: 5, h: 1 },
                screen: a.screen(),
                active: true,
                copy: None,
                border_text: None,
            }],
            status: Some(StatusLine {
                left: seg("[s] ", Style::default()),
                windows: vec![],
                alerts: Vec::new(),
                separator: " ".into(),
                justify: Justify::Left,
                right: Vec::new(),
                message: Some("hello".into()),
                prompt: None,
                fg: Color::Default,
                bg: Color::Default,
            }),
            status_top: true,
            border_fg: Color::Default,
            active_border_fg: Color::Default,
            lines: BorderLines::Single,
            frames: false,
            ui: Ui::default(),
        };
        let (g, _, _) = compose(&f);
        let row: String = (0..12).map(|x| g.get(x, 0).text()).collect();
        assert_eq!(row, "hello       ");
        f.status.as_mut().unwrap().prompt = Some(("(rename) ".into(), "ab".into(), 1));
        let (_, cursor, _) = compose(&f);
        assert_eq!(cursor, Some((10, 0)));
    }

    /// `pane-border-status`: the text lands on the row the layout left free,
    /// above or below the pane, clipped to the pane's columns, and a pane
    /// flush with the top has nowhere to put a top line.
    #[test]
    fn border_text_goes_on_the_reserved_row() {
        let a = screen(6, 2, b"abcdef\r\nghijkl");
        let label = |s: &str| vec![Segment { text: s.to_string(), style: Style::default() }];
        let row = |g: &Grid, y: u16| (0..g.cols).map(|x| g.get(x, y).text()).collect::<String>();
        let frame = |rect: Rect, text: Option<(Vec<Segment>, bool)>| Frame {
            cols: 6,
            rows: 4,
            panes: vec![PaneView { rect, screen: a.screen(), active: true, copy: None, border_text: text }],
            status: None,
            status_top: false,
            border_fg: Color::Default,
            active_border_fg: Color::Default,
            lines: BorderLines::Single,
            frames: false,
            ui: Ui::default(),
        };
        // Top: row 0 is the label, the pane starts on row 1.
        let (g, _, _) = compose(&frame(Rect { x: 0, y: 1, w: 6, h: 2 }, Some((label(" 0: long label"), true))));
        assert_eq!(row(&g, 0), " 0: lo", "clipped to the pane's width");
        assert_eq!(row(&g, 1), "abcdef");
        // Bottom: the row after the pane.
        let (g, _, _) = compose(&frame(Rect { x: 0, y: 0, w: 6, h: 2 }, Some((label("[0]"), false))));
        assert_eq!(row(&g, 0), "abcdef");
        let r2 = row(&g, 2);
        assert!(r2.starts_with("[0]"), "{r2}");
        // The rest of the reserved row is border line, as in tmux.
        assert!(r2[3..].chars().all(|c| "─┬┐┼┤".contains(c)), "{r2}");
        // A pane on row 0 asked for a top line: nothing to draw, nothing broken.
        let (g, _, _) = compose(&frame(Rect { x: 0, y: 0, w: 6, h: 2 }, Some((label("[0]"), true))));
        assert_eq!(row(&g, 0), "abcdef");
    }

    /// Tree lines from depths: `├─` with a sibling to come, `└─` for the
    /// last, `│` under an ancestor whose siblings are still to come.
    #[test]
    fn tree_lines_follow_the_depths() {
        let leads = tree_leads(&[0, 1, 2, 3, 3, 2, 3, 1, 2, 3]);
        assert_eq!(
            leads,
            ["", "├─ ", "│  ├─ ", "│  │  ├─ ", "│  │  └─ ", "│  └─ ", "│     └─ ", "└─ ", "   └─ ", "      └─ "]
        );
        // A lone node, and nothing at all.
        assert_eq!(tree_leads(&[0, 1]), ["", "└─ "]);
        assert!(tree_leads(&[]).is_empty());
        // A filter can leave a deeper line without its parents: no panic,
        // the lines still drawn.
        assert_eq!(tree_leads(&[0, 3]).len(), 2);
    }

    /// The tree view's blocks: each level its colour as in the chart (the
    /// root cyan, a session blue, a window purple, a pane green), the
    /// selected one yellow, the tree lines faint.
    #[test]
    fn the_tree_blocks_wear_their_levels_colours() {
        let rows: Vec<(String, String, usize)> = tree_leads(&[0, 1, 2, 3, 3])
            .into_iter()
            .zip(["keepane", "1 dev", "2 edit", "3 pwsh", "4 pwsh"])
            .zip([0, 1, 2, 3, 3])
            .map(|((lead, text), d)| (lead, text.to_string(), d))
            .collect();
        let mut g = Grid::new(30, 6);
        draw_tree(&mut g, Rect { x: 0, y: 0, w: 30, h: 6 }, &rows, 4, 0, "", "");
        let block = |y: u16| {
            let x = (0..30).find(|&x| g.get(x, y).style.bg != Color::Default).expect("a block");
            g.get(x, y).style.bg
        };
        let want = [Color::Idx(6), Color::Idx(4), Color::Idx(5), Color::Idx(2), Color::Idx(3)];
        assert_eq!((0..5).map(block).collect::<Vec<_>>(), want);
        assert_eq!(g.get(0, 1).style.fg, Color::Idx(8), "the tree lines faint");
    }

    /// `pane-dim`: dark paper 35% darker, light paper 5%; none
    /// for the terminal's own colours; only cells on the pane's own
    /// background change, not one a program painted.
    #[test]
    fn a_dimmed_pane_keeps_what_programs_painted() {
        assert_eq!(dimmed(Color::Rgb(0x17, 0x17, 0x16)), Some(Color::Rgb(0x0f, 0x0f, 0x0e)));
        assert_eq!(dimmed(Color::Rgb(0xf0, 0xe7, 0xd2)), Some(Color::Rgb(0xe4, 0xdb, 0xc8)));
        assert_eq!(dimmed(Color::Default), None);
        // One of the 16: the terminal decides its look, nothing to shade; one
        // of the 256 past them shades as its RGB.
        assert_eq!(dimmed(Color::Idx(0)), None);
        assert_eq!(dimmed(Color::Idx(235)), Some(Color::Rgb(0x19, 0x19, 0x19)));
        let mut tiny = Grid::new(1, 1);
        dim_rect(&mut tiny, Rect { x: 0, y: 0, w: 5, h: 5 }, Color::Rgb(1, 2, 3));
        assert_eq!(tiny.get(0, 0).style.bg, Color::Rgb(1, 2, 3), "a rect past the grid is clipped");
        let mut g = Grid::new(4, 2);
        g.put_str(0, 0, "ab", Style::colors(Color::Default, Color::Idx(4)), 2);
        dim_rect(&mut g, Rect { x: 0, y: 0, w: 3, h: 1 }, Color::Rgb(1, 2, 3));
        assert_eq!(g.get(0, 0).style.bg, Color::Idx(4), "painted by the program");
        assert_eq!(g.get(2, 0).style.bg, Color::Rgb(1, 2, 3), "the pane's own");
        assert_eq!(g.get(3, 0).style.bg, Color::Default, "outside the rect");
        assert_eq!(g.get(0, 1).style.bg, Color::Default, "outside the rect");
    }

    /// A theme's colours: the palette's first 16 everywhere, the default
    /// colours everywhere but the status line, nothing at all when the theme
    /// leaves the colours to the terminal.
    #[test]
    fn a_theme_recolors_all_but_the_status_lines_defaults() {
        let red = Style::colors(Color::Idx(1), Color::Default);
        let mut g = Grid::new(3, 2);
        g.put_str(0, 0, "ab", red, 3);
        g.put_str(0, 1, "cd", red, 3);
        let before = g.clone();
        recolor(&mut g, Some(1), Color::Default, Color::Default, &[]);
        assert_eq!(g, before, "nothing set: the terminal's own colours");
        recolor(&mut g, Some(1), Color::Default, Color::Default, &[Color::Idx(9); 15]);
        assert_eq!(g, before, "not 16 colours: no palette");
        let (fg, bg) = (Color::Rgb(1, 2, 3), Color::Rgb(9, 9, 9));
        let mut palette = vec![Color::Idx(0); 16];
        palette[1] = Color::Rgb(0xf5, 0x2a, 0x65);
        recolor(&mut g, Some(1), fg, bg, &palette);
        // A pane row: its red is the theme's, its default background too, and
        // a blank cell takes both defaults.
        assert_eq!((g.get(0, 0).style.fg, g.get(0, 0).style.bg), (palette[1], bg));
        assert_eq!((g.get(2, 0).style.fg, g.get(2, 0).style.bg), (fg, bg));
        // The status line: the palette, but its defaults stay the terminal's.
        assert_eq!((g.get(0, 1).style.fg, g.get(0, 1).style.bg), (palette[1], Color::Default));
        assert_eq!((g.get(2, 1).style.fg, g.get(2, 1).style.bg), (Color::Default, Color::Default));
        // Colours past the 16 and explicit ones are the program's.
        let mut g = Grid::new(1, 1);
        g.put_str(0, 0, "x", Style::colors(Color::Idx(200), Color::Rgb(4, 5, 6)), 1);
        recolor(&mut g, None, fg, bg, &palette);
        assert_eq!((g.get(0, 0).style.fg, g.get(0, 0).style.bg), (Color::Idx(200), Color::Rgb(4, 5, 6)));
    }

    /// Paper: a program that took the terminal for a dark one paints its
    /// input box black and leaves its text default or white; drawn as the
    /// paper's ink, it would vanish. Text the theme coloured that falls
    /// under 3:1 on a background the program painted takes the theme's text
    /// or paper, whichever reads; everything that read already, and every
    /// colour the program chose itself, stays as it was.
    #[test]
    fn the_themes_ink_never_vanishes_on_a_programs_own_background() {
        let (ink, paper) = (Color::Rgb(0x33, 0x30, 0x2a), Color::Rgb(0xf0, 0xe7, 0xd2));
        let mut palette = vec![Color::Rgb(0xe3, 0xd8, 0xbf); 16];
        palette[1] = Color::Rgb(0xa6, 0x36, 0x3d);
        palette[7] = Color::Rgb(0x5a, 0x53, 0x46);
        palette[15] = ink;
        let cases = [
            // (fg, bg, what it becomes, why)
            (Color::Default, Color::Rgb(0, 0, 0), paper, "default text on a black box"),
            (Color::Default, Color::Rgb(30, 30, 30), paper, "on a near-black one"),
            (Color::Default, Color::Idx(235), paper, "on a 256-colour grey"),
            (Color::Idx(7), Color::Rgb(20, 20, 20), paper, "white, which the paper draws as ink"),
            (Color::Idx(15), Color::Idx(16), paper, "bright white on the cube's black"),
            (Color::Default, Color::Rgb(255, 255, 255), ink, "on white: reads already"),
            (Color::Default, Color::Idx(4), ink, "on the theme's own colour: reads already"),
            (Color::Idx(1), Color::Rgb(250, 250, 250), palette[1], "red on white reads"),
            (Color::Rgb(40, 40, 40), Color::Rgb(0, 0, 0), Color::Rgb(40, 40, 40), "the program's own colour"),
            (Color::Idx(244), Color::Rgb(0, 0, 0), Color::Idx(244), "one of the 256: the program's"),
            (Color::Default, Color::Default, ink, "no background painted"),
            (Color::Idx(7), Color::Idx(0), palette[7], "on the theme's own black: 5.4:1 already"),
        ];
        for (f, b, want, why) in cases {
            let mut g = Grid::new(1, 1);
            g.put_str(0, 0, "x", Style::colors(f, b), 1);
            recolor(&mut g, None, ink, paper, &palette);
            assert_eq!(g.get(0, 0).style.fg, want, "{why}");
        }
        // Reversed text is left as it is; so is the status line, and a
        // theme that leaves the colours to the terminal.
        let mut g = Grid::new(2, 2);
        g.put_str(0, 0, "x", Style { inverse: true, ..Style::colors(Color::Default, Color::Rgb(0, 0, 0)) }, 1);
        g.put_str(0, 1, "x", Style::colors(Color::Default, Color::Rgb(0, 0, 0)), 1);
        recolor(&mut g, Some(1), ink, paper, &palette);
        assert_eq!((g.get(0, 0).style.fg, g.get(0, 1).style.fg), (ink, Color::Default));
        let mut g = Grid::new(1, 1);
        g.put_str(0, 0, "x", Style::colors(Color::Default, Color::Rgb(0, 0, 0)), 1);
        recolor(&mut g, None, Color::Default, Color::Default, &[]);
        assert_eq!(g.get(0, 0).style.fg, Color::Default, "the terminal's colours: nothing known");
        // The dark paper: a light box a program painted gets its text too.
        let (dark_ink, dark_paper) = (Color::Rgb(0xce, 0xca, 0xbe), Color::Rgb(0x17, 0x17, 0x16));
        let mut g = Grid::new(1, 1);
        g.put_str(0, 0, "x", Style::colors(Color::Default, Color::Rgb(250, 250, 250)), 1);
        recolor(&mut g, None, dark_ink, dark_paper, &[]);
        assert_eq!(g.get(0, 0).style.fg, dark_paper);
    }

    #[test]
    fn copy_selection_inverts() {
        let a = screen(5, 2, b"abcde\r\nfghij");
        let f = Frame {
            cols: 5,
            rows: 2,
            panes: vec![PaneView {
                rect: Rect { x: 0, y: 0, w: 5, h: 2 },
                screen: a.screen(),
                active: true,
                copy: Some(CopyView { cx: 1, cy: 1, sel: Some(((0, 3), (1, 1))), rect: false, offset: 0 }),
                border_text: None,
            }],
            status: None,
            status_top: false,
            border_fg: Color::Default,
            active_border_fg: Color::Default,
            lines: BorderLines::Single,
            frames: false,
            ui: Ui::default(),
        };
        let (g, cursor, _) = compose(&f);
        assert!(cursor.is_none());
        assert!(!g.get(2, 0).style.inverse);
        assert!(g.get(3, 0).style.inverse);
        assert!(g.get(4, 0).style.inverse);
        assert!(g.get(0, 1).style.inverse);
        // Cursor cell is inside the selection: double inversion cancels.
        assert!(!g.get(1, 1).style.inverse);
        assert!(!g.get(2, 1).style.inverse);
    }

    /// root; s1 (windows w1 current, w2); w1 (panes p1, p2 active); w2 (p3); s2 (w3 (p4)).
    fn chart_nodes() -> Vec<ChartNode> {
        let n = |kind: &'static str, depth: usize, title: &str, info: &str, active: bool| ChartNode {
            kind,
            depth,
            title: title.into(),
            info: info.into(),
            active,
        };
        vec![
            n("", 0, "keepane", "", false),
            n("session", 1, "1  dev", "2 windows · attached", false),
            n("window", 2, "2  0:edit*", "2 panes", true),
            n("pane", 3, "3  0:pwsh", "normal", false),
            n("pane", 3, "4  1:pwsh*", "shell · %builder", true),
            n("window", 2, "5  1:logs", "1 pane", false),
            n("pane", 3, "6  0:pwsh*", "normal", true),
            n("session", 1, "7  ops", "1 window", false),
            n("window", 2, "8  0:deploy*", "1 pane", true),
            n("pane", 3, "9  0:ping*", "normal", true),
        ]
    }

    /// The joins meet: whatever goes down (`┌` `┬` `┐`, a corner of a box
    /// too) has something coming up right under it, and every `┴` has
    /// something coming down right above it.
    fn joins_land(t: &[String]) -> Result<(), String> {
        let rows: Vec<Vec<char>> = t.iter().map(|r| r.chars().collect()).collect();
        let at = |y: usize, x: usize| rows.get(y).and_then(|r| r.get(x)).copied().unwrap_or(' ');
        for (y, row) in rows.iter().enumerate() {
            for (x, &c) in row.iter().enumerate() {
                if "┌┬┐".contains(c) && !"┴│┼┤├┘└".contains(at(y + 1, x)) {
                    return Err(format!("row {y} col {x}: {c} over {:?}", at(y + 1, x)));
                }
                // (Under the root's name when the root is one line.)
                if c == '┴' && (y == 0 || !("┌┬┐┼├┤│".contains(at(y - 1, x)) || at(y - 1, x).is_alphanumeric()))
                {
                    return Err(format!("row {y} col {x}: ┴ under {:?}", at(y.saturating_sub(1), x)));
                }
            }
        }
        Ok(())
    }
    fn chart_text(g: &Grid) -> Vec<String> {
        (0..g.rows)
            .map(|y| (0..g.cols).map(|x| g.get(x, y).text()).collect::<String>().trim_end().to_string())
            .collect()
    }

    /// The branch: up to the root, then down the current children (else
    /// the first).
    #[test]
    fn the_chart_follows_the_branch_of_the_selection() {
        let nodes = chart_nodes();
        let depths: Vec<usize> = nodes.iter().map(|n| n.depth).collect();
        let active: Vec<bool> = nodes.iter().map(|n| n.active).collect();
        assert_eq!(chart_path(&depths, &active, 1), vec![0, 1, 2, 4], "a session: its current window, its active pane");
        assert_eq!(chart_path(&depths, &active, 5), vec![0, 1, 5, 6]);
        assert_eq!(chart_path(&depths, &active, 3), vec![0, 1, 2, 3], "a pane: nothing below it");
        // No current child (a filter took it away): the first.
        let none = vec![false; depths.len()];
        assert_eq!(chart_path(&depths, &none, 1), vec![0, 1, 2, 3]);
        assert_eq!(chart_path(&depths, &active, 99), Vec::<usize>::new());
    }

    /// Four rows of boxes: the root centred, the sessions, the session's
    /// windows, the window's panes, joined by lines; each box says what it
    /// is in its top border; each in its kind's colour, the selected one in
    /// the highlight colour; nothing filled.
    #[test]
    fn the_chart_draws_its_rows() {
        let nodes = chart_nodes();
        let mut g = Grid::new(80, 24);
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 24 }, &nodes, 4, false, "Enter go", "");
        let t = chart_text(&g);
        let all = t.join("\n");
        eprintln!("{all}");
        let row = |s: &str| t.iter().position(|r| r.contains(s)).unwrap_or_else(|| panic!("no {s}: {all}"));
        // The root, centred, in a box.
        let r0 = row("keepane");
        let root = t[r0].find("keepane").unwrap();
        assert!((34..=40).contains(&root) && t[r0 - 1].contains('╭') && t[r0 + 1].contains('┬'), "{all}");
        // The sessions, dev's windows, edit's panes (not logs', not ops').
        let (s, w, p) = (row("1  dev"), row("2  0:edit*"), row("4  1:pwsh*"));
        assert!(s < w && w < p, "{all}");
        assert!(t[s].contains("7  ops") && t[w].contains("5  1:logs") && t[p].contains("3  0:pwsh"), "{all}");
        assert!(!all.contains("deploy") && !all.contains("6  0:pwsh"), "{all}");
        assert!(t[s - 1].matches("╭ session ").count() == 2 && t[p - 1].matches("╭ pane ").count() == 2, "{all}");
        assert!(t[s + 1].contains("2 windows · attached") && t[p + 1].contains("shell · %builder"), "{all}");
        // Joins: the bar under the root spans both sessions, and every join
        // lands on a box.
        joins_land(&t).map_err(|e| format!("{e}\n{all}")).unwrap();
        let bar = s - 2;
        assert!(t[bar].contains('┌') && t[bar].contains('┐') && t[bar].contains('┴'), "{all}");
        let col = |y: usize, c: char| t[y].chars().position(|x| x == c).unwrap();
        assert_eq!(t[s - 1].chars().nth(col(bar, '┌')), Some('┴'), "{all}");
        // Colours: the selected pane solid (the highlight, bold), nothing
        // else filled; the others' names in the text's colour, the branch's
        // bold.
        let cell = |y: usize, s: &str| g.get(t[y][..t[y].find(s).unwrap()].width() as u16, y as u16).clone();
        let hi = g.ui.mode;
        let filled: Vec<u16> =
            (0..23u16).filter(|&y| (0..80).any(|x| g.get(x, y).style.bg != Color::Default)).collect();
        assert!(filled.iter().all(|&y| (0..80).all(|x| [Color::Default, hi.bg].contains(&g.get(x, y).style.bg))));
        let one_block =
            filled.len() <= 4 && filled.windows(2).all(|w| w[1] == w[0] + 1) && filled.contains(&(p as u16));
        assert!(one_block, "only the selected block's rows: {filled:?}");
        let sel = cell(p, "4  1:pwsh*");
        assert_eq!(sel.style, Style { bold: true, ..hi }, "the selected block's text");
        let dev = cell(s, "1  dev");
        assert!(dev.style.fg == Color::Default && dev.style.bold, "on the branch: bold");
        let ops = cell(s, "7  ops");
        assert!(ops.style.fg == Color::Default && !ops.style.bold, "off it: plain");
        // Each box in its kind's colour (its border, the `│` beside its
        // name), its info faint, the joins faint; the selected box all yellow.
        let at = |y: usize, s: &str| t[y][..t[y].find(s).unwrap()].width() as u16;
        let fg = |x: u16, y: usize| g.get(x, y as u16).style.fg;
        assert_eq!(fg(at(s - 1, "╭ session "), s - 1), Color::Idx(4), "a session's border blue");
        assert_eq!(fg(at(s, "1  dev") - 2, s), Color::Idx(4), "and its side");
        assert_eq!(fg(at(w - 1, "╭ window "), w - 1), Color::Idx(5), "a window's purple");
        assert_eq!(fg(at(p - 1, "╭ pane "), p - 1), Color::Idx(2), "a pane's green");
        assert_eq!(fg(at(r0 - 1, "╭"), r0 - 1), Color::Idx(6), "the root's cyan");
        assert_eq!(fg(at(s + 1, "2 windows"), s + 1), Color::Idx(8), "the info faint");
        assert_eq!(fg(col(bar, '┌') as u16, bar), Color::Idx(8), "the joins faint");
        let sel_box = t[p - 1].rfind("╭ pane ").map(|b| t[p - 1][..b].width() as u16).unwrap();
        assert!(t[p - 1][..].matches("╭ pane ").count() == 2, "{all}");
        assert_eq!(fg(sel_box, p - 1), Color::Idx(3), "the selected box's border yellow");
        // The footer says where the cursor is and how to move.
        assert!(t[23].starts_with("[5/10] hjkl move  Enter go"), "{:?}", t[23]);
    }

    /// A key hint row: on the quiet bar (white on black, the theme's own),
    /// each group's key yellow and bold, the rest and the count in the
    /// bar's text; a note at the right end bold.
    #[test]
    fn a_hint_bar_marks_its_keys() {
        let mut g = Grid::new(60, 3);
        draw_chooser(&mut g, Rect { x: 0, y: 0, w: 60, h: 3 }, &["a".into(), "b".into()], 1, 0, "x kill", "[1 tagged]");
        let t: String = (0..60).map(|x| g.get(x, 2).text()).collect();
        assert!(t.starts_with("[2/2] j/k move  g/G top/bottom  x kill  q quit"), "{t:?}");
        let style = |s: &str| g.get(t[..t.find(s).unwrap()].width() as u16, 2).style;
        for k in ["j/k", "g/G", "x kill", "q quit"] {
            let st = style(k);
            assert!(st.fg == Color::Idx(3) && st.bold && st.bg == Color::Idx(0), "{k}: {st:?}");
        }
        // What a key does, and the count: the bar's text.
        for word in ["[2/2]", "move", "top/bottom", "kill", "quit"] {
            let st = style(word);
            assert!(st.fg == Color::Idx(7) && !st.bold && st.bg == Color::Idx(0), "{word}: {st:?}");
        }
        let note = style("[1 tagged]");
        assert!(note.fg == Color::Idx(15) && note.bold, "{note:?}");
        assert_eq!(g.get(50, 2).style.bg, Color::Idx(0), "the bar across the row");
    }

    /// A list line's leading key `(x)` yellow and bold, a line of `-` a
    /// faint rule, a tinted line (a session) in its colour; the selected
    /// line bold yellow on black (`mode-style`) whatever it is.
    #[test]
    fn a_list_marks_keys_rules_and_sessions() {
        let lines: Vec<String> = ["(h) Split", "----", "(0) - dev: 1 windows", "plain", "(toolongkey) x"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let tints = [None, None, Some(Color::Idx(4)), None, None];
        let mut g = Grid::new(30, 6);
        draw_chooser_tinted(&mut g, Rect { x: 0, y: 0, w: 30, h: 6 }, &lines, &tints, 3, 0, "", "");
        let row = |y: u16| (0..30).map(|x| g.get(x, y).text()).collect::<String>();
        let key = g.get(0, 0).style;
        assert!(key.fg == Color::Idx(3) && key.bold, "(h): {key:?}");
        assert_eq!(g.get(4, 0).style.fg, Color::Default, "what it does: plain");
        assert_eq!((row(1).trim_end(), g.get(0, 1).style.fg), ("────", Color::Idx(8)), "a faint rule");
        assert_eq!(g.get(0, 2).style.fg, Color::Idx(3), "a session's key yellow");
        let dev = g.get(4, 2).style;
        assert!(dev.fg == Color::Idx(4) && dev.bold, "the session blue: {dev:?}");
        assert_eq!((g.get(0, 3).style.fg, g.get(0, 3).style.bg), (Color::Idx(3), Color::Idx(0)), "selected");
        assert_eq!(g.get(0, 4).style.fg, Color::Default, "not a key: too long");
    }

    /// Odd lines and sizes: no panic, and the key mark only on a real
    /// `(x) ` lead (wide characters inside counted by bytes, cut on a
    /// character).
    #[test]
    fn list_keys_and_hint_bars_hold_at_the_edges() {
        let lines: Vec<String> = ["(", "()", "() x", "(x)", "(中) 名字", "", "-", "(1234567) x", "（全角） x"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut drawn = 0;
        for w in [0, 1, 2, 3, 5, 8, 40] {
            for h in [0, 1, 2, 12] {
                let mut g = Grid::new(w.max(1), h.max(1));
                draw_chooser_tinted(
                    &mut g,
                    Rect { x: 0, y: 0, w, h },
                    &lines,
                    &[Some(Color::Idx(4))],
                    99,
                    0,
                    "x kill",
                    "[f]",
                );
                draw_hint_bar(&mut g, Rect { x: 0, y: 0, w, h: 1 }, "");
                draw_hint_bar(&mut g, Rect { x: 0, y: 0, w, h: 1 }, "[1/2]");
                draw_hint_bar(&mut g, Rect { x: 0, y: 0, w, h: 1 }, "[1/2] ");
                draw_hint_bar(&mut g, Rect { x: 0, y: 0, w, h: 1 }, "  a  b ");
                drawn += 1;
            }
        }
        assert_eq!(drawn, 28);
        let mut g = Grid::new(40, 12);
        draw_chooser_tinted(&mut g, Rect { x: 0, y: 0, w: 40, h: 12 }, &lines, &[], 99, 0, "", "");
        let keyed: Vec<usize> = (0..lines.len()).filter(|&y| g.get(0, y as u16).style.bold).collect();
        assert_eq!(keyed, [4], "only `(中) ` is a key: {keyed:?}");
        assert_eq!(g.get(3, 4).style.fg, Color::Idx(3), "past the wide character, still the key");
        assert_eq!(g.get(5, 4).style.fg, Color::Default, "the name after it plain");
        assert_eq!(g.get(0, 6).text(), "─", "one dash: a rule");
    }

    /// Every month's weekend red, whatever day it starts on: the last two
    /// columns of each week, never a weekday.
    #[test]
    fn every_months_weekend_is_red() {
        use chrono::TimeZone;
        for month in 1..=12 {
            let now = chrono::Local.with_ymd_and_hms(2026, month, 1, 9, 5, 0).unwrap();
            let mut g = Grid::new(30, 17);
            draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 17 }, now, 24, Color::Idx(4), &[], true, false);
            let text = |y: u16| (0..30).map(|x| g.get(x, y).text()).collect::<String>();
            let head = (0..17).find(|&y| text(y).contains("Mo Tu")).expect("the calendar");
            let x0 = text(head).find("Mo").unwrap() as u16;
            for y in head + 1..17 {
                for x in x0..x0 + 20 {
                    let t = g.get(x, y).text();
                    if t.trim().is_empty() || g.get(x, y).style.inverse {
                        continue;
                    }
                    let weekend = x - x0 >= 15;
                    let red = g.get(x, y).style.fg == Color::Idx(1);
                    assert_eq!(red, weekend, "month {month}, row {y}, column {}: {t:?}", x - x0);
                }
            }
        }
    }

    /// The clock: the hours, the colon and the minutes each in their ink;
    /// one colour (`clock-mode-colour`) is all of it. The month's name in
    /// the hours' colour, the days' names faint, the weekend red.
    #[test]
    fn the_clock_wears_its_inks() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 10, 16, 14, 25, 0).unwrap();
        let ink = ClockInk { hours: Color::Idx(1), minutes: Color::Idx(3), colon: Color::Idx(8) };
        let mut g = Grid::new(30, 16);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 16 }, now, 24, ink, &[], true, false);
        // 14:25 is 5 characters of 4 columns, centred: from column 5.
        let want = [Color::Idx(1), Color::Idx(1), Color::Idx(8), Color::Idx(3), Color::Idx(3)];
        let mut seen = [0; 5];
        for (x, y) in (0..g.rows).flat_map(|y| (0..g.cols).map(move |x| (x, y))) {
            if g.get(x, y).text() == "█" {
                let i = usize::from((x - 5) / 4);
                assert_eq!(g.get(x, y).style.fg, want[i], "character {i} at {x},{y}");
                seen[i] += 1;
            }
        }
        assert!(seen.iter().all(|&n| n > 0), "every character drawn: {seen:?}");
        let text = |y: u16| (0..30).map(|x| g.get(x, y).text()).collect::<String>();
        let head = (0..16).find(|&y| text(y).contains("Mo Tu")).expect("the calendar");
        let x = text(head).find("Mo").unwrap() as u16;
        let name = text(head - 1).find("October").unwrap() as u16;
        assert_eq!(g.get(name, head - 1).style.fg, Color::Idx(1), "the month in the hours' colour");
        assert_eq!(g.get(x, head).style.fg, Color::Idx(8), "the days' names faint");
        assert_eq!(g.get(x + 15, head).style.fg, Color::Idx(1), "Sa red");
        assert_eq!(g.get(x + 18, head + 1).style.fg, Color::Idx(1), "a Sunday red");
        assert_eq!(g.get(x, head + 1).style.fg, Color::Default, "a Monday plain");
        // One colour: all of it.
        let mut g = Grid::new(30, 8);
        draw_clock(&mut g, Rect { x: 0, y: 0, w: 30, h: 8 }, now, 24, Color::Idx(4), &[], false, false);
        assert!(
            (0..8).all(|y| (0..30).all(|x| g.get(x, y).text() != "█" || g.get(x, y).style.fg == Color::Idx(4))),
            "one colour"
        );
    }
    /// `a`: every node at once, each parent over its own; boxes when they
    /// fit, else one line each, else numbers, scrolled to the selection.
    #[test]
    fn the_chart_opens_every_node_and_shrinks_to_fit() {
        let nodes = chart_nodes();
        let draw = |w: u16, h: u16, sel: usize| {
            let mut g = Grid::new(w, h);
            draw_chart(&mut g, Rect { x: 0, y: 0, w, h }, &nodes, sel, true, "", "");
            (chart_text(&g), g)
        };
        // Room: every box, joined.
        let (t, g) = draw(80, 24, 4);
        let all = t.join("\n");
        eprintln!("{all}");
        for name in [
            "1  dev",
            "7  ops",
            "2  0:edit*",
            "5  1:logs",
            "8  0:deploy*",
            "3  0:pwsh",
            "4  1:pwsh*",
            "6  0:pwsh*",
            "9  0:ping*",
        ] {
            assert!(all.contains(name), "{name}: {all}");
        }
        assert_eq!(all.matches("╭ pane ").count(), 4, "{all}");
        joins_land(&t).map_err(|e| format!("{e}\n{all}")).unwrap();
        // ops over its one window, over its one pane: one column.
        let col = |s: &str| {
            let y = t.iter().position(|r| r.contains(s)).unwrap();
            t[y][..t[y].find(s).unwrap()].width()
        };
        assert!(
            col("8  0:deploy*").abs_diff(col("9  0:ping*")) <= 2 && col("7  ops").abs_diff(col("8  0:deploy*")) <= 2,
            "{all}"
        );
        let x = col("4  1:pwsh*") as u16;
        let y = t.iter().position(|r| r.contains("4  1:pwsh*")).unwrap() as u16;
        assert_eq!(g.get(x, y).style.fg, Color::Idx(3), "the selection");
        // A parent sits over the middle of its children: the middle of a box
        // from its side borders on the line of its name.
        let mid = |s: &str| {
            let y = t.iter().position(|r| r.contains(s)).unwrap();
            let r: Vec<char> = t[y].chars().collect();
            let at = t[y][..t[y].find(s).unwrap()].chars().count();
            let l = (0..at).rev().find(|&i| r[i] == '│').unwrap() as i32;
            let rr = (at..r.len()).find(|&i| r[i] == '│').unwrap() as i32;
            (l + rr) / 2
        };
        let between = |p: &str, a: &str, b: &str| (mid(p) - (mid(a) + mid(b)) / 2).abs() <= 2;
        assert!(between("1  dev", "2  0:edit*", "5  1:logs"), "{all}");
        assert!(between("2  0:edit*", "3  0:pwsh", "4  1:pwsh*"), "{all}");
        // Titles too long for full boxes on 80 columns: narrower boxes, cut.
        let mut long = chart_nodes();
        for n in long.iter_mut().filter(|n| n.kind == "pane") {
            n.title = format!("{}  0:管理员: C:\\WINDOWS\\system32\\cmd.exe", chart_number(&n.title));
        }
        let mut g = Grid::new(80, 24);
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 24 }, &long, 4, true, "", "");
        let t = chart_text(&g);
        let all = t.join("\n");
        eprintln!("{all}");
        assert_eq!(all.matches("╭ pane").count(), 4, "still boxes: {all}");
        assert!(t.iter().any(|r| r.contains("3  0:") && r.contains('…')), "{all}");
        // Narrower: one line each, still joined; the brackets in the kind's
        // colour, the name in the text's.
        let (t, g) = draw(56, 24, 4);
        let all = t.join("\n");
        eprintln!("{all}");
        assert!(!all.contains("╭ pane") && all.contains("[4  1:pwsh*]") && all.contains("[9  0:ping*]"), "{all}");
        assert!(all.contains('┴') || all.contains('┬') || all.contains('┌'), "joined: {all}");
        let at = |t: &[String], s: &str| {
            let y = t.iter().position(|r| r.contains(s)).unwrap();
            (t[y][..t[y].find(s).unwrap()].width() as u16, y as u16)
        };
        let (x, y) = at(&t, "[9  0:ping*]");
        assert_eq!((g.get(x, y).style.fg, g.get(x + 1, y).style.fg), (Color::Idx(2), Color::Default), "a pane's line");
        assert_eq!(g.get(x + 11, y).style.fg, Color::Idx(2), "its closing bracket");
        // Narrower still: numbers; too narrow even so: scrolled, the
        // selection in view, ‹ › at the edges.
        let (t, g) = draw(30, 24, 4);
        let all = t.join("\n");
        eprintln!("{all}");
        assert!(all.contains("[4]") && all.contains("[9]") && !all.contains("pwsh"), "{all}");
        let (x, y) = at(&t, "[7]");
        assert_eq!(
            (g.get(x, y).style.fg, g.get(x + 1, y).style.fg),
            (Color::Idx(4), Color::Default),
            "a session's number"
        );
        let (x, y) = at(&t, "[4]");
        assert_eq!(g.get(x + 1, y).style.fg, Color::Idx(3), "the selected number yellow");
        let mut many =
            vec![ChartNode { kind: "", depth: 0, title: "keepane".into(), info: String::new(), active: false }];
        many.push(ChartNode { kind: "session", depth: 1, title: "1  s".into(), info: String::new(), active: false });
        for k in 0..30 {
            many.push(ChartNode {
                kind: "window",
                depth: 2,
                title: format!("{}  {k}:w", k + 2),
                info: String::new(),
                active: false,
            });
        }
        let mut g = Grid::new(40, 12);
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 40, h: 12 }, &many, 25, true, "", "");
        let t = chart_text(&g);
        let all = t.join("\n");
        eprintln!("{all}");
        let row = t.iter().find(|r| r.contains("[25]")).unwrap_or_else(|| panic!("the selection in view: {all}"));
        assert!(row.starts_with('‹') && row.ends_with('›'), "{row:?}");
        // Any size: no panic.
        for (w, h) in [(1u16, 1u16), (2, 2), (5, 30), (200, 3), (12, 5)] {
            let mut g = Grid::new(w, h);
            draw_chart(&mut g, Rect { x: 0, y: 0, w, h }, &nodes, 4, true, "", "");
            draw_chart(&mut g, Rect { x: 0, y: 0, w, h }, &many, 31, true, "", "");
        }
    }

    /// Paired with other machines: a row of them under the root (`host`),
    /// and below, the sessions of the machine on the branch only.
    #[test]
    fn the_chart_has_a_row_of_machines() {
        let n = |kind: &'static str, depth: usize, title: &str, active: bool| ChartNode {
            kind,
            depth,
            title: title.into(),
            info: String::new(),
            active,
        };
        let nodes = vec![
            n("", 0, "keepane", false),
            n("host", 1, "1  DFINE", true),
            n("session", 2, "2  dev", false),
            n("window", 3, "3  0:edit*", true),
            n("pane", 4, "4  0:pwsh*", true),
            n("host", 1, "5  100.64.0.3:7681", false),
            n("session", 2, "6  work", false),
            n("window", 3, "7  0:vim", false),
            n("pane", 4, "8  0:vim*", true),
            n("window", 3, "9  1:logs*", true),
            n("pane", 4, "10  0:tail*", true),
        ];
        let mut g = Grid::new(80, 24);
        // On the other machine's session: its current window (1:logs).
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 24 }, &nodes, 6, false, "", "");
        let t = chart_text(&g);
        let all = t.join("\n");
        eprintln!("{all}");
        let hosts = t.iter().position(|r| r.contains("1  DFINE")).expect("the machines");
        assert_eq!(t[hosts - 1].matches("╭ host ").count(), 2, "{all}");
        assert!(t[hosts].contains("5  100.64.0.3:7681"), "{all}");
        assert!(
            all.contains("6  work") && !all.contains("2  dev"),
            "this machine's sessions are not on the branch: {all}"
        );
        assert!(all.contains("9  1:logs*") && all.contains("10  0:tail*") && !all.contains("8  0:vim*"), "{all}");
        let at = |y: usize, s: &str| t[y][..t[y].find(s).unwrap()].width() as u16;
        let other = g.get(at(hosts, "5  100.64"), hosts as u16).style;
        assert!(other.bold && other.fg == Color::Default, "the machine on the branch: bold, in the terminal's colour");
        // An 80x24 terminal leaves the chart 22 rows: the root gives up its
        // box, the joins stay (one line each).
        let mut g = Grid::new(80, 23);
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 23 }, &nodes, 6, false, "", "");
        let t = chart_text(&g);
        let all = t.join("\n");
        assert!(t[0].contains("keepane") && !t[0].contains('┌'), "{all}");
        assert!(t[1].contains('┌') && t[1].contains('┴'), "the bar under the root: {all}");
        assert!(all.contains("10  0:tail*"), "{all}");
        joins_land(&t).map_err(|e| format!("{e}\n{all}")).unwrap();

        // Up and down in the middle of a tall screen; a branch shorter than
        // the tree (a machine with no sessions) keeps the same place.
        let mut nodes = nodes;
        nodes.push(n("host", 1, "11  10.0.0.9:7681", false));
        let at = |sel: usize| {
            let mut g = Grid::new(100, 60);
            draw_chart(&mut g, Rect { x: 0, y: 0, w: 100, h: 60 }, &nodes, sel, false, "", "");
            chart_text(&g)
        };
        let (deep, short) = (at(4), at(11));
        let used: Vec<usize> = (0..59).filter(|&y| !deep[y].is_empty()).collect();
        let (first, last) = (used[0], *used.last().unwrap());
        assert!(first.abs_diff(58 - last) <= 1, "{first} blank above, {} below: {}", 58 - last, deep.join("\n"));
        let root = |t: &[String]| t.iter().position(|r| r.contains("keepane")).unwrap();
        assert_eq!(root(&deep), root(&short), "{}\n----\n{}", deep.join("\n"), short.join("\n"));
        assert!(!short.join("\n").contains("╭ session"), "the bare machine's branch stops at it");
        // Too tall for the screen: scrolled so that the selection is in view
        // (before, from the top, and a deep one fell off the bottom), with
        // no blank below the tree; one near the top shows the top.
        let mut g = Grid::new(80, 16);
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 16 }, &nodes, 4, false, "", "");
        let t = chart_text(&g);
        let y = t
            .iter()
            .position(|r| r.contains("4  0:pwsh*"))
            .unwrap_or_else(|| panic!("the selection is drawn: {}", t.join("\n")));
        let x = t[y][..t[y].find("4  0:pwsh*").unwrap()].width() as u16;
        assert!(g.get(x, y as u16).style.bold, "the selection, in the highlight: {}", t.join("\n"));
        assert!(!t[0].contains("keepane") && !t[14].is_empty(), "scrolled to the bottom: {}", t.join("\n"));
        let mut g = Grid::new(80, 16);
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 16 }, &nodes, 1, false, "", "");
        assert!(chart_text(&g)[0].contains("keepane"), "{}", chart_text(&g).join("\n"));
        // The whole tree, deeper than the screen in any size: the selection
        // at the bottom of a chain of 30 is drawn, and so is the top one's.
        let mut chain = vec![n("", 0, "keepane", false)];
        for d in 1..=30 {
            chain.push(n("window", d, &format!("{d}  w{d}"), false));
        }
        for sel in [30, 1] {
            let mut g = Grid::new(40, 12);
            draw_chart(&mut g, Rect { x: 0, y: 0, w: 40, h: 12 }, &chain, sel, true, "", "");
            let t = chart_text(&g);
            let all = t[..11].join("\n");
            assert!(all.contains(&sel.to_string()), "selection {sel} drawn: {all}");
        }
    }

    /// A row wider than the screen scrolls to keep the branch's block in
    /// view, with `‹` `›` for what is past the edges; short screens drop
    /// the join lines; nothing panics at any size.
    #[test]
    fn the_chart_scrolls_and_shrinks() {
        let node = |kind: &'static str, depth: usize, title: String, info: &str| ChartNode {
            kind,
            depth,
            title,
            info: info.into(),
            active: false,
        };
        let mut nodes = vec![node("", 0, "keepane".into(), ""), node("session", 1, "1  s".into(), "30 windows")];
        for k in 0..30 {
            nodes.push(node("window", 2, format!("{}  {k}:window-{k}", k + 2), "1 pane"));
        }
        let mut g = Grid::new(60, 14);
        // The 21st window selected: it is on screen, with more either side.
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 60, h: 14 }, &nodes, 22, false, "", "");
        let t = chart_text(&g);
        eprintln!("{}", t.join("\n"));
        let y = t.iter().position(|r| r.contains("window-20")).expect("the selected window is drawn");
        assert!(t[y].starts_with('‹') && t[y].ends_with('›'), "{:?}", t[y]);
        let x = t[y][..t[y].find("22  20").unwrap()].width() as u16;
        assert_eq!(g.get(x, y as u16).style.fg, Color::Idx(3), "the selection is the one in view");
        // The first window: no ‹, it starts at the left edge.
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 60, h: 14 }, &nodes, 2, false, "", "");
        let t = chart_text(&g);
        let row = t.iter().find(|r| r.contains("0:window-0")).unwrap();
        assert!(!row.starts_with('‹') && row.ends_with('›'), "{row:?}");
        // Short: one join line, then none; the selection's row still drawn.
        let nodes = chart_nodes();
        for (h, joins) in [(19u16, 1usize), (16, 0)] {
            let mut g = Grid::new(80, h);
            draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h }, &nodes, 4, false, "", "");
            let t = chart_text(&g);
            // The root's box (3), then three rows of joins and a box (4):
            // the panes' names on the second line of the last.
            let pane_row = 3 + 2 * (joins + 4) + joins + 1;
            assert!(t[pane_row].contains("4  1:pwsh*"), "h {h}: {}", t.join("\n"));
            assert_eq!(
                t.iter().filter(|r| r.contains('┌') && !r.contains("┌ ") && r.contains('┐')).count(),
                joins.min(1) * 3,
                "h {h}: {}",
                t.join("\n")
            );
        }
        // Degenerate sizes, wide names: no panic.
        let mut nodes = chart_nodes();
        nodes[1].title = "1  会话会话会话会话会话会话会话会话会话会话".into();
        for (w, h) in [(1u16, 1u16), (2, 2), (20, 3), (5, 30), (200, 2)] {
            let mut g = Grid::new(w, h);
            draw_chart(&mut g, Rect { x: 0, y: 0, w, h }, &nodes, 1, false, "Enter go", "[1 tagged]");
        }
        // A block longer than the widest a block gets is cut with `…`.
        let mut g = Grid::new(80, 24);
        draw_chart(&mut g, Rect { x: 0, y: 0, w: 80, h: 24 }, &nodes, 1, false, "", "");
        assert!(chart_text(&g).iter().any(|r| r.contains("1  会") && r.contains('…')), "{}", chart_text(&g).join("\n"));
    }
}
