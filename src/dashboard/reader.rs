//! `[4]`'s cursor and marks (docs/design/dashboard.md). While `[4]` is
//! focused a cursor stands on what it shows: its line bold, its cell
//! reversed. Vim's keys move it (`j` `k` `h` `l`, `w` `b`, `^` `$`, `g`
//! `G`); `v` marks characters from it and `V` lines; `y` copies what is
//! marked, or the cursor's line, to the clipboard. `0` stays the board's
//! (it focuses `[0]`), so a line's start is `^` (or Home); `h` at a line's
//! start still goes back to the left, and Esc drops a mark before it
//! closes the board.

use super::{Action, Board, Panel, strip};
use crate::keys::{Key, KeyCode};

/// How a mark takes what is between it and the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Characters, from one to the other, across lines (`v`).
    Chars,
    /// Whole lines (`V`).
    Lines,
}

/// The cursor and the mark, as lines of all `[4]` has (not only those shown)
/// and characters in them. No cursor: it stands where `[4]` is read from,
/// the last line shown or the first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reader {
    pub at: Option<(usize, usize)>,
    pub mark: Option<((usize, usize), Mark)>,
}

/// What `[4]` showed last: its lines as text, the first shown, its rows,
/// and whether it is read from the bottom.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    pub lines: Vec<String>,
    pub from: usize,
    pub room: usize,
    pub read_up: bool,
    /// Its columns: what is past them is cut when drawn, and the cursor
    /// stays short of it.
    pub cols: usize,
}

impl Seen {
    /// The cursor: where it was put, kept inside the lines; else where the
    /// view is read from.
    fn cursor(&self, at: Option<(usize, usize)>) -> (usize, usize) {
        let last = self.lines.len().saturating_sub(1);
        match at {
            Some((l, c)) => (l.min(last), c),
            None if self.read_up => ((self.from + self.room).min(self.lines.len()).saturating_sub(1), 0),
            None => (self.from.min(last), 0),
        }
    }
}

/// Characters in a line.
fn width(line: &str) -> usize {
    line.chars().count()
}

/// How many of a line's characters fit in `cols` columns (a wide one two).
fn fitting(line: &str, cols: usize) -> usize {
    let mut used = 0;
    line.chars()
        .take_while(|ch| {
            used += unicode_width::UnicodeWidthChar::width(*ch).unwrap_or(0);
            used <= cols
        })
        .count()
}

/// The start and the end (both in) of a mark from `a` to `b`.
fn ordered(a: (usize, usize), b: (usize, usize)) -> ((usize, usize), (usize, usize)) {
    if a <= b { (a, b) } else { (b, a) }
}

/// What is marked of line `i` (`len` characters): the characters from and
/// to (both in), or none.
fn marked_on(
    i: usize,
    len: usize,
    cursor: (usize, usize),
    mark: Option<((usize, usize), Mark)>,
) -> Option<(usize, usize)> {
    let (anchor, how) = mark?;
    let (s, e) = ordered(anchor, cursor);
    if i < s.0 || i > e.0 {
        return None;
    }
    match how {
        Mark::Lines => Some((0, len.saturating_sub(1))),
        Mark::Chars => {
            let from = if i == s.0 { s.1 } else { 0 };
            let to = if i == e.0 { e.1 } else { len.saturating_sub(1) };
            Some((from, to))
        }
    }
}

/// Line `i` as `[4]` draws it with the cursor and the mark: a line with
/// neither as it is (its colours); one with either as its text, the
/// cursor's line bold, what is marked and the cursor's cell reversed.
pub fn paint(line: &str, i: usize, cursor: (usize, usize), mark: Option<((usize, usize), Mark)>) -> String {
    let text = strip(line);
    let len = width(&text);
    let marked = marked_on(i, len, cursor, mark);
    if i != cursor.0 && marked.is_none() {
        return line.to_string();
    }
    let style = |j: usize| -> &'static str {
        let in_mark = marked.is_some_and(|(f, t)| len > 0 && j >= f && j <= t);
        if in_mark || (i == cursor.0 && j == cursor.1) {
            "7"
        } else if i == cursor.0 {
            "1"
        } else {
            "0"
        }
    };
    let mut out = String::new();
    let mut last = "";
    let mut chars: Vec<char> = text.chars().collect();
    // The cursor past the line's end (an empty line): a cell to show it in.
    if i == cursor.0 && cursor.1 >= len {
        chars.resize(cursor.1 + 1, ' ');
    }
    for (j, ch) in chars.into_iter().enumerate() {
        let s = style(j);
        if s != last {
            out.push_str(&format!("\x1b[0;{s}m"));
            last = s;
        }
        out.push(ch);
    }
    out.push_str("\x1b[0m");
    out
}

/// What `y` copies: what is marked, else the cursor's line; as text.
pub fn copied(lines: &[String], cursor: (usize, usize), mark: Option<((usize, usize), Mark)>) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let Some((anchor, _)) = mark else {
        return lines[cursor.0.min(lines.len() - 1)].clone();
    };
    let (s, e) = ordered(anchor, cursor);
    (s.0..=e.0.min(lines.len() - 1))
        .map(|i| {
            let chars: Vec<char> = lines[i].chars().collect();
            match marked_on(i, chars.len(), cursor, mark) {
                Some((f, t)) if !chars.is_empty() => {
                    chars[f.min(chars.len())..=t.min(chars.len() - 1)].iter().collect()
                }
                _ => String::new(),
            }
        })
        .collect::<Vec<String>>()
        .join("\n")
}

/// The start of the next word after column `c` (`w`), or the line's end.
fn next_word(line: &str, c: usize) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let mut j = c;
    while j < chars.len() && !chars[j].is_whitespace() {
        j += 1;
    }
    while j < chars.len() && chars[j].is_whitespace() {
        j += 1;
    }
    j.min(chars.len().saturating_sub(1))
}

/// The start of the word before column `c` (`b`).
fn word_before(line: &str, c: usize) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let mut j = c.min(chars.len());
    while j > 0 && chars[j - 1].is_whitespace() {
        j -= 1;
    }
    while j > 0 && !chars[j - 1].is_whitespace() {
        j -= 1;
    }
    j
}

impl Board {
    /// `[4]`'s lines from `body` for `room` rows, scrolled by `scroll` (from
    /// the bottom when `read_up`), with the cursor and the mark while it is
    /// focused; what it showed kept for the keys.
    pub(super) fn view_body(&self, body: Vec<String>, room: usize, read_up: bool, cols: usize) -> Vec<String> {
        let most = body.len().saturating_sub(room);
        self.scroll_most.set(most);
        let scroll = self.scroll.min(most);
        let from = if read_up { body.len().saturating_sub(scroll).saturating_sub(room) } else { scroll };
        let end = (from + room).min(body.len());
        let seen = Seen { lines: body.iter().map(|l| strip(l)).collect(), from, room, read_up, cols };
        let cursor = (self.focus == Panel::Main && !body.is_empty()).then(|| seen.cursor(self.reader.at));
        let shown = (from..end)
            .map(|i| match cursor {
                Some(c) => paint(&body[i], i, c, self.reader.mark),
                None => body[i].clone(),
            })
            .collect();
        *self.seen.borrow_mut() = seen;
        shown
    }

    /// A key for `[4]`'s cursor and marks; None: not one of them, for the
    /// board's other keys.
    pub(super) fn reader_key(&mut self, k: Key) -> Option<Action> {
        let seen = self.seen.borrow().clone();
        if seen.lines.is_empty() {
            return None;
        }
        let last = seen.lines.len() - 1;
        let (mut l, mut c) = seen.cursor(self.reader.at);
        // The last character drawn of a line (one wider than [4] is cut).
        let end_of = |l: usize| fitting(&seen.lines[l], seen.cols).min(width(&seen.lines[l])).saturating_sub(1);
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => l = (l + 1).min(last),
            KeyCode::Char('k') | KeyCode::Up => l = l.saturating_sub(1),
            KeyCode::Char('g') => l = 0,
            KeyCode::Char('G') => l = last,
            KeyCode::Char('h') | KeyCode::Left if c == 0 && self.reader.mark.is_none() => return None,
            KeyCode::Char('h') | KeyCode::Left => c = c.saturating_sub(1),
            KeyCode::Char('l') | KeyCode::Right => c = (c + 1).min(end_of(l)),
            KeyCode::Char('^') | KeyCode::Home => c = 0,
            KeyCode::Char('$') | KeyCode::End => c = end_of(l),
            KeyCode::Char('w') => c = next_word(&seen.lines[l], c),
            KeyCode::Char('b') => c = word_before(&seen.lines[l], c),
            KeyCode::Char(ch @ ('v' | 'V')) => {
                let how = if ch == 'v' { Mark::Chars } else { Mark::Lines };
                self.reader.mark = match self.reader.mark {
                    Some((_, was)) if was == how => None,
                    Some((anchor, _)) => Some((anchor, how)),
                    None => Some(((l, c), how)),
                };
            }
            KeyCode::Char('y') => {
                let text = copied(&seen.lines, (l, c), self.reader.mark);
                let said = format!("copied {}", crate::format::count(text.lines().count().max(1), "line"));
                self.reader.mark = None;
                self.reader.at = Some((l, c));
                return Some(Action::Copy { text, said });
            }
            KeyCode::Escape if self.reader.mark.is_some() => self.reader.mark = None,
            _ => return None,
        }
        self.reader.at = Some((l, c.min(end_of(l))));
        self.show_line(l, &seen);
        Some(Action::Redraw)
    }

    /// `[4]` scrolled so that line `l` shows.
    fn show_line(&mut self, l: usize, seen: &Seen) {
        let room = seen.room.max(1);
        let from = if l < seen.from {
            l
        } else if l >= seen.from + room {
            l + 1 - room
        } else {
            return;
        };
        let from = from.min(seen.lines.len().saturating_sub(room));
        self.scroll = if seen.read_up { seen.lines.len().saturating_sub(from + room) } else { from };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|s| s.to_string()).collect()
    }

    /// `y` copies the cursor's line, a run of characters across lines, or
    /// whole lines; either way round.
    #[test]
    fn what_is_marked_is_copied() {
        let l = lines(&["alpha beta", "gamma", "delta epsilon"]);
        assert_eq!(copied(&l, (1, 2), None), "gamma");
        assert_eq!(copied(&l, (0, 8), Some(((0, 6), Mark::Chars))), "bet");
        assert_eq!(copied(&l, (2, 4), Some(((0, 6), Mark::Chars))), "beta\ngamma\ndelta");
        assert_eq!(copied(&l, (0, 6), Some(((2, 4), Mark::Chars))), "beta\ngamma\ndelta", "backwards");
        assert_eq!(copied(&l, (1, 0), Some(((2, 3), Mark::Lines))), "gamma\ndelta epsilon");
        assert_eq!(copied(&lines(&["中文字"]), (0, 1), Some(((0, 0), Mark::Chars))), "中文", "by characters");
        assert_eq!(
            copied(&lines(&["a", "", "b"]), (2, 0), Some(((0, 0), Mark::Chars))),
            "a\n\nb",
            "an empty line in it"
        );
        assert_eq!(copied(&[], (0, 0), None), "");
    }

    /// A line with no cursor and no mark keeps its colours; the cursor's is
    /// bold with its cell reversed; what is marked is reversed.
    #[test]
    fn the_cursor_and_the_mark_are_drawn() {
        let coloured = "\x1b[32mok\x1b[0m";
        assert_eq!(paint(coloured, 3, (1, 0), None), coloured);
        assert_eq!(paint(coloured, 1, (1, 1), None), "\x1b[0;1mo\x1b[0;7mk\x1b[0m");
        assert_eq!(paint("abcd", 0, (0, 2), Some(((0, 1), Mark::Chars))), "\x1b[0;1ma\x1b[0;7mbc\x1b[0;1md\x1b[0m");
        assert_eq!(paint("xy", 1, (2, 0), Some(((0, 0), Mark::Lines))), "\x1b[0;7mxy\x1b[0m");
        assert_eq!(paint("", 0, (0, 0), None), "\x1b[0;7m \x1b[0m", "an empty line shows the cursor");
    }

    /// Words, and where an unplaced cursor stands: at the bottom of what is
    /// read from the bottom, at the top of the rest.
    #[test]
    fn words_and_where_the_cursor_starts() {
        assert_eq!(next_word("ab  cd ef", 0), 4);
        assert_eq!(next_word("ab", 0), 1, "the line's end");
        assert_eq!(word_before("ab  cd ef", 7), 4);
        assert_eq!(word_before("ab  cd", 4), 0);
        let seen = |read_up| Seen { lines: lines(&["1", "2", "3", "4", "5"]), from: 1, room: 3, read_up, cols: 80 };
        assert_eq!((fitting("abcdef", 4), fitting("中文字", 4), fitting("ab", 9)), (4, 2, 2), "what is drawn");
        assert_eq!(seen(true).cursor(None), (3, 0));
        assert_eq!(seen(false).cursor(None), (1, 0));
        assert_eq!(seen(false).cursor(Some((9, 4))), (4, 4), "kept inside the lines");
    }
}
