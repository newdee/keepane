//! When a pane is done, and who is told (`done-events`): a command that ran
//! `done-after` seconds or more ended, an agent's turn ended, an agent waits
//! for the person (its hook ran `pane-wait`), a message's task ended, the
//! pane's program exited, or a pane with no agent in it rang the bell. Kept for the phone's page
//! (`list-done`), raised on the desktop with `notify`, handed to the
//! `pane-done` hook (in `KEEPANE_DONE_*` variables) and sent to
//! `done-webhook`, as keepane's JSON, plain text, or the body a chat's
//! incoming webhook takes (Feishu, WeCom, DingTalk, Slack, Discord), signed
//! with `done-webhook-secret` for a Feishu or DingTalk bot that checks.
//!
//! The webhook goes out through `curl`, as `update` and `public_ip` do: its
//! address and body on curl's standard input (`-K -`), so neither shows in
//! the list of processes, on a thread of its own, so a slow chat never holds
//! the server up.

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::actor::WorkMode;
use super::{ClientId, Event, Outcome, PaneId, Server};
use crate::command::Target;

/// How many are kept for `list-done` and the phone.
pub const KEPT: usize = 100;

/// One telling per pane in this long: an agent's turn and the task it
/// finished end together, and are one thing to the person told.
const GATE: Duration = Duration::from_secs(3);

/// One bell per pane in this long: a program can ring on and on (a binary
/// file printed, a completion that keeps failing), and a bell asks for the
/// person once.
const BELL_GATE: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Command,
    Agent,
    Wait,
    Task,
    Exit,
    Bell,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Command => "command",
            Kind::Agent => "agent",
            Kind::Wait => "wait",
            Kind::Task => "task",
            Kind::Exit => "exit",
            Kind::Bell => "bell",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub id: u64,
    pub at: chrono::DateTime<chrono::Local>,
    pub kind: Kind,
    pub pane: PaneId,
    /// `session:window.pane`, as it was then.
    pub place: String,
    pub name: String,
    pub text: String,
    /// Whether it went well, when that is known.
    pub ok: Option<bool>,
    /// The exit code itself, when it is known.
    pub exit: Option<i32>,
    pub secs: Option<u64>,
    /// What it printed last (`done-lines`), oldest first; for an agent, what
    /// it last said it is doing (`pane-status`).
    pub output: Vec<String>,
    /// What an agent's work did in its repository.
    pub git: Option<crate::git::Work>,
}

/// The most of a pane's last lines a telling carries, in characters.
const OUTPUT_MAX: usize = 1500;

/// A pane's last lines, as many as fit in `OUTPUT_MAX`, keeping the last.
pub fn trim_output(mut lines: Vec<String>) -> Vec<String> {
    let mut total = 0;
    let mut keep = lines.len();
    for (i, l) in lines.iter().enumerate().rev() {
        total += l.chars().count() + 1;
        if total > OUTPUT_MAX {
            break;
        }
        keep = i;
    }
    lines.drain(..keep);
    lines
}

impl Done {
    /// The pane: its name and where it is, or where it is.
    pub fn who(&self) -> String {
        if self.name.is_empty() { self.place.clone() } else { format!("{} ({})", self.name, self.place) }
    }

    /// One line that says it all.
    pub fn line(&self) -> String {
        format!("{}: {}", self.who(), self.text)
    }

    /// The line, what the pane printed last under it, and what the work
    /// did in its repository.
    pub fn full(&self) -> String {
        let mut out = vec![self.line()];
        out.extend(self.output.iter().cloned());
        if let Some(g) = &self.git {
            out.push(format!("git: {}", g.lines().join("\n")));
        }
        out.join("\n")
    }

    pub fn json(&self, host: &str) -> Value {
        json!({
            "id": self.id,
            "at": self.at.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            "kind": self.kind.as_str(),
            "host": host,
            "pane": format!("%{}", self.pane),
            "name": self.name,
            "place": self.place,
            "text": self.line(),
            "ok": self.ok,
            "exit": self.exit,
            "seconds": self.secs,
            "output": self.output,
            "git": self.git,
        })
    }
}

/// How it ended, as far as that is known: whether it went well, its exit
/// code, how long it took, what an agent's work did in its repository.
#[derive(Default)]
pub struct Ended {
    pub ok: Option<bool>,
    pub exit: Option<i32>,
    pub secs: Option<u64>,
    pub git: Option<crate::git::Work>,
}

/// What is kept: the latest ones, the next number, when each pane was last
/// told of, and when its bell was.
#[derive(Default)]
pub struct DoneLog {
    pub list: VecDeque<Done>,
    next: u64,
    last: HashMap<PaneId, Instant>,
    bells: HashMap<PaneId, Instant>,
}

/// A span as a person reads it: `45s`, `5m 12s`, `1h 3m`.
pub fn took(secs: u64) -> String {
    match secs {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

/// What a person reads when a command ends: its exit code only when the
/// shell gave the code itself.
pub fn command_text(command: &str, secs: u64, failed: bool, exit: Option<i32>) -> String {
    let command = if command.is_empty() { "a command" } else { command };
    match (failed, exit) {
        (true, Some(code)) => format!("{command} failed (exit {code}) after {}", took(secs)),
        (true, None) => format!("{command} failed after {}", took(secs)),
        _ => format!("{command} finished in {}", took(secs)),
    }
}

/// A pane's command line as a person names the program: `pwsh` for
/// `"C:\Program Files\PowerShell\7\pwsh.exe" -NoLogo`, `bash` for
/// `/bin/bash -l`. Either separator, on any system (the line may be
/// Windows' read on Linux, or the other way round).
pub fn program_name(command: &str) -> String {
    let c = command.trim();
    let program = if let Some(rest) = c.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest)
    } else if let Some(i) = c.to_ascii_lowercase().find(".exe") {
        // An unquoted Windows path may hold spaces: up to its `.exe`.
        &c[..i + 4]
    } else {
        c.split_whitespace().next().unwrap_or(c)
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let lower = name.to_ascii_lowercase();
    match lower.strip_suffix(".exe") {
        Some(_) => name[..name.len() - 4].to_string(),
        None => name.to_string(),
    }
}

/// A message's words, short: its first line, at most 60 characters.
pub fn gist(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    let mut out: String = line.chars().take(60).collect();
    if line.chars().count() > 60 || text.lines().nth(1).is_some() {
        out.push('…');
    }
    out
}

/// What an agent whose turn ended still runs in the background, as said
/// after "the agent finished its turn": `(how many, the oldest, since)` as
/// `Stats::background` gives it; empty when nothing runs.
pub fn still_running((count, oldest, _): (usize, String, i64)) -> String {
    match count {
        0 => String::new(),
        1 => format!("; still running in the background: {}", gist(&oldest)),
        n => format!("; {n} still running in the background, the first: {}", gist(&oldest)),
    }
}

/// A request for the webhook: where it goes, its content type, its body.
pub struct Request {
    pub url: String,
    pub content_type: &'static str,
    pub body: String,
}

/// The webhook's request, in the shape `format` names. A chat's message
/// starts `keepane`, which a Feishu or DingTalk bot's keyword check can be
/// set to. With a `secret`, a Feishu or DingTalk message is signed as its
/// bot's signature check wants (Feishu: in the body, the time in seconds;
/// DingTalk: in the address, in milliseconds); `now_ms` is the Unix time in
/// milliseconds. Other shapes have no signature and go as they are.
#[cfg(test)]
pub fn webhook_request(url: &str, format: &str, secret: &str, d: &Done, host: &str, now_ms: i64) -> Request {
    let text = format!("keepane · {host}\n{}", d.full());
    message_request(url, format, secret, &text, &d.full(), d.json(host), now_ms)
}

/// The webhook's request for any message: `text` for a chat (it starts
/// `keepane`), `plain` for the `text` shape, `json` for the plain JSON one.
pub fn message_request(
    url: &str,
    format: &str,
    secret: &str,
    text: &str,
    plain: &str,
    json: Value,
    now_ms: i64,
) -> Request {
    let json_type = "application/json; charset=utf-8";
    let mut url = url.to_string();
    let mut body = match format {
        "text" => return Request { url, content_type: "text/plain; charset=utf-8", body: plain.to_string() },
        "feishu" => json!({ "msg_type": "text", "content": { "text": text } }),
        "wecom" | "dingtalk" => json!({ "msgtype": "text", "text": { "content": text } }),
        "slack" => json!({ "text": text }),
        "discord" => json!({ "content": text }),
        _ => json,
    };
    if !secret.is_empty() {
        match format {
            "feishu" => {
                let ts = now_ms.div_euclid(1000).to_string();
                let sign = crate::link::b64_std(&crate::link::hmac(format!("{ts}\n{secret}").as_bytes(), b""));
                body["timestamp"] = json!(ts);
                body["sign"] = json!(sign);
            }
            "dingtalk" => {
                let ts = now_ms.to_string();
                let sign =
                    crate::link::b64_std(&crate::link::hmac(secret.as_bytes(), format!("{ts}\n{secret}").as_bytes()));
                let join = if url.contains('?') { '&' } else { '?' };
                url = format!("{url}{join}timestamp={ts}&sign={}", url_escape(&sign));
            }
            _ => {}
        }
    }
    Request { url, content_type: json_type, body: body.to_string() }
}

/// Base64's `+`, `/` and `=` as an address's query writes them.
fn url_escape(s: &str) -> String {
    s.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D")
}

/// A string as curl's config file quotes it.
pub(super) fn curl_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What curl reads on its standard input (`-K -`): the whole request.
pub fn curl_config(url: &str, content_type: &str, body: &str) -> String {
    format!(
        "url = {}\nheader = {}\ndata-binary = {}\nmax-time = 10\nsilent\nshow-error\nfail\n",
        curl_quote(url),
        curl_quote(&format!("Content-Type: {content_type}")),
        curl_quote(body)
    )
}

/// A chat that answers 200 and still refuses (Feishu, WeCom, DingTalk say
/// so in their JSON: a `code`, `errcode` or `StatusCode` that is not 0):
/// what it said.
pub fn chat_refused(answer: &str) -> Option<String> {
    let v: Value = serde_json::from_str(answer.trim()).ok()?;
    let code = ["code", "errcode", "StatusCode"].iter().find_map(|k| v.get(*k).and_then(Value::as_i64))?;
    if code == 0 {
        return None;
    }
    let msg = ["msg", "errmsg", "StatusMessage"].iter().find_map(|k| v.get(*k).and_then(Value::as_str)).unwrap_or("");
    Some(format!("refused ({code}): {msg}"))
}

/// Send one request through curl; what went wrong, if anything.
fn run_curl(config: &str) -> Result<(), String> {
    let mut c = crate::platform::process::quiet_command("curl");
    c.args(["-K", "-"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("curl could not be run: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(config.as_bytes()).map_err(|e| format!("curl: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("curl exited with {}", out.status) } else { err });
    }
    match chat_refused(&String::from_utf8_lossy(&out.stdout)) {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

impl Server {
    /// Where a pane is, as a person names it: `session:window.pane`.
    pub(super) fn place_text(&self, pid: PaneId) -> String {
        let Some((sid, widx)) = self.place_of(pid) else { return format!("%{pid}") };
        let Some(s) = self.session(sid) else { return format!("%{pid}") };
        let pidx = s.windows[widx].layout.panes().iter().position(|p| *p == pid).unwrap_or(0);
        format!("{}:{}.{}", s.name, widx + self.opts.base_index, pidx + self.opts.pane_base_index)
    }

    /// A pane is done: kept and told, if `done-events` has this kind, the
    /// pane is one `done-panes` covers, and it was not told of a moment ago
    /// (nor, for a bell, its bell in the last minute).
    pub(super) fn pane_done(&mut self, pane: PaneId, kind: Kind, text: String, ended: Ended) {
        let Ended { ok, exit, secs, git } = ended;
        // An agent's turn over, or the program: whatever it waited on is.
        if matches!(kind, Kind::Agent | Kind::Task | Kind::Exit) {
            self.feishu_wait_over(pane);
        }
        if !self.opts.done_events.split_whitespace().any(|e| e == kind.as_str()) {
            return;
        }
        let Some(p) = self.pane_ref(pane) else { return };
        let name = p.actor.name.clone().unwrap_or_default();
        // What it printed last: a command's own lines, what a program left
        // at its end, what an agent last said it is doing.
        let n = self.opts.done_lines;
        let output = match kind {
            _ if n == 0 => Vec::new(),
            Kind::Agent => p.actor.status.as_ref().map(|(s, _)| vec![s.clone()]).unwrap_or_default(),
            // What it asks is on its screen; a bell's cause is what came last.
            Kind::Exit | Kind::Wait | Kind::Bell => p.last_lines(n, false),
            Kind::Command | Kind::Task => p.last_lines(n, true),
        };
        let output = trim_output(output);
        if self.opts.done_panes != "all" && name.is_empty() && p.actor.mode == WorkMode::Normal {
            return;
        }
        let now = Instant::now();
        // Only the last few seconds matter: the table stays as small as that.
        self.done.last.retain(|_, t| now.duration_since(*t) < GATE);
        self.done.bells.retain(|_, t| now.duration_since(*t) < BELL_GATE);
        if self.done.last.contains_key(&pane) || (kind == Kind::Bell && self.done.bells.contains_key(&pane)) {
            return;
        }
        self.done.last.insert(pane, now);
        if kind == Kind::Bell {
            self.done.bells.insert(pane, now);
        }
        self.done.next += 1;
        let d = Done {
            id: self.done.next,
            at: chrono::Local::now(),
            kind,
            pane,
            place: self.place_text(pane),
            name,
            text,
            ok,
            exit,
            secs,
            output,
            git,
        };
        self.done.list.push_back(d.clone());
        while self.done.list.len() > KEPT {
            self.done.list.pop_front();
        }
        let host = crate::sysinfo::hostname();
        let addr = self.address_of(pane);
        self.observe.pane(&addr, "done", &format!(",\"kind\":\"{}\",\"text\":{}", kind.as_str(), json!(d.text)));
        // The hook, with what it is about in its environment.
        self.hook_env = vec![
            ("KEEPANE_DONE_KIND".into(), kind.as_str().into()),
            ("KEEPANE_DONE_TEXT".into(), d.line()),
            ("KEEPANE_DONE_OUTPUT".into(), d.output.join("\n")),
            ("KEEPANE_DONE_PANE".into(), format!("%{pane}")),
            ("KEEPANE_DONE_NAME".into(), d.name.clone()),
            ("KEEPANE_DONE_OK".into(), d.ok.map(|o| if o { "1" } else { "0" }).unwrap_or_default().into()),
            ("KEEPANE_DONE_EXIT".into(), d.exit.map(|c| c.to_string()).unwrap_or_default()),
            ("KEEPANE_DONE_SECONDS".into(), d.secs.map(|s| s.to_string()).unwrap_or_default()),
            ("KEEPANE_DONE_GIT".into(), d.git.as_ref().map(|g| g.summary()).unwrap_or_default()),
            ("KEEPANE_DONE_JSON".into(), d.json(&host).to_string()),
        ];
        self.fire_hook("pane-done", None);
        self.hook_env.clear();
        if self.opts.notify {
            let go = crate::notify::go_to_pane_url(&self.socket, pane);
            // The line, and the last two the pane printed: what a notification shows.
            // With what the work did in its repository, in a line, first.
            let mut lines: Vec<String> = vec![d.text.clone()];
            lines.extend(d.git.as_ref().map(|g| g.summary()));
            lines.extend(d.output.iter().rev().take(2).rev().cloned());
            let body = lines.join("\n");
            crate::notify::notify_with(&format!("keepane: {}", d.who()), &body, Some(&go));
        }
        let text = format!("keepane · {host}\n{}", d.full());
        self.send_webhook(&text, &d.full(), d.json(&host));
        self.feishu_tell(&d, &host);
    }

    /// A message to the `done-webhook`, when one is set, in its format, by
    /// curl on a thread of its own (a failure comes back as an event).
    pub(super) fn send_webhook(&self, text: &str, plain: &str, json: Value) {
        let o = &self.opts;
        if o.done_webhook.is_empty() {
            return;
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let r =
            message_request(&o.done_webhook, &o.done_webhook_format, &o.done_webhook_secret, text, plain, json, now_ms);
        let config = curl_config(&r.url, r.content_type, &r.body);
        let events = self.events.clone();
        let spawned = std::thread::Builder::new().name("done-webhook".into()).spawn(move || {
            if let Err(why) = run_curl(&config) {
                let _ = events.send(Event::DoneWebhookFailed(why));
            }
        });
        if let Err(e) = spawned {
            log::warn!("done-webhook: {e}");
        }
    }

    /// `pane-wait`: the program in a pane waits for the person. The pane
    /// is `-t`'s, else the one it runs in (`-q`: outside a pane, nothing,
    /// quietly: the hook runs in every session of the agent).
    pub(super) fn pane_wait(
        &mut self,
        cid: Option<ClientId>,
        quiet: bool,
        target: Option<&Target>,
        text: &str,
    ) -> Outcome {
        let pid = match target {
            Some(t) => match self.resolve(Some(t), cid) {
                Ok((_, _, p)) => p,
                Err(e) => return Outcome::Error(e),
            },
            None => match self.caller_pane(cid) {
                Some(p) => p,
                None if quiet => return Outcome::Ok,
                None => return Outcome::Error("pane-wait: not run inside a keepane pane".into()),
            },
        };
        self.pane_wait_on(pid, text);
        Outcome::Ok
    }

    /// Pane `pid`'s program waits for the person, for `text` (its hook
    /// said, or its screen shows: `screenrules`): kept for the Trace and
    /// the clock, and told as `done-events` `wait`.
    pub(super) fn pane_wait_on(&mut self, pid: PaneId, text: &str) {
        let text = if text.trim().is_empty() {
            "waits for you".to_string()
        } else {
            format!("waits for you: {}", text.trim())
        };
        // Kept for the Trace whatever `done-events` tells.
        if let Some(p) = self.find_pane_mut(pid) {
            p.actor.waiting = Some((text.clone(), chrono::Utc::now().timestamp_millis()));
        }
        // Its screen showed this wait already (`screenrules`), and that was
        // told: the hook's words kept, not told again.
        if self.screen_watch.get(&pid).is_some_and(|w| w.waiting) {
            return;
        }
        self.pane_done(pid, Kind::Wait, text, Ended::default());
    }
}

/// What a kept wait (`pane_wait_on`) waits for, as `#{pane_waiting}` says
/// it: the program's own words on one line, else "waits for you".
pub(super) fn waiting_said(kept: &str) -> String {
    let words = kept.strip_prefix("waits for you: ").unwrap_or(kept);
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Server {
    /// `list-done`: the ones after number `after`, a line each, or JSON
    /// with the newest number there is (`last`: smaller than what a page
    /// saw means the server started again, and its numbers with it).
    pub(super) fn list_done(&self, after: u64, json_out: bool) -> String {
        let host = crate::sysinfo::hostname();
        let newer = self.done.list.iter().filter(|d| d.id > after);
        if json_out {
            let all: Vec<Value> = newer.map(|d| d.json(&host)).collect();
            return json!({ "last": self.done.next, "done": all }).to_string();
        }
        newer
            .map(|d| format!("#{} {} {:<7} {}", d.id, d.at.format("%H:%M:%S"), d.kind.as_str(), d.line()))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_wait_says_on_one_line() {
        assert_eq!(waiting_said("waits for you: Claude needs\tyour\npermission"), "Claude needs your permission");
        assert_eq!(waiting_said("waits for you"), "waits for you");
    }

    /// The body `format` gives, unsigned.
    fn webhook_body(format: &str, d: &Done) -> String {
        webhook_request("https://x/hook", format, "", d, "desk", 0).body
    }

    fn done(kind: Kind, name: &str, text: &str) -> Done {
        Done {
            id: 3,
            at: chrono::Local::now(),
            kind,
            pane: 4,
            place: "work:0.1".into(),
            name: name.into(),
            text: text.into(),
            ok: Some(true),
            exit: Some(0),
            secs: Some(312),
            output: Vec::new(),
            git: None,
        }
    }

    /// What the pane printed last goes under the line, in every channel
    /// that shows text, and as a list in keepane's JSON; the last lines are
    /// the ones kept when there is too much.
    #[test]
    fn the_last_lines_go_with_the_telling() {
        let mut d = done(Kind::Command, "build", "cargo test failed after 40s");
        assert_eq!(d.full(), d.line(), "no lines: the line alone");
        d.output = vec!["test a ... FAILED".into(), "error: 1 failed".into()];
        assert_eq!(d.full(), "build (work:0.1): cargo test failed after 40s\ntest a ... FAILED\nerror: 1 failed");
        assert_eq!(webhook_body("text", &d), d.full());
        let feishu: Value = serde_json::from_str(&webhook_body("feishu", &d)).unwrap();
        assert!(feishu["content"]["text"].as_str().unwrap().ends_with("error: 1 failed"));
        let j: Value = serde_json::from_str(&webhook_body("json", &d)).unwrap();
        assert_eq!(j["output"], json!(["test a ... FAILED", "error: 1 failed"]));
        assert_eq!(j["text"], d.line(), "the line stays one line");
        let long: Vec<String> = (0..40).map(|i| format!("{i:02} {}", "x".repeat(97))).collect();
        let kept = trim_output(long);
        assert!(kept.iter().map(|l| l.chars().count() + 1).sum::<usize>() <= OUTPUT_MAX);
        assert_eq!(kept.last().map(|l| &l[..2]), Some("39"), "the last lines are kept");
        assert_eq!(trim_output(vec!["a".into()]), ["a"]);
    }

    /// What an agent's work did in its repository goes under the line (after
    /// what the pane printed) in every channel that shows text, and whole in
    /// keepane's JSON; none, nothing.
    #[test]
    fn an_agents_work_goes_with_the_telling() {
        let mut d = done(Kind::Agent, "agent", "the agent finished #4: fix the parser");
        assert_eq!(d.json("desk")["git"], Value::Null);
        d.output = vec!["fixed".into()];
        d.git = Some(crate::git::Work {
            branch: "main".into(),
            to: Some("5d6e7f8a".repeat(5)),
            from: Some("5d6e7f8a".repeat(5)),
            file_count: 1,
            added: 3,
            removed: 1,
            files: vec![crate::git::File { path: "src/a.rs".into(), added: Some(3), removed: Some(1) }],
            measured: true,
            ..Default::default()
        });
        assert_eq!(
            d.full(),
            "agent (work:0.1): the agent finished #4: fix the parser\nfixed\ngit: main 5d6e7f8: 1 file +3 -1\n  src/a.rs +3 -1"
        );
        assert_eq!(webhook_body("text", &d), d.full());
        let j: Value = serde_json::from_str(&webhook_body("json", &d)).unwrap();
        assert_eq!((j["git"]["branch"].as_str(), j["git"]["file_count"].as_u64()), (Some("main"), Some(1)));
        assert_eq!(j["text"], d.line(), "the line stays one line");
    }

    #[test]
    fn spans_and_lines_read_as_a_person_would() {
        assert_eq!(took(45), "45s");
        assert_eq!(took(312), "5m 12s");
        assert_eq!(took(3780), "1h 3m");
        assert_eq!(command_text("cargo test", 312, false, Some(0)), "cargo test finished in 5m 12s");
        assert_eq!(command_text("cargo test", 312, false, None), "cargo test finished in 5m 12s");
        assert_eq!(command_text("cargo test", 40, true, Some(101)), "cargo test failed (exit 101) after 40s");
        assert_eq!(command_text("cargo test", 40, true, None), "cargo test failed after 40s", "PowerShell: no code");
        assert_eq!(command_text("", 40, false, None), "a command finished in 40s");
        assert_eq!(program_name("\"C:\\Program Files\\PowerShell\\7\\pwsh.exe\" -NoLogo"), "pwsh");
        assert_eq!(program_name("C:\\Program Files\\PowerShell\\7\\pwsh.exe -NoLogo"), "pwsh");
        assert_eq!(program_name("C:\\Windows\\System32\\cmd.EXE"), "cmd");
        assert_eq!(program_name("/bin/bash -l"), "bash");
        assert_eq!(program_name("claude"), "claude");
        assert_eq!(program_name("  "), "");
        assert_eq!(gist("review the diff\nand the tests"), "review the diff…");
        assert_eq!(gist(&"x".repeat(70)).chars().count(), 61);
        // A turn over with work left in the background: said after it.
        assert_eq!(still_running((0, String::new(), 0)), "", "nothing runs: the line as it was");
        assert_eq!(still_running((1, "gh run watch 7".into(), 5)), "; still running in the background: gh run watch 7");
        assert_eq!(
            still_running((3, "cargo test".into(), 5)),
            "; 3 still running in the background, the first: cargo test"
        );
        assert_eq!(done(Kind::Command, "build", "t").line(), "build (work:0.1): t");
        assert_eq!(done(Kind::Command, "", "t").line(), "work:0.1: t");
    }

    #[test]
    fn each_chat_gets_its_own_body() {
        let d = done(Kind::Command, "build", "cargo test finished in 5m 12s");
        let body = |f| serde_json::from_str::<Value>(&webhook_body(f, &d)).unwrap();
        let said = "keepane · desk\nbuild (work:0.1): cargo test finished in 5m 12s";
        assert_eq!(body("feishu"), json!({"msg_type": "text", "content": {"text": said}}));
        assert_eq!(body("wecom"), json!({"msgtype": "text", "text": {"content": said}}));
        assert_eq!(body("dingtalk"), json!({"msgtype": "text", "text": {"content": said}}));
        assert_eq!(body("slack"), json!({"text": said}));
        assert_eq!(body("discord"), json!({"content": said}));
        let j = body("json");
        assert_eq!(
            (j["kind"].as_str(), j["pane"].as_str(), j["seconds"].as_u64()),
            (Some("command"), Some("%4"), Some(312))
        );
        assert_eq!(j["text"], "build (work:0.1): cargo test finished in 5m 12s");
        let r = webhook_request("https://x/hook", "text", "s", &d, "desk", 0);
        assert_eq!(
            (r.content_type, r.body.as_str(), r.url.as_str()),
            ("text/plain; charset=utf-8", "build (work:0.1): cargo test finished in 5m 12s", "https://x/hook"),
            "plain text: a secret changes nothing"
        );
    }

    /// With a secret, Feishu's body and DingTalk's address carry the time
    /// and the signature their docs give (the values from .NET's
    /// HMACSHA256, not from this code); without one, nothing is added; the
    /// other chats are never signed.
    #[test]
    fn a_secret_signs_feishu_and_dingtalk() {
        let d = done(Kind::Wait, "agent", "waits for you");
        let feishu = webhook_request("https://f/hook", "feishu", "abc", &d, "desk", 1_599_360_473_999);
        let body: Value = serde_json::from_str(&feishu.body).unwrap();
        assert_eq!(body["timestamp"], "1599360473", "seconds, as a string");
        assert_eq!(body["sign"], "cgtpJzI2j6bUDggbdGYjskCK3FPgKpTkwosfWsMzKqM=");
        assert_eq!(body["msg_type"], "text");
        assert_eq!(feishu.url, "https://f/hook");
        let ding =
            webhook_request("https://d/robot/send?access_token=t", "dingtalk", "SEC123", &d, "desk", 1_599_360_473_000);
        assert_eq!(
            ding.url,
            "https://d/robot/send?access_token=t&timestamp=1599360473000&sign=CJZXDPkcvkc8JitAy5%2Fib6OAhntAOvAnBpnQsV7QhAU%3D"
        );
        assert!(!ding.body.contains("sign"), "DingTalk's goes in the address only");
        let bare = webhook_request("https://d/send", "dingtalk", "SEC123", &d, "desk", 1);
        assert!(bare.url.starts_with("https://d/send?timestamp=1&sign="));
        let unsigned = webhook_request("https://f/hook", "feishu", "", &d, "desk", 1_599_360_473_999);
        assert_eq!(unsigned.body, webhook_body("feishu", &d));
        assert!(!unsigned.body.contains("sign"));
        for f in ["wecom", "slack", "discord", "json"] {
            let r = webhook_request("https://x/hook", f, "abc", &d, "desk", 5);
            assert_eq!((r.url.as_str(), r.body), ("https://x/hook", webhook_body(f, &d)), "{f}");
        }
    }

    /// curl reads its config quoted: a quote, a backslash or a line break
    /// in the body (or the address) stays what it was.
    #[test]
    fn curl_config_quotes_what_it_carries() {
        let cfg = curl_config("https://x/hook?a=1&b=\"2\"", "application/json", "{\"t\":\"a\\b\nc\"}");
        assert_eq!(
            cfg,
            "url = \"https://x/hook?a=1&b=\\\"2\\\"\"\nheader = \"Content-Type: application/json\"\n\
             data-binary = \"{\\\"t\\\":\\\"a\\\\b\\nc\\\"}\"\nmax-time = 10\nsilent\nshow-error\nfail\n"
        );
    }

    #[test]
    fn a_chat_that_says_no_is_heard() {
        assert_eq!(
            chat_refused("{\"code\":19021,\"msg\":\"sign match fail\"}").as_deref(),
            Some("refused (19021): sign match fail")
        );
        assert_eq!(
            chat_refused("{\"errcode\":310000,\"errmsg\":\"keywords not in content\"}").as_deref(),
            Some("refused (310000): keywords not in content")
        );
        assert_eq!(chat_refused("{\"StatusCode\":0,\"StatusMessage\":\"success\",\"code\":0}"), None);
        assert_eq!(chat_refused("{\"errcode\":0,\"errmsg\":\"ok\"}"), None);
        assert_eq!(chat_refused("ok"), None, "not JSON: taken as fine");
        assert_eq!(chat_refused(""), None);
    }
}
