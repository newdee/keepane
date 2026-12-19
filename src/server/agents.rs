//! The agents in the panes: what each has used and cost so far, how full
//! its context is, how busy its processes are (`list-agents`, the `agent_*`
//! formats, the dashboard, the page). Only agents keepane runs: a pane's
//! process, or one under it, that is Claude Code, Codex, pi or Cursor CLI
//! (its CPU and memory only).
//!
//! The numbers come from the transcripts each agent writes for its work in
//! a directory (read as they grow, from where the last read stopped) and
//! from the process table; a token's price from `prices` (pi says its own
//! cost). A look takes a moment (files, processes), so it runs on a thread
//! of its own, every two seconds, and the server keeps the last answer.

use super::layout::PaneId;
use super::prices::Prices;
use super::{Event, Server};
use crate::format::{human_count, human_dollars};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How often the panes' agents are looked at.
const EVERY: Duration = Duration::from_secs(2);
/// The turns of each agent its trace keeps.
const TRACE_TURNS: usize = 20;

/// The agents keepane reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    Claude,
    Codex,
    Pi,
    /// Cursor CLI: known by its process only. Its chats are not read: no
    /// tokens, cost or trace, its CPU and memory only.
    Cursor,
    /// An agent of a definition file (docs/design/agent-defs.md), by its
    /// number (`agentdef::intern`): known by its process and its hooks;
    /// no transcript is read, as for Cursor.
    Defined(u16),
}

impl Kind {
    /// As the formats and `list-agents` write it.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Claude => "claude",
            Kind::Codex => "codex",
            Kind::Pi => "pi",
            Kind::Cursor => "cursor",
            Kind::Defined(i) => crate::agentdef::interned(i),
        }
    }

    /// Whether keepane reads its transcripts: its tokens, cost, tools,
    /// turns and trace are known. Cursor's and a defined agent's are not;
    /// unknown, not none.
    pub fn read(self) -> bool {
        matches!(self, Kind::Claude | Kind::Codex | Kind::Pi)
    }

    /// Its definition, for a defined agent (as loaded now).
    pub fn def(self) -> Option<crate::agentdef::Def> {
        let Kind::Defined(i) = self else { return None };
        crate::agentdef::current().get(crate::agentdef::interned(i)).cloned()
    }

    /// The agent a process is: by its program's name, or, for one a script
    /// runner runs (node, bun), by what its command line runs. Either path
    /// separator, on any system. Cursor CLI's new name, `agent`, is too
    /// common a word to go by alone: it runs from Cursor's own folder
    /// (`cursor-agent`), as does the node that runs its script. Then the
    /// agents of definition files, by their programs and command lines.
    pub fn of(name: &str, command_line: impl FnOnce() -> Option<String>) -> Option<Kind> {
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
        let stem = base.strip_suffix(".exe").unwrap_or(&base);
        let defined = |line: Option<String>| {
            let reg = crate::agentdef::current();
            reg.of_process(name, || line).map(|d| Kind::Defined(crate::agentdef::intern(&d.name)))
        };
        match stem {
            "claude" => return Some(Kind::Claude),
            "codex" => return Some(Kind::Codex),
            "pi" => return Some(Kind::Pi),
            "cursor-agent" => return Some(Kind::Cursor),
            "node" | "bun" | "deno" | "agent" | "cmd" => {}
            _ => return defined(None),
        }
        let line = command_line()?;
        let lower = line.to_ascii_lowercase().replace('\\', "/");
        if stem == "cmd" {
            // Only a defined agent's shim runs through cmd.exe.
            return defined(Some(line));
        }
        if lower.contains("@anthropic-ai/claude-code") || lower.contains("/claude-code/") {
            Some(Kind::Claude)
        } else if lower.contains("@openai/codex") {
            Some(Kind::Codex)
        } else if lower.contains("pi-coding-agent") {
            Some(Kind::Pi)
        } else if lower.contains("cursor-agent") {
            Some(Kind::Cursor)
        } else {
            defined(Some(line))
        }
    }
}

/// Tokens by what was done with them: sent fresh, read from the cache,
/// written to it (of those, kept an hour), received.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub cache_write_1h: u64,
    pub output: u64,
}

impl Tokens {
    /// All of them, each counted once. (Numbers a transcript gives are the
    /// agent's to write: sums saturate rather than overflow.)
    pub fn total(&self) -> u64 {
        self.input.saturating_add(self.cache_read).saturating_add(self.cache_write).saturating_add(self.output)
    }

    fn add(&mut self, o: &Tokens) {
        self.input = self.input.saturating_add(o.input);
        self.cache_read = self.cache_read.saturating_add(o.cache_read);
        self.cache_write = self.cache_write.saturating_add(o.cache_write);
        self.cache_write_1h = self.cache_write_1h.saturating_add(o.cache_write_1h);
        self.output = self.output.saturating_add(o.output);
    }

    /// What `now` has that `self` had not: each count's growth. A count
    /// that went down means the totals began again: then all of `now`.
    fn since(&self, now: &Tokens) -> Tokens {
        let down = now.input < self.input
            || now.cache_read < self.cache_read
            || now.cache_write < self.cache_write
            || now.output < self.output;
        if down {
            return *now;
        }
        Tokens {
            input: now.input - self.input,
            cache_read: now.cache_read - self.cache_read,
            cache_write: now.cache_write - self.cache_write,
            cache_write_1h: now.cache_write_1h.saturating_sub(self.cache_write_1h),
            output: now.output - self.output,
        }
    }
}

/// How much of an agent's plan's limits is used, as it says (Codex's
/// `rate_limits`): its main window (five hours) and its second (a week).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub primary: Option<LimitWindow>,
    pub secondary: Option<LimitWindow>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimitWindow {
    pub used_percent: f64,
    pub window_minutes: Option<u64>,
    /// When it starts again, seconds since 1970.
    pub resets_at: Option<i64>,
}

impl LimitWindow {
    /// Codex's `{"used_percent", "window_minutes", "resets_at"}` (older:
    /// `resets_in_seconds`, from the line's time).
    fn of(v: &Value, at: i64) -> Option<LimitWindow> {
        let used = v["used_percent"].as_f64()?;
        let resets_at =
            v["resets_at"].as_i64().or_else(|| v["resets_in_seconds"].as_i64().map(|s| at.saturating_add(s)));
        Some(LimitWindow { used_percent: used, window_minutes: v["window_minutes"].as_u64(), resets_at })
    }

    fn json(&self) -> Value {
        serde_json::json!({
            "used_percent": self.used_percent,
            "window_minutes": self.window_minutes,
            "resets_at": self.resets_at,
        })
    }
}

impl Limits {
    /// `34%/12%`: each window's share used, rounded; empty when none known.
    pub fn text(&self) -> String {
        let pct = |w: &Option<LimitWindow>| w.map(|w| format!("{:.0}%", w.used_percent));
        match (pct(&self.primary), pct(&self.secondary)) {
            (Some(a), Some(b)) => format!("{a}/{b}"),
            (Some(a), None) | (None, Some(a)) => a,
            (None, None) => String::new(),
        }
    }

    fn json(&self) -> Value {
        serde_json::json!({
            "primary": self.primary.map(|w| w.json()),
            "secondary": self.secondary.map(|w| w.json()),
        })
    }
}

/// What an agent's transcripts add up to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// The model of the last reply.
    pub model: String,
    pub tokens: Tokens,
    /// The same tokens, by the model that used them (each at its price).
    pub by_model: BTreeMap<String, Tokens>,
    /// What the agent itself says its replies cost (pi), summed; None for
    /// one that does not say.
    pub cost: Option<f64>,
    /// The tokens the last reply was given (its context), and the model's
    /// window when the agent says it (Codex).
    pub context: u64,
    pub window: Option<u64>,
    /// What of the context the agent does not count as used (Codex: 12000,
    /// its own figure for what any session starts with), so the share is
    /// the one it shows.
    pub context_base: u64,
    /// Its plan's limits, when it says them (Codex).
    pub limits: Option<Limits>,
    /// The running totals last read (Codex), for what each new one adds.
    pub running: Tokens,
    /// Tools called, replies made.
    pub tools: u64,
    pub turns: u64,
    /// The last turn it tells of: running or over, and when.
    pub turn: Option<Turn>,
}

/// A turn of the agent's as its transcript tells it: begun (`over` none),
/// or over, done or broken off by the person; when, as the line says (the
/// time it was read when the line does not say).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub over: Option<TurnEnd>,
    pub at: chrono::DateTime<chrono::Local>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEnd {
    Done,
    Interrupted,
}

/// A transcript line's time, else now.
fn line_time(v: &Value) -> chrono::DateTime<chrono::Local> {
    v["timestamp"]
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map_or_else(chrono::Local::now, |t| t.with_timezone(&chrono::Local))
}

impl Usage {
    /// `other`'s counts added to these; with `latest`, its model and
    /// context taken too (it is the newer of the agent's own transcripts,
    /// not a helper's).
    fn add(&mut self, other: &Usage, latest: bool) {
        self.tokens.add(&other.tokens);
        for (m, t) in &other.by_model {
            self.by_model.entry(m.clone()).or_default().add(t);
        }
        self.tools += other.tools;
        self.turns += other.turns;
        self.cost = match (self.cost, other.cost) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
        };
        if latest && !other.model.is_empty() {
            self.model = other.model.clone();
            self.context = other.context;
            self.window = other.window;
            self.context_base = other.context_base;
        }
        if latest && other.limits.is_some() {
            self.limits = other.limits;
        }
        // The agent's own turns (not a helper's), the latest of its
        // transcripts'.
        if latest && other.turn.is_some_and(|o| self.turn.is_none_or(|s| o.at >= s.at)) {
            self.turn = other.turn;
        }
    }

    /// Dollars: the agent's own figure, else each model's tokens at its
    /// price (nothing used yet: 0); None when it says none and no model it
    /// used is priced (or there is no list). With it, whether some tokens
    /// went unpriced (a model not on the list): the cost is then of the
    /// rest, at least that much.
    pub fn priced(&self, prices: Option<&Prices>) -> (Option<f64>, bool) {
        if self.cost.is_some() {
            return (self.cost, false);
        }
        let used: Vec<(&String, &Tokens)> = self.by_model.iter().filter(|(_, t)| t.total() > 0).collect();
        if used.is_empty() {
            return (Some(0.0), false);
        }
        let Some(prices) = prices else { return (None, false) };
        let priced: Vec<f64> = used.iter().filter_map(|(m, t)| prices.of(m).map(|p| p.cost(t))).collect();
        let partial = priced.len() < used.len();
        if priced.is_empty() { (None, false) } else { (Some(priced.iter().sum()), partial) }
    }

    /// One reply's tokens, under its model (or the last one named).
    fn count(&mut self, model: Option<&str>, t: Tokens) {
        if let Some(m) = model.filter(|m| !m.is_empty()) {
            self.model = m.to_string();
        }
        self.tokens.add(&t);
        self.by_model.entry(self.model.clone()).or_default().add(&t);
    }
}

fn n(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// One line of a transcript into `u`. `seen` keeps the replies counted: a
/// Claude reply comes as several lines (its thinking, its text, each tool
/// call), each carrying the same usage.
pub fn feed(kind: Kind, line: &str, u: &mut Usage, seen: &mut HashSet<String>) {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    match kind {
        Kind::Claude => claude(&v, u, seen),
        Kind::Codex => codex(&v, u),
        Kind::Pi => pi(&v, u),
        Kind::Cursor | Kind::Defined(_) => {}
    }
}

fn claude(v: &Value, u: &mut Usage, seen: &mut HashSet<String>) {
    if let Some(m) = claude_model_named(v) {
        u.model = m;
        return;
    }
    if v["type"] == "user" {
        claude_turn(v, u);
        return;
    }
    if v["type"] != "assistant" {
        return;
    }
    let m = &v["message"];
    // A reply that ends the turn (not one that calls a tool and goes on).
    if matches!(m["stop_reason"].as_str(), Some("end_turn" | "stop_sequence" | "max_tokens")) {
        u.turn = Some(Turn { over: Some(TurnEnd::Done), at: line_time(v) });
    }
    // Each line holds its own blocks: its tool calls count, whatever line.
    u.tools += m["content"].as_array().map_or(0, |c| c.iter().filter(|b| b["type"] == "tool_use").count() as u64);
    let id = m["id"].as_str().or_else(|| v["uuid"].as_str()).unwrap_or_default();
    if !seen.insert(id.to_string()) {
        return;
    }
    // The real counts are per iteration when there are any (the top level
    // reads 0 then); the context is the last one's. A reply keepane's agent
    // made up itself (`<synthetic>`) used no model.
    let usage = &m["usage"];
    let parts: Vec<&Value> = match usage["iterations"].as_array() {
        Some(it) if !it.is_empty() => it.iter().collect(),
        _ => vec![usage],
    };
    let mut t = Tokens::default();
    for p in &parts {
        t.add(&Tokens {
            input: n(&p["input_tokens"]),
            cache_read: n(&p["cache_read_input_tokens"]),
            cache_write: n(&p["cache_creation_input_tokens"]),
            cache_write_1h: n(&p["cache_creation"]["ephemeral_1h_input_tokens"]),
            output: n(&p["output_tokens"]),
        });
    }
    let model = m["model"].as_str().filter(|m| !m.starts_with('<'));
    if model.is_none() && m["model"].is_string() {
        return;
    }
    u.count(model, t);
    if let Some(last) = parts.last() {
        u.context = n(&last["input_tokens"])
            .saturating_add(n(&last["cache_read_input_tokens"]))
            .saturating_add(n(&last["cache_creation_input_tokens"]));
    }
    u.turns += 1;
}

/// The model a Claude line says is now in use, before any reply of it:
/// `/model`'s answer (`Set model to `Opus 5.5 (1M context)``, its name as
/// shown, without what is in brackets), then, when the next prompt goes,
/// the model's identity given to the agent and each request's model (the
/// main thread's; a subagent writes its own transcript).
fn claude_model_named(v: &Value) -> Option<String> {
    let id = match v["type"].as_str()? {
        "attachment" if v["attachment"]["type"] == "model" => v["attachment"]["identity"]["modelId"].as_str(),
        "api-request" if v["querySource"] == "repl_main_thread" => v["params"]["model"].as_str(),
        "user" => {
            let text = v["message"]["content"].as_str()?;
            let named = text.trim_start().strip_prefix("<local-command-stdout>Set model to `")?;
            let name = named.split('`').next()?;
            let name = name.split(" (").next().unwrap_or(name).trim();
            return (!name.is_empty()).then(|| name.to_string());
        }
        _ => None,
    };
    id.filter(|m| !m.is_empty() && !m.starts_with('<')).map(String::from)
}

/// A Claude `user` line: the person's prompt begins a turn, and so does a
/// scheduled task's; their breaking it off ends one. A tool's result, a
/// line keepane's agent adds itself (`isMeta`), and a command Claude Code
/// answers on its own (`/model`, written `<command-name>…`, and what it
/// printed) are no turn.
fn claude_turn(v: &Value, u: &mut Usage) {
    // One the agent adds itself is no turn, unless it starts one of its own
    // (a scheduled task's prompt: `turnOrigin`).
    if v["isMeta"].as_bool() == Some(true) && !v["turnOrigin"].is_string() {
        return;
    }
    let content = &v["message"]["content"];
    let texts: Vec<&str> = match content {
        Value::String(s) => vec![s.as_str()],
        Value::Array(blocks) => {
            blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect()
        }
        _ => Vec::new(),
    };
    let Some(first) = texts.first().map(|t| t.trim_start()) else { return };
    let over = if first.starts_with("[Request interrupted by user") {
        Some(TurnEnd::Interrupted)
    } else if first.starts_with('<') {
        return;
    } else {
        None
    };
    u.turn = Some(Turn { over, at: line_time(v) });
}

/// How full the context is, percent, as the agent shows it: past `base`
/// (what any session starts with) of the window past it; none for a
/// window no bigger than that.
fn context_share(context: u64, window: u64, base: u64) -> Option<u32> {
    (window > base).then(|| (context.saturating_sub(base).min(window - base) * 100 / (window - base)) as u32)
}

/// Tokens Codex leaves out of a context's share: what any session starts
/// with (its prompt, its tools), as its own status line counts.
const CODEX_BASE: u64 = 12_000;

fn codex(v: &Value, u: &mut Usage) {
    let p = &v["payload"];
    match (v["type"].as_str(), p["type"].as_str()) {
        (Some("turn_context"), _) => {
            if let Some(m) = p["model"].as_str() {
                u.model = m.to_string();
            }
        }
        // Running totals: what they say now is all of it; what each adds
        // goes to the model of that moment (a session can change model).
        // Its input counts the cached part too; its output, the reasoning.
        (Some("event_msg"), Some("token_count")) => {
            let info = &p["info"];
            if !info.is_null() {
                let total = &info["total_token_usage"];
                let cached = n(&total["cached_input_tokens"]);
                // Both parts of its input, as the cached one is (its
                // `total_tokens` is input and output): each counted once.
                let written = n(&total["cache_write_input_tokens"]);
                let now = Tokens {
                    input: n(&total["input_tokens"]).saturating_sub(cached.saturating_add(written)),
                    cache_read: cached,
                    cache_write: written,
                    output: n(&total["output_tokens"]),
                    ..Tokens::default()
                };
                let added = u.running.since(&now);
                u.running = now;
                u.tokens = now;
                u.by_model.entry(u.model.clone()).or_default().add(&added);
                // What is in its context now, as Codex counts it.
                let last = &info["last_token_usage"];
                u.context = last["total_tokens"]
                    .as_u64()
                    .unwrap_or_else(|| n(&last["input_tokens"]).saturating_add(n(&last["output_tokens"])));
                u.window = info["model_context_window"].as_u64();
                u.context_base = CODEX_BASE;
            }
            let at = line_time(v).timestamp();
            let limits = &p["rate_limits"];
            let l = Limits {
                primary: LimitWindow::of(&limits["primary"], at),
                secondary: LimitWindow::of(&limits["secondary"], at),
            };
            if l.primary.is_some() || l.secondary.is_some() {
                u.limits = Some(l);
            }
        }
        (Some("event_msg"), Some("task_started")) => {
            u.turns += 1;
            u.turn = Some(Turn { over: None, at: line_time(v) });
        }
        (Some("event_msg"), Some(end @ ("task_complete" | "turn_aborted"))) => {
            let over = if end == "turn_aborted" { TurnEnd::Interrupted } else { TurnEnd::Done };
            u.turn = Some(Turn { over: Some(over), at: line_time(v) });
        }
        (Some("response_item"), Some("function_call" | "custom_tool_call" | "local_shell_call")) => u.tools += 1,
        _ => {}
    }
}

fn pi(v: &Value, u: &mut Usage) {
    if v["type"] == "model_change" {
        if let Some(m) = v["modelId"].as_str() {
            u.model = m.to_string();
        }
        return;
    }
    let m = &v["message"];
    if v["type"] != "message" {
        return;
    }
    // The person's message begins a turn; a reply that calls no tool ends
    // it (broken off: `aborted`).
    if m["role"] == "user" {
        u.turn = Some(Turn { over: None, at: line_time(v) });
        return;
    }
    if m["role"] != "assistant" {
        return;
    }
    match m["stopReason"].as_str() {
        Some("toolUse") | None => {}
        Some("aborted") => u.turn = Some(Turn { over: Some(TurnEnd::Interrupted), at: line_time(v) }),
        Some(_) => u.turn = Some(Turn { over: Some(TurnEnd::Done), at: line_time(v) }),
    }
    let us = &m["usage"];
    let t = Tokens {
        input: n(&us["input"]),
        cache_read: n(&us["cacheRead"]),
        cache_write: n(&us["cacheWrite"]),
        cache_write_1h: 0,
        output: n(&us["output"]),
    };
    u.count(m["model"].as_str(), t);
    if let Some(c) = us["cost"]["total"].as_f64() {
        u.cost = Some(u.cost.unwrap_or(0.0) + c);
    }
    u.context = t.input.saturating_add(t.cache_read).saturating_add(t.cache_write);
    u.tools += m["content"].as_array().map_or(0, |c| c.iter().filter(|b| b["type"] == "toolCall").count() as u64);
    u.turns += 1;
}

/// One transcript, read as it grows.
pub struct Tail {
    kind: Kind,
    pub path: PathBuf,
    /// A helper's (a Claude subagent's): its tokens count, its model and
    /// context are not the agent's.
    helper: bool,
    offset: u64,
    partial: Vec<u8>,
    seen: HashSet<String>,
    pub usage: Usage,
    /// Its steps, for the trace.
    pub steps: super::trace::Steps,
}

impl Tail {
    pub fn new(kind: Kind, path: PathBuf) -> Tail {
        Tail {
            kind,
            path,
            helper: false,
            offset: 0,
            partial: Vec::new(),
            seen: HashSet::new(),
            usage: Usage::default(),
            steps: Default::default(),
        }
    }

    /// What was written since the last read, whole lines only. A file that
    /// got shorter was written anew: read from the start.
    ///
    /// Read a piece (`TAIL_PIECE`) at a time, the whole lines of each piece
    /// taken at once: what is held is a piece and the line not ended, never
    /// all that was written (a transcript is hundreds of MB, read whole when
    /// its agent is first seen). The room a long line took is given back
    /// after (`TAIL_KEEP`).
    pub fn read(&mut self) {
        let Ok(mut f) = std::fs::File::open(&self.path) else { return };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset {
            let helper = self.helper;
            *self = Tail::new(self.kind, std::mem::take(&mut self.path));
            self.helper = helper;
        }
        if len == self.offset || f.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut f = f.take(len - self.offset);
        let mut piece = vec![0; TAIL_PIECE];
        loop {
            let n = match f.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            self.offset += n as u64;
            let new = self.partial.len();
            self.partial.extend_from_slice(&piece[..n]);
            self.take_lines(new);
        }
        if self.partial.capacity() > TAIL_KEEP {
            self.partial.shrink_to(self.partial.len().max(TAIL_KEEP));
        }
    }

    /// The whole lines held, read; what is left of the last one kept. No
    /// line ends before `new` (the bytes there were looked at already: a
    /// line longer than a piece is not looked over again for each piece).
    fn take_lines(&mut self, new: usize) {
        let Some(first) = self.partial[new..].iter().position(|b| *b == b'\n') else { return };
        // One pass over the lines (a line taken off the front each time
        // would move the rest each time: a long transcript read in minutes,
        // not a moment).
        let (mut start, mut end) = (0, new + first);
        loop {
            if let Ok(s) = std::str::from_utf8(&self.partial[start..end]) {
                feed(self.kind, s.trim_end(), &mut self.usage, &mut self.seen);
                self.steps.feed(self.kind, s.trim_end());
            }
            start = end + 1;
            match self.partial[start..].iter().position(|b| *b == b'\n') {
                Some(i) => end = start + i,
                None => break,
            }
        }
        self.partial.drain(..start);
    }
}

/// How much of a transcript is read at a time.
const TAIL_PIECE: usize = 1 << 20;
/// The room kept for the line not ended between reads; more is given back.
const TAIL_KEEP: usize = 64 * 1024;

/// How Claude Code names a project's folder: each character of the path
/// that is not a letter or a digit a `-`.
pub fn claude_folder(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// How pi names it: the path without its first separator, each separator
/// and `:` a `-`, between `--` and `--`.
pub fn pi_folder(cwd: &str) -> String {
    let rest = cwd.strip_prefix(['/', '\\']).unwrap_or(cwd);
    format!("--{}--", rest.replace(['/', '\\', ':'], "-"))
}

/// A directory as compared with another: case matters only off Windows; a
/// trailing separator never.
pub(super) fn dir_key(d: &str) -> String {
    let d = d.trim_end_matches(['/', '\\']);
    if cfg!(windows) { d.to_ascii_lowercase() } else { d.to_string() }
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The `.jsonl` files right in `dir` written to since `since` (all of them
/// with None).
fn jsonl_in(dir: &Path, since: Option<SystemTime>) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .filter(|p| since.is_none_or(|s| modified(p).is_some_and(|m| m >= s)))
        .collect()
}

/// The transcripts `kind` wrote for work in `cwd` since `since`, oldest
/// write first. `home` and `env` say where the agents keep them.
pub fn transcripts(
    kind: Kind,
    cwd: &str,
    since: SystemTime,
    home: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<PathBuf> {
    let set = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut files = match kind {
        Kind::Claude => {
            let dir = set("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
            jsonl_in(&dir.join("projects").join(claude_folder(cwd)), Some(since))
        }
        Kind::Pi => jsonl_in(&home.join(".pi").join("agent").join("sessions").join(pi_folder(cwd)), Some(since)),
        Kind::Cursor | Kind::Defined(_) => Vec::new(),
        Kind::Codex => {
            // A folder a day (local dates): the days since `since`, a week
            // at most; each session says its directory on its first line.
            let dir = set("CODEX_HOME").unwrap_or_else(|| home.join(".codex")).join("sessions");
            let today = chrono::Local::now().date_naive();
            let from: chrono::DateTime<chrono::Local> = since.into();
            let mut day = from.date_naive().max(today - chrono::Days::new(7));
            let want = dir_key(cwd);
            let mut out = Vec::new();
            while day <= today {
                let d = dir
                    .join(day.format("%Y").to_string())
                    .join(day.format("%m").to_string())
                    .join(day.format("%d").to_string());
                out.extend(
                    jsonl_in(&d, Some(since)).into_iter().filter(|p| codex_cwd(p).is_some_and(|c| dir_key(&c) == want)),
                );
                day = day + chrono::Days::new(1);
            }
            out
        }
    };
    files.sort_by_key(|p| modified(p));
    files
}

/// The directory a Codex session worked in: its first line, `session_meta`.
pub(super) fn codex_cwd(path: &Path) -> Option<String> {
    let f = std::fs::File::open(path).ok()?;
    let mut first = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(f), &mut first).ok()?;
    let v: Value = serde_json::from_str(first.trim()).ok()?;
    v["payload"]["cwd"].as_str().map(str::to_string)
}

/// The transcripts of a Claude session's helpers (its subagents): beside
/// the session's file, in a folder of its name.
fn helpers_of(session: &Path) -> Vec<PathBuf> {
    let Some(stem) = session.file_stem() else { return Vec::new() };
    jsonl_in(&session.with_file_name(stem).join("subagents"), None)
}

/// A helper's transcript among a session's own: older Claude Code kept its
/// subagents' beside the sessions, as `agent-<id>.jsonl` (a session's own
/// is named by its id).
fn is_helper(kind: Kind, path: &Path) -> bool {
    kind == Kind::Claude && path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("agent-"))
}

/// A pane's agent, as the formats and `list-agents` give it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub kind: Kind,
    /// The agent's process.
    pub pid: u32,
    pub usage: Usage,
    /// Dollars so far; None when not known (or `agent-cost off`).
    pub cost: Option<f64>,
    /// Some tokens were of a model the price list does not have: `cost` is
    /// of the rest, the least it can be.
    pub cost_partial: bool,
    /// The context's share of the window, percent, when the window is known.
    pub context_pct: Option<u32>,
    /// The agent's processes (it and those under it): CPU, percent of one
    /// core, since the last look; memory held, bytes.
    pub cpu: f64,
    pub mem: u64,
    /// Transcripts read (its own and its helpers').
    pub files: usize,
    /// What it did, step by step: its latest turns (`trace-pane`).
    pub trace: Arc<Vec<super::trace::Span>>,
}

impl Stats {
    /// The cost as it reads: `$2.10`, `$2.10+` when some tokens went
    /// unpriced, empty when not known.
    pub fn cost_text(&self) -> String {
        let more = if self.cost_partial { "+" } else { "" };
        self.cost.map(|c| format!("{}{more}", human_dollars(c))).unwrap_or_default()
    }

    /// How full the context is: `34%`, or its size when the window is not
    /// known, empty before the first reply.
    pub fn context_text(&self) -> String {
        match self.context_pct {
            Some(p) => format!("{p}%"),
            None if self.usage.context > 0 => human_count(self.usage.context),
            None => String::new(),
        }
    }

    /// As `list-agents -J` gives it: every figure a number (cost and the
    /// context's share null when not known).
    pub fn json(&self, pane: &str, target: &str) -> Value {
        let t = &self.usage.tokens;
        serde_json::json!({
            "pane": pane,
            "target": target,
            "agent": self.kind.word(),
            "pid": self.pid,
            "model": self.usage.model,
            // To a millionth of a dollar: a sum of many products has a
            // float's noise in its last digits (223.07633699999997).
            "cost": self.cost.map(|c| (c * 1e6).round() / 1e6),
            "cost_partial": self.cost_partial,
            "tokens": {
                "input": t.input, "cache_read": t.cache_read, "cache_write": t.cache_write,
                "output": t.output, "total": t.total(),
            },
            "context": self.usage.context,
            "context_pct": self.context_pct,
            "cpu": (self.cpu * 10.0).round() / 10.0,
            "mem": self.mem,
            "tools": self.usage.tools,
            "turns": self.usage.turns,
            "transcripts": self.files,
            "limits": self.usage.limits.map(|l| l.json()),
        })
    }

    /// Its plan's limits used: `34%/12%`, empty when not said.
    pub fn limit_text(&self) -> String {
        self.usage.limits.map(|l| l.text()).unwrap_or_default()
    }

    /// What the board shows of it, as a machine copying its pane is told
    /// (`link_proto::PaneShape::agent`).
    pub fn shape(&self) -> crate::link_proto::AgentShape {
        let [tokens, ..] = self.counts();
        crate::link_proto::AgentShape {
            kind: self.kind.word().to_string(),
            model: self.usage.model.clone(),
            cost: self.cost_text(),
            tokens,
            context: self.context_text(),
            limit: self.limit_text(),
        }
    }

    /// The `agent_*` formats.
    pub fn fill(&self, ctx: &mut crate::format::Context) {
        ctx.agent = self.kind.word().to_string();
        ctx.agent_model = self.usage.model.clone();
        ctx.agent_cost = self.cost_text();
        ctx.agent_context = self.context_text();
        ctx.agent_limit = self.limit_text();
        ctx.agent_cpu = format!("{:.0}%", self.cpu);
        ctx.agent_mem = crate::sysinfo::human_bytes(self.mem);
        [ctx.agent_tokens, ctx.agent_tools, ctx.agent_turns] = self.counts();
        (ctx.agent_background, ctx.agent_background_text, ctx.agent_background_since) = self.background();
    }

    /// What it began in the background and still runs (a command run with
    /// `run_in_background`, a subagent so started), whichever turn began
    /// it: how many, the oldest one (its command, else its tool) on one
    /// line, and when that began (unix seconds). Its turn may be over: it
    /// still works, though it is free for a message.
    pub fn background(&self) -> (usize, String, i64) {
        let running: Vec<&super::trace::Span> = self.trace.iter().filter(|s| s.background && s.end.is_none()).collect();
        let Some(oldest) = running.iter().min_by_key(|s| s.start) else { return (0, String::new(), 0) };
        let what = if oldest.detail.is_empty() { &oldest.name } else { &oldest.detail };
        (running.len(), what.split_whitespace().collect::<Vec<_>>().join(" "), oldest.start.div_euclid(1000))
    }

    /// Tokens, tools called and turns, as they read; empty when not known
    /// (an agent whose transcripts are not read).
    pub fn counts(&self) -> [String; 3] {
        if !self.kind.read() {
            return Default::default();
        }
        let u = &self.usage;
        [human_count(u.tokens.total()), u.tools.to_string(), u.turns.to_string()]
    }
}

/// A pane as the watcher needs it.
#[derive(Clone, Debug)]
pub struct PaneInfo {
    pub id: PaneId,
    /// The pane's own process.
    pub pid: u32,
    /// Its directory, when the agent's own cannot be read.
    pub path: String,
}

struct Track {
    kind: Kind,
    agent: u32,
    started: u64,
    cwd: String,
    tails: Vec<Tail>,
    cpu_at: Option<(u64, Instant)>,
    cpu: f64,
    mem: u64,
    /// The transcripts its hook named (`Bind`): once there is one, these
    /// (and their helpers') are its own, and no guess is made for it.
    bound: Vec<PathBuf>,
    /// The model its hook named, until a transcript says one.
    model: Option<String>,
}

/// What an agent's hook said of its session (`pane-ready` with the hook's
/// standard input; docs/design/agent-accuracy.md): the file it writes and
/// its model, for pane `pane`, at `at` (seconds since 1970). Only an agent
/// started by then takes it: one started later is another agent.
#[derive(Clone, Debug, PartialEq)]
pub struct Bind {
    pub pane: PaneId,
    pub at: u64,
    pub transcript: Option<PathBuf>,
    /// The session's id: its transcript found by it when no path is given
    /// (`transcript_of_session`).
    pub session: Option<String>,
    pub model: Option<String>,
}

/// The transcript of session `id` of `kind`'s agent working in `cwd`, where
/// the agent keeps it: Claude Code's `<projects>/<folder>/<id>.jsonl`,
/// Codex's `sessions/YYYY/MM/DD/rollout-…-<id>.jsonl`. An id of anything but
/// letters, digits, `-` and `_` names nothing (it would be part of a path).
pub fn transcript_of_session(
    kind: Kind,
    cwd: &str,
    id: &str,
    home: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<PathBuf> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let set = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    match kind {
        Kind::Claude => {
            let dir = set("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
            Some(dir.join("projects").join(claude_folder(cwd)).join(format!("{id}.jsonl"))).filter(|p| p.is_file())
        }
        Kind::Codex => {
            let end = format!("-{id}.jsonl");
            let dirs = |d: &Path| -> Vec<PathBuf> {
                std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
            };
            let sessions = set("CODEX_HOME").unwrap_or_else(|| home.join(".codex")).join("sessions");
            // Newest day first: a session is looked for soon after it starts.
            let mut days: Vec<PathBuf> = dirs(&sessions).iter().flat_map(|y| dirs(y)).flat_map(|m| dirs(&m)).collect();
            days.sort();
            days.iter().rev().find_map(|d| {
                std::fs::read_dir(d)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&end)))
            })
        }
        _ => None,
    }
}

/// How long a binding waits for its pane's agent to be found (a session's
/// first hook can come before the first look sees the process).
const BIND_WAIT: u64 = 30;
/// A binding counts for an agent started up to this long after it arrived
/// (the hook's clock and the process's start are read apart).
const BIND_SLACK: u64 = 2;

/// What the process `pid`, now named `name`, is: as found before under that
/// name, else looked at (and kept, once its command line could be read: one
/// just started is asked again next look).
fn kind_of(kinds: &mut HashMap<u32, (String, Option<Kind>)>, pid: u32, name: &str) -> Option<Kind> {
    if let Some((seen, k)) = kinds.get(&pid)
        && seen == name
    {
        return *k;
    }
    let mut read = true;
    let k = Kind::of(name, || {
        let line = crate::proccwd::process_command_line(pid);
        read = line.is_some();
        line
    });
    if read {
        kinds.insert(pid, (name.to_string(), k));
    }
    k
}
/// Looks at the panes' agents, keeping what it read between looks.
#[derive(Default)]
pub struct Watcher {
    tracks: HashMap<PaneId, Track>,
    /// What each process seen is, by the name it had then (a node running
    /// something else is asked its command line once, not every look). On
    /// Unix a process can `exec` another program under the same id: a new
    /// name is looked at again.
    kinds: HashMap<u32, (String, Option<Kind>)>,
    /// Bindings whose pane's agent is not found yet (`BIND_WAIT`).
    pending: Vec<Bind>,
}

impl Watcher {
    /// Each pane's agent now, if it runs one. `prices` prices the tokens of
    /// an agent that does not say its cost; without it, such an agent's
    /// cost is not known (pi's own figure, and nothing used yet, still are).
    pub fn look(&mut self, panes: &[PaneInfo], prices: Option<&Prices>, binds: Vec<Bind>) -> HashMap<PaneId, Stats> {
        let home = dirs::home_dir().unwrap_or_default();
        let env = |k: &str| std::env::var(k).ok();
        self.find(panes);
        self.bind(binds, secs(SystemTime::now()), &home, &env);
        self.sample();
        let owner = self.owners(&home, &env);
        let mut out = HashMap::new();
        for (id, t) in self.tracks.iter_mut() {
            let mine: HashSet<&PathBuf> = owner.iter().filter(|(_, o)| *o == id).map(|(f, _)| f).collect();
            let mut want: Vec<(PathBuf, bool)> = mine.iter().map(|f| ((*f).clone(), is_helper(t.kind, f))).collect();
            if t.kind == Kind::Claude {
                want.extend(mine.iter().flat_map(|f| helpers_of(f)).map(|h| (h, true)));
            }
            t.tails.retain(|tail| want.iter().any(|(p, _)| *p == tail.path));
            for (p, helper) in want {
                if !t.tails.iter().any(|tail| tail.path == p) {
                    let mut tail = Tail::new(t.kind, p);
                    tail.helper = helper;
                    t.tails.push(tail);
                }
            }
            for tail in &mut t.tails {
                tail.read();
            }
            // Oldest first, so the newest of its own gives the model and
            // the context.
            t.tails.sort_by_key(|tail| modified(&tail.path));
            let mut usage = Usage::default();
            for tail in &t.tails {
                usage.add(&tail.usage, !tail.helper);
            }
            // The hook's model until a transcript says one (Codex writes it
            // after the first question; Cursor's are not read).
            if usage.model.is_empty()
                && let Some(m) = &t.model
            {
                usage.model = m.clone();
            }
            let price = prices.and_then(|p| p.of(&usage.model));
            let window = usage.window.or_else(|| price.and_then(|p| p.window));
            let context_pct = window.and_then(|w| context_share(usage.context, w, usage.context_base));
            let (cost, cost_partial) = if t.kind.read() { usage.priced(prices) } else { (None, false) };
            let own: Vec<&super::trace::Steps> =
                t.tails.iter().filter(|tail| !tail.helper).map(|tail| &tail.steps).collect();
            let helpers: Vec<(String, &super::trace::Steps)> = t
                .tails
                .iter()
                .filter(|tail| tail.helper)
                .map(|tail| {
                    let stem = tail.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    (stem.strip_prefix("agent-").unwrap_or(&stem).to_string(), &tail.steps)
                })
                .collect();
            let trace =
                Arc::new(super::trace::merge(&own, &helpers, TRACE_TURNS, chrono::Utc::now().timestamp_millis()));
            let stats = Stats {
                trace,
                kind: t.kind,
                pid: t.agent,
                cost,
                cost_partial,
                context_pct,
                cpu: t.cpu,
                mem: t.mem,
                files: t.tails.len(),
                usage,
            };
            out.insert(*id, stats);
        }
        out
    }

    /// Each pane's agent: the one found before while it still runs there,
    /// else the first agent process in the pane's tree, if any.
    fn find(&mut self, panes: &[PaneInfo]) {
        let alive: HashSet<PaneId> = panes.iter().map(|p| p.id).collect();
        self.tracks.retain(|id, _| alive.contains(id));
        let mut present = HashSet::new();
        for p in panes {
            let tree = crate::sysinfo::tree_of(p.pid);
            present.extend(tree.iter().map(|(pid, _)| *pid));
            let kinds = &mut self.kinds;
            // Still that agent: the same process, not since become another.
            if self.tracks.get(&p.id).is_some_and(|t| {
                tree.iter().any(|(pid, name)| *pid == t.agent && kind_of(kinds, *pid, name) == Some(t.kind))
            }) {
                continue;
            }
            self.tracks.remove(&p.id);
            let found = tree.iter().find_map(|(pid, name)| kind_of(kinds, *pid, name).map(|k| (*pid, k)));
            let Some((agent, kind)) = found else { continue };
            let Some((_, _, started)) = crate::sysinfo::usage_of(agent) else { continue };
            let cwd = crate::proccwd::process_cwd(agent).unwrap_or_else(|| p.path.clone());
            let track = Track {
                kind,
                agent,
                started,
                cwd,
                tails: Vec::new(),
                cpu_at: None,
                cpu: 0.0,
                mem: 0,
                bound: Vec::new(),
                model: None,
            };
            self.tracks.insert(p.id, track);
        }
        self.kinds.retain(|pid, _| present.contains(pid));
    }

    /// The CPU and memory of each agent's processes.
    fn sample(&mut self) {
        for t in self.tracks.values_mut() {
            let (mut cpu_ns, mut mem) = (0u64, 0u64);
            for (pid, _) in crate::sysinfo::tree_of(t.agent) {
                if let Some((c, m, _)) = crate::sysinfo::usage_of(pid) {
                    cpu_ns += c;
                    mem += m;
                }
            }
            let now = Instant::now();
            if let Some((before, at)) = t.cpu_at {
                let wall = now.duration_since(at).as_nanos() as f64;
                if wall > 0.0 {
                    t.cpu = cpu_ns.saturating_sub(before) as f64 * 100.0 / wall;
                }
            }
            t.cpu_at = Some((cpu_ns, now));
            t.mem = mem;
        }
    }

    /// Bindings from the hooks, each to its pane's agent when that agent was
    /// started by the time it came; kept a while for an agent not found yet,
    /// dropped when the pane's agent is a later one.
    fn bind(&mut self, binds: Vec<Bind>, now: u64, home: &Path, env: &dyn Fn(&str) -> Option<String>) {
        let waiting = std::mem::take(&mut self.pending);
        for b in waiting.into_iter().chain(binds) {
            match self.tracks.get_mut(&b.pane) {
                Some(t) if t.started <= b.at + BIND_SLACK => {
                    let by_id =
                        || b.session.as_deref().and_then(|id| transcript_of_session(t.kind, &t.cwd, id, home, env));
                    if let Some(p) = b.transcript.clone().or_else(by_id).filter(|p| !t.bound.contains(p)) {
                        t.bound.push(p);
                    }
                    log::info!(
                        "agents: %{} {} (pid {}) bound: {} transcript(s), model {:?}",
                        b.pane,
                        t.kind.word(),
                        t.agent,
                        t.bound.len(),
                        b.model
                    );
                    if b.model.is_some() {
                        t.model = b.model;
                    }
                }
                // Another agent since: not its.
                Some(t) => log::info!(
                    "agents: %{} binding at {} dropped: its {} (pid {}) started at {}, later",
                    b.pane,
                    b.at,
                    t.kind.word(),
                    t.agent,
                    t.started
                ),
                None if now.saturating_sub(b.at) < BIND_WAIT => self.pending.push(b),
                None => log::info!("agents: %{} binding at {} dropped: no agent found in {BIND_WAIT}s", b.pane, b.at),
            }
        }
    }

    /// Each transcript to one agent. One its hook named is that agent's
    /// alone, and an agent with one has only those. The rest by guess: of
    /// those of its kind working in its directory, the one started last
    /// before the transcript began (one begun before any of them started
    /// was resumed: the first one's).
    fn owners(&self, home: &Path, env: &dyn Fn(&str) -> Option<String>) -> HashMap<PathBuf, PaneId> {
        let mut owner = HashMap::new();
        for (id, t) in &self.tracks {
            for f in t.bound.iter().filter(|f| f.is_file()) {
                owner.insert(f.clone(), *id);
            }
        }
        let mut groups: BTreeMap<(&'static str, String), Vec<PaneId>> = BTreeMap::new();
        for (id, t) in self.tracks.iter().filter(|(_, t)| t.bound.is_empty()) {
            groups.entry((t.kind.word(), dir_key(&t.cwd))).or_default().push(*id);
        }
        for ids in groups.values_mut() {
            ids.sort_by_key(|id| (self.tracks[id].started, *id));
            let first = &self.tracks[&ids[0]];
            let since = UNIX_EPOCH + Duration::from_secs(first.started.saturating_sub(5));
            for file in transcripts(first.kind, &first.cwd, since, home, env) {
                if owner.contains_key(&file) {
                    continue;
                }
                let began =
                    std::fs::metadata(&file).and_then(|m| m.created().or_else(|_| m.modified())).map_or(0, secs);
                let pick = ids.iter().rev().find(|id| self.tracks[*id].started <= began + 5).unwrap_or(&ids[0]);
                owner.insert(file, *pick);
            }
        }
        owner
    }
}

/// What the watcher's thread is asked: the panes, and the prices to use.
struct Ask {
    panes: Vec<PaneInfo>,
    prices: Option<Arc<Prices>>,
    /// The hooks' bindings since the last look.
    binds: Vec<Bind>,
}

#[derive(Default)]
pub(super) struct Agents {
    /// The last look's answer.
    pub stats: HashMap<PaneId, Stats>,
    to_watcher: Option<std::sync::mpsc::Sender<Ask>>,
    asking: bool,
    last: Option<Instant>,
    /// Bindings for the next look (`agents_bind`).
    binds: Vec<Bind>,
}

impl Server {
    /// What pane `me`'s agent's hook said (`pane-ready`): taken by the next
    /// look. A transcript is taken as a path (relative to nothing: a hook
    /// gives it whole), a model as said; empty words are none.
    pub(super) fn agents_bind(&mut self, me: PaneId, said: crate::command::HookSaid) {
        let word = |w: Option<String>| w.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let transcript = word(said.transcript).map(PathBuf::from).filter(|p| p.is_absolute());
        let (session, model) = (word(said.session), word(said.model));
        if transcript.is_none() && session.is_none() && model.is_none() {
            return;
        }
        let at = secs(SystemTime::now());
        self.agents.binds.push(Bind { pane: me, at, transcript, session, model });
        // Seen at the next look, not a whole interval later.
        self.agents.last = None;
    }

    /// Every tick: ask the watcher to look again when it is time.
    pub(super) fn agents_tick(&mut self) {
        if self.agents.asking || self.agents.last.is_some_and(|l| l.elapsed() < EVERY) {
            return;
        }
        let panes: Vec<PaneInfo> = self
            .sessions
            .iter()
            .flat_map(|s| s.windows.iter())
            .flat_map(|w| w.panes.iter())
            .filter(|p| p.exit_code.is_none())
            .filter_map(|p| Some(PaneInfo { id: p.id, pid: p.pid?, path: p.cwd.clone().unwrap_or_default() }))
            .collect();
        // The list gives a model's window too: kept for that with cost off
        // (cost is then left out when the answer comes).
        let prices = self.prices.prices.clone();
        let tx = match &self.agents.to_watcher {
            Some(tx) => tx.clone(),
            None => {
                let (tx, rx) = std::sync::mpsc::channel::<Ask>();
                let events = self.events.clone();
                std::thread::spawn(move || {
                    let mut w = Watcher::default();
                    let mut ssh_known = HashMap::new();
                    while let Ok(ask) = rx.recv() {
                        // A look that panics (a bug) answers nothing and
                        // starts over, rather than leave the server waiting.
                        let look =
                            std::panic::AssertUnwindSafe(|| w.look(&ask.panes, ask.prices.as_deref(), ask.binds));
                        let stats = match std::panic::catch_unwind(look) {
                            Ok(stats) => stats,
                            Err(_) => {
                                log::error!("agents: a look failed; starting over");
                                w = Watcher::default();
                                HashMap::new()
                            }
                        };
                        // Each pane's `ssh`, from the same process snapshot.
                        let look = std::panic::AssertUnwindSafe(|| super::sshhosts::seen(&ask.panes, &mut ssh_known));
                        let ssh = std::panic::catch_unwind(look).unwrap_or_else(|_| {
                            log::error!("ssh-hosts: a look failed; starting over");
                            ssh_known = HashMap::new();
                            HashMap::new()
                        });
                        if events.send(Event::AgentStats(stats)).is_err() || events.send(Event::SshSeen(ssh)).is_err() {
                            break;
                        }
                    }
                });
                self.agents.to_watcher = Some(tx.clone());
                tx
            }
        };
        self.agents.last = Some(Instant::now());
        let binds = std::mem::take(&mut self.agents.binds);
        self.agents.asking = tx.send(Ask { panes, prices, binds }).is_ok();
        if !self.agents.asking {
            // Its thread is gone: a new one next time.
            self.agents.to_watcher = None;
        }
    }

    /// `list-agents [-J]`: each pane's agent, in the order of the sessions,
    /// their windows and the windows' panes.
    pub(super) fn list_agents(&self, json: bool) -> super::Outcome {
        let mut rows = Vec::new();
        for s in &self.sessions {
            for (wi, w) in s.windows.iter().enumerate() {
                for (pi, id) in w.layout.panes().iter().enumerate() {
                    if let Some(a) = self.agents.stats.get(id) {
                        let at = format!("{}:{}.{}", s.name, wi + self.opts.base_index, pi + self.opts.pane_base_index);
                        rows.push((format!("%{id}"), at, a));
                    }
                }
            }
        }
        if json {
            let list: Vec<Value> = rows.iter().map(|(pane, at, a)| a.json(pane, at)).collect();
            return super::Outcome::Text(Value::Array(list).to_string());
        }
        if rows.is_empty() {
            return super::Outcome::Ok;
        }
        let dash = |s: String| if s.is_empty() { "-".to_string() } else { s };
        let lines: Vec<String> = rows
            .iter()
            .map(|(pane, at, a)| {
                let [tokens, tools, turns] = a.counts().map(dash);
                // The plan's limits at the end, only for an agent that says them.
                let limit = a.limit_text();
                let limit = if limit.is_empty() { String::new() } else { format!(" limit {limit}") };
                format!(
                    "{pane} {at} {} {} cost {} tokens {tokens} context {} cpu {:.0}% mem {} tools {tools} turns {turns}{limit}",
                    a.kind.word(),
                    dash(a.usage.model.clone()),
                    dash(a.cost_text()),
                    dash(a.context_text()),
                    a.cpu,
                    crate::sysinfo::human_bytes(a.mem),
                )
            })
            .collect();
        super::Outcome::Text(lines.join("\n"))
    }

    /// `trace-pane [-J] [-t pane]`: what the pane's agent did, step by step:
    /// as JSON (each step with its parent, kind, times in milliseconds,
    /// and the time now), or a tree, a line a step.
    pub(super) fn trace_pane(
        &self,
        target: Option<&crate::command::Target>,
        cid: Option<super::ClientId>,
        json: bool,
    ) -> super::Outcome {
        let (_, _, pid) = match self.resolve(target, cid) {
            Ok(r) => r,
            Err(e) => return super::Outcome::Error(e),
        };
        let now = chrono::Utc::now().timestamp_millis();
        let Some(a) = self.agents.stats.get(&pid) else {
            if json {
                let v = serde_json::json!({ "pane": format!("%{pid}"), "agent": null, "now": now, "spans": [] });
                return super::Outcome::Text(v.to_string());
            }
            return super::Outcome::Error(format!(
                "%{pid} runs no agent keepane reads (Claude Code, Codex, pi, Cursor CLI)"
            ));
        };
        let waiting = self.waits_for_you(pid).map(|(text, at)| serde_json::json!({ "text": text, "at": at }));
        if json {
            let v = serde_json::json!({
                "pane": format!("%{pid}"),
                "agent": a.kind.word(),
                "model": a.usage.model,
                "cost": a.cost.map(|c| (c * 1e6).round() / 1e6),
                "tokens": a.usage.tokens.total(),
                "now": now,
                "waiting": waiting,
                "spans": a.trace.iter().map(super::trace::Span::json).collect::<Vec<_>>(),
            });
            return super::Outcome::Text(v.to_string());
        }
        let mut lines = super::trace::tree(&a.trace, now);
        if let Some(w) = waiting {
            lines.push(w["text"].as_str().unwrap_or_default().to_string());
        }
        if lines.is_empty() { super::Outcome::Ok } else { super::Outcome::Text(lines.join("\n")) }
    }
    /// What the agent in pane `pid` waits on you for (`pane-wait`, from its
    /// permission hook) and when, while nothing happened in its Trace since
    /// it said so; None for a pane no agent is read in (nothing would ever
    /// tell that the wait is over).
    pub(super) fn waits_for_you(&self, pid: PaneId) -> Option<&(String, i64)> {
        let a = self.agents.stats.get(&pid)?;
        let latest = a.trace.iter().map(|s| s.end.unwrap_or(s.start).max(s.start)).max().unwrap_or(0);
        // One its screen shows lasts while the screen shows it (its Trace
        // can move on meanwhile: Codex writes the command it asks about).
        let on_screen = self.screen_watch.get(&pid).is_some_and(|w| w.waiting);
        self.pane_ref(pid).and_then(|p| p.actor.waiting.as_ref()).filter(|(_, at)| on_screen || *at >= latest)
    }

    pub(super) fn agents_seen(&mut self, stats: HashMap<PaneId, Stats>) {
        self.agents.asking = false;
        if !self.opts.agent_cost {
            // Cost off: none shown, the agent's own figure neither.
            let stats = stats.into_iter().map(|(id, s)| (id, Stats { cost: None, cost_partial: false, ..s }));
            self.agents.stats = stats.collect();
        } else {
            self.agents.stats = stats;
        }
        self.turns_seen();
    }

    /// What the agents' transcripts say of their turns, for the panes in
    /// `ai`, each turn acted on once, and only one newer than what last
    /// went in (keys, a message): a turn over frees a pane that is not free,
    /// as its hook would (with no hook, or broken off by the person, when
    /// no hook runs); a turn begun while the pane was free makes it busy.
    /// The first turn seen in a pane only says where it stands: it is not
    /// told as just ended (a transcript taken up again holds old turns).
    pub(super) fn turns_seen(&mut self) {
        let turns: Vec<(PaneId, Turn)> =
            self.agents.stats.iter().filter_map(|(id, s)| s.usage.turn.map(|t| (*id, t))).collect();
        for (pid, turn) in turns {
            let Some(p) = self.find_pane_mut(pid) else { continue };
            let seen = (turn.at, turn.over.is_some());
            if p.actor.mode != super::actor::WorkMode::Ai || p.actor.turn_seen == Some(seen) {
                continue;
            }
            let first = p.actor.turn_seen.is_none();
            p.actor.turn_seen = Some(seen);
            // To the millisecond, as transcripts write it: one in the same
            // millisecond as what went in counts as after it.
            if p.actor.last_input.is_some_and(|i| turn.at.timestamp_millis() < i.timestamp_millis()) {
                continue;
            }
            match turn.over {
                None if p.actor.idle() => {
                    p.actor.turn_began();
                    let addr = self.address_of(pid);
                    self.observe.pane(&addr, "busy", "");
                }
                None => {}
                Some(_) if p.actor.idle() => {}
                Some(end) => self.agent_ready(pid, !first, Some(end == TurnEnd::Interrupted)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_all(kind: Kind, lines: &[&str]) -> Usage {
        let (mut u, mut seen) = (Usage::default(), HashSet::new());
        for l in lines {
            feed(kind, l, &mut u, &mut seen);
        }
        u
    }

    fn claude_reply(id: &str, model: &str, blocks: &[&str], usage: &str) -> String {
        let blocks: Vec<String> = blocks.iter().map(|b| format!(r#"{{"type":"{b}"}}"#)).collect();
        format!(
            r#"{{"type":"assistant","message":{{"id":"{id}","model":"{model}","content":[{}],"usage":{usage}}}}}"#,
            blocks.join(",")
        )
    }

    /// Each agent's transcript says when a turn began and ended, and how
    /// (done, or broken off by the person), at the time its line says: the
    /// last one counts. What is no turn says nothing.
    /// A scheduled task's prompt (`isMeta` with `turnOrigin`) begins a turn
    /// as the person's does; a line the agent adds itself does not.
    #[test]
    fn a_scheduled_prompt_begins_a_turn() {
        let line = |meta: bool, origin: Option<&str>| {
            serde_json::json!({"type": "user", "isMeta": meta, "turnOrigin": origin, "timestamp": "2026-10-23T10:00:00Z",
                "message": {"role": "user", "content": "check the release run"}})
            .to_string()
        };
        assert_eq!(feed_all(Kind::Claude, &[&line(true, Some("scheduled"))]).turn.map(|t| t.over), Some(None));
        assert_eq!(feed_all(Kind::Claude, &[&line(true, None)]).turn, None);
        assert_eq!(feed_all(Kind::Claude, &[&line(false, None)]).turn.map(|t| t.over), Some(None));
    }
    #[test]
    fn the_transcripts_tell_the_turns() {
        let at = |t: &str| chrono::DateTime::parse_from_rfc3339(t).unwrap().with_timezone(&chrono::Local);
        let turn = |kind: Kind, lines: &[&str]| feed_all(kind, lines).turn.map(|t| (t.over, t.at));
        let (t1, t2) = ("2026-10-13T06:03:09.951Z", "2026-10-13T06:03:15.099Z");
        // Claude: the person's prompt; a reply that calls a tool goes on;
        // one that ends the turn; the person breaking it off.
        let prompt = format!(r#"{{"type":"user","message":{{"role":"user","content":"fix it"}},"timestamp":"{t1}"}}"#);
        let tool = format!(
            r#"{{"type":"assistant","message":{{"id":"m1","stop_reason":"tool_use","content":[]}},"timestamp":"{t2}"}}"#
        );
        let end = format!(
            r#"{{"type":"assistant","message":{{"id":"m2","stop_reason":"end_turn","content":[]}},"timestamp":"{t2}"}}"#
        );
        let broke = format!(
            r#"{{"type":"user","message":{{"role":"user","content":[{{"type":"text","text":"[Request interrupted by user]"}}]}},"timestamp":"{t2}"}}"#
        );
        assert_eq!(turn(Kind::Claude, &[&prompt]), Some((None, at(t1))));
        assert_eq!(turn(Kind::Claude, &[&prompt, &tool]), Some((None, at(t1))), "a tool call: still going");
        assert_eq!(turn(Kind::Claude, &[&prompt, &tool, &end]), Some((Some(TurnEnd::Done), at(t2))));
        assert_eq!(turn(Kind::Claude, &[&prompt, &broke]), Some((Some(TurnEnd::Interrupted), at(t2))));
        // No turn: a tool's result, a line it adds itself, a command Claude
        // Code answers on its own and what that printed.
        for none in [
            format!(
                r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","content":"ok"}}]}},"timestamp":"{t2}"}}"#
            ),
            format!(r#"{{"type":"user","isMeta":true,"message":{{"content":"Caveat"}},"timestamp":"{t2}"}}"#),
            format!(
                r#"{{"type":"user","message":{{"content":"<command-name>/model</command-name>"}},"timestamp":"{t2}"}}"#
            ),
            format!(
                r#"{{"type":"user","message":{{"content":"<local-command-stdout>Set model</local-command-stdout>"}},"timestamp":"{t2}"}}"#
            ),
        ] {
            assert_eq!(turn(Kind::Claude, &[&end, &none]), Some((Some(TurnEnd::Done), at(t2))), "{none}");
        }
        // Codex: as it writes them.
        let ev =
            |kind: &str, t: &str| format!(r#"{{"timestamp":"{t}","type":"event_msg","payload":{{"type":"{kind}"}}}}"#);
        assert_eq!(turn(Kind::Codex, &[&ev("task_started", t1)]), Some((None, at(t1))));
        assert_eq!(
            turn(Kind::Codex, &[&ev("task_started", t1), &ev("token_count", t2), &ev("task_complete", t2)]),
            Some((Some(TurnEnd::Done), at(t2)))
        );
        assert_eq!(
            turn(Kind::Codex, &[&ev("task_started", t1), &ev("turn_aborted", t2)]),
            Some((Some(TurnEnd::Interrupted), at(t2)))
        );
        // pi: the person's message; a reply that calls a tool goes on; one
        // that stops ends it; one broken off.
        let pi = |role: &str, stop: &str| {
            format!(
                r#"{{"type":"message","timestamp":"{t2}","message":{{"role":"{role}","stopReason":"{stop}","usage":{{}}}}}}"#
            )
        };
        assert_eq!(turn(Kind::Pi, &[&pi("user", "")]), Some((None, at(t2))));
        assert_eq!(turn(Kind::Pi, &[&pi("user", ""), &pi("assistant", "toolUse")]), Some((None, at(t2))));
        assert_eq!(turn(Kind::Pi, &[&pi("assistant", "stop")]), Some((Some(TurnEnd::Done), at(t2))));
        assert_eq!(turn(Kind::Pi, &[&pi("assistant", "aborted")]), Some((Some(TurnEnd::Interrupted), at(t2))));
        // Nothing of turns: none.
        assert_eq!(turn(Kind::Codex, &[&ev("token_count", t1)]), None);
        // The agent's own transcripts give the turn, the newest; a helper's
        // (a subagent's) never.
        let mut sum = Usage::default();
        let own = |t: &str, over| Usage { turn: Some(Turn { over, at: at(t) }), ..Usage::default() };
        sum.add(&own(t1, Some(TurnEnd::Done)), true);
        sum.add(&own(t2, None), false);
        assert_eq!(
            sum.turn,
            Some(Turn { over: Some(TurnEnd::Done), at: at(t1) }),
            "a helper's turn is not the agent's"
        );
        sum.add(&own(t2, None), true);
        assert_eq!(sum.turn, Some(Turn { over: None, at: at(t2) }));
        sum.add(&own(t1, Some(TurnEnd::Done)), true);
        assert_eq!(sum.turn.unwrap().at, at(t2), "an older transcript's turn does not win");
    }

    #[test]
    fn claude_counts_each_reply_once_from_its_iterations() {
        // A reply in three lines (thinking, text, a tool call), each with the
        // same usage; the top level reads 0, the iteration holds the counts.
        let usage = concat!(
            r#"{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0,"#,
            r#""iterations":[{"input_tokens":2,"output_tokens":300,"cache_read_input_tokens":1000,"#,
            r#""cache_creation_input_tokens":50,"cache_creation":{"ephemeral_1h_input_tokens":50}}]}"#
        );
        let line = |b: &str| claude_reply("msg_1", "claude-opus-5-5", &[b], usage);
        let (a, b, c) = (line("thinking"), line("text"), line("tool_use"));
        let second = claude_reply(
            "msg_2",
            "claude-haiku-4-5",
            &["tool_use", "tool_use"],
            r#"{"input_tokens":3,"output_tokens":10,"cache_read_input_tokens":1300,"cache_creation_input_tokens":0}"#,
        );
        let synthetic = claude_reply("msg_3", "<synthetic>", &["text"], r#"{"input_tokens":0,"output_tokens":0}"#);
        let u = feed_all(Kind::Claude, &[&a, &b, &c, r#"{"type":"user"}"#, "not json", &second, &synthetic]);
        let t = u.tokens;
        assert_eq!((t.input, t.output, t.cache_read, t.cache_write, t.cache_write_1h), (5, 310, 2300, 50, 50));
        assert_eq!(u.turns, 2, "two replies; the made-up one is none");
        assert_eq!(u.tools, 3, "a tool call in one line of the first, two in the second");
        assert_eq!(u.context, 1303, "the last reply's: fresh, cached, written");
        assert_eq!(u.model, "claude-haiku-4-5");
        assert_eq!(u.by_model["claude-opus-5-5"].output, 300, "each model's own");
        assert_eq!(u.by_model["claude-haiku-4-5"].output, 10);
        assert_eq!(t.total(), 5 + 310 + 2300 + 50);
    }

    #[test]
    fn a_claude_model_switch_shows_before_its_first_reply() {
        let reply = claude_reply("msg_1", "claude-fable-5-1", &["text"], r#"{"input_tokens":1,"output_tokens":2}"#);
        let set = |name: &str| {
            format!(
                r#"{{"type":"user","message":{{"role":"user","content":"<local-command-stdout>Set model to `{name}` and saved as your default for new sessions</local-command-stdout>"}}}}"#
            )
        };
        let identity = r#"{"type":"attachment","attachment":{"type":"model","identity":{"modelId":"claude-opus-5-5","marketingName":"Opus 5.5"}}}"#;
        let request = |model: &str, source: &str| {
            format!(r#"{{"type":"api-request","querySource":"{source}","params":{{"model":"{model}"}}}}"#)
        };
        // Replies alone, as before.
        assert_eq!(feed_all(Kind::Claude, &[&reply]).model, "claude-fable-5-1");
        // `/model`: its name as shown, what is in brackets left out.
        let named = set("Opus 5.5 (1M context) (default)");
        assert_eq!(feed_all(Kind::Claude, &[&reply, &named]).model, "Opus 5.5");
        assert_eq!(feed_all(Kind::Claude, &[&reply, &set("Fable 5.1")]).model, "Fable 5.1");
        // The next prompt: the identity it is given, then each request.
        assert_eq!(feed_all(Kind::Claude, &[&reply, &named, identity]).model, "claude-opus-5-5");
        let main = request("claude-opus-5-5", "repl_main_thread");
        assert_eq!(feed_all(Kind::Claude, &[&reply, &main]).model, "claude-opus-5-5");
        // Another kind of request (a title made by a small model) is not the agent's.
        assert_eq!(feed_all(Kind::Claude, &[&reply, &request("claude-haiku-4-5", "title")]).model, "claude-fable-5-1");
        // None of these is a turn or counts tokens.
        let u = feed_all(Kind::Claude, &[&reply, &named, identity, &main]);
        assert_eq!((u.turns, u.tokens.output), (1, 2));
        assert_eq!(u.by_model.keys().collect::<Vec<_>>(), ["claude-fable-5-1"]);
        // Other local commands' output says nothing of the model.
        let other = r#"{"type":"user","message":{"content":"<local-command-stdout>Set effort to high</local-command-stdout>"}}"#;
        assert_eq!(feed_all(Kind::Claude, &[&reply, other]).model, "claude-fable-5-1");
    }

    #[test]
    fn codex_takes_its_running_totals() {
        let tc = |input: u64, cached: u64, out: u64, last: u64| {
            format!(
                concat!(
                    r#"{{"type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":"#,
                    r#"{{"input_tokens":{},"cached_input_tokens":{},"output_tokens":{}}},"#,
                    r#""last_token_usage":{{"input_tokens":{}}},"model_context_window":258400}}}}}}"#
                ),
                input, cached, out, last
            )
        };
        let u = feed_all(
            Kind::Codex,
            &[
                r#"{"type":"session_meta","payload":{"cwd":"C:\\src"}}"#,
                r#"{"type":"turn_context","payload":{"model":"gpt-5.5"}}"#,
                r#"{"type":"event_msg","payload":{"type":"task_started"}}"#,
                r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#,
                &tc(1000, 600, 50, 1000),
                r#"{"type":"response_item","payload":{"type":"function_call"}}"#,
                &tc(3000, 2000, 120, 2000),
            ],
        );
        let t = u.tokens;
        assert_eq!((t.input, t.cache_read, t.output), (1000, 2000, 120), "the last totals, input less its cached part");
        assert_eq!((u.context, u.window), (2000, Some(258400)));
        assert_eq!((u.turns, u.tools), (1, 1));
        assert_eq!(u.model, "gpt-5.5");
        assert_eq!(u.by_model, BTreeMap::from([("gpt-5.5".to_string(), t)]), "all of it, once");
    }

    /// Codex's figures as Codex has them: what each running total adds goes
    /// to the model of that moment (a switch mid-session prices each part
    /// at its own model), totals that start again count from nothing; the
    /// context is what is in it now (`total_tokens`), its share past the
    /// 12000 any session starts with; the plan's limits as it says them.
    #[test]
    fn codex_prices_each_part_at_its_model_and_says_its_limits() {
        let tc = |input: u64, cached: u64, out: u64, last_total: u64, limits: &str| {
            format!(
                r#"{{"timestamp":"2026-11-17T10:00:00.000Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{input},"cached_input_tokens":{cached},"cache_write_input_tokens":5,"output_tokens":{out},"reasoning_output_tokens":3}},"last_token_usage":{{"input_tokens":1,"output_tokens":1,"total_tokens":{last_total}}},"model_context_window":112000}},"rate_limits":{limits}}}}}"#
            )
        };
        let none = r#"{"primary":null,"secondary":null}"#;
        let limits = r#"{"primary":{"used_percent":34.4,"window_minutes":300,"resets_at":1763400000},"secondary":{"used_percent":12.0,"window_minutes":10080,"resets_in_seconds":60}}"#;
        let u = feed_all(
            Kind::Codex,
            &[
                r#"{"type":"turn_context","payload":{"model":"gpt-5.5"}}"#,
                &tc(1000, 600, 50, 1000, none),
                r#"{"type":"turn_context","payload":{"model":"gpt-5.5-mini"}}"#,
                &tc(3000, 2000, 120, 62000, limits),
            ],
        );
        let at = |m: &str| u.by_model[m];
        assert_eq!((at("gpt-5.5").input, at("gpt-5.5").cache_read, at("gpt-5.5").output), (395, 600, 50));
        assert_eq!(
            (at("gpt-5.5-mini").input, at("gpt-5.5-mini").cache_read, at("gpt-5.5-mini").output),
            (600, 1400, 70),
            "only what the second total added"
        );
        assert_eq!(
            (u.tokens.input, u.tokens.cache_read, u.tokens.cache_write),
            (995, 2000, 5),
            "the totals: input less both of its cache parts"
        );
        assert_eq!((u.context, u.window, u.context_base), (62000, Some(112000), CODEX_BASE));
        let l = u.limits.expect("said");
        assert_eq!(l.primary.unwrap().resets_at, Some(1763400000));
        let reset = chrono::DateTime::parse_from_rfc3339("2026-11-17T10:00:00.000Z").unwrap().timestamp() + 60;
        assert_eq!((l.secondary.unwrap().window_minutes, l.secondary.unwrap().resets_at), (Some(10080), Some(reset)));
        assert_eq!(l.text(), "34%/12%");
        // The share as Codex shows it: (62000 - 12000) / (112000 - 12000).
        let s = Stats { usage: u.clone(), ..Stats::default() };
        assert_eq!(s.limit_text(), "34%/12%");
        assert_eq!(s.json("%1", "a:0.0")["limits"]["primary"]["window_minutes"], 300);
        // Totals that start again (a new session in the same file): all new.
        let again = feed_all(Kind::Codex, &[&tc(3000, 2000, 120, 1, none), &tc(500, 100, 10, 1, none)]);
        assert_eq!(again.by_model[""].input, 995 + 395, "995, then all of the new 395");
        assert!(again.limits.is_none(), "none said: none");
        // The share: Codex's (past 12000), Claude's (all of it); never past 100.
        assert_eq!(context_share(62000, 112000, CODEX_BASE), Some(50));
        assert_eq!(context_share(8000, 112000, CODEX_BASE), Some(0), "less than any session starts with");
        assert_eq!(context_share(40000, 100000, 0), Some(40));
        assert_eq!(context_share(500000, 100000, 0), Some(100));
        assert_eq!(context_share(1, 12000, CODEX_BASE), None, "a window no bigger than the base");
    }

    /// Numbers a transcript gives are the agent's to write: absurd ones
    /// make absurd figures, never a panic (which would start the watcher
    /// over and blank every agent).
    #[test]
    fn absurd_numbers_saturate() {
        let max = u64::MAX;
        let big = format!(
            r#"{{"type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{max},"cached_input_tokens":{max},"cache_write_input_tokens":{max},"output_tokens":{max}}},"last_token_usage":{{"input_tokens":{max},"output_tokens":{max}}},"model_context_window":{max}}},"rate_limits":{{"primary":{{"used_percent":1e308,"resets_in_seconds":{}}}}}}}}}"#,
            i64::MAX
        );
        let u = feed_all(Kind::Codex, &[&big, &big]);
        assert_eq!(u.tokens.total(), max);
        assert_eq!(u.context, max);
        assert!(u.limits.unwrap().primary.unwrap().resets_at.is_some());
        let mut many = Tokens { input: max, ..Tokens::default() };
        many.add(&Tokens { input: 1, output: max, ..Tokens::default() });
        assert_eq!((many.input, many.total()), (max, max));
        let claude = format!(
            r#"{{"type":"assistant","message":{{"id":"m","model":"x","content":[],"usage":{{"input_tokens":{max},"cache_read_input_tokens":{max},"output_tokens":1}}}}}}"#
        );
        assert_eq!(feed_all(Kind::Claude, &[&claude]).context, max);
        let iterations = format!(
            r#"{{"type":"assistant","message":{{"id":"m2","model":"x","content":[],"usage":{{"iterations":[{{"output_tokens":{max}}},{{"output_tokens":{max}}}]}}}}}}"#
        );
        assert_eq!(feed_all(Kind::Claude, &[&iterations]).tokens.output, max);
    }

    #[test]
    fn pi_says_its_own_cost() {
        let reply = |cost: f64| {
            format!(
                concat!(
                    r#"{{"type":"message","message":{{"role":"assistant","model":"claude-sonnet-5","#,
                    r#""content":[{{"type":"toolCall"}}],"#,
                    r#""usage":{{"input":10,"output":20,"cacheRead":100,"cacheWrite":5,"cost":{{"total":{}}}}}}}}}"#
                ),
                cost
            )
        };
        let u = feed_all(Kind::Pi, &[r#"{"type":"session","cwd":"/src"}"#, &reply(0.25), &reply(0.5)]);
        assert_eq!(u.cost, Some(0.75));
        let t = u.tokens;
        assert_eq!((t.input, t.output, t.cache_read, t.cache_write), (20, 40, 200, 10));
        assert_eq!((u.turns, u.tools, u.context), (2, 2, 115));
        let none = Prices::default();
        assert_eq!(u.priced(Some(&none)), (Some(0.75), false), "its own figure, priced or not");
        assert_eq!(u.priced(None), (Some(0.75), false), "with no list at all too");
    }

    #[test]
    fn cost_is_nothing_before_a_reply_and_marked_when_partly_unpriced() {
        let list = r#"{"m": {"input_cost_per_token": 1e-06, "output_cost_per_token": 2e-06}}"#;
        let prices = Prices::from_litellm(list, 0).unwrap();
        let fresh = Usage::default();
        assert_eq!(fresh.priced(Some(&prices)), (Some(0.0), false));
        assert_eq!(fresh.priced(None), (Some(0.0), false), "nothing used costs nothing, list or not");
        let mut u = Usage::default();
        u.count(Some("m"), Tokens { input: 1_000_000, ..Tokens::default() });
        assert_eq!(u.priced(Some(&prices)), (Some(1.0), false));
        assert_eq!(u.priced(None), (None, false), "no list: not known");
        u.count(Some("unknown"), Tokens { input: 5, ..Tokens::default() });
        assert_eq!(u.priced(Some(&prices)), (Some(1.0), true), "the rest priced, marked");
        let s = Stats { cost: Some(1.0), cost_partial: true, ..Stats::default() };
        assert_eq!(s.cost_text(), "$1.00+");
        assert_eq!(Stats::default().cost_text(), "");
        let mut only = Usage::default();
        only.count(Some("unknown"), Tokens { output: 5, ..Tokens::default() });
        assert_eq!(only.priced(Some(&prices)), (None, false), "nothing priced: not known");
    }

    #[test]
    fn helpers_add_their_tokens_but_not_their_context() {
        let mut main = Usage { model: "claude-opus-5-5".into(), context: 900, ..Usage::default() };
        main.count(None, Tokens { input: 10, ..Tokens::default() });
        let mut helper = Usage { model: "claude-haiku-4-5".into(), context: 50, turns: 3, ..Usage::default() };
        helper.count(None, Tokens { output: 7, ..Tokens::default() });
        let mut sum = Usage::default();
        sum.add(&main, true);
        sum.add(&helper, false);
        assert_eq!((sum.model.as_str(), sum.context), ("claude-opus-5-5", 900));
        assert_eq!((sum.tokens.input, sum.tokens.output, sum.turns), (10, 7, 3));
        assert_eq!(sum.by_model.len(), 2);
        assert_eq!(sum.cost, None, "neither says its cost");
    }

    #[test]
    fn a_tail_reads_whole_lines_as_they_come() {
        let dir = std::env::temp_dir().join(format!("keepane-tail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s.jsonl");
        let reply = |id: &str| claude_reply(id, "m", &[], r#"{"input_tokens":1,"output_tokens":2}"#);
        std::fs::write(&f, format!("{}\n{}", reply("a"), &reply("b")[..20])).unwrap();
        let mut t = Tail::new(Kind::Claude, f.clone());
        t.read();
        assert_eq!(t.usage.turns, 1, "the half-written line waits");
        std::fs::write(&f, format!("{}\n{}\n", reply("a"), reply("b"))).unwrap();
        t.read();
        assert_eq!(t.usage.turns, 2);
        t.read();
        assert_eq!(t.usage.turns, 2, "nothing new, nothing counted again");
        std::fs::write(&f, format!("{}\n", reply("c"))).unwrap();
        t.read();
        assert_eq!(t.usage.turns, 1, "written anew: read from the start");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_long_transcript_is_read_without_being_held() {
        let dir = std::env::temp_dir().join(format!("keepane-tail-long-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s.jsonl");
        let reply = |id: &str| claude_reply(id, "m", &[], r#"{"input_tokens":1,"output_tokens":2}"#);
        // A line longer than a piece (a picture in it), then lines enough to
        // cross piece ends many times, the last one half written.
        let long = reply("long").replacen('{', &format!(r#"{{"pad":"{}","#, "x".repeat(TAIL_PIECE * 2 + 7)), 1);
        let mut text = format!("{long}\n");
        let mut n = 1;
        while text.len() < TAIL_PIECE * 5 {
            text.push_str(&reply(&format!("r{n}")));
            text.push('\n');
            n += 1;
        }
        let last = reply("last");
        text.push_str(&last[..last.len() / 2]);
        std::fs::write(&f, &text).unwrap();
        let mut t = Tail::new(Kind::Claude, f.clone());
        t.read();
        assert_eq!(t.usage.turns, n, "every whole line, the long one too");
        assert_eq!(t.usage.tokens.output, 2 * n);
        assert_eq!(t.offset, text.len() as u64);
        assert_eq!(t.partial, last.as_bytes()[..last.len() / 2], "the half line waits");
        assert!(t.partial.capacity() <= TAIL_KEEP, "room given back: {} bytes held", t.partial.capacity());
        // The rest of it comes: the line read once, whole.
        text.push_str(&last[last.len() / 2..]);
        text.push('\n');
        std::fs::write(&f, &text).unwrap();
        t.read();
        assert_eq!(t.usage.turns, n + 1);
        assert!(t.partial.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn transcripts_are_found_where_each_agent_keeps_them() {
        let home = std::env::temp_dir().join(format!("keepane-agents-home-{}", std::process::id()));
        let cwd = if cfg!(windows) { r"C:\work\proj" } else { "/work/proj" };
        let claude = home.join(".claude").join("projects").join(claude_folder(cwd));
        let pi = home.join(".pi").join("agent").join("sessions").join(pi_folder(cwd));
        let today = chrono::Local::now().date_naive();
        let codex = home.join(".codex").join("sessions").join(today.format("%Y/%m/%d").to_string());
        for d in [&claude, &pi, &codex, &claude.join("s1").join("subagents")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(claude.join("s1.jsonl"), "").unwrap();
        std::fs::write(claude.join("notes.txt"), "").unwrap();
        std::fs::write(claude.join("s1").join("subagents").join("agent-a.jsonl"), "").unwrap();
        std::fs::write(pi.join("p.jsonl"), "").unwrap();
        let meta = |dir: &str| format!("{}\n", serde_json::json!({"type":"session_meta","payload":{"cwd": dir}}));
        std::fs::write(codex.join("rollout-mine.jsonl"), meta(&format!("{cwd}/"))).unwrap();
        std::fs::write(codex.join("rollout-other.jsonl"), meta("/elsewhere")).unwrap();
        let none = |_: &str| None;
        let hour_ago = SystemTime::now() - Duration::from_secs(3600);
        let names = |v: Vec<PathBuf>| -> Vec<String> {
            v.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(names(transcripts(Kind::Claude, cwd, hour_ago, &home, &none)), ["s1.jsonl"]);
        assert_eq!(names(helpers_of(&claude.join("s1.jsonl"))), ["agent-a.jsonl"]);
        // Older Claude Code: a helper's beside the sessions.
        assert!(is_helper(Kind::Claude, &claude.join("agent-1f2e.jsonl")));
        assert!(
            !is_helper(Kind::Claude, &claude.join("0c6d-4b1a.jsonl"))
                && !is_helper(Kind::Pi, &pi.join("agent-x.jsonl"))
        );
        assert_eq!(names(transcripts(Kind::Pi, cwd, hour_ago, &home, &none)), ["p.jsonl"]);
        assert_eq!(names(transcripts(Kind::Codex, cwd, hour_ago, &home, &none)), ["rollout-mine.jsonl"]);
        let later = SystemTime::now() + Duration::from_secs(3600);
        assert!(transcripts(Kind::Claude, cwd, later, &home, &none).is_empty(), "none written since");
        // CLAUDE_CONFIG_DIR moves Claude's.
        let moved = |k: &str| (k == "CLAUDE_CONFIG_DIR").then(|| home.join("nowhere").to_string_lossy().into_owned());
        assert!(transcripts(Kind::Claude, cwd, hour_ago, &home, &moved).is_empty());
        std::fs::remove_dir_all(&home).ok();
    }

    /// Two agents of a kind in one directory: a transcript begun after both
    /// started is the one started last's (the one started first had begun
    /// its own before).
    #[test]
    fn a_new_transcript_is_the_latest_started_agents() {
        let home = std::env::temp_dir().join(format!("keepane-agents-owner-{}", std::process::id()));
        let cwd = if cfg!(windows) { r"C:\work\two" } else { "/work/two" };
        let dir = home.join(".claude").join("projects").join(claude_folder(cwd));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("new.jsonl"), "").unwrap();
        let now = secs(SystemTime::now());
        let track = |started: u64| Track {
            kind: Kind::Claude,
            agent: 0,
            started,
            cwd: cwd.to_string(),
            tails: Vec::new(),
            cpu_at: None,
            cpu: 0.0,
            mem: 0,
            bound: Vec::new(),
            model: None,
        };
        let mut w = Watcher::default();
        w.tracks.insert(1, track(now - 100));
        w.tracks.insert(2, track(now - 50));
        let owner = w.owners(&home, &|_| None);
        assert_eq!(owner.get(&dir.join("new.jsonl")), Some(&2), "{owner:?}");

        // The first one's hook named that file: it is the first one's, the
        // second gets no guess at it. A file the hook named outside the
        // folder (a resumed session's, kept elsewhere) is its too.
        let elsewhere = home.join("old").join("resumed.jsonl");
        std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
        std::fs::write(&elsewhere, "").unwrap();
        w.bind(
            vec![
                Bind {
                    pane: 1,
                    at: now,
                    transcript: Some(dir.join("new.jsonl")),
                    session: None,
                    model: Some("claude-x".into()),
                },
                Bind { pane: 1, at: now, transcript: Some(elsewhere.clone()), session: None, model: None },
            ],
            now,
            &home,
            &|_| None,
        );
        let owner = w.owners(&home, &|_| None);
        assert_eq!((owner.get(&dir.join("new.jsonl")), owner.get(&elsewhere)), (Some(&1), Some(&1)), "{owner:?}");
        assert_eq!(owner.len(), 2, "{owner:?}");
        assert_eq!(w.tracks[&1].model.as_deref(), Some("claude-x"), "a later bind without a model keeps it");
        std::fs::remove_dir_all(&home).ok();
    }

    /// A hook that says the session's id but not its file: the file found
    /// where the agent keeps it; an id that would be a path names nothing.
    #[test]
    fn a_session_id_finds_its_transcript() {
        let home = std::env::temp_dir().join(format!("keepane-agents-sid-{}", std::process::id()));
        let cwd = if cfg!(windows) { r"C:\work\sid" } else { "/work/sid" };
        let claude = home.join(".claude").join("projects").join(claude_folder(cwd));
        std::fs::create_dir_all(&claude).unwrap();
        std::fs::write(claude.join("abc-1.jsonl"), "").unwrap();
        let day = home.join(".codex").join("sessions").join("2025").join("12").join("30");
        std::fs::create_dir_all(&day).unwrap();
        std::fs::write(day.join("rollout-2025-12-30T10-00-00-0193ab.jsonl"), "").unwrap();
        let none = |_: &str| None;
        assert_eq!(transcript_of_session(Kind::Claude, cwd, "abc-1", &home, &none), Some(claude.join("abc-1.jsonl")));
        assert_eq!(
            transcript_of_session(Kind::Codex, cwd, "0193ab", &home, &none),
            Some(day.join("rollout-2025-12-30T10-00-00-0193ab.jsonl"))
        );
        assert_eq!(transcript_of_session(Kind::Claude, cwd, "nope", &home, &none), None);
        assert_eq!(transcript_of_session(Kind::Claude, cwd, "../abc-1", &home, &none), None, "a path, not an id");
        assert_eq!(transcript_of_session(Kind::Cursor, cwd, "abc-1", &home, &none), None);
        // A hook's binding with the id alone: that file is the agent's.
        let mut w = Watcher::default();
        w.tracks.insert(
            7,
            Track {
                kind: Kind::Claude,
                agent: 0,
                started: 10,
                cwd: cwd.to_string(),
                tails: Vec::new(),
                cpu_at: None,
                cpu: 0.0,
                mem: 0,
                bound: Vec::new(),
                model: None,
            },
        );
        let only_id = Bind { pane: 7, at: 20, transcript: None, session: Some("abc-1".into()), model: None };
        w.bind(vec![only_id], 20, &home, &none);
        assert_eq!(w.tracks[&7].bound, [claude.join("abc-1.jsonl")]);
        std::fs::remove_dir_all(&home).ok();
    }

    /// A binding goes to the pane's agent only if that agent had started
    /// when it came (a later agent is another); one for a pane whose agent
    /// is not found yet waits `BIND_WAIT`, then goes.
    #[test]
    fn a_binding_is_for_the_agent_that_was_there() {
        let now = 1_000_000;
        let track = |started: u64| Track {
            kind: Kind::Codex,
            agent: 0,
            started,
            cwd: String::new(),
            tails: Vec::new(),
            cpu_at: None,
            cpu: 0.0,
            mem: 0,
            bound: Vec::new(),
            model: None,
        };
        let bind = |pane, at| Bind {
            pane,
            at,
            transcript: Some(PathBuf::from(format!("/t/{pane}-{at}.jsonl"))),
            session: None,
            model: None,
        };
        let mut w = Watcher::default();
        w.tracks.insert(1, track(now - 10));
        w.tracks.insert(2, track(now + 60));
        w.bind(vec![bind(1, now), bind(2, now), bind(3, now)], now, Path::new(""), &|_| None);
        assert_eq!(w.tracks[&1].bound.len(), 1, "started before it: its");
        assert!(w.tracks[&2].bound.is_empty(), "started after it: another agent's");
        assert_eq!(w.pending, [bind(3, now)], "pane 3's agent not found yet: kept");
        w.tracks.insert(3, track(now - 1));
        w.bind(Vec::new(), now + 5, Path::new(""), &|_| None);
        assert_eq!((w.tracks[&3].bound.len(), w.pending.len()), (1, 0), "found: taken");
        w.bind(vec![bind(4, now)], now + BIND_WAIT, Path::new(""), &|_| None);
        assert!(w.pending.is_empty(), "waited too long: dropped");
        w.bind(vec![bind(1, now)], now, Path::new(""), &|_| None);
        assert_eq!(w.tracks[&1].bound.len(), 1, "the same file once");
    }

    #[test]
    fn the_formats_say_it_as_it_reads() {
        let mut usage =
            Usage { model: "claude-opus-5-5".into(), tools: 42, turns: 10, context: 340_000, ..Usage::default() };
        usage.tokens = Tokens { input: 1_000, cache_read: 1_200_000, output: 3_000, ..Tokens::default() };
        let s = Stats {
            usage,
            cost: Some(2.1),
            cost_partial: false,
            context_pct: Some(34),
            cpu: 12.4,
            mem: 812 * 1024 * 1024,
            ..Stats::default()
        };
        let mut ctx = crate::format::Context::default();
        s.fill(&mut ctx);
        let got = [
            &ctx.agent,
            &ctx.agent_model,
            &ctx.agent_cost,
            &ctx.agent_tokens,
            &ctx.agent_context,
            &ctx.agent_cpu,
            &ctx.agent_mem,
            &ctx.agent_tools,
            &ctx.agent_turns,
        ];
        assert_eq!(got, ["claude", "claude-opus-5-5", "$2.10", "1.2M", "34%", "12%", "812M", "42", "10"]);
        let no_window = Stats { context_pct: None, ..s };
        assert_eq!(no_window.context_text(), "340k", "its size when the window is not known");
    }

    #[test]
    fn list_agents_json_gives_numbers() {
        let s = Stats { cost: Some(221.948615 + 1.127722), context_pct: Some(30), ..Stats::default() };
        let v = s.json("%2", "a:0.0");
        assert_eq!(v["cost"], serde_json::json!(223.076337), "to a millionth, no float noise");
        assert_eq!((v["agent"].as_str(), v["context_pct"].as_u64()), (Some("claude"), Some(30)));
        let none = Stats::default().json("%2", "a:0.0");
        assert!(none["cost"].is_null() && none["context_pct"].is_null(), "not known: null");
    }

    #[test]
    fn folder_names_and_directories() {
        assert_eq!(claude_folder(r"C:\Users\me\src\x.y"), "C--Users-me-src-x-y");
        assert_eq!(claude_folder("/home/me/src"), "-home-me-src");
        assert_eq!(pi_folder(r"C:\Users\me\src"), "--C--Users-me-src--");
        assert_eq!(pi_folder("/home/me/src"), "--home-me-src--");
        assert_eq!(dir_key(r"C:\src\"), dir_key(r"C:\src"));
        assert_eq!(dir_key("/a/b/"), dir_key("/a/b"));
    }

    #[test]
    fn a_process_is_looked_at_again_under_a_new_name() {
        let mut kinds = HashMap::new();
        assert_eq!(kind_of(&mut kinds, 7, "wrapper"), None);
        assert_eq!(kind_of(&mut kinds, 7, "codex"), Some(Kind::Codex), "it ran exec");
        assert_eq!(kind_of(&mut kinds, 7, "codex"), Some(Kind::Codex));
        assert_eq!(kind_of(&mut kinds, 7, "sleep"), None, "and again");
        assert_eq!(kinds.len(), 1, "one entry a process");
    }

    #[test]
    fn which_process_is_an_agent() {
        let none = || None;
        assert_eq!(Kind::of("claude.exe", none), Some(Kind::Claude));
        assert_eq!(Kind::of("/usr/local/bin/codex", none), Some(Kind::Codex));
        assert_eq!(Kind::of(r"C:\bin\pi.EXE", none), Some(Kind::Pi));
        assert_eq!(Kind::of("pwsh", || Some("anything".into())), None);
        let cl = |s: &str| {
            let s = s.to_string();
            move || Some(s)
        };
        let claude = r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js";
        assert_eq!(Kind::of("node.exe", cl(claude)), Some(Kind::Claude));
        let pi = "node /usr/lib/node_modules/@mariozechner/pi-coding-agent/dist/cli.js";
        assert_eq!(Kind::of("node", cl(pi)), Some(Kind::Pi));
        assert_eq!(Kind::of("node", cl("node /x/@openai/codex/bin/codex.js")), Some(Kind::Codex));
        assert_eq!(
            Kind::of("bun", cl("bun x @anthropic-ai/claude-code")),
            Some(Kind::Claude),
            "run by its package name"
        );
        assert_eq!(Kind::of("node", cl("node server.js")), None);
        assert_eq!(Kind::of("node", none), None, "a command line not read: not an agent");
        // Cursor CLI: by its old name; by its new one (`agent`) or as the
        // node that runs its script, only from Cursor's own folder.
        assert_eq!(Kind::of(r"C:\Users\me\AppData\Local\cursor-agent\cursor-agent.exe", none), Some(Kind::Cursor));
        let unix = "/home/me/.local/bin/agent --use-system-ca /home/me/.local/share/cursor-agent/versions/1/index.js";
        assert_eq!(Kind::of("node", cl(unix)), Some(Kind::Cursor));
        assert_eq!(Kind::of("agent", cl(unix)), Some(Kind::Cursor));
        let win = r#""C:\Users\me\AppData\Local\cursor-agent\agent.exe" -p hi"#;
        assert_eq!(Kind::of("agent.exe", cl(win)), Some(Kind::Cursor));
        assert_eq!(Kind::of("agent", cl("agent --serve")), None, "another program called agent");
        assert_eq!(Kind::of("agent", none), None);
        assert_eq!(Kind::Cursor.word(), "cursor");
        // An agent of a definition file (the shipped codewhale): by its
        // programs, its .cmd shim run by cmd.exe, the node that runs it.
        let cw = Kind::of("codew.exe", none).expect("codewhale is defined");
        assert!(matches!(cw, Kind::Defined(_)) && cw.word() == "codewhale" && !cw.read(), "{cw:?}");
        assert_eq!(Kind::of(r"C:\npm\codewhale.exe", none), Some(cw));
        assert_eq!(Kind::of("cmd.exe", cl(r#"cmd.exe /c "C:\npm\codewhale.cmd""#)), Some(cw));
        assert_eq!(Kind::of("node", cl("node /npm/node_modules/codewhale/bin/codewhale.js")), Some(cw));
        assert_eq!(Kind::of("cmd.exe", cl("cmd.exe /c dir")), None, "another cmd");
        assert_eq!(Kind::of("cmd.exe", none), None);
        assert_eq!(cw.def().map(|d| d.title().to_string()).as_deref(), Some("CodeWhale"));
        // Its transcripts are not read: its counts are not known, not 0.
        let cursor = Stats { kind: Kind::Cursor, ..Stats::default() };
        assert_eq!(cursor.counts(), [String::new(), String::new(), String::new()]);
        let mut ctx = crate::format::Context::default();
        cursor.fill(&mut ctx);
        assert_eq!((ctx.agent.as_str(), ctx.agent_tokens.as_str(), ctx.agent_cost.as_str()), ("cursor", "", ""));
        assert_eq!(Stats::default().counts(), ["0".to_string(), "0".into(), "0".into()], "Claude's: known");
    }

    /// What an agent still runs in the background: only steps begun so and
    /// not over, whichever turn began them; the oldest named, its command
    /// on one line; nothing when none runs.
    #[test]
    fn what_still_runs_in_the_background() {
        use super::super::trace::{Span, SpanKind};
        let step = |id: &str, start: i64, background: bool, end: Option<i64>, detail: &str| {
            let mut s = Span::new(id.into(), Some("t1".into()), SpanKind::of_tool("Bash"), "Bash".into(), start);
            (s.background, s.end, s.detail) = (background, end, detail.into());
            s
        };
        let mut a = Stats::default();
        assert_eq!(a.background(), (0, String::new(), 0), "no steps");
        a.trace = Arc::new(vec![
            step("a", 1_000, false, None, "cargo build"),
            step("b", 9_000, true, None, "cargo test"),
            step("c", 5_500, true, None, "gh run watch 7\n  --exit-status"),
            step("d", 2_000, true, Some(3_000), "npm run dev"),
        ]);
        assert_eq!(a.background(), (2, "gh run watch 7 --exit-status".into(), 5));
        let mut ctx = crate::format::Context::default();
        a.fill(&mut ctx);
        assert_eq!(
            (ctx.agent_background, ctx.agent_background_text.as_str(), ctx.agent_background_since),
            (2, "gh run watch 7 --exit-status", 5)
        );
        // Over (its task told it ended): none left.
        a.trace = Arc::new(vec![step("c", 5_500, true, Some(9_000), "gh run watch 7")]);
        assert_eq!(a.background().0, 0);
    }

    /// The watcher on this machine's processes: a pane whose process (this
    /// test) runs no agent has none.
    #[test]
    fn a_pane_without_an_agent_has_none() {
        let mut w = Watcher::default();
        let me = PaneInfo { id: 1, pid: std::process::id(), path: String::new() };
        assert!(w.look(&[me], None, Vec::new()).is_empty());
        assert!(w.look(&[], None, Vec::new()).is_empty(), "no panes, no agents");
    }
}
