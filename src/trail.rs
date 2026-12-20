//! The picked line's trail: when the pick moves in a list (keepane's own,
//! `choose-tree` and the menus, and the dashboard's panels), the line it
//! left keeps its highlight a moment, drawn back from its right end, so the
//! eye sees where it came from (`animation`, `animation-time`). The new
//! line is picked at once: the trail never holds a key back.
//!
//! Drawn back, not faded: a list's ground is mostly the terminal's own
//! (`Color::Default`), whose colour keepane does not know, so no colour
//! between the highlight and the ground can be worked out.
//!
//! Both the server and the dashboard find the runs of the highlight in
//! what they drew, and keep the last frame's. A run of the last frame is
//! left behind when no run of the new one is on its row over the same
//! columns, and the same line is still there (not a list scrolled, a page
//! turned, a filter typed).

use std::time::{Duration, Instant};

/// Part of a row in the highlight: row `y`, from column `x`, `w` columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub y: u16,
    pub x: u16,
    pub w: u16,
}

impl Run {
    fn over(&self, other: &Run) -> bool {
        self.y == other.y && self.x < other.x + other.w && other.x < self.x + self.w
    }
}

/// Runs this short are not a picked line (a cursor, a badge).
pub const SHORTEST: u16 = 3;

/// What a line reads as, to tell whether it is still the same: its text
/// without the blanks and the bar's mark (`▌`) at either end.
fn core(s: &str) -> &str {
    s.trim_matches(|c: char| c == ' ' || c == '▌')
}

/// The runs of `old` (the last frame's, each with what it drew) that the
/// pick left: no run of `new` over them, and `now` (the text the new frame
/// has there) reads as `then` (what the run had).
pub fn left_behind<T: Clone>(
    old: &[(Run, T)],
    new: &[Run],
    now: impl Fn(Run) -> String,
    then: impl Fn(&T) -> String,
) -> Vec<(Run, T)> {
    old.iter()
        .filter(|(r, _)| !new.iter().any(|n| n.over(r)))
        .filter(|(r, t)| {
            let was = then(t);
            !core(&was).is_empty() && core(&now(*r)) == core(&was)
        })
        .cloned()
        .collect()
}

/// A trail being drawn: the runs left behind and when.
#[derive(Clone, Debug)]
pub struct Fade<T> {
    pub start: Instant,
    pub runs: Vec<(Run, T)>,
}

impl<T> Fade<T> {
    /// None when nothing was left behind.
    pub fn new(runs: Vec<(Run, T)>, start: Instant) -> Option<Fade<T>> {
        (!runs.is_empty()).then_some(Fade { start, runs })
    }

    /// How far it is at `now`, 0 to 1, of `ms` in all; None once it is over
    /// (or `ms` is 0: no trail).
    pub fn at(&self, now: Instant, ms: u64) -> Option<f32> {
        if ms == 0 {
            return None;
        }
        let t = now.saturating_duration_since(self.start).as_secs_f32() / Duration::from_millis(ms).as_secs_f32();
        (t < 1.0).then_some(t)
    }
}

/// How many of a run's `w` columns still show at `t` (0 to 1): all at
/// first, drawn back from the right, none at the end.
pub fn kept(w: u16, t: f32) -> u16 {
    let left = (1.0 - t.clamp(0.0, 1.0)) * f32::from(w);
    (left.ceil() as u16).min(w)
}

/// The runs of `picked` cells in rows `rows` of columns `cols`, each at
/// least `SHORTEST` long.
pub fn runs(rows: std::ops::Range<u16>, cols: std::ops::Range<u16>, picked: impl Fn(u16, u16) -> bool) -> Vec<Run> {
    let mut out = Vec::new();
    for y in rows {
        let mut start = None;
        for x in cols.clone().chain(std::iter::once(cols.end)) {
            let on = x < cols.end && picked(x, y);
            match (on, start) {
                (true, None) => start = Some(x),
                (false, Some(s)) => {
                    if x - s >= SHORTEST {
                        out.push(Run { y, x: s, w: x - s });
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(y: u16, x: u16, w: u16) -> Run {
        Run { y, x, w }
    }

    /// A trail is drawn back from the right over its time: whole at the
    /// start, nothing at the end, never more than the run.
    #[test]
    fn a_trail_is_drawn_back_from_the_right() {
        assert_eq!(kept(20, 0.0), 20);
        assert_eq!(kept(20, 0.5), 10);
        assert_eq!(kept(20, 0.96), 1);
        assert_eq!(kept(20, 1.0), 0);
        assert_eq!(kept(20, -1.0), 20);
        assert_eq!(kept(0, 0.3), 0);
        let f = Fade::new(vec![(run(1, 0, 5), ())], Instant::now()).unwrap();
        assert_eq!(f.at(f.start, 160), Some(0.0));
        assert!((f.at(f.start + Duration::from_millis(80), 160).unwrap() - 0.5).abs() < 1e-3);
        assert_eq!(f.at(f.start + Duration::from_millis(160), 160), None, "over");
        assert_eq!(f.at(f.start, 0), None, "animation-time 0: no trail");
        assert!(Fade::<()>::new(Vec::new(), Instant::now()).is_none(), "nothing left: no fade");
    }

    /// Left behind: a run on a row the new frame does not pick, where the
    /// same line still reads. Not: a run the pick is still over, a line
    /// scrolled away under it, a run of nothing but blanks.
    #[test]
    fn what_the_pick_left_is_the_same_line_on_a_row_no_longer_picked() {
        let old = vec![(run(2, 0, 10), " ▌ alpha".to_string())];
        let text = |s: &'static str| move |_: Run| s.to_string();
        let then = |t: &String| t.clone();
        assert_eq!(left_behind(&old, &[run(3, 0, 10)], text("   alpha  "), then).len(), 1, "moved down a line");
        assert!(left_behind(&old, &[run(2, 4, 3)], text("   alpha  "), then).is_empty(), "still picked there");
        assert_eq!(left_behind(&old, &[run(2, 11, 4)], text("   alpha  "), then).len(), 1, "beside it, same row");
        assert!(left_behind(&old, &[run(3, 0, 10)], text("   beta   "), then).is_empty(), "scrolled: another line");
        let blank = vec![(run(2, 0, 10), "   ▌   ".to_string())];
        assert!(left_behind(&blank, &[], text("          "), then).is_empty(), "nothing to tell it by");
    }

    /// Runs are the picked cells side by side, row by row; shorter than
    /// `SHORTEST` (a cursor) they are not runs.
    #[test]
    fn runs_are_the_picked_cells_side_by_side() {
        let picked = |x: u16, y: u16| (y == 1 && (2..9).contains(&x)) || (y == 2 && x == 4) || (y == 3 && x >= 6);
        assert_eq!(runs(0..4, 0..10, picked), vec![run(1, 2, 7), run(3, 6, 4)]);
        assert!(runs(0..4, 3..3, picked).is_empty(), "no columns");
    }
}
