//! What the date brings to `clock-mode-animation random`: fireworks on New
//! Year's Day and on the Spring Festival, snow over whatever it picked in
//! December. A kind set by name is left as it is.

use super::*;
use chrono::{Datelike, NaiveDate};

/// The first day of the Chinese New Year (the Spring Festival), 2026 to
/// 2034, as published tables give it; a later year has none here (New
/// Year's Day still has its fireworks).
const SPRING_FESTIVALS: [(i32, u32, u32); 9] = [
    (2026, 2, 17),
    (2027, 2, 6),
    (2028, 1, 26),
    (2029, 2, 13),
    (2030, 2, 3),
    (2031, 1, 23),
    (2032, 2, 11),
    (2033, 1, 31),
    (2034, 2, 19),
];

/// A day of fireworks: New Year's Day, or the Spring Festival.
pub fn festive(day: NaiveDate) -> bool {
    (day.month(), day.day()) == (1, 1) || SPRING_FESTIVALS.contains(&(day.year(), day.month(), day.day()))
}

/// A month of snow: December.
pub fn snowy(day: NaiveDate) -> bool {
    day.month() == 12
}

/// How fast the flakes fall, rows a second, and how many a cell of the
/// band has.
const FALL: f64 = 1.2;
const FLAKES: f32 = 0.025;

impl Anim {
    /// Snow falling over the band, in the cells the animation left empty:
    /// it never hides what the animation drew.
    pub(super) fn draw_snow(&self, g: &mut Grid, band: Rect, pal: &Palette) {
        let (w, h) = (i64::from(band.w), i64::from(band.h));
        let flakes = ((w * h) as f32 * FLAKES).round().max(1.0) as u64;
        for i in 0..flakes {
            let hs = hash(self.seed, i, 181);
            let speed = FALL * (0.6 + f64::from(unit(hash(hs, 2, 0))));
            let y = (f64::from(unit(hash(hs, 1, 0))) * h as f64 + self.t * speed).rem_euclid(h as f64) as i64;
            let x = (hs % w as u64) as i64 + (noise(hs, self.t * 0.4) * 3.0) as i64 - 1;
            let (gx, gy) = (u32::from(band.x) + x.max(0) as u32, u32::from(band.y) + y.max(0) as u32);
            let inside = (0..w).contains(&x) && gx < u32::from(g.cols) && gy < u32::from(g.rows);
            if inside && g.get(gx as u16, gy as u16).text() == " " {
                put(g, band, x, y, if hs & 1 == 0 { "*" } else { "·" }, pal.shade(BRIGHT_WHITE, 0.35));
            }
        }
    }
}
