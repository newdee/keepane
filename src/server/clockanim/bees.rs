use super::*;

/// `bees`: how open each pane's flower is (0 a bud, 1 in bloom), how far
/// the bees have flown, legs of their flight.
#[derive(Clone, Debug, Default)]
pub(super) struct Meadow {
    pub(super) bloom: Vec<f32>,
    pub(super) flown: f64,
}

/// A bee: its wings and its body.
const BEE: [&str; 3] = ["ʚ", "●", "ɞ"];
/// How busy a pane must be for its flower to open.
pub(super) const OPENS_AT: f32 = 0.1;
/// Legs a second each bee flies, the cores resting and all busy.
const LEGS_IDLE: f64 = 0.6;
const LEGS_BUSY: f64 = 1.6;
/// The jar's columns at the right, with the room before it.
const JAR_ROOM: i64 = 5;
/// The jar's rows at most.
pub(super) const JAR_H: i64 = 5;
/// How fast a message's bee flies to the jar, columns a second.
const CARRIER: f64 = 10.0;

/// How many bees: two while the cores rest, up to six all busy.
pub(super) fn bees(load: &Load) -> usize {
    2 + (4.0 * share(load.cpu)).round() as usize
}

impl Anim {
    pub(super) fn step_bees(&mut self, dt: f64) {
        let load = &self.input.load;
        let m = &mut self.meadow;
        let n = self.out_rates.len().max(1);
        if m.bloom.len() != n {
            m.bloom = vec![0.0; n];
        }
        let ease = (1.0 - (-dt / 0.8).exp()) as f32;
        for (i, b) in m.bloom.iter_mut().enumerate() {
            let open = self.out_rates.get(i).is_some_and(|r| out_level(*r) > OPENS_AT);
            *b += (if open { 1.0 } else { 0.0 } - *b) * ease;
        }
        m.flown += dt * (LEGS_IDLE + (LEGS_BUSY - LEGS_IDLE) * f64::from(share(load.cpu)));
    }

    /// Where the flowers stand in a meadow `w` wide: their columns, as many
    /// as there are panes and room for.
    pub(super) fn flowers(&self, w: i64) -> Vec<i64> {
        let meadow = w - JAR_ROOM;
        let n = self.meadow.bloom.len().max(1).min((meadow / 6).max(1) as usize) as i64;
        let room = meadow / n;
        (0..n).map(|i| i * room + room / 2).collect()
    }

    /// The row of flower `i`'s head above ground row `gy`.
    fn head_row(i: usize, gy: i64) -> i64 {
        (gy - 2 - (i % 2) as i64).max(0)
    }

    /// Where bee `b` makes for at the end of leg `k`: over an open flower,
    /// else somewhere in the air.
    fn bee_target(&self, b: u64, k: i64, flowers: &[i64], w: i64, gy: i64) -> (f64, f64) {
        let hs = hash(self.seed, b, k as u64 ^ 0x178);
        let open: Vec<usize> =
            (0..flowers.len()).filter(|&i| self.meadow.bloom.get(i).is_some_and(|b| *b > 0.5)).collect();
        if !open.is_empty() && hs & 1 == 0 {
            let i = open[(hs >> 8) as usize % open.len()];
            return (flowers[i] as f64, (Self::head_row(i, gy) - 1).max(0) as f64);
        }
        let x = f64::from(unit(hs)) * (w - JAR_ROOM).max(1) as f64;
        let y = f64::from(unit(hash(hs, 1, 0))) * gy.max(1) as f64;
        (x, y)
    }

    /// A meadow: a flower a pane of the clock's window, opening while its
    /// pane prints; bees flying from flower to flower (more of them, and
    /// quicker, the busier the cores); a jar of honey at the right, as full
    /// as the memory is. A message is a bee carrying its envelope to the jar.
    pub(super) fn draw_bees(&self, g: &mut Grid, band: Rect, pal: &Palette) {
        let load = &self.input.load;
        let (w, h) = (i64::from(band.w), i64::from(band.h));
        let gy = h - 1;
        // The grass.
        for x in 0..w {
            put(
                g,
                band,
                x,
                gy,
                if hash(self.seed, x as u64, 179).is_multiple_of(3) { "▂" } else { "▁" },
                pal.shade(GREEN, 0.2),
            );
        }
        // The jar, full to the memory used.
        let jx = w - JAR_ROOM + 1;
        let jar = (gy - 1).clamp(1, JAR_H);
        let full = (share(load.memory.unwrap_or(0.0)) * jar as f32).round() as i64;
        for r in 0..jar {
            let y = gy - 1 - r;
            put(g, band, jx, y, "[", pal.shade(WHITE, 0.3));
            put(g, band, jx + 2, y, "]", pal.shade(WHITE, 0.3));
            if r < full {
                put(g, band, jx + 1, y, "█", pal.shade(YELLOW, 0.0));
            }
        }
        // The flowers: a stem, and a bud, or a flower in bloom.
        let flowers = self.flowers(w);
        for (i, &x) in flowers.iter().enumerate() {
            let top = Self::head_row(i, gy);
            for y in top + 1..gy {
                put(g, band, x, y, "│", pal.shade(GREEN, 0.0));
            }
            let b = self.meadow.bloom.get(i).copied().unwrap_or(0.0);
            let (head, colour) = match b {
                b if b > 0.66 => ("@", FISH_COLOURS[i % FISH_COLOURS.len()]),
                b if b > 0.33 => ("*", FISH_COLOURS[i % FISH_COLOURS.len()]),
                _ => ("o", GREEN),
            };
            put(g, band, x, top, head, Style { bold: b > 0.66, ..pal.shade(colour, 0.0) });
        }
        // The bees, each flying its legs from one place to the next.
        for b in 0..bees(load) as u64 {
            let along = self.meadow.flown + f64::from(unit(hash(self.seed, b, 180))) * 3.0;
            let (k, f) = (along.floor() as i64, along.fract());
            let (from, to) = (self.bee_target(b, k, &flowers, w, gy), self.bee_target(b, k + 1, &flowers, w, gy));
            let s = f * f * (3.0 - 2.0 * f);
            let x = from.0 + (to.0 - from.0) * s;
            let y = from.1 + (to.1 - from.1) * s;
            self.bee(g, band, pal, x.round() as i64, y.round() as i64);
        }
        // A message: a bee brings its envelope to the jar.
        for &(_, at) in &self.drops {
            let x = ((self.t - at) * CARRIER) as i64 - 3;
            if x + 3 >= jx {
                continue;
            }
            self.bee(g, band, pal, x + 1, 0);
            put(g, band, x + 3, 0, ENVELOPE, Style { bold: true, ..pal.shade(BRIGHT_WHITE, 0.0) });
        }
    }

    /// A bee, its body at `x`, `y`.
    fn bee(&self, g: &mut Grid, band: Rect, pal: &Palette, x: i64, y: i64) {
        put(g, band, x - 1, y, BEE[0], pal.shade(WHITE, 0.3));
        put(g, band, x, y, BEE[1], Style { bold: true, ..pal.shade(BRIGHT_YELLOW, 0.0) });
        put(g, band, x + 1, y, BEE[2], pal.shade(WHITE, 0.3));
    }
}
