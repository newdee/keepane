//! Speech to text for the web page's microphone (docs/design/voice-https.md
//! §5): CrispASR's server running Cohere Transcribe 2 Nano (Q8_0), both
//! installed by `keepane web voice` under keepane's data folder (or named
//! by `web-asr-bin` and `web-asr-model`). The server starts it when the
//! first recording comes, on this machine's loopback only, and stops it
//! after ten idle minutes or when keepane itself ends.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The CrispASR release the assets below are from (MIT).
pub const VERSION: &str = "v0.8.57";
const RELEASES: &str = "https://github.com/CrispStrobe/CrispASR/releases/download";

/// One platform's build: its file, its SHA-256, the folder it unpacks to.
struct Asset {
    file: &'static str,
    sha256: &'static str,
    dir: &'static str,
}

/// This platform's build, if CrispASR makes one.
fn asset() -> Option<&'static Asset> {
    const WIN_X64: Asset = Asset {
        file: "crispasr-windows-x86_64-cpu.zip",
        sha256: "08beddf6eb2fed9e4c099211945e0ddb591c16b8825edee46b664a2b2d04807e",
        dir: "crispasr-windows-x86_64-cpu",
    };
    const MAC_ARM: Asset = Asset {
        file: "crispasr-macos-arm64.tar.gz",
        sha256: "b66466005a270ed7b1a2cb43c98e8815d6de74fbe0e9f4b735dc7a102494e02a",
        dir: "crispasr-macos-arm64",
    };
    const MAC_X64: Asset = Asset {
        file: "crispasr-macos-x86_64.tar.gz",
        sha256: "28702f6b1f13306506a534049d7ee792fabd0ee6bef3f0e90860af4d9dd28759",
        dir: "crispasr-macos-x86_64",
    };
    const LINUX_X64: Asset = Asset {
        file: "crispasr-linux-x86_64.tar.gz",
        sha256: "fbe7f34ce647eb0c76e020bc2295c37d17ae8f166a3a9f009c16877aaec838d4",
        dir: "crispasr-linux-x86_64",
    };
    const LINUX_ARM: Asset = Asset {
        file: "crispasr-linux-arm64.tar.gz",
        sha256: "d4fd9a8e3dc8e3e7901ae8c456fe04681b4c2185f70285692902b7e22c31cb22",
        dir: "crispasr-linux-arm64",
    };
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some(&WIN_X64),
        ("macos", "aarch64") => Some(&MAC_ARM),
        ("macos", "x86_64") => Some(&MAC_X64),
        ("linux", "x86_64") => Some(&LINUX_X64),
        ("linux", "aarch64") => Some(&LINUX_ARM),
        _ => None,
    }
}

/// The model: Cohere Transcribe 2 Nano, 8-bit (Apache-2.0), at a pinned
/// revision.
const MODEL_FILE: &str = "cohere-transcribe-2-nano-q8_0.gguf";
/// Its path on Hugging Face and on any mirror of it, at that revision.
const MODEL_PATH: &str = "cstr/cohere-transcribe-2.0-nano-GGUF/resolve/3288e3c84a0c6deb017035da4ff25406c2874f4e/cohere-transcribe-2-nano-q8_0.gguf";
const MODEL_SHA256: &str = "190d17c4cc5eb57cea55d4b8dae41ec1c033c6f7e8a7bd1efcd526d0cc4e9037";
const MODEL_SIZE: u64 = 504_498_240;
const HUGGING_FACE: &str = "https://huggingface.co";
const HF_MIRROR: &str = "https://hf-mirror.com";
/// The same file on keepane's own release, tried when neither answers.
const MODEL_OWN: &str =
    "https://github.com/newdee/keepane/releases/download/asr-models-1/cohere-transcribe-2-nano-q8_0.gguf";

/// Where the model is downloaded from, in the order tried: the source
/// picked (`web-asr-source`, or `--from`: `hf-mirror`, else Hugging Face or
/// the `HF_ENDPOINT` set), the other one, then keepane's own release. The
/// same file each time (its SHA-256 is checked).
fn model_urls(source: &str, hf_endpoint: Option<&str>) -> Vec<String> {
    let hf = hf_endpoint.map(|e| e.trim().trim_end_matches('/')).filter(|e| !e.is_empty()).unwrap_or(HUGGING_FACE);
    let bases = if source == "hf-mirror" { [HF_MIRROR, hf, HUGGING_FACE] } else { [hf, HF_MIRROR, HUGGING_FACE] };
    let mut urls: Vec<String> = Vec::new();
    for b in bases {
        let u = format!("{b}/{MODEL_PATH}");
        if !urls.contains(&u) {
            urls.push(u);
        }
    }
    urls.push(MODEL_OWN.to_string());
    urls
}

/// The longest recording taken, in seconds, and so the largest body: 16 kHz
/// mono 16-bit, plus room for the WAV header.
pub const MAX_SECONDS: usize = 120;
pub const MAX_WAV: usize = MAX_SECONDS * 16_000 * 2 + 4096;
/// Transcriptions at once; a third is told to try again.
const AT_ONCE: usize = 2;
/// How long CrispASR may take to come up, and to answer one recording.
const START_TIMEOUT: Duration = Duration::from_secs(30);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(60);
/// Unused this long, it is stopped (its model holds about 560 MB).
const IDLE: Duration = Duration::from_secs(10 * 60);

/// Where `keepane web voice` puts them.
pub fn home() -> PathBuf {
    crate::logger::log_dir().join("asr")
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "crispasr.exe" } else { "crispasr" }
}

/// The program and the model to use: the options' when set, else the ones
/// `keepane web voice` installed. None while either is missing.
pub fn paths(bin: &str, model: &str) -> Option<(PathBuf, PathBuf)> {
    let bin = match bin.trim() {
        "" => home().join(asset()?.dir).join(exe_name()),
        b => PathBuf::from(b),
    };
    let model = match model.trim() {
        "" => home().join(MODEL_FILE),
        m => PathBuf::from(m),
    };
    (bin.is_file() && model.is_file()).then_some((bin, model))
}

fn sha256_of(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).with_context(|| path.display().to_string())?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// `url` into `to` with curl (the system's, as keepane's other downloads),
/// its progress shown; then checked against `sha256`, or removed. A source
/// that does not answer gives up soon (20 s to connect, under 1 KB/s for a
/// minute; tried `retries` times more), so the next can be tried.
fn fetch(url: &str, to: &Path, sha256: &str, retries: u8) -> Result<()> {
    let part = to.with_extension("part");
    let status = std::process::Command::new("curl")
        .args([
            "-fL",
            "--retry",
            &retries.to_string(),
            "--connect-timeout",
            "20",
            "--speed-limit",
            "1024",
            "--speed-time",
            "60",
        ])
        .args(["-#", "-o"])
        .arg(&part)
        .arg(url)
        .status()
        .context("running curl")?;
    if !status.success() {
        let _ = std::fs::remove_file(&part);
        bail!("curl could not fetch {url} ({status})");
    }
    let got = sha256_of(&part)?;
    if got != sha256 {
        let _ = std::fs::remove_file(&part);
        bail!("{url}: SHA-256 {got}, not the {sha256} expected; removed");
    }
    std::fs::rename(&part, to)?;
    Ok(())
}

/// The model from the first of `urls` that gives it whole and right (its
/// SHA-256 `sha256`); else
/// each one's failure, and what to do.
fn fetch_model(urls: &[String], to: &Path, sha256: &str) -> Result<()> {
    let mut failed = Vec::new();
    for (i, url) in urls.iter().enumerate() {
        if i > 0 {
            println!("  trying {url}");
        }
        // Once more each: the next source is there.
        match fetch(url, to, sha256, 1) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("  {e:#}");
                failed.push(format!("  {e:#}"));
            }
        }
    }
    bail!(
        "the model could not be downloaded from any source:\n{}\nDownload {MODEL_FILE} yourself and `keepane set -g web-asr-model PATH`",
        failed.join("\n")
    )
}

/// `keepane web voice`: CrispASR and the model, each fetched once and
/// checked by its SHA-256 (about 520 MB in all); what is there already and
/// right is kept. The model from `source` first (`web-asr-source`).
pub fn install(source: &str) -> Result<()> {
    let a = asset().with_context(|| {
        format!(
            "CrispASR has no build for {}/{}: set web-asr-bin and web-asr-model to your own",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let dir = home();
    std::fs::create_dir_all(&dir)?;
    let marker = dir.join("crispasr.version");
    let bin = dir.join(a.dir).join(exe_name());
    if bin.is_file() && std::fs::read_to_string(&marker).is_ok_and(|v| v.trim() == VERSION) {
        println!("CrispASR {VERSION}: there ({})", bin.display());
    } else {
        println!("CrispASR {VERSION} ({}):", a.file);
        let archive = dir.join(a.file);
        // Its one source: twice more.
        fetch(&format!("{RELEASES}/{VERSION}/{}", a.file), &archive, a.sha256, 2)?;
        // tar reads both the zip (Windows' own bsdtar) and the tar.gz.
        let status = std::process::Command::new("tar")
            .arg("-xf")
            .arg(&archive)
            .arg("-C")
            .arg(&dir)
            .status()
            .context("running tar")?;
        let _ = std::fs::remove_file(&archive);
        if !status.success() || !bin.is_file() {
            bail!("unpacking {} gave no {}", a.file, bin.display());
        }
        std::fs::write(&marker, VERSION)?;
        println!("  {}", bin.display());
    }
    let model = dir.join(MODEL_FILE);
    let size = std::fs::metadata(&model).map(|m| m.len()).unwrap_or(0);
    if size == MODEL_SIZE && sha256_of(&model)? == MODEL_SHA256 {
        println!("The model: there ({})", model.display());
    } else {
        let urls = model_urls(source, std::env::var("HF_ENDPOINT").ok().as_deref());
        println!("The model, Cohere Transcribe 2 Nano Q8_0 (481 MB), from {}:", urls[0]);
        fetch_model(&urls, &model, MODEL_SHA256)?;
        println!("  {}", model.display());
    }
    Ok(())
}

/// A recording as the page sends it, checked before CrispASR sees it: a
/// WAV of 16 kHz mono 16-bit PCM, at most `MAX_SECONDS` long.
pub fn check_wav(wav: &[u8]) -> Result<(), String> {
    if wav.len() > MAX_WAV {
        return Err(format!("longer than {MAX_SECONDS} s"));
    }
    if wav.len() < 12 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return Err("not a WAV".into());
    }
    let (mut at, mut fmt_ok, mut data) = (12usize, false, None);
    while at + 8 <= wav.len() {
        let id = &wav[at..at + 4];
        let size = u32::from_le_bytes(wav[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = at + 8;
        if id == b"fmt " && body + 16 <= wav.len() {
            let u16_at = |i: usize| u16::from_le_bytes([wav[body + i], wav[body + i + 1]]);
            let rate = u32::from_le_bytes(wav[body + 4..body + 8].try_into().unwrap());
            fmt_ok = u16_at(0) == 1 && u16_at(2) == 1 && rate == 16_000 && u16_at(14) == 16;
            if !fmt_ok {
                return Err("not 16 kHz mono 16-bit PCM".into());
            }
        } else if id == b"data" {
            data = Some(size.min(wav.len() - body));
            break;
        }
        at = body + size + (size & 1);
    }
    match data {
        _ if !fmt_ok => Err("a WAV without its format".into()),
        None => Err("a WAV without sound".into()),
        Some(0) => Err("an empty recording".into()),
        Some(_) => Ok(()),
    }
}

/// CrispASR running: its process (and what it starts), where it answers,
/// what it was started with.
struct Running {
    child: std::process::Child,
    _tree: Option<crate::platform::process::Tree>,
    port: u16,
    with: (PathBuf, PathBuf),
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The one transcriber of this process.
pub struct Asr {
    running: tokio::sync::Mutex<Option<Running>>,
    gate: tokio::sync::Semaphore,
    last: std::sync::Mutex<Instant>,
    reaper: std::sync::Once,
}

static ASR: OnceLock<Asr> = OnceLock::new();

pub fn global() -> &'static Asr {
    ASR.get_or_init(|| Asr {
        running: tokio::sync::Mutex::new(None),
        gate: tokio::sync::Semaphore::new(AT_ONCE),
        last: std::sync::Mutex::new(Instant::now()),
        reaper: std::sync::Once::new(),
    })
}

/// keepane is ending: CrispASR with it (on Windows its job object would
/// end it anyway; elsewhere nothing else would).
pub fn stop() {
    if let Some(a) = ASR.get()
        && let Ok(mut r) = a.running.try_lock()
    {
        r.take();
    }
}

/// A transcription that could not be made: the HTTP status to answer with,
/// and why.
pub type Refused = (u16, String);

impl Asr {
    /// What `wav` says, in `lang` (`zh`, `en`; None: CrispASR's guess),
    /// with the program and model `with`.
    pub async fn transcribe(
        &self,
        with: (PathBuf, PathBuf),
        wav: Vec<u8>,
        lang: Option<&str>,
    ) -> Result<String, Refused> {
        check_wav(&wav).map_err(|e| (400, e))?;
        let Ok(_permit) = self.gate.try_acquire() else {
            return Err((503, format!("{AT_ONCE} recordings are being transcribed already: try again")));
        };
        self.touch();
        let port = self.ready(with).await?;
        let said = tokio::time::timeout(ANSWER_TIMEOUT, post(port, &wav, lang))
            .await
            .map_err(|_| (504, format!("no answer in {} s", ANSWER_TIMEOUT.as_secs())))?
            .map_err(|e| (502, format!("{e:#}")));
        self.touch();
        said
    }

    fn touch(&self) {
        if let Ok(mut l) = self.last.lock() {
            *l = Instant::now();
        }
    }

    /// The port CrispASR answers on: started now if it is not running (or
    /// ran with another program or model, or ended).
    async fn ready(&self, with: (PathBuf, PathBuf)) -> Result<u16, Refused> {
        let mut r = self.running.lock().await;
        if let Some(run) = r.as_mut()
            && run.with == with
            && matches!(run.child.try_wait(), Ok(None))
        {
            return Ok(run.port);
        }
        r.take();
        let run = start(&with).map_err(|e| (500, format!("starting CrispASR: {e:#}")))?;
        let port = run.port;
        *r = Some(run);
        drop(r);
        let began = Instant::now();
        loop {
            if healthy(port).await {
                break;
            }
            let mut r = self.running.lock().await;
            let ended = r.as_mut().is_none_or(|run| !matches!(run.child.try_wait(), Ok(None)));
            if ended || began.elapsed() > START_TIMEOUT {
                r.take();
                let why = if ended { "it ended" } else { "no answer" };
                return Err((500, format!("CrispASR did not come up ({why}; see {})", log_path().display())));
            }
            drop(r);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        log::info!("asr: CrispASR up on 127.0.0.1:{port} in {} ms", began.elapsed().as_millis());
        self.reaper.call_once(|| {
            tokio::spawn(async {
                let a = global();
                loop {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    let idle = a.last.lock().map(|l| l.elapsed()).unwrap_or_default();
                    if idle >= IDLE && a.gate.available_permits() == AT_ONCE {
                        let mut r = a.running.lock().await;
                        if r.take().is_some() {
                            log::info!("asr: CrispASR stopped after {} idle minutes", IDLE.as_secs() / 60);
                        }
                    }
                }
            });
        });
        Ok(port)
    }
}

fn log_path() -> PathBuf {
    crate::logger::log_dir().join("asr.log")
}

/// CrispASR's server on a free loopback port, with the settings RAQS found
/// best for short dictation: voice activity found by WebRTC's detector, a
/// recording with no voice refused, half a second of silence a break.
fn start((bin, model): &(PathBuf, PathBuf)) -> Result<Running> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port();
    let mut c = crate::platform::process::quiet_command(&bin.to_string_lossy());
    c.arg("--server").arg("-m").arg(model);
    c.args(["--host", "127.0.0.1", "--port", &port.to_string(), "-t", "4"]);
    c.args(["--vad", "--require-vad", "-vm", "webrtc", "-vp", "500", "-vsd", "1000"]);
    // Its shared libraries sit beside it (Windows looks there by itself).
    #[cfg(unix)]
    let dir = bin.parent().unwrap_or(Path::new("."));
    #[cfg(target_os = "linux")]
    c.env("LD_LIBRARY_PATH", dir);
    #[cfg(target_os = "macos")]
    c.env("DYLD_LIBRARY_PATH", dir);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let log = std::fs::OpenOptions::new().create(true).append(true).open(log_path())?;
    c.stdin(std::process::Stdio::null()).stdout(log.try_clone()?).stderr(log);
    let child = c.spawn().with_context(|| bin.display().to_string())?;
    let tree = crate::platform::process::Tree::of(&child).ok();
    Ok(Running { child, _tree: tree, port, with: (bin.clone(), model.clone()) })
}

/// One request to CrispASR on `port`; its status and body (unchunked).
async fn ask(port: u16, head: &str, body: &[u8]) -> Result<(u16, Vec<u8>)> {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    s.write_all(head.as_bytes()).await?;
    s.write_all(body).await?;
    let mut out = Vec::new();
    s.read_to_end(&mut out).await?;
    let end = out.windows(4).position(|w| w == b"\r\n\r\n").context("no answer")?;
    let head = String::from_utf8_lossy(&out[..end]).to_string();
    let status: u16 = head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).context("no status")?;
    let body = out[end + 4..].to_vec();
    let chunked = head.lines().any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
        })
    });
    Ok((status, if chunked { unchunk(&body) } else { body }))
}

/// A chunked body put back together.
fn unchunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(eol) = b.windows(2).position(|w| w == b"\r\n") {
        let size = std::str::from_utf8(&b[..eol])
            .ok()
            .and_then(|s| usize::from_str_radix(s.split(';').next().unwrap_or("").trim(), 16).ok())
            .unwrap_or(0);
        if size == 0 || eol + 2 + size > b.len() {
            break;
        }
        out.extend_from_slice(&b[eol + 2..eol + 2 + size]);
        b = &b[(eol + 4 + size).min(b.len())..];
    }
    out
}

async fn healthy(port: u16) -> bool {
    let head = format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    matches!(tokio::time::timeout(Duration::from_secs(2), ask(port, &head, b"")).await, Ok(Ok((200, _))))
}

/// The recording to CrispASR's OpenAI-style endpoint; the text it heard.
async fn post(port: u16, wav: &[u8], lang: Option<&str>) -> Result<String> {
    let boundary = format!("keepane{:x}", Instant::now().elapsed().as_nanos() ^ u128::from(std::process::id()));
    let mut body = Vec::with_capacity(wav.len() + 512);
    let field = |body: &mut Vec<u8>, name: &str, value: &str| {
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes(),
        );
    };
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(b"\r\n");
    if let Some(l) = lang {
        field(&mut body, "language", l);
    }
    field(&mut body, "response_format", "json");
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    let head = format!(
        "POST /v1/audio/transcriptions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let (status, answer) = ask(port, &head, &body).await?;
    let text = String::from_utf8_lossy(&answer);
    if status != 200 {
        bail!("CrispASR answered {status}: {}", text.trim());
    }
    let v: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("CrispASR answered: {}", text.trim()))?;
    Ok(v["text"].as_str().unwrap_or_default().trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV of `samples` silent 16-bit samples at `rate`, `channels`.
    pub fn wav(samples: usize, rate: u32, channels: u16) -> Vec<u8> {
        let data = samples * 2 * usize::from(channels);
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&((36 + data) as u32).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&channels.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
        w.extend_from_slice(&(2 * channels).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data as u32).to_le_bytes());
        w.resize(w.len() + data, 0);
        w
    }

    /// Only what the page sends gets through: 16 kHz mono 16-bit PCM, not
    /// empty, at most two minutes; a chunk before `fmt ` (`LIST`) skipped.
    #[test]
    fn a_recording_is_checked_before_it_is_heard() {
        assert_eq!(check_wav(&wav(16_000, 16_000, 1)), Ok(()));
        assert_eq!(check_wav(&wav(MAX_SECONDS * 16_000, 16_000, 1)), Ok(()), "two minutes: taken");
        assert!(check_wav(&wav(MAX_SECONDS * 16_000 + 2100, 16_000, 1)).unwrap_err().contains("longer"));
        assert!(check_wav(&wav(16_000, 44_100, 1)).unwrap_err().contains("16 kHz"));
        assert!(check_wav(&wav(16_000, 16_000, 2)).unwrap_err().contains("mono"));
        assert_eq!(check_wav(&wav(0, 16_000, 1)), Err("an empty recording".into()));
        assert_eq!(check_wav(b"OggS not a wav at all"), Err("not a WAV".into()));
        assert_eq!(check_wav(b""), Err("not a WAV".into()));
        // A LIST chunk first, odd-sized (padded): still found.
        let w = wav(100, 16_000, 1);
        let mut listed = w[..12].to_vec();
        listed.extend_from_slice(b"LIST");
        listed.extend_from_slice(&3u32.to_le_bytes());
        listed.extend_from_slice(b"abc\0");
        listed.extend_from_slice(&w[12..]);
        assert_eq!(check_wav(&listed), Ok(()));
        // No format chunk.
        let mut bare = w[..12].to_vec();
        bare.extend_from_slice(&w[36..]);
        assert_eq!(check_wav(&bare), Err("a WAV without its format".into()));
    }

    #[test]
    fn a_chunked_answer_reads_whole() {
        assert_eq!(unchunk(b"5\r\nhello\r\n7\r\n, world\r\n0\r\n\r\n"), b"hello, world");
        assert_eq!(unchunk(b"0\r\n\r\n"), b"");
        assert_eq!(unchunk(b"zz\r\n"), b"", "not a size: nothing");
    }

    /// The model's sources in order: the one picked, the other, keepane's
    /// own release last; `HF_ENDPOINT` stands for Hugging Face; none twice.
    #[test]
    fn the_model_comes_from_the_source_picked_then_the_others() {
        let at = |b: &str| format!("{b}/{MODEL_PATH}");
        assert_eq!(model_urls("huggingface", None), [at(HUGGING_FACE), at(HF_MIRROR), MODEL_OWN.to_string()]);
        assert_eq!(model_urls("hf-mirror", None), [at(HF_MIRROR), at(HUGGING_FACE), MODEL_OWN.to_string()]);
        let mine = "https://hf.example.cn";
        assert_eq!(
            model_urls("huggingface", Some("https://hf.example.cn/")),
            [at(mine), at(HF_MIRROR), at(HUGGING_FACE), MODEL_OWN.to_string()]
        );
        assert_eq!(
            model_urls("hf-mirror", Some(mine)),
            [at(HF_MIRROR), at(mine), at(HUGGING_FACE), MODEL_OWN.to_string()]
        );
        assert_eq!(model_urls("hf-mirror", Some("https://hf-mirror.com")), model_urls("hf-mirror", None), "once");
        assert_eq!(model_urls("huggingface", Some(" ")), model_urls("huggingface", None), "blank: unset");
        assert_eq!(
            model_urls("huggingface", None)[0],
            "https://huggingface.co/cstr/cohere-transcribe-2.0-nano-GGUF/resolve/3288e3c84a0c6deb017035da4ff25406c2874f4e/cohere-transcribe-2-nano-q8_0.gguf",
            "the pinned revision, as before"
        );
    }

    /// A source that cannot be reached, or gives another file, gives way to
    /// the next; the first right one is kept; none right: each one's
    /// failure and what to do, and no file left.
    #[test]
    fn a_source_that_fails_gives_way_to_the_next() {
        let dir = std::env::temp_dir().join(format!("keepane-asr-src-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file_url =
            |p: &Path| format!("file:///{}", p.display().to_string().replace('\\', "/").trim_start_matches('/'));
        let (good, other) = (dir.join("good.bin"), dir.join("other.bin"));
        std::fs::write(&good, b"the model").unwrap();
        std::fs::write(&other, b"not the model").unwrap();
        let sha = sha256_of(&good).unwrap();
        let missing = file_url(&dir.join("missing.bin"));
        let to = dir.join("got.gguf");
        let urls = [missing.clone(), file_url(&other), file_url(&good)];
        fetch_model(&urls, &to, &sha).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"the model");
        assert!(!to.with_extension("part").exists(), "no part left");
        std::fs::remove_file(&to).unwrap();
        let err = format!("{:#}", fetch_model(&[missing, file_url(&other)], &to, &sha).unwrap_err());
        assert!(err.contains("missing.bin") && err.contains("SHA-256"), "each failure: {err}");
        assert!(err.contains("web-asr-model"), "what to do: {err}");
        assert!(!to.exists() && !to.with_extension("part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The options name the program and the model; empty, the installed
    /// ones; either missing, none.
    #[test]
    fn the_program_and_model_are_the_options_or_the_installed() {
        let dir = std::env::temp_dir().join(format!("keepane-asr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (bin, model) = (dir.join("asr-bin"), dir.join("m.gguf"));
        std::fs::write(&bin, "x").unwrap();
        assert_eq!(paths(&bin.to_string_lossy(), &model.to_string_lossy()), None, "no model");
        std::fs::write(&model, "x").unwrap();
        assert_eq!(
            paths(&format!(" {} ", bin.display()), &model.to_string_lossy()),
            Some((bin.clone(), model.clone()))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
