//! The microphone, for speaking into a pane (docs/design/voice-terminal.md):
//! this machine's default input, recorded as 16 kHz mono (what the speech to
//! text takes) on a thread of its own, with how loud it is now for the
//! waveform. Windows and macOS through cpal (WASAPI, Core Audio); Linux
//! through `arecord` (ALSA's own recorder: the static build cannot link
//! ALSA's library). `KEEPANE_MIC_FILE` names a WAV recording to play
//! instead, in real time: what the tests speak with.

use anyhow::{Context, Result, bail};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The rate recorded at, as the speech to text takes it.
pub const RATE: u32 = 16_000;
/// How long a stop waits for the microphone's thread to let go of the
/// device. The thread looks at `stop` every 10 ms, so it is done by then,
/// unless the device hangs it (a driver): then it is left to end alone, and
/// the server, which stops recordings, is not held.
const LET_GO: Duration = Duration::from_millis(250);

/// What the recording thread and its owner share.
#[derive(Default)]
struct Shared {
    /// The sound so far, 16 kHz mono, -1..1.
    samples: Mutex<Vec<f32>>,
    /// The loudest since last asked (`level`), as an f32's bits: positive
    /// floats order as their bits do, so `fetch_max` keeps the loudest.
    peak: AtomicU32,
    /// The microphone is open and sound comes.
    open: AtomicBool,
    /// Why it could not be opened, or stopped by itself.
    failed: Mutex<Option<String>>,
    stop: AtomicBool,
}

impl Shared {
    fn fail(&self, why: String) {
        if let Ok(mut f) = self.failed.lock() {
            f.get_or_insert(why);
        }
    }
}

/// A recording under way. Dropped, it stops and its sound is gone.
pub struct Recording {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Recording {
    /// Starts recording on a thread of its own and returns at once: the
    /// microphone takes a moment to open (`open`), or cannot be (`failed`).
    pub fn start() -> Result<Recording> {
        let shared = Arc::new(Shared::default());
        let s = Arc::clone(&shared);
        let file = std::env::var_os("KEEPANE_MIC_FILE").filter(|f| !f.is_empty());
        let thread = std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || {
                let r = match file {
                    Some(f) => play_file(&s, std::path::Path::new(&f)),
                    None => record(&s),
                };
                if let Err(e) = r {
                    s.fail(format!("{e:#}"));
                }
            })
            .context("starting the microphone's thread")?;
        Ok(Recording { shared, thread: Some(thread) })
    }

    pub fn open(&self) -> bool {
        self.shared.open.load(Ordering::SeqCst)
    }

    pub fn failed(&self) -> Option<String> {
        self.shared.failed.lock().ok()?.clone()
    }

    /// How loud it was since last asked, 0 (silence) to 1 (shouting), on a
    /// scale of decibels as speech spans them.
    pub fn level(&self) -> f32 {
        loudness(f32::from_bits(self.shared.peak.swap(0, Ordering::SeqCst)))
    }

    /// Stops and gives the sound: 16 kHz mono 16-bit samples.
    pub fn stop(mut self) -> Vec<i16> {
        self.end();
        let samples = self.shared.samples.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
        samples.iter().map(|&x| (x.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).collect()
    }

    fn end(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let until = Instant::now() + LET_GO;
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            if t.is_finished() {
                let _ = t.join();
            }
        }
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        self.end();
    }
}

/// A peak amplitude as 0..1: -55 dB (a quiet room) is 0, -10 dB is 1.
fn loudness(peak: f32) -> f32 {
    if peak <= 0.0 {
        return 0.0;
    }
    ((20.0 * peak.log10() + 55.0) / 45.0).clamp(0.0, 1.0)
}

/// Sound at any rate and any number of channels to 16 kHz mono: the
/// channels averaged, each output sample the average of the input frames it
/// covers (enough of a low-pass for speech).
/// Counted in whole numbers (each input frame adds `RATE`, each output
/// sample takes `rate`), so no rounding drifts over a long recording.
struct Down {
    channels: usize,
    rate: u32,
    t: u32,
    sum: f32,
    n: u32,
}

impl Down {
    fn new(rate: u32, channels: u16) -> Down {
        Down { channels: usize::from(channels.max(1)), rate: rate.max(1), t: 0, sum: 0.0, n: 0 }
    }

    /// `frames`, interleaved, onto `out`; the loudest of them.
    fn feed(&mut self, frames: &[f32], out: &mut Vec<f32>) -> f32 {
        let mut peak = 0f32;
        for frame in frames.chunks(self.channels) {
            let x = frame.iter().sum::<f32>() / frame.len() as f32;
            peak = peak.max(x.abs());
            self.sum += x;
            self.n += 1;
            self.t += RATE;
            if self.t >= self.rate {
                let x = self.sum / self.n as f32;
                while self.t >= self.rate {
                    out.push(x);
                    self.t -= self.rate;
                }
                self.sum = 0.0;
                self.n = 0;
            }
        }
        peak
    }
}

/// `frames` (interleaved, at the device's rate) into the recording.
fn take(s: &Shared, down: &mut Down, frames: &[f32]) {
    if let Ok(mut out) = s.samples.lock() {
        let peak = down.feed(frames, &mut out);
        s.peak.fetch_max(peak.to_bits(), Ordering::SeqCst);
    }
    s.open.store(true, Ordering::SeqCst);
}

#[cfg(any(windows, target_os = "macos"))]
fn record(s: &Arc<Shared>) -> Result<()> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_input_device().context("this computer has no microphone")?;
    let config = device.default_input_config().context("the microphone")?;
    let (rate, channels) = (config.sample_rate(), config.channels());
    let fail = {
        let s = Arc::clone(s);
        move |e: cpal::Error| s.fail(format!("the microphone: {e}"))
    };
    macro_rules! stream {
        ($t:ty) => {{
            let s = Arc::clone(s);
            let mut down = Down::new(rate, channels);
            let mut buf: Vec<f32> = Vec::new();
            device.build_input_stream::<$t, _, _>(
                config.config(),
                move |data: &[$t], _: &cpal::InputCallbackInfo| {
                    buf.clear();
                    buf.extend(data.iter().map(|&x| <f32 as cpal::FromSample<$t>>::from_sample_(x)));
                    take(&s, &mut down, &buf);
                },
                fail,
                None,
            )
        }};
    }
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => stream!(f32),
        cpal::SampleFormat::I16 => stream!(i16),
        cpal::SampleFormat::U16 => stream!(u16),
        cpal::SampleFormat::I32 => stream!(i32),
        cpal::SampleFormat::F64 => stream!(f64),
        cpal::SampleFormat::U8 => stream!(u8),
        cpal::SampleFormat::I8 => stream!(i8),
        f => bail!("the microphone gives {f:?} samples, which are not read here"),
    }
    .context("opening the microphone")?;
    stream.play().context("starting the microphone")?;
    while !s.stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    drop(stream);
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn record(s: &Arc<Shared>) -> Result<()> {
    use std::io::Read;
    let mut child = std::process::Command::new("arecord")
        .args(["-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("recording needs arecord (ALSA's alsa-utils)")?;
    let mut out = child.stdout.take().context("arecord gave no output")?;
    // Read on a thread of its own: a read blocks until sound comes, and the
    // stop is looked at here.
    let reader = {
        let s = Arc::clone(s);
        std::thread::spawn(move || {
            let mut down = Down::new(RATE, 1);
            let mut bytes = [0u8; 640];
            let mut frames = Vec::with_capacity(320);
            while let Ok(n) = out.read(&mut bytes) {
                if n == 0 {
                    break;
                }
                frames.clear();
                frames.extend(bytes[..n & !1].chunks(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0));
                take(&s, &mut down, &frames);
            }
        })
    };
    while !s.stop.load(Ordering::SeqCst) {
        if let Ok(Some(status)) = child.try_wait() {
            // Why, in its words (it says little, so the pipe never fills).
            let mut why = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut why);
            }
            bail!("arecord ended ({status}): {}", why.trim());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = reader.join();
    Ok(())
}

/// A WAV recording (16-bit PCM) played as if spoken now, then silence until
/// stopped: as much sound as the time since it began, by the clock (a sleep
/// can take longer than asked, macOS's often does, and a count of them
/// would fall behind).
fn play_file(s: &Arc<Shared>, path: &std::path::Path) -> Result<()> {
    let wav = std::fs::read(path).with_context(|| path.display().to_string())?;
    let (rate, channels, data) = pcm_of(&wav).with_context(|| format!("{}: not a 16-bit PCM WAV", path.display()))?;
    let channels_n = usize::from(channels.max(1));
    let mut down = Down::new(rate, channels);
    let samples: Vec<f32> = data.chunks(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect();
    // Past the end, silence, a piece at a time (whole frames).
    let silence = vec![0f32; 1024 * channels_n];
    let began = std::time::Instant::now();
    let mut fed = 0;
    while !s.stop.load(Ordering::SeqCst) {
        let due = (began.elapsed().as_secs_f64() * f64::from(rate)) as usize * channels_n;
        while fed < due {
            let piece = if fed < samples.len() {
                &samples[fed..due.min(samples.len())]
            } else {
                &silence[..(due - fed).min(silence.len())]
            };
            take(s, &mut down, piece);
            fed += piece.len();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// A WAV's rate, channels and 16-bit sound.
fn pcm_of(wav: &[u8]) -> Option<(u32, u16, &[u8])> {
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let (mut at, mut fmt) = (12usize, None);
    while at + 8 <= wav.len() {
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().ok()?) as usize;
        let body = at + 8;
        match &wav[at..at + 4] {
            b"fmt " if body + 16 <= wav.len() => {
                let u16_at = |i: usize| u16::from_le_bytes([wav[body + i], wav[body + i + 1]]);
                let rate = u32::from_le_bytes(wav[body + 4..body + 8].try_into().ok()?);
                (u16_at(0) == 1 && u16_at(14) == 16).then_some(())?;
                fmt = Some((rate, u16_at(2)));
            }
            b"data" => {
                let (rate, channels) = fmt?;
                return Some((rate, channels, &wav[body..(body + size).min(wav.len()) & !1]));
            }
            _ => {}
        }
        at = body + size + (size & 1);
    }
    None
}

/// 16 kHz mono 16-bit samples as a WAV, as the speech to text takes it.
pub fn wav_of(samples: &[i16]) -> Vec<u8> {
    let data = samples.len() * 2;
    let mut w = Vec::with_capacity(44 + data);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&((36 + data) as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data as u32).to_le_bytes());
    for s in samples {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any rate and channels come out 16 kHz mono: 48 kHz stereo is a
    /// third as many samples, the channels averaged; 16 kHz mono as is;
    /// 8 kHz twice as many.
    #[test]
    fn sound_comes_out_16_khz_mono() {
        let mut out = Vec::new();
        let stereo: Vec<f32> = (0..4800).flat_map(|_| [0.5f32, 0.1]).collect();
        let peak = Down::new(48_000, 2).feed(&stereo, &mut out);
        assert_eq!(out.len(), 1600);
        assert!(out.iter().all(|x| (x - 0.3).abs() < 1e-5), "the channels averaged");
        assert!((peak - 0.3).abs() < 1e-5);
        let mut out = Vec::new();
        Down::new(16_000, 1).feed(&[0.25; 160], &mut out);
        assert_eq!(out, vec![0.25; 160]);
        let mut out = Vec::new();
        Down::new(8_000, 1).feed(&[0.5; 80], &mut out);
        assert_eq!(out.len(), 160);
        // 44.1 kHz in pieces: as many as in one go (nothing lost between).
        let (mut a, mut b) = (Vec::new(), Vec::new());
        let mut d = Down::new(44_100, 1);
        for _ in 0..10 {
            d.feed(&[0.1; 441], &mut a);
        }
        Down::new(44_100, 1).feed(&[0.1; 4410], &mut b);
        assert_eq!(a.len(), b.len());
        assert_eq!(b.len(), 1600);
    }

    #[test]
    fn loudness_spans_speech() {
        assert_eq!(loudness(0.0), 0.0);
        assert_eq!(loudness(0.001), 0.0, "-60 dB: a quiet room");
        assert!((loudness(10f32.powf(-32.5 / 20.0)) - 0.5).abs() < 1e-3, "-32.5 dB: half");
        assert_eq!(loudness(0.5), 1.0);
    }

    /// This machine's own microphone opens and gives sound (run by hand:
    /// `cargo test --lib mic -- --ignored`; CI machines have none).
    #[test]
    #[ignore]
    fn the_real_microphone_records() {
        let r = Recording::start().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        let (open, failed, level) = (r.open(), r.failed(), r.level());
        let n = r.stop().len();
        println!("open {open} failed {failed:?} level {level:.2} samples {n}");
        assert!(open && failed.is_none() && n > 8_000, "open {open} failed {failed:?} samples {n}");
    }

    /// A recording made here reads back as one: its rate, channel and sound.
    #[test]
    fn a_wav_made_reads_back() {
        let wav = wav_of(&[0, 1000, -1000, i16::MAX]);
        let (rate, channels, data) = pcm_of(&wav).unwrap();
        assert_eq!((rate, channels, data.len()), (16_000, 1, 8));
        assert_eq!(crate::asr::check_wav(&wav), Ok(()));
        assert_eq!(pcm_of(b"RIFF....WAVE"), None, "no format, no sound");
    }

    /// Played from a file, it opens, says how loud, and gives back about
    /// as much sound as the time it ran.
    /// A microphone whose thread does not let go (a hung driver) holds a
    /// stop no longer than `LET_GO`: the server goes on.
    #[test]
    fn a_hung_microphone_does_not_hold_the_stop() {
        let shared = Arc::new(Shared::default());
        let s = Arc::clone(&shared);
        shared.samples.lock().unwrap().extend([0.5f32; 160]);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            drop(s);
        });
        let rec = Recording { shared, thread: Some(thread) };
        let began = Instant::now();
        let samples = rec.stop();
        let took = began.elapsed();
        assert!(took >= LET_GO && took < Duration::from_secs(1), "{took:?}");
        assert_eq!(samples.len(), 160, "what was recorded is kept");
        // One that ends at once is waited for, and no longer.
        let rec = Recording { shared: Arc::new(Shared::default()), thread: Some(std::thread::spawn(|| {})) };
        let began = Instant::now();
        drop(rec);
        assert!(began.elapsed() < LET_GO, "{:?}", began.elapsed());
    }
    #[test]
    fn a_file_plays_as_a_microphone() {
        let dir = std::env::temp_dir().join(format!("keepane-mic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.wav");
        let tone: Vec<i16> = (0..16_000).map(|i| ((i as f32 / 16.0).sin() * 16_000.0) as i16).collect();
        std::fs::write(&path, wav_of(&tone)).unwrap();
        let shared = Arc::new(Shared::default());
        let s = Arc::clone(&shared);
        let p = path.clone();
        let t = std::thread::spawn(move || play_file(&s, &p));
        std::thread::sleep(Duration::from_millis(300));
        assert!(shared.open.load(Ordering::SeqCst));
        assert!(loudness(f32::from_bits(shared.peak.load(Ordering::SeqCst))) > 0.8, "a loud tone");
        shared.stop.store(true, Ordering::SeqCst);
        t.join().unwrap().unwrap();
        let n = shared.samples.lock().unwrap().len();
        assert!((3_200..=8_000).contains(&n), "about 0.3 s: {n}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
