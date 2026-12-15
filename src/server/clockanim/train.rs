use super::*;

/// `train`: how far the train has gone, columns; how many puffs of smoke
/// it has made.
#[derive(Clone, Debug, Default)]
pub(super) struct Line {
    pub(super) gone: f64,
    pub(super) puffs: f64,
}

/// The engine, facing right: its cab and chimney, its boiler, its wheels.
const ENGINE: [&str; 3] = ["▗▄▖  ▐▌ ", "▐█▌████▙", " o o  o "];
/// A carriage: its roof, its side with two windows (`W`) and the coupling
/// to the one in front, its wheels.
const CARRIAGE: [&str; 3] = ["▗▄▄▄▄▄▖ ", "▐WW WW▌─", " o   o  "];
pub(super) const CAR_W: i64 = 8;
/// Where the chimney is in the engine.
const CHIMNEY: i64 = 5;
/// How busy a pane must be for its carriage's windows to light.
pub(super) const LIT_AT: f32 = 0.15;
/// How long a puff of smoke lasts, in puffs made after it.
const PUFF_LIFE: f64 = 4.0;
/// How long the signal shows a message, seconds.
const SIGNAL: f64 = 4.0;

/// Columns a second: 4 with a quiet network, 20 with a busy one.
pub(super) fn train_speed(load: &Load) -> f64 {
    4.0 + 16.0 * f64::from(load.net.map_or(0.0, |(rx, tx)| bytes_level(rx + tx)))
}

impl Anim {
    pub(super) fn step_train(&mut self, dt: f64) {
        let load = &self.input.load;
        self.line.gone += dt * train_speed(load);
        self.line.puffs += dt * (1.5 + 5.0 * f64::from(share(load.cpu)));
    }

    /// How many carriages: one a pane of the clock's window, as many as
    /// the band holds behind the engine.
    pub(super) fn carriages(&self, w: i64) -> usize {
        self.out_rates.len().max(1).min(((w - CAR_W) / CAR_W).max(0) as usize)
    }

    /// A train running along its rails (faster the busier the network), a
    /// carriage a pane of the clock's window, its windows lit while its
    /// pane prints; smoke from the engine (more the busier the cores). A
    /// message raises a signal by the track with its envelope.
    pub(super) fn draw_train(&self, g: &mut Grid, band: Rect, pal: &Palette) {
        let (w, h) = (i64::from(band.w), i64::from(band.h));
        let gy = h - 1;
        let line = &self.line;
        for x in 0..w {
            put(g, band, x, gy, "═", pal.shade(WHITE, 0.4));
        }
        let cars = self.carriages(w);
        let long = CAR_W * (cars as i64 + 1);
        // Its left end: in from the left, out at the right, round again.
        let x0 = (line.gone.rem_euclid((w + long) as f64)) as i64 - long;
        let engine_x = x0 + CAR_W * cars as i64;
        // Smoke, behind the train: each puff rising and left behind.
        let made = line.puffs.floor() as i64;
        for k in (made - PUFF_LIFE as i64)..=made {
            let age = line.puffs - k as f64;
            if !(0.0..PUFF_LIFE).contains(&age) {
                continue;
            }
            let x = engine_x + CHIMNEY - (age * 2.5) as i64;
            let y = gy - 4 - (age * 0.8) as i64;
            let glyph = if age < 1.2 {
                "o"
            } else if age < 2.6 {
                "°"
            } else {
                "·"
            };
            put(g, band, x, y, glyph, pal.shade(WHITE, (age / PUFF_LIFE) as f32 * 0.7));
        }
        // The carriages, the first pane's behind the engine.
        let wheels = pal.shade(WHITE, 0.2);
        for j in 0..cars {
            let x = x0 + CAR_W * j as i64;
            let pane = cars - 1 - j;
            let lit = self.out_rates.get(pane).is_some_and(|r| out_level(*r) > LIT_AT);
            for (r, row) in CARRIAGE.iter().enumerate() {
                for (dx, c) in row.chars().enumerate().filter(|(_, c)| *c != ' ') {
                    let mut buf = [0u8; 4];
                    let (text, style): (&str, Style) = match c {
                        'W' if lit => ("█", Style { bold: true, ..pal.shade(BRIGHT_YELLOW, 0.0) }),
                        'W' => ("█", pal.shade(BLUE, 0.6)),
                        'o' => ("o", wheels),
                        c => (c.encode_utf8(&mut buf), pal.shade(BLUE, 0.0)),
                    };
                    put(g, band, x + dx as i64, gy - 3 + r as i64, text, style);
                }
            }
        }
        for (r, row) in ENGINE.iter().enumerate() {
            for (dx, c) in row.chars().enumerate().filter(|(_, c)| *c != ' ') {
                let style = if c == 'o' { wheels } else { pal.shade(RED, 0.0) };
                put(g, band, engine_x + dx as i64, gy - 3 + r as i64, c.encode_utf8(&mut [0; 4]), style);
            }
        }
        // A message: the signal by the track, its flag up and its envelope.
        if self.drops.iter().any(|&(_, at)| self.t - at < SIGNAL) {
            let x = w - 4;
            put(g, band, x, gy - 1, "│", pal.shade(WHITE, 0.0));
            put(g, band, x, gy - 2, "│", pal.shade(WHITE, 0.0));
            put(g, band, x + 1, gy - 2, "▀", Style { bold: true, ..pal.shade(RED, 0.0) });
            put(g, band, x + 2, gy - 2, ENVELOPE, Style { bold: true, ..pal.shade(BRIGHT_WHITE, 0.0) });
        }
    }
}
