//! UnifyTerm's plugins on the page (docs/design/ut-plugins-web.md): one
//! `ut plugin serve` for every page this host serves, spoken to in JSON-RPC
//! over its standard input and output (UnifyTerm's
//! docs/plan-plugin-serve.md, `bridge` 1). UnifyTerm runs the plugins; this
//! only passes the page's requests on, keeps what the plugins say between
//! the page's visits (the lines of a log, that a view changed), and hands
//! the page tokens where an answer names a file on this machine.
//!
//! No `ut`, one too old, or one that speaks another bridge: the page is told
//! there is nothing (`available: false`) and shows no plugins at all.

use super::{Request, Response, State};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, Weak};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc, oneshot};

/// The bridge's version this speaks (`hello`).
pub const BRIDGE: u64 = 1;
/// The first `ut` with `plugin serve`.
pub const LEAST_UT: (u32, u32, u32) = (0, 41, 0);
/// Unasked for this long, `ut plugin serve` is closed (asked again, started again).
const IDLE: Duration = Duration::from_secs(5 * 60);
/// No `ut` here: looked for again after this long (it may be installed since).
const LOOK_AGAIN: Duration = Duration::from_secs(5 * 60);
/// After `ut plugin serve` ended or would not start: the first wait before
/// starting it again, doubled each time after, up to `MOST_WAIT`.
const FIRST_WAIT: Duration = Duration::from_secs(30);
const MOST_WAIT: Duration = Duration::from_secs(10 * 60);
/// How long an answer is waited for: serve's own times (10 s, an action
/// 60 s) and a little more, for it to say it timed out.
const ASK_WAIT: Duration = Duration::from_secs(15);
const ACT_WAIT: Duration = Duration::from_secs(70);
/// What is closed down after its standard input: waited for this long.
const CLOSE_WAIT: Duration = Duration::from_secs(3);
/// A log's lines kept (UnifyTerm's default `log_lines`).
const LOG_LINES: usize = 10_000;
/// Lines a page is given at once.
const LOG_GIVEN: usize = 2_000;
/// A log no page has read for this long is closed.
const LOG_UNREAD: Duration = Duration::from_secs(30);
/// Notices of a log kept before its `log/open` is answered.
const EARLY: usize = 16;
/// A token stands for its file this long; at most this many are kept.
const TOKEN_LIFE: Duration = Duration::from_secs(60 * 60);
const TOKENS_MOST: usize = 1000;
/// The most of a file the page is given (UnifyTerm's window reads as much).
const FILE_MOST: u64 = 64 * 1024 * 1024;
/// How often closing a quiet serve and quiet logs is looked at.
const TICK: Duration = Duration::from_secs(5);

/// What the page may ask a plugin, to read; and to change (not read-only).
/// `log/open` and `log/close` are not among them: a log is opened through
/// `log_open`, which shares one stream among the pages.
pub const READS: &[&str] = &[
    "items/list",
    "thread/get",
    "rows/list",
    "row/get",
    "stats/get",
    "file/get",
    "people/suggest",
    "sources/list",
    "events/list",
    "series/list",
    "spans/list",
];
pub const CHANGES: &[&str] = &["action/run", "sources/add", "sources/update", "sources/remove", "sources/decline"];

/// The fields of an answer that name a file on this machine (`"x-ut-path":
/// true` in UnifyTerm's schema): by method, the way to each, `[]` for each
/// item of a list. They reach the page as tokens (`Tokens`).
pub const PATH_FIELDS: &[(&str, &[&str])] = &[
    ("file/get", &["path"]),
    ("row/get", &["file"]),
    ("action/run", &["preview"]),
    ("action/run", &["opens", "[]", "path"]),
];

/// An error as JSON-RPC gives it: serve's own (UnifyTerm's
/// docs/plan-plugin-serve.md, part six), a plugin's, or this side's.
#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

impl RpcError {
    fn new(code: i64, message: impl Into<String>) -> RpcError {
        RpcError { code, message: message.into(), data: None }
    }
    fn json(&self) -> Value {
        let mut e = json!({"code": self.code, "message": self.message});
        if let Some(d) = &self.data {
            e["data"] = d.clone();
        }
        e
    }
}

/// serve ended, or would not answer: this side's codes, below serve's.
pub const ENDED: i64 = -32090;
pub const NO_ANSWER: i64 = -32091;
pub const UNAVAILABLE: i64 = -32092;

type Answer = Result<Value, RpcError>;

/// A started `ut plugin serve`: what it says comes from `from`, what it is
/// told goes to `to`; `child` is ended once `to` is closed.
pub struct Pipes {
    pub from: Box<dyn AsyncRead + Send + Unpin>,
    pub to: Box<dyn AsyncWrite + Send + Unpin>,
    pub child: Option<tokio::process::Child>,
}

/// Why there is no serve: no usable `ut` here (looked for again later), or
/// it would not start (tried again after a wait).
#[derive(Debug, Clone, PartialEq)]
pub enum NotStarted {
    NoUt(String),
    Failed(String),
}

type Launched = Pin<Box<dyn Future<Output = Result<Pipes, NotStarted>> + Send>>;
/// How serve is started: `ut plugin serve` (`launch_ut`), or a stand-in in tests.
pub type Launch = Arc<dyn Fn() -> Launched + Send + Sync>;

/// The real one: UnifyTerm's `ut` found (`dashboard::ut::find`), 0.41.0 or
/// later, started as `ut plugin serve` with no window of its own.
pub fn launch_ut() -> Launch {
    Arc::new(|| -> Launched {
        Box::pin(async {
            let found = tokio::task::spawn_blocking(|| {
                let program = crate::dashboard::ut::find()?;
                let version = crate::dashboard::ut::version_of(&program)?;
                Some((program, version))
            })
            .await
            .ok()
            .flatten();
            let Some((program, v)) = found else {
                return Err(NotStarted::NoUt("no UnifyTerm `ut` found".into()));
            };
            if v < LEAST_UT {
                return Err(NotStarted::NoUt(format!(
                    "{} is ut {}.{}.{}: plugins need {}.{}.{} or later",
                    program.display(),
                    v.0,
                    v.1,
                    v.2,
                    LEAST_UT.0,
                    LEAST_UT.1,
                    LEAST_UT.2
                )));
            }
            let mut c = crate::platform::process::quiet_program(&program);
            c.args(["plugin", "serve"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());
            let mut c = tokio::process::Command::from(c);
            c.kill_on_drop(true);
            let mut child =
                c.spawn().map_err(|e| NotStarted::Failed(format!("{} plugin serve: {e}", program.display())))?;
            let (Some(to), Some(from), Some(err)) = (child.stdin.take(), child.stdout.take(), child.stderr.take())
            else {
                return Err(NotStarted::Failed("ut plugin serve: no pipes".into()));
            };
            // Its log: into keepane's, a line at a time.
            tokio::spawn(async move {
                let mut lines = BufReader::new(err).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    log::info!("ut serve: {l}");
                }
            });
            log::info!("web: plugins: {} plugin serve (ut {}.{}.{})", program.display(), v.0, v.1, v.2);
            Ok(Pipes { from: Box::new(from), to: Box::new(to), child: Some(child) })
        })
    })
}

/// One run of serve: requests out, answers matched to them by `id`.
struct Conn {
    tx: mpsc::UnboundedSender<String>,
    pending: Arc<StdMutex<HashMap<u64, oneshot::Sender<Answer>>>>,
    next: AtomicU64,
    alive: Arc<AtomicBool>,
}

impl Conn {
    /// Started on `pipes`: a task writes what is sent (and ends the process
    /// once the last sender is gone), another reads, answering the requests
    /// and handing every notification to `shared` as of run `run`.
    fn start(pipes: Pipes, run: u64, shared: Arc<StdMutex<Shared>>) -> Conn {
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let pending: Arc<StdMutex<HashMap<u64, oneshot::Sender<Answer>>>> = Arc::default();
        let alive = Arc::new(AtomicBool::new(true));
        let Pipes { from, mut to, mut child } = pipes;
        tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                if to.write_all(line.as_bytes()).await.is_err()
                    || to.write_all(b"\n").await.is_err()
                    || to.flush().await.is_err()
                {
                    break;
                }
            }
            // Its standard input closed: serve shuts its plugins down and
            // ends; one that does not is ended.
            let _ = to.shutdown().await;
            drop(to);
            if let Some(c) = child.as_mut()
                && tokio::time::timeout(CLOSE_WAIT, c.wait()).await.is_err()
            {
                let _ = c.kill().await;
            }
        });
        let (p, a) = (pending.clone(), alive.clone());
        tokio::spawn(async move {
            let mut lines = BufReader::new(from).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    log::warn!("web: plugins: not JSON from ut plugin serve: {line:.200}");
                    continue;
                };
                if let Some(id) = v.get("id").and_then(Value::as_u64)
                    && (v.get("result").is_some() || v.get("error").is_some())
                {
                    let answer = match v.get("error") {
                        Some(e) => Err(RpcError {
                            code: e["code"].as_i64().unwrap_or(-32603),
                            message: e["message"].as_str().unwrap_or("").to_string(),
                            data: e.get("data").cloned(),
                        }),
                        None => Ok(v["result"].clone()),
                    };
                    if let Some(tx) = p.lock().unwrap().remove(&id) {
                        let _ = tx.send(answer);
                    }
                } else if let Some(m) = v.get("method").and_then(Value::as_str) {
                    shared.lock().unwrap().notice(run, m, v.get("params").unwrap_or(&Value::Null));
                }
            }
            a.store(false, Ordering::SeqCst);
            for (_, tx) in p.lock().unwrap().drain() {
                let _ = tx.send(Err(RpcError::new(ENDED, "ut plugin serve ended")));
            }
            log::info!("web: plugins: ut plugin serve ended");
        });
        Conn { tx, pending, next: AtomicU64::new(1), alive }
    }

    fn alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    async fn call(&self, method: &str, params: Value, wait: Duration) -> Answer {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        if !self.alive() || self.tx.send(line).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err(RpcError::new(ENDED, "ut plugin serve ended"));
        }
        match tokio::time::timeout(wait, rx).await {
            Ok(Ok(a)) => a,
            Ok(Err(_)) => Err(RpcError::new(ENDED, "ut plugin serve ended")),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err(RpcError::new(NO_ANSWER, format!("ut plugin serve did not answer {method} in {}s", wait.as_secs())))
            }
        }
    }
}

/// A line of a log as kept: its number here, then the plugin's fields.
#[derive(Debug, Clone)]
struct Line {
    n: u64,
    time: i64,
    level: Value,
    source: Value,
    text: String,
}

/// A log the pages read: one stream of a plugin, shared by the pages that
/// opened the same view, item and filter.
struct Log {
    id: u64,
    plugin: String,
    view: String,
    item: Value,
    filter: Value,
    /// The plugin's stream, in run `run`; None until opened again (serve or
    /// the plugin started again).
    stream: Option<String>,
    run: u64,
    opening: bool,
    title: Value,
    sources: Value,
    lines: VecDeque<Line>,
    next: u64,
    ended: Option<String>,
    read: Instant,
    last_time: Option<i64>,
}

impl Log {
    fn same(&self, plugin: &str, view: &str, item: &Value, filter: &Value) -> bool {
        self.plugin == plugin && self.view == view && &self.item == item && &self.filter == filter
    }

    fn take(&mut self, lines: &Value) {
        for l in lines.as_array().into_iter().flatten().take(1000) {
            let time = l["time"].as_i64().unwrap_or(0);
            if time > 0 {
                self.last_time = Some(self.last_time.map_or(time, |t| t.max(time)));
            }
            self.lines.push_back(Line {
                n: self.next,
                time,
                level: l.get("level").cloned().unwrap_or(Value::Null),
                source: l.get("source").cloned().unwrap_or(Value::Null),
                text: l["text"].as_str().unwrap_or("").to_string(),
            });
            self.next += 1;
            if self.lines.len() > LOG_LINES {
                self.lines.pop_front();
            }
        }
    }
}

/// Files the page may have, by token: only paths serve's answers gave.
#[derive(Default)]
struct Tokens {
    by: HashMap<String, (PathBuf, Instant)>,
    order: VecDeque<String>,
}

impl Tokens {
    /// A token for `path`: random, then the file's name (for the page to
    /// show and to know its kind by).
    fn give(&mut self, path: &str) -> String {
        let name = path.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        let mut bytes = [0u8; 16];
        let _ = crate::platform::random::fill(&mut bytes);
        let token = format!("{}/{name}", super::base64url(&bytes));
        self.by.insert(token.clone(), (PathBuf::from(path), Instant::now()));
        self.order.push_back(token.clone());
        while self.order.len() > TOKENS_MOST {
            if let Some(old) = self.order.pop_front() {
                self.by.remove(&old);
            }
        }
        token
    }

    fn path(&self, token: &str) -> Option<PathBuf> {
        self.by.get(token).filter(|(_, at)| at.elapsed() < TOKEN_LIFE).map(|(p, _)| p.clone())
    }
}

/// What serve said between the pages' requests, and what is kept for them.
#[derive(Default)]
struct Shared {
    run: u64,
    /// `view/changed` heard, by plugin and view ("" for the whole plugin):
    /// how many times; the page reads a view again when its number moves.
    changed: HashMap<String, HashMap<String, u64>>,
    /// Each plugin's last `status`.
    status: HashMap<String, Value>,
    logs: Vec<Log>,
    next_log: u64,
    /// `log/lines` and `log/ended` for a stream not known yet: (run,
    /// plugin, stream, method, params).
    early: VecDeque<(u64, String, String, String, Value)>,
    tokens: Tokens,
    /// An action's `tab`, by token: (plugin, the tab, when).
    tabs: HashMap<String, (String, Value, Instant)>,
}

impl Shared {
    fn bump(&mut self, plugin: &str, view: &str) {
        *self.changed.entry(plugin.to_string()).or_default().entry(view.to_string()).or_default() += 1;
    }

    fn notice(&mut self, run: u64, method: &str, params: &Value) {
        if run != self.run {
            return;
        }
        match method {
            "plugin/notice" => {
                let plugin = params["plugin"].as_str().unwrap_or("").to_string();
                let p = &params["params"];
                match params["method"].as_str().unwrap_or("") {
                    "view/changed" => self.bump(&plugin, p["view"].as_str().unwrap_or("")),
                    "manifest/changed" => self.bump(&plugin, ""),
                    "status" => {
                        self.status.insert(plugin, p.clone());
                    }
                    m @ ("log/lines" | "log/ended") => {
                        let stream = p["stream"].as_str().unwrap_or("").to_string();
                        if !self.deliver(&plugin, &stream, m, p) {
                            self.early.push_back((run, plugin, stream, m.to_string(), p.clone()));
                            while self.early.len() > EARLY {
                                self.early.pop_front();
                            }
                        }
                    }
                    _ => {}
                }
            }
            "plugin/state" => {
                let plugin = params["name"].as_str().unwrap_or("").to_string();
                if params["state"] != "running" {
                    // Its streams are gone with it: opened again when read.
                    for l in self.logs.iter_mut().filter(|l| l.plugin == plugin) {
                        l.stream = None;
                    }
                }
                self.bump(&plugin, "");
            }
            _ => {}
        }
    }

    /// Lines or the end of a stream into its log; false: no log has it.
    fn deliver(&mut self, plugin: &str, stream: &str, method: &str, p: &Value) -> bool {
        let run = self.run;
        let Some(log) =
            self.logs.iter_mut().find(|l| l.plugin == plugin && l.run == run && l.stream.as_deref() == Some(stream))
        else {
            return false;
        };
        if method == "log/lines" {
            log.take(&p["lines"]);
        } else {
            log.ended = Some(p["why"].as_str().unwrap_or("ended").to_string());
        }
        true
    }

    /// What came for `stream` before its log knew it.
    fn catch_up(&mut self, plugin: &str, stream: &str) {
        let run = self.run;
        let early: Vec<_> = self.early.drain(..).collect();
        for (r, pl, st, m, p) in early {
            if r == run && pl == plugin && st == stream {
                self.deliver(plugin, stream, &m, &p);
            } else if r == run {
                self.early.push_back((r, pl, st, m, p));
            }
        }
    }

    /// The fields that name files, as tokens; a `tab` kept under one.
    fn hand_over(&mut self, plugin: &str, method: &str, answer: &mut Value) {
        for (m, way) in PATH_FIELDS {
            if *m == method {
                tokenize(answer, way, &mut self.tokens);
            }
        }
        if method == "action/run"
            && let Some(tab) = answer.get_mut("tab").filter(|t| t.is_object())
        {
            let mut bytes = [0u8; 16];
            let _ = crate::platform::random::fill(&mut bytes);
            let t = super::base64url(&bytes);
            self.tabs.retain(|_, (_, _, at)| at.elapsed() < TOKEN_LIFE);
            self.tabs.insert(t.clone(), (plugin.to_string(), tab.clone(), Instant::now()));
            tab["t"] = Value::String(t);
        }
        // Markdown made into HTML here (pulldown-cmark, its own HTML escaped),
        // for the page to draw as it draws HTML (only what it allows).
        let md = |v: &mut Value| {
            if v["format"] == "markdown"
                && let Some(text) = v["text"].as_str()
            {
                v["html"] = Value::String(crate::share_page::markdown(text));
            }
        };
        match method {
            "thread/get" => answer["messages"].as_array_mut().into_iter().flatten().for_each(md),
            "row/get" => md(answer),
            _ => {}
        }
    }
}

/// The string at `way` in `v` (each item of a list at `[]`) made a token.
fn tokenize(v: &mut Value, way: &[&str], tokens: &mut Tokens) {
    match way.split_first() {
        None => {
            if let Some(path) = v.as_str() {
                let t = tokens.give(path);
                *v = Value::String(t);
            }
        }
        Some((&"[]", rest)) => {
            for item in v.as_array_mut().into_iter().flatten() {
                tokenize(item, rest, tokens);
            }
        }
        Some((key, rest)) => {
            if let Some(inner) = v.get_mut(*key) {
                tokenize(inner, rest, tokens);
            }
        }
    }
}

struct Inner {
    conn: Option<Arc<Conn>>,
    runs: u64,
    /// Not started again before this; why, until then.
    next_try: Option<Instant>,
    why: String,
    /// Not tried again for `LOOK_AGAIN` because there is nothing to use (no
    /// `ut`, too old, another bridge), not because serve went wrong: what a
    /// peek may take for "no plugins".
    none: bool,
    wait: Duration,
    last_used: Instant,
    ticking: bool,
    /// `hello`'s answer: the `ut` version.
    ut: String,
}

/// The page's way to UnifyTerm's plugins: one per page host (`State`).
pub struct Bridge {
    launch: Launch,
    inner: Mutex<Inner>,
    shared: Arc<StdMutex<Shared>>,
    /// Whether the last list had plugins in it, and when it was made.
    known: StdMutex<Option<(bool, Instant)>>,
    me: Weak<Bridge>,
}

impl Bridge {
    pub fn new(launch: Launch) -> Arc<Bridge> {
        Arc::new_cyclic(|me| Bridge {
            launch,
            inner: Mutex::new(Inner {
                conn: None,
                runs: 0,
                next_try: None,
                why: String::new(),
                none: false,
                wait: FIRST_WAIT,
                last_used: Instant::now(),
                ticking: false,
                ut: String::new(),
            }),
            shared: Arc::default(),
            known: StdMutex::new(None),
            me: me.clone(),
        })
    }

    /// serve, started (and greeted) if it is not running; why not otherwise.
    async fn conn(&self) -> Result<Arc<Conn>, RpcError> {
        let mut i = self.inner.lock().await;
        i.last_used = Instant::now();
        if let Some(c) = &i.conn
            && c.alive()
        {
            return Ok(c.clone());
        }
        if i.conn.take().is_some() {
            i.why = "ut plugin serve ended".into();
            i.none = false;
            i.next_try = Some(Instant::now() + i.wait);
            i.wait = (i.wait * 2).min(MOST_WAIT);
        }
        if let Some(t) = i.next_try
            && Instant::now() < t
        {
            return Err(RpcError::new(UNAVAILABLE, i.why.clone()));
        }
        if !i.ticking {
            i.ticking = true;
            let me = self.me.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(TICK).await;
                    let Some(b) = me.upgrade() else { break };
                    b.tick().await;
                }
            });
        }
        let pipes = match (self.launch)().await {
            Ok(p) => p,
            Err(NotStarted::NoUt(why)) => {
                log::info!("web: plugins: none ({why})");
                i.why = why;
                i.none = true;
                i.next_try = Some(Instant::now() + LOOK_AGAIN);
                return Err(RpcError::new(UNAVAILABLE, i.why.clone()));
            }
            Err(NotStarted::Failed(why)) => {
                log::warn!("web: plugins: {why}");
                i.why = why;
                i.none = false;
                i.next_try = Some(Instant::now() + i.wait);
                i.wait = (i.wait * 2).min(MOST_WAIT);
                return Err(RpcError::new(UNAVAILABLE, i.why.clone()));
            }
        };
        i.runs += 1;
        let run = i.runs;
        {
            let mut s = self.shared.lock().unwrap();
            s.run = run;
            s.early.clear();
            // Every stream of the run before is gone.
            for l in &mut s.logs {
                l.stream = None;
            }
        }
        let conn = Arc::new(Conn::start(pipes, run, self.shared.clone()));
        let hello = json!({"bridge": BRIDGE, "client": {"name": "keepane", "version": env!("CARGO_PKG_VERSION")}});
        let refused = match conn.call("hello", hello, ASK_WAIT).await {
            Ok(a) if a["bridge"].as_u64() == Some(BRIDGE) => {
                i.ut = a["ut"].as_str().unwrap_or("").to_string();
                None
            }
            Ok(a) => Some(format!("ut plugin serve speaks bridge {}, keepane {BRIDGE}", a["bridge"])),
            Err(e) => Some(format!("ut plugin serve: hello: {}", e.message)),
        };
        if let Some(why) = refused {
            log::info!("web: plugins: none ({why})");
            i.why = why;
            i.none = true;
            i.next_try = Some(Instant::now() + LOOK_AGAIN);
            return Err(RpcError::new(UNAVAILABLE, i.why.clone()));
        }
        i.wait = FIRST_WAIT;
        i.none = false;
        i.next_try = None;
        i.conn = Some(conn.clone());
        Ok(conn)
    }

    /// Every `TICK`: serve closed when no page has asked for `IDLE`; logs
    /// no page has read for `LOG_UNREAD` closed.
    async fn tick(&self) {
        let conn = {
            let mut i = self.inner.lock().await;
            if i.conn.is_some() && i.last_used.elapsed() >= IDLE {
                log::info!("web: plugins: no page asked for {} min: ut plugin serve closed", IDLE.as_secs() / 60);
                i.conn = None;
            }
            i.conn.clone()
        };
        let closed: Vec<(String, String)> = {
            let mut s = self.shared.lock().unwrap();
            let run = s.run;
            let mut closed = Vec::new();
            s.logs.retain(|l| {
                let keep = l.read.elapsed() < LOG_UNREAD;
                if !keep
                    && l.run == run
                    && let Some(st) = &l.stream
                {
                    closed.push((l.plugin.clone(), st.clone()));
                }
                keep
            });
            closed
        };
        if let Some(c) = conn {
            for (plugin, stream) in closed {
                let params = json!({"plugin": plugin, "method": "log/close", "params": {"stream": stream}});
                let _ = c.call("plugin/call", params, ASK_WAIT).await;
            }
        }
    }

    /// `GET /api/ut/plugins`: the plugins, as serve lists them, and what was
    /// heard of them; `available: false` when there are none to be had.
    pub async fn list(&self) -> Value {
        let conn = match self.conn().await {
            Ok(c) => c,
            Err(e) => {
                // Nothing to use: "no plugins" for a while. serve that went
                // wrong (it ended, it did not start): what was known stays,
                // as it is started again in a moment.
                if self.inner.lock().await.none {
                    self.know(false);
                }
                return json!({"available": false, "why": e.message});
            }
        };
        match conn.call("plugins/list", json!({}), ASK_WAIT).await {
            Ok(a) => {
                self.know(a["plugins"].as_array().is_some_and(|p| !p.is_empty()));
                let ut = self.inner.lock().await.ut.clone();
                let s = self.shared.lock().unwrap();
                json!({
                    "available": true,
                    "ut": ut,
                    "plugins": a["plugins"],
                    "changed": s.changed,
                    "status": s.status,
                })
            }
            Err(e) => json!({"available": false, "why": e.message}),
        }
    }

    fn know(&self, some: bool) {
        *self.known.lock().unwrap() = Some((some, Instant::now()));
    }

    /// `GET /api/ut/plugins?peek=1`: whether there are plugins to show (the
    /// page's places), without keeping serve up for it: what the last list
    /// said; none known, or none there `LOOK_AGAIN` ago, listed again.
    pub async fn peek(&self) -> bool {
        if let Some((some, at)) = *self.known.lock().unwrap()
            && (some || at.elapsed() < LOOK_AGAIN)
        {
            return some;
        }
        let l = self.list().await;
        l["available"] == true && l["plugins"].as_array().is_some_and(|p| !p.is_empty())
    }

    pub async fn start(&self, plugin: &str) -> Answer {
        let conn = self.conn().await?;
        conn.call("plugin/start", json!({"plugin": plugin}), ASK_WAIT).await
    }

    /// A plugin asked `method`: only those the page may ask, and only a
    /// reading one from a read-only page (`Err` with HTTP's status then).
    pub async fn call(
        &self,
        plugin: &str,
        method: &str,
        params: Value,
        read_only: bool,
    ) -> Result<Answer, (u16, &'static str)> {
        let change = CHANGES.contains(&method);
        if !change && !READS.contains(&method) {
            return Err((400, "method: not one the page may ask"));
        }
        if change && read_only {
            return Err((403, "read-only: plugins are only looked at from here"));
        }
        let conn = match self.conn().await {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let wait = if change { ACT_WAIT } else { ASK_WAIT };
        let params = json!({"plugin": plugin, "method": method, "params": params});
        Ok(match conn.call("plugin/call", params, wait).await {
            Ok(mut a) => {
                self.shared.lock().unwrap().hand_over(plugin, method, &mut a);
                Ok(a)
            }
            Err(e) => Err(e),
        })
    }

    /// A log opened for the page: the stream already open for the same
    /// view, item and filter, or a new one. `{log, title, sources}`.
    pub async fn log_open(&self, plugin: &str, view: &str, item: Value, filter: Value) -> Answer {
        {
            let mut s = self.shared.lock().unwrap();
            let run = s.run;
            if let Some(l) = s.logs.iter_mut().find(|l| {
                l.same(plugin, view, &item, &filter) && l.ended.is_none() && l.run == run && l.stream.is_some()
            }) {
                l.read = Instant::now();
                return Ok(json!({"log": l.id, "title": l.title, "sources": l.sources}));
            }
        }
        let conn = self.conn().await?;
        let params =
            json!({"plugin": plugin, "method": "log/open", "params": {"view": view, "item": item, "filter": filter}});
        let a = conn.call("plugin/call", params, ASK_WAIT).await?;
        let Some(stream) = a["stream"].as_str().map(str::to_string) else {
            return Err(RpcError::new(-32603, "log/open: no stream in the answer"));
        };
        let mut s = self.shared.lock().unwrap();
        let run = s.run;
        // Opened by another page meanwhile: that one, this stream closed.
        if let Some(l) = s
            .logs
            .iter_mut()
            .find(|l| l.same(plugin, view, &item, &filter) && l.ended.is_none() && l.run == run && l.stream.is_some())
        {
            l.read = Instant::now();
            let id = l.id;
            let (title, sources) = (l.title.clone(), l.sources.clone());
            drop(s);
            let p = json!({"plugin": plugin, "method": "log/close", "params": {"stream": stream}});
            tokio::spawn(async move {
                let _ = conn.call("plugin/call", p, ASK_WAIT).await;
            });
            return Ok(json!({"log": id, "title": title, "sources": sources}));
        }
        // An ended one of the same: opened anew in its place.
        s.logs.retain(|l| !l.same(plugin, view, &item, &filter));
        s.next_log += 1;
        let id = s.next_log;
        s.logs.push(Log {
            id,
            plugin: plugin.to_string(),
            view: view.to_string(),
            item,
            filter,
            stream: Some(stream.clone()),
            run,
            opening: false,
            title: a.get("title").cloned().unwrap_or(Value::Null),
            sources: a.get("sources").cloned().unwrap_or(Value::Null),
            lines: VecDeque::new(),
            next: 1,
            ended: None,
            read: Instant::now(),
            last_time: None,
        });
        s.catch_up(plugin, &stream);
        Ok(json!({"log": id, "title": a.get("title"), "sources": a.get("sources")}))
    }

    /// A log's lines after number `after`: `{lines: [[n, time, level,
    /// source, text]], next, dropped, ended}`; None: no such log (closed:
    /// the page opens it again). A log whose stream went with its plugin
    /// or serve is opened again here, from its last line's time.
    pub async fn log_read(&self, id: u64, after: u64) -> Option<Value> {
        let reopen = {
            let mut s = self.shared.lock().unwrap();
            let run = s.run;
            let l = s.logs.iter_mut().find(|l| l.id == id)?;
            l.read = Instant::now();
            let stale = (l.stream.is_none() || l.run != run) && l.ended.is_none() && !l.opening;
            if stale {
                l.opening = true;
            }
            stale.then(|| (l.plugin.clone(), l.view.clone(), l.item.clone(), l.filter.clone(), l.last_time))
        };
        if let Some((plugin, view, item, filter, since)) = reopen {
            let mut params = json!({"view": view, "item": item, "filter": filter});
            if let Some(t) = since {
                params["since"] = json!(t);
            }
            let got = match self.conn().await {
                Ok(c) => {
                    c.call("plugin/call", json!({"plugin": plugin, "method": "log/open", "params": params}), ASK_WAIT)
                        .await
                }
                Err(e) => Err(e),
            };
            let mut s = self.shared.lock().unwrap();
            let run = s.run;
            let mut opened = None;
            if let Some(l) = s.logs.iter_mut().find(|l| l.id == id) {
                l.opening = false;
                if let Ok(a) = &got
                    && let Some(st) = a["stream"].as_str()
                {
                    l.stream = Some(st.to_string());
                    l.run = run;
                    opened = Some(st.to_string());
                }
            }
            if let Some(st) = opened {
                s.catch_up(&plugin, &st);
            }
        }
        let s = self.shared.lock().unwrap();
        let l = s.logs.iter().find(|l| l.id == id)?;
        let first = l.lines.front().map_or(l.next, |x| x.n);
        let lines: Vec<Value> = l
            .lines
            .iter()
            .filter(|x| x.n > after)
            .take(LOG_GIVEN)
            .map(|x| json!([x.n, x.time, x.level, x.source, x.text]))
            .collect();
        let next = lines.last().and_then(|x| x[0].as_u64()).unwrap_or(after.max(first.saturating_sub(1)));
        Some(json!({
            "lines": lines,
            "next": next,
            "dropped": after + 1 < first,
            "ended": l.ended,
            "title": l.title,
            "sources": l.sources,
        }))
    }

    /// The file a token stands for.
    pub fn file(&self, token: &str) -> Option<PathBuf> {
        self.shared.lock().unwrap().tokens.path(token)
    }

    /// An action's `tab`, by its token: (plugin, title, command). Given
    /// once: the token is gone after, so one confirm runs it once.
    pub fn tab(&self, token: &str) -> Option<(String, String, Vec<String>)> {
        let (plugin, tab, at) = self.shared.lock().unwrap().tabs.remove(token)?;
        if at.elapsed() >= TOKEN_LIFE {
            return None;
        }
        let command: Vec<String> =
            tab["command"].as_array()?.iter().map(|c| c.as_str().map(str::to_string)).collect::<Option<_>>()?;
        (!command.is_empty()).then(|| (plugin, tab["title"].as_str().unwrap_or("").to_string(), command))
    }
}

fn body(req: &Request) -> Option<Value> {
    serde_json::from_slice::<Value>(&req.body).ok().filter(Value::is_object)
}

/// A plugin's name as the page may give it.
fn plugin_of(v: &Value) -> Option<&str> {
    v["plugin"].as_str().filter(|p| !p.is_empty() && p.len() <= 100)
}

fn answered(a: Answer) -> Response {
    Response::json(match a {
        Ok(v) => json!({"result": v}).to_string(),
        Err(e) => json!({"error": e.json()}).to_string(),
    })
}

/// The page's requests under `/api/ut/plugins` (the key already checked).
pub async fn handle(req: &Request, state: &State) -> Response {
    let b = &state.plugins;
    let get = req.method == "GET";
    match (get, req.path.as_str()) {
        (true, "/api/ut/plugins") if req.param("peek") == Some("1") => {
            Response::json(json!({"available": b.peek().await}).to_string())
        }
        (true, "/api/ut/plugins") => Response::json(b.list().await.to_string()),
        (false, "/api/ut/plugins/start") => {
            let Some(v) = body(req) else { return Response::text(400, "a JSON object") };
            let Some(plugin) = plugin_of(&v) else { return Response::text(400, "plugin: its name") };
            answered(b.start(plugin).await)
        }
        (false, "/api/ut/plugins/call") => {
            let Some(v) = body(req) else { return Response::text(400, "a JSON object") };
            let (Some(plugin), Some(method)) = (plugin_of(&v), v["method"].as_str()) else {
                return Response::text(400, "plugin and method");
            };
            let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
            match b.call(plugin, method, params, state.read_only).await {
                Ok(a) => answered(a),
                Err((status, why)) => Response::text(status, why),
            }
        }
        (false, "/api/ut/plugins/log/open") => {
            let Some(v) = body(req) else { return Response::text(400, "a JSON object") };
            let (Some(plugin), Some(view)) = (plugin_of(&v), v["view"].as_str()) else {
                return Response::text(400, "plugin and view");
            };
            let item = v.get("item").cloned().unwrap_or(Value::Null);
            let filter = v.get("filter").cloned().unwrap_or(Value::Null);
            answered(b.log_open(plugin, view, item, filter).await)
        }
        (true, "/api/ut/plugins/log") => {
            let Some(id) = req.param("log").and_then(|n| n.parse::<u64>().ok()) else {
                return Response::text(400, "log: its number");
            };
            let after = req.param("after").and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
            match b.log_read(id, after).await {
                Some(v) => Response::json(v.to_string()),
                None => Response::text(404, "no such log (closed: open it again)"),
            }
        }
        (true, "/api/ut/plugins/file") => {
            let Some(path) = req.param("t").and_then(|t| b.file(t)) else {
                return Response::text(404, "no such file (its token is old: ask the plugin again)");
            };
            file(&path, req.param("view") == Some("1")).await
        }
        (false, "/api/ut/plugins/tab") => {
            if state.read_only {
                return Response::text(403, "read-only");
            }
            let Some(v) = body(req) else { return Response::text(400, "a JSON object") };
            let Some((plugin, title, command)) = v["t"].as_str().and_then(|t| b.tab(t)) else {
                return Response::text(404, "no such tab (its token is old: run the action again)");
            };
            let name = if title.is_empty() { plugin } else { format!("{plugin} {title}") };
            let mut argv = vec!["new-window".to_string(), "-d".into(), "-n".into(), name];
            if let Some(home) = dirs::home_dir() {
                argv.extend(["-c".into(), home.to_string_lossy().into_owned()]);
            }
            argv.push("--".into());
            argv.extend(command);
            let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
            match crate::client::query(&state.socket, &argv).await {
                Ok((0, _, _)) => Response::text(200, "opened"),
                Ok((_, _, err)) => Response::text(400, err.trim()),
                Err(e) => Response::text(500, &format!("{e:#}")),
            }
        }
        (true, _) | (false, _) => Response::text(404, "not found"),
    }
}

/// A file a token gave: to be shown (`view`), else whole as a download;
/// `FILE_MOST` at most.
async fn file(path: &Path, view: bool) -> Response {
    let size = match tokio::fs::metadata(path).await {
        Ok(m) if m.is_file() => m.len(),
        _ => return Response::text(404, "no such file (moved or deleted)"),
    };
    if size > FILE_MOST {
        return Response::text(413, "larger than 64 MB: open it on the computer");
    }
    if view {
        return super::preview::file(path).await;
    }
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let mut r = Response::new(200, "application/octet-stream", bytes);
            r.headers.push(("Content-Disposition", crate::share::disposition(&name)));
            r
        }
        Err(e) => Response::text(500, &format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// A stand-in serve on an in-memory pipe, answering by `answer`
    /// (method, params) → its result, an error, or nothing at all; what it
    /// is to say of its own accord is sent on the channel it gives back.
    /// Counts the times it was started.
    struct Fake {
        launch: Launch,
        starts: Arc<AtomicU64>,
        say: Arc<StdMutex<Option<mpsc::UnboundedSender<String>>>>,
        asked: Arc<StdMutex<Vec<(String, Value)>>>,
    }

    type Answerer = Arc<dyn Fn(&str, &Value) -> Option<Answer> + Send + Sync>;

    /// Said to the fake: it ends.
    const END: &str = "\u{0}end";

    fn fake(answer: Answerer) -> Fake {
        let starts = Arc::new(AtomicU64::new(0));
        let say: Arc<StdMutex<Option<mpsc::UnboundedSender<String>>>> = Arc::default();
        let asked: Arc<StdMutex<Vec<(String, Value)>>> = Arc::default();
        let (st, sy, ak) = (starts.clone(), say.clone(), asked.clone());
        let launch: Launch = Arc::new(move || -> Launched {
            let (answer, starts, say, asked) = (answer.clone(), st.clone(), sy.clone(), ak.clone());
            Box::pin(async move {
                starts.fetch_add(1, Ordering::SeqCst);
                let (ours, theirs) = tokio::io::duplex(1 << 20);
                let (their_read, mut their_write) = tokio::io::split(theirs);
                let (our_read, our_write) = tokio::io::split(ours);
                let (tx, mut rx) = mpsc::unbounded_channel::<String>();
                *say.lock().unwrap() = Some(tx.clone());
                // Out: what it answers and what it says; `END` ends it (its
                // output closed, as when the process ends).
                tokio::spawn(async move {
                    while let Some(l) = rx.recv().await {
                        if l == END || their_write.write_all(format!("{l}\n").as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    let _ = their_write.shutdown().await;
                });
                // In: each request answered (or not); after the `delay` its
                // params ask for (ms), so answers can pass each other.
                tokio::spawn(async move {
                    let mut lines = BufReader::new(their_read).lines();
                    while let Ok(Some(l)) = lines.next_line().await {
                        let v: Value = serde_json::from_str(&l).unwrap();
                        let m = v["method"].as_str().unwrap().to_string();
                        asked.lock().unwrap().push((m.clone(), v["params"].clone()));
                        let out = match answer(&m, &v["params"]) {
                            Some(Ok(r)) => json!({"jsonrpc": "2.0", "id": v["id"], "result": r}),
                            Some(Err(e)) => json!({"jsonrpc": "2.0", "id": v["id"], "error": e.json()}),
                            None => continue,
                        };
                        let delay = v["params"]["params"]["delay"].as_u64().unwrap_or(0);
                        let tx = tx.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(delay)).await;
                            let _ = tx.send(out.to_string());
                        });
                    }
                });
                Ok(Pipes { from: Box::new(our_read), to: Box::new(our_write), child: None })
            })
        });
        Fake { launch, starts, say, asked }
    }

    fn hello_and(rest: impl Fn(&str, &Value) -> Option<Answer> + Send + Sync + 'static) -> Answerer {
        Arc::new(move |m, p| match m {
            "hello" => Some(Ok(json!({"bridge": 1, "ut": "0.41.0", "protocol": 1}))),
            _ => rest(m, p),
        })
    }

    fn say(f: &Fake, method: &str, params: Value) {
        let line = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string();
        f.say.lock().unwrap().as_ref().unwrap().send(line).unwrap();
    }

    async fn settle() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    /// A serve that speaks another bridge is not used: the page is told
    /// there are no plugins, and it is not started again at once.
    #[tokio::test]
    async fn another_bridge_is_not_used() {
        let f = fake(Arc::new(|m, _| match m {
            "hello" => Some(Ok(json!({"bridge": 2, "ut": "0.50.0"}))),
            _ => Some(Ok(json!({"plugins": []}))),
        }));
        let b = Bridge::new(f.launch.clone());
        let l = b.list().await;
        assert_eq!(l["available"], false, "{l}");
        assert!(l["why"].as_str().unwrap().contains("bridge 2"), "{l}");
        let l = b.list().await;
        assert_eq!(l["available"], false);
        assert_eq!(f.starts.load(Ordering::SeqCst), 1, "not started again at once");
    }

    /// No `ut`: nothing, said why; looked for again only later.
    #[tokio::test]
    async fn no_ut_is_no_plugins() {
        let starts = Arc::new(AtomicU64::new(0));
        let s = starts.clone();
        let launch: Launch = Arc::new(move || -> Launched {
            s.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(NotStarted::NoUt("no UnifyTerm `ut` found".into())) })
        });
        let b = Bridge::new(launch);
        assert_eq!(b.list().await, json!({"available": false, "why": "no UnifyTerm `ut` found"}));
        b.list().await;
        assert_eq!(starts.load(Ordering::SeqCst), 1, "looked for again only after LOOK_AGAIN");
    }

    /// Peeking says whether there are plugins to show: from what the last
    /// list said, asking serve only when nothing is known; none and no `ut`
    /// are both "no".
    #[tokio::test]
    async fn a_peek_says_from_the_last_list() {
        let f = fake(hello_and(|m, _| match m {
            "plugins/list" => Some(Ok(json!({"plugins": [{"name": "procs", "state": "stopped"}]}))),
            _ => None,
        }));
        let b = Bridge::new(f.launch.clone());
        assert!(b.peek().await);
        assert!(b.peek().await);
        let lists = || f.asked.lock().unwrap().iter().filter(|(m, _)| m == "plugins/list").count();
        assert_eq!(lists(), 1, "the second peek is answered from the first");
        b.list().await;
        assert_eq!(lists(), 2);

        let none = fake(hello_and(|m, _| match m {
            "plugins/list" => Some(Ok(json!({"plugins": []}))),
            _ => None,
        }));
        assert!(!Bridge::new(none.launch.clone()).peek().await, "serve with no plugins: nothing to show");

        let starts = Arc::new(AtomicU64::new(0));
        let s = starts.clone();
        let launch: Launch = Arc::new(move || -> Launched {
            s.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(NotStarted::NoUt("no UnifyTerm `ut` found".into())) })
        });
        let b = Bridge::new(launch);
        assert!(!b.peek().await);
        assert!(!b.peek().await);
        assert_eq!(starts.load(Ordering::SeqCst), 1, "no ut: not looked for again before LOOK_AGAIN");
    }

    /// serve that ends is started again in a moment: a peek meanwhile still
    /// says there are plugins (the page keeps its Plugins place).
    #[tokio::test]
    async fn a_serve_that_ended_is_not_no_plugins() {
        let f = fake(hello_and(|m, _| match m {
            "plugins/list" => Some(Ok(json!({"plugins": [{"name": "procs", "state": "running"}]}))),
            _ => None,
        }));
        let b = Bridge::new(f.launch.clone());
        assert!(b.peek().await);
        f.say.lock().unwrap().as_ref().unwrap().send(END.into()).unwrap();
        settle().await;
        let l = b.list().await;
        assert_eq!(l["available"], false, "{l}");
        assert!(b.peek().await, "ended is not none");
        assert_eq!(f.starts.load(Ordering::SeqCst), 1, "not started again before its wait");
    }

    /// Answers find their requests by id, whatever order they come in.
    #[tokio::test]
    async fn answers_find_their_requests_out_of_order() {
        let f = fake(hello_and(|m, p| match m {
            "plugin/call" => Some(Ok(json!({"rows": [{"id": p["params"]["view"]}]}))),
            _ => None,
        }));
        let b = Bridge::new(f.launch.clone());
        b.conn().await.unwrap();
        // The slow one asked first, answered after the fast one.
        let order = Arc::new(StdMutex::new(Vec::new()));
        let ask = |view: &'static str, delay: u64| {
            let (b, order) = (b.clone(), order.clone());
            async move {
                let a = b.call("p", "rows/list", json!({"view": view, "delay": delay}), false).await;
                order.lock().unwrap().push(view);
                a
            }
        };
        let (slow, fast) = tokio::join!(ask("slow", 300), ask("fast", 0));
        assert_eq!(slow.unwrap().unwrap()["rows"][0]["id"], "slow");
        assert_eq!(fast.unwrap().unwrap()["rows"][0]["id"], "fast");
        assert_eq!(*order.lock().unwrap(), ["fast", "slow"], "answered out of order");
    }

    /// The page asks only what it may: a changing method from a read-only
    /// page, a method off the lists, and logs by `call` never reach serve.
    #[tokio::test]
    async fn only_what_the_page_may_ask_reaches_serve() {
        let f = fake(hello_and(|_, _| Some(Ok(json!({"note": "done"})))));
        let b = Bridge::new(f.launch.clone());
        assert_eq!(b.call("p", "action/run", json!({}), true).await.unwrap_err().0, 403);
        assert_eq!(b.call("p", "sources/remove", json!({}), true).await.unwrap_err().0, 403);
        for m in ["tool/call", "initialize", "shutdown", "log/open", "log/close", "sources/propose"] {
            assert_eq!(b.call("p", m, json!({}), false).await.unwrap_err().0, 400, "{m}");
        }
        assert!(f.asked.lock().unwrap().is_empty(), "serve never started for them");
        assert_eq!(b.call("p", "rows/list", json!({}), true).await.unwrap().unwrap()["note"], "done", "reading is");
        assert_eq!(b.call("p", "action/run", json!({}), false).await.unwrap().unwrap()["note"], "done");
        let asked = f.asked.lock().unwrap().clone();
        let calls: Vec<&str> =
            asked.iter().filter(|(m, _)| m == "plugin/call").map(|(_, p)| p["method"].as_str().unwrap()).collect();
        assert_eq!(calls, ["rows/list", "action/run"]);
    }

    /// serve's error (an action to confirm) reaches the page whole, its
    /// data with it.
    #[tokio::test]
    async fn an_error_reaches_the_page_whole() {
        let f = fake(hello_and(|_, _| {
            Some(Err(RpcError { code: -32005, message: "confirm".into(), data: Some(json!({"confirm": "End 3?"})) }))
        }));
        let b = Bridge::new(f.launch.clone());
        let e = b.call("procs", "action/run", json!({"action": "end"}), false).await.unwrap().unwrap_err();
        assert_eq!((e.code, e.data), (-32005, Some(json!({"confirm": "End 3?"}))));
    }

    /// A path in an answer reaches the page as a token, never as itself;
    /// the token gives the file back. Paths in text stay text.
    #[tokio::test]
    async fn paths_reach_the_page_as_tokens() {
        let dir = std::env::temp_dir().join(format!("keepane-plugins-tokens-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let shot = dir.join("shot.png");
        std::fs::write(&shot, b"\x89PNG").unwrap();
        let p = shot.to_string_lossy().into_owned();
        let p2 = p.clone();
        let f = fake(hello_and(move |_, q| {
            Some(Ok(match q["method"].as_str().unwrap() {
                "row/get" => json!({"title": "a", "file": p2, "text": format!("see {p2}")}),
                "action/run" => json!({"preview": p2,
                                        "opens": [{"url": "https://x.y", "local": false}, {"path": p2}]}),
                _ => json!({"path": p2}),
            }))
        }));
        let b = Bridge::new(f.launch.clone());
        let row = b.call("files", "row/get", json!({}), false).await.unwrap().unwrap();
        let t = row["file"].as_str().unwrap();
        assert!(t.ends_with("/shot.png") && !t.contains(&*dir.to_string_lossy()), "{t}");
        assert_eq!(b.file(t), Some(shot.clone()), "the token gives the file");
        assert_eq!(row["text"], format!("see {p}"), "a path in text stays text");
        let got = b.call("files", "file/get", json!({}), false).await.unwrap().unwrap();
        assert_eq!(b.file(got["path"].as_str().unwrap()), Some(shot.clone()));
        let ran = b.call("files", "action/run", json!({}), false).await.unwrap().unwrap();
        assert_eq!(b.file(ran["preview"].as_str().unwrap()), Some(shot.clone()));
        assert_eq!(ran["opens"][0]["url"], "https://x.y", "a link stays a link");
        assert_eq!(b.file(ran["opens"][1]["path"].as_str().unwrap()), Some(shot.clone()));
        assert_eq!(b.file(&p), None, "a path is not a token");
        assert_eq!(b.file("made-up/shot.png"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Markdown comes with its HTML made here, its own HTML escaped.
    #[tokio::test]
    async fn markdown_comes_with_its_html() {
        let f = fake(hello_and(|_, _| {
            Some(Ok(json!({"messages": [
                {"id": "1", "text": "**hi** <script>x</script>", "format": "markdown"},
                {"id": "2", "text": "plain"}
            ]})))
        }));
        let b = Bridge::new(f.launch.clone());
        let t = b.call("feishu", "thread/get", json!({}), false).await.unwrap().unwrap();
        let html = t["messages"][0]["html"].as_str().unwrap();
        assert!(html.contains("<strong>hi</strong>") && html.contains("&lt;script&gt;"), "{html}");
        assert!(t["messages"][1].get("html").is_none());
    }

    /// An action's `tab` is kept under a token: only that command, by it.
    #[tokio::test]
    async fn a_tab_is_kept_under_a_token() {
        let f = fake(hello_and(|_, _| {
            Some(Ok(json!({"tab": {"title": "shell", "command": ["docker", "exec", "-it", "web", "sh"]}})))
        }));
        let b = Bridge::new(f.launch.clone());
        let a = b.call("docker", "action/run", json!({}), false).await.unwrap().unwrap();
        let t = a["tab"]["t"].as_str().unwrap();
        assert_eq!(
            b.tab(t),
            Some(("docker".into(), "shell".into(), ["docker", "exec", "-it", "web", "sh"].map(String::from).to_vec()))
        );
        assert_eq!(b.tab(t), None, "given once");
        assert_eq!(b.tab("made-up"), None);
    }

    /// One stream for the pages that open the same log; lines before the
    /// open's answer kept; read by number; another stream's lines not taken.
    #[tokio::test]
    async fn pages_share_a_log_and_read_it_by_number() {
        let f = fake(hello_and(|m, p| match (m, p["method"].as_str()) {
            ("plugin/call", Some("log/open")) => Some(Ok(json!({"stream": "s1", "title": "web", "sources": null}))),
            ("plugin/call", Some("log/close")) => Some(Ok(json!({}))),
            _ => None,
        }));
        let b = Bridge::new(f.launch.clone());
        // serve up, then the lines that will beat the answer.
        b.conn().await.unwrap();
        let line = |n: i64| json!({"time": 1000 + n, "text": format!("line {n}"), "level": "info"});
        say(
            &f,
            "plugin/notice",
            json!({"plugin": "docker", "method": "log/lines", "params": {"stream": "s1", "lines": [line(1)]}}),
        );
        settle().await;
        let a = b.log_open("docker", "logs", json!("web"), Value::Null).await.unwrap();
        let again = b.log_open("docker", "logs", json!("web"), Value::Null).await.unwrap();
        assert_eq!(a["log"], again["log"], "one stream for both");
        let opens = f.asked.lock().unwrap().iter().filter(|(_, p)| p["method"] == "log/open").count();
        assert_eq!(opens, 1);
        let id = a["log"].as_u64().unwrap();
        say(
            &f,
            "plugin/notice",
            json!({"plugin": "docker", "method": "log/lines", "params": {"stream": "s1", "lines": [line(2), line(3)]}}),
        );
        say(
            &f,
            "plugin/notice",
            json!({"plugin": "docker", "method": "log/lines", "params": {"stream": "other", "lines": [line(9)]}}),
        );
        settle().await;
        let r = b.log_read(id, 0).await.unwrap();
        let texts: Vec<&str> = r["lines"].as_array().unwrap().iter().map(|l| l[4].as_str().unwrap()).collect();
        assert_eq!(texts, ["line 1", "line 2", "line 3"], "the early line first; another stream's not");
        assert_eq!(r["next"], 3);
        let r = b.log_read(id, 2).await.unwrap();
        assert_eq!(r["lines"].as_array().unwrap().len(), 1, "after number 2: one");
        let r = b.log_read(id, 3).await.unwrap();
        assert_eq!((r["lines"].as_array().unwrap().len(), r["next"].as_u64()), (0, Some(3)), "nothing new");
        say(
            &f,
            "plugin/notice",
            json!({"plugin": "docker", "method": "log/ended", "params": {"stream": "s1", "why": "container stopped"}}),
        );
        settle().await;
        assert_eq!(b.log_read(id, 3).await.unwrap()["ended"], "container stopped");
    }

    /// The oldest lines go past `LOG_LINES`, and a page behind them is
    /// told so.
    #[tokio::test]
    async fn a_long_log_keeps_its_last_lines() {
        let f = fake(hello_and(|m, p| match (m, p["method"].as_str()) {
            ("plugin/call", Some("log/open")) => Some(Ok(json!({"stream": "s"}))),
            _ => None,
        }));
        let b = Bridge::new(f.launch.clone());
        let id = b.log_open("syslog", "log", Value::Null, Value::Null).await.unwrap()["log"].as_u64().unwrap();
        for k in 0..11 {
            let lines: Vec<Value> = (0..1000).map(|i| json!({"time": k * 1000 + i, "text": "x"})).collect();
            say(
                &f,
                "plugin/notice",
                json!({"plugin": "syslog", "method": "log/lines", "params": {"stream": "s", "lines": lines}}),
            );
        }
        for _ in 0..50 {
            if b.log_read(id, 0).await.unwrap()["lines"][0][0] == 1001 {
                break;
            }
            settle().await;
        }
        let r = b.log_read(id, 0).await.unwrap();
        assert_eq!(r["dropped"], true, "the first 1000 are gone");
        assert_eq!(r["lines"][0][0], 1001, "the oldest kept is number 1001");
        assert_eq!(r["lines"].as_array().unwrap().len(), LOG_GIVEN, "given LOG_GIVEN at a time");
        assert_eq!(b.log_read(id, 9000).await.unwrap()["dropped"], false);
    }

    /// serve started again: a log is opened again from its last line's
    /// time, and goes on.
    #[tokio::test]
    async fn a_log_goes_on_after_serve_starts_again() {
        let f = fake(hello_and(|m, p| match (m, p["method"].as_str()) {
            ("plugin/call", Some("log/open")) => Some(Ok(json!({"stream": "s"}))),
            _ => None,
        }));
        let b = Bridge::new(f.launch.clone());
        let id = b.log_open("docker", "logs", json!("web"), Value::Null).await.unwrap()["log"].as_u64().unwrap();
        say(
            &f,
            "plugin/notice",
            json!({"plugin": "docker", "method": "log/lines", "params": {"stream": "s", "lines": [{"time": 5000, "text": "a"}]}}),
        );
        settle().await;
        assert_eq!(b.log_read(id, 0).await.unwrap()["lines"].as_array().unwrap().len(), 1);
        // The plugin went away and came back.
        say(&f, "plugin/state", json!({"name": "docker", "state": "starting"}));
        settle().await;
        b.log_read(id, 1).await.unwrap();
        let opens: Vec<Value> = f
            .asked
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, p)| p["method"] == "log/open")
            .map(|(_, p)| p["params"].clone())
            .collect();
        assert_eq!(opens.len(), 2, "{opens:?}");
        assert_eq!(opens[1]["since"], 5000, "from its last line's time");
        say(
            &f,
            "plugin/notice",
            json!({"plugin": "docker", "method": "log/lines", "params": {"stream": "s", "lines": [{"time": 6000, "text": "b"}]}}),
        );
        settle().await;
        let r = b.log_read(id, 1).await.unwrap();
        assert_eq!(r["lines"][0][4], "b", "goes on after it");
        assert_eq!(r["lines"][0][0], 2, "its numbers go on");
    }

    /// serve gone: what waits for an answer is answered; the next request
    /// waits `FIRST_WAIT` before starting it again.
    #[tokio::test]
    async fn requests_waiting_on_an_ended_serve_are_answered() {
        let f = fake(hello_and(|_, _| None));
        let b = Bridge::new(f.launch.clone());
        b.conn().await.unwrap();
        let waiting = tokio::spawn({
            let b = b.clone();
            async move { b.call("p", "rows/list", json!({}), false).await }
        });
        settle().await;
        // serve's output closed: as when it ends.
        f.say.lock().unwrap().as_ref().unwrap().send(END.into()).unwrap();
        let e = tokio::time::timeout(Duration::from_secs(5), waiting).await.unwrap().unwrap().unwrap().unwrap_err();
        assert_eq!(e.code, ENDED, "{e:?}");
        let l = b.list().await;
        assert_eq!((l["available"].as_bool(), l["why"].as_str()), (Some(false), Some("ut plugin serve ended")));
        assert_eq!(f.starts.load(Ordering::SeqCst), 1, "not started again before FIRST_WAIT");
    }

    /// `view/changed` and a plugin's `status` are kept for the page's next
    /// look.
    #[tokio::test]
    async fn what_was_heard_is_kept_for_the_page() {
        let f = fake(hello_and(|m, _| {
            (m == "plugins/list").then(|| Ok(json!({"plugins": [{"name": "rss", "state": "running"}]})))
        }));
        let b = Bridge::new(f.launch.clone());
        assert_eq!(b.list().await["available"], true);
        say(&f, "plugin/notice", json!({"plugin": "rss", "method": "view/changed", "params": {"view": "feeds"}}));
        say(&f, "plugin/notice", json!({"plugin": "rss", "method": "view/changed", "params": {"view": "feeds"}}));
        say(
            &f,
            "plugin/notice",
            json!({"plugin": "rss", "method": "status", "params": {"text": "synced 10:42", "tone": "green"}}),
        );
        say(&f, "plugin/notice", json!({"plugin": "rss", "method": "badge", "params": {"count": 3}}));
        settle().await;
        let l = b.list().await;
        assert_eq!(l["changed"]["rss"]["feeds"], 2, "{l}");
        assert_eq!(l["status"]["rss"]["text"], "synced 10:42");
        assert_eq!(l["ut"], "0.41.0");
        assert_eq!(l["plugins"][0]["name"], "rss");
    }

    /// Every path field UnifyTerm's schema marks (`"x-ut-path": true`) in an
    /// answer the page may ask for is in `PATH_FIELDS`, and no other: read
    /// from the schema itself (web/src/plugins/schema.json, a copy of
    /// UnifyTerm's docs/plugin-schema.json), so a new one is not missed.
    #[test]
    fn path_fields_are_the_schemas() {
        fn ways(schema: &Value, node: &Value, way: &mut Vec<String>, seen: &mut Vec<String>, out: &mut Vec<String>) {
            if let Some(r) = node["$ref"].as_str() {
                if seen.iter().any(|s| s == r) {
                    return;
                }
                let name = r.trim_start_matches("#/$defs/");
                seen.push(r.to_string());
                ways(schema, &schema["$defs"][name], way, seen, out);
                seen.pop();
                return;
            }
            if node["x-ut-path"] == true {
                out.push(way.join("."));
            }
            for (k, v) in node["properties"].as_object().into_iter().flatten() {
                way.push(k.clone());
                ways(schema, v, way, seen, out);
                way.pop();
            }
            if node["items"].is_object() {
                way.push("[]".into());
                ways(schema, &node["items"], way, seen, out);
                way.pop();
            }
            for v in ["anyOf", "oneOf", "allOf"].iter().filter_map(|k| node[*k].as_array()).flatten() {
                ways(schema, v, way, seen, out);
            }
        }
        let schema: Value = serde_json::from_str(include_str!("../../web/src/plugins/schema.json")).unwrap();
        let mut want = Vec::new();
        for m in READS.iter().chain(CHANGES) {
            // `action/run` through the bridge answers more than the plugin's.
            let answer =
                if *m == "action/run" { &schema["x-bridge-action-answer"] } else { &schema["x-methods"][*m]["result"] };
            assert!(!answer.is_null(), "{m} is in the schema");
            let mut found = Vec::new();
            ways(&schema, answer, &mut Vec::new(), &mut Vec::new(), &mut found);
            want.extend(found.into_iter().map(|w| format!("{m} {w}")));
        }
        let mut have: Vec<String> = PATH_FIELDS.iter().map(|(m, w)| format!("{m} {}", w.join("."))).collect();
        want.sort();
        have.sort();
        assert_eq!(have, want);
    }
}
