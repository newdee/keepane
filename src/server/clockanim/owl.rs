use super::*;

/// `owl`: how far each owl is in its blinking (one cycle a blink), the
/// fireflies have drifted, the stars twinkled.
#[derive(Clone, Debug, Default)]
pub(super) struct Perch {
    pub(super) blinks: f64,
    flies: f64,
    twinkle: f64,
}

/// An owl, four rows: its ears, its face, its body, its claws on the
/// branch (the branch's row). Its face looking ahead, to the left and to
/// the right; `O` its open eyes.
const EARS: &str = " ,_, ";
const AHEAD: &str = "(O,O)";
const LEFT: &str = "(,OO)";
const RIGHT: &str = "(OO,)";
const BODY: &str = "(   )";
pub(super) const OWL_W: i64 = 5;
/// The columns an owl takes on the branch, with the room beside it.
const OWL_ROOM: i64 = 8;
/// How long a blink lasts, seconds: longer than a frame (0.1 s), so each
/// blink is seen however quick they come.
const BLINK: f64 = 0.2;
/// How busy a pane must be for its owl to hoot (the others turn to it).
pub(super) const HOOTS_AT: f32 = 0.15;
/// How fast a message's pigeon flies, columns a second.
const PIGEON: f64 = 14.0;

/// Blinks a second: one in four seconds while the cores rest, one and a
/// quarter all busy.
fn blink_rate(load: &Load) -> f64 {
    0.25 + f64::from(share(load.cpu))
}

impl Anim {
    pub(super) fn step_owl(&mut self, dt: f64) {
        let load = &self.input.load;
        self.perch.blinks += dt * blink_rate(load);
        self.perch.flies += dt;
        self.perch.twinkle += dt * (0.5 + 3.0 * f64::from(load.net.map_or(0.0, |(rx, tx)| bytes_level(rx + tx))));
    }

    /// The owl whose pane prints the most, when one prints enough: it
    /// hoots, and the others turn their heads to it.
    pub(super) fn hooting(&self, owls: usize) -> Option<usize> {
        let (i, rate) = self.out_rates.iter().take(owls).enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        (out_level(*rate) > HOOTS_AT).then_some(i)
    }

    /// Whether owl `i` has its eyes shut now.
    pub(super) fn blinking(&self, i: usize) -> bool {
        let rate = blink_rate(&self.input.load);
        (self.perch.blinks + f64::from(unit(hash(self.seed, i as u64, 173)))).fract() < BLINK * rate
    }

    /// Night: an owl a pane of the clock's window on a branch, blinking
    /// (quicker the busier the cores); the owl whose pane prints the most
    /// hoots and the others turn to it. Fireflies drift about them, stars
    /// twinkle over (more with the network). A message is a pigeon flying
    /// over with its envelope.
    pub(super) fn draw_owl(&self, g: &mut Grid, band: Rect, pal: &Palette) {
        let load = &self.input.load;
        let (w, h) = (i64::from(band.w), i64::from(band.h));
        let gy = h - 1;
        let perch = &self.perch;
        // Stars, over the owls' heads where there are rows for them.
        let sky = gy - 4;
        if sky > 0 {
            let net = load.net.map_or(0.0, |(rx, tx)| bytes_level(rx + tx));
            let stars = ((w * sky) as f32 * (0.03 + 0.05 * net)).round() as u64;
            for i in 0..stars {
                let hs = hash(self.seed, i, 174);
                let v = noise(hs, perch.twinkle);
                if v < 0.4 {
                    continue;
                }
                let (x, y) = ((hs % w as u64) as i64, ((hs >> 20) % sky as u64) as i64);
                put(
                    g,
                    band,
                    x,
                    y,
                    if v > 0.75 { "*" } else { "·" },
                    pal.shade(WHITE, if v > 0.75 { 0.2 } else { 0.5 }),
                );
            }
        }
        // Fireflies, behind the owls.
        for i in 0..(w / 10).max(2) as u64 {
            if noise(hash(self.seed, i, 175), perch.flies * 1.5) < 0.3 {
                continue;
            }
            let x = noise(hash(self.seed, i, 176), perch.flies * 0.35) * w as f32;
            let y = noise(hash(self.seed, i, 177), perch.flies * 0.3) * gy.max(1) as f32;
            let colour = if i % 2 == 0 { BRIGHT_YELLOW } else { BRIGHT_GREEN };
            put(g, band, x as i64, y as i64, "·", Style { bold: true, ..pal.shade(colour, 0.0) });
        }
        // The branch.
        for x in 0..w {
            put(g, band, x, gy, "━", pal.shade(YELLOW, 0.1));
        }
        // An owl a pane, as many as the branch holds, each in a room of its own.
        let owls = self.out_rates.len().max(1).min((w / OWL_ROOM).max(1) as usize);
        let room = w / owls as i64;
        let hoot = self.hooting(owls);
        let body = pal.shade(WHITE, 0.0);
        let eye = Style { bold: true, ..pal.shade(BRIGHT_YELLOW, 0.0) };
        for i in 0..owls {
            let x = i as i64 * room + (room - OWL_W) / 2;
            let face = match hoot {
                Some(b) if b < i => LEFT,
                Some(b) if b > i => RIGHT,
                _ => AHEAD,
            };
            let shut = self.blinking(i);
            for (r, row) in [EARS, face, BODY].iter().enumerate() {
                for (dx, c) in row.chars().enumerate().filter(|(_, c)| *c != ' ') {
                    let mut buf = [0u8; 4];
                    let (text, style): (&str, Style) = match c {
                        'O' if shut => ("-", eye),
                        'O' => ("O", eye),
                        c => (c.encode_utf8(&mut buf), body),
                    };
                    put(g, band, x + dx as i64, gy - 3 + r as i64, text, style);
                }
            }
            // Its claws, on the branch.
            put(g, band, x + 1, gy, "\"", body);
            put(g, band, x + 3, gy, "\"", body);
            if hoot == Some(i) {
                put(g, band, x + OWL_W, gy - 3, "♪", Style { bold: true, ..pal.shade(MAGENTA, 0.0) });
            }
        }
        // A message: a pigeon flies over, its envelope beside it.
        for &(_, at) in &self.drops {
            let x = ((self.t - at) * PIGEON) as i64 - 4;
            if x > w {
                continue;
            }
            for (dx, c) in ["~", "v", "~"].iter().enumerate() {
                put(g, band, x + dx as i64, 0, c, pal.shade(BRIGHT_WHITE, 0.0));
            }
            put(g, band, x + 3, 0, ENVELOPE, Style { bold: true, ..pal.shade(BRIGHT_WHITE, 0.0) });
        }
    }
}
