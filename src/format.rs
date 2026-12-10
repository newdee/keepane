//! tmux-style format strings for the status line.
//!
//! Supported: `#S #W #I #P #T #H #F`, `#{session_name}`-style variables,
//! `#[fg=red,bg=default,bold]` style changes, `#(command)` whose output is
//! taken from a cache filled by the server (see `ShellCache`), `%H:%M` and
//! other strftime fields, and `##` for a literal `#`.

use crate::config::parse_color;
use crate::server::render::Style;
use std::collections::HashMap;
use vt100::Color;

/// Values a format can refer to: the session, window and pane a format is
/// being expanded for, and the client it is drawn on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Context {
    pub session: String,
    pub session_id: u32,
    pub session_windows: usize,
    /// Clients attached to the session.
    pub session_attached: usize,
    /// Unix time the session was created.
    pub session_created: i64,
    pub window: String,
    pub window_id: u32,
    pub window_index: usize,
    pub window_panes: usize,
    pub window_active: bool,
    pub window_last: bool,
    pub window_zoomed: bool,
    pub window_width: u16,
    pub window_height: u16,
    pub window_bell: bool,
    pub window_activity: bool,
    pub window_silence: bool,
    /// Window flags: `*` current, `-` last, `#` `!` `~` alerts, `Z` zoomed.
    pub flags: String,
    pub pane_index: usize,
    pub pane_id: u32,
    pub pane_title: String,
    pub pane_command: String,
    /// The command line the pane was started with.
    pub pane_start_command: String,
    /// Last known working directory of the pane (`#{pane_current_path}`).
    pub pane_path: String,
    pub pane_width: u16,
    pub pane_height: u16,
    pub pane_active: bool,
    /// The pane's program has exited (`remain-on-exit`), with this code.
    pub pane_dead: bool,
    /// Its program draws in the alternate screen (a full-screen program:
    /// no scrollback while it does), and it asked for the mouse.
    pub alternate_on: bool,
    pub mouse_any_flag: bool,
    pub pane_dead_status: Option<u32>,
    pub pane_synchronized: bool,
    /// In copy mode.
    pub pane_in_mode: bool,
    /// `passthrough` is on: its keys, the prefix too, go to its program.
    pub pane_passthrough: bool,
    pub pane_pid: Option<u32>,
    /// Unix time the pane's program was started, and of its last output.
    pub pane_start_time: i64,
    pub pane_activity: i64,
    /// How many times the pane has printed (keepane's own): changes with every
    /// output, where `pane_activity` changes once a second at most.
    pub pane_output_count: u64,
    /// Unix time the program exited, 0 while it runs.
    pub pane_dead_time: i64,
    /// Pane messages (docs/design/mailbox.md): the pane's name, its full
    /// address (`$1:@3.%7`), its work mode, whether it is free for its next
    /// message, how many wait in its inbox, and what it last said it is doing.
    pub pane_name: String,
    pub pane_address: String,
    pub pane_work_mode: String,
    pub pane_idle: bool,
    /// What it is up to, in a word (`Actor::state`): idle, busy, typing,
    /// no-agent, unknown, exited, or `-` in `normal` mode.
    pub pane_state: String,
    /// An `ai` pane whose agent has not said it is free since it started
    /// (no turn-end hook, most likely).
    pub pane_unheard: bool,
    /// What its agent waits on the person for (a permission, a question),
    /// on one line; empty when it waits for nothing. Since when, as a unix
    /// time (0 when it does not wait).
    pub pane_waiting: String,
    pub pane_waiting_since: i64,
    pub pane_inbox: usize,
    pub pane_status: String,
    /// The id of the message the pane is working on, empty when none.
    pub pane_message: String,
    /// Unix times: the session's last output and last attach.
    pub session_activity: i64,
    pub session_last_attached: i64,
    /// Unix time of the window's last output.
    pub window_activity_time: i64,
    /// First / last window of the session.
    pub window_start: bool,
    pub window_end: bool,
    /// The layout preset the window was last given, if any.
    pub window_layout: String,
    /// The pane was the active one before the current.
    pub pane_last: bool,
    /// The pane's cell rectangle in the window, and which edges it touches.
    pub pane_top: u16,
    pub pane_left: u16,
    pub pane_bottom: u16,
    pub pane_right: u16,
    pub pane_at_top: bool,
    pub pane_at_bottom: bool,
    pub pane_at_left: bool,
    pub pane_at_right: bool,
    pub cursor_x: u16,
    pub cursor_y: u16,
    /// Lines in the scrollback, and how many it may hold.
    pub history_size: usize,
    pub history_limit: usize,
    /// "copy-mode" while in copy mode, else empty.
    pub pane_mode: String,
    pub client_width: u16,
    pub client_height: u16,
    pub client_name: String,
    pub client_session: String,
    pub client_created: i64,
    pub client_activity: i64,
    pub client_prefix: bool,
    pub host: String,
    pub socket: String,
    /// The machine, read in-process (no `#(command)` needed): CPU and RAM
    /// in use as "37%", RAM in use as "6.2G", the battery as "84%" (empty
    /// with no battery) and whether it is charging, the time since boot.
    pub cpu_percentage: String,
    pub ram_percentage: String,
    pub ram_used: String,
    pub battery_percentage: String,
    pub battery_charging: bool,
    pub uptime: i64,
    /// The branch (or short commit) of the repository the pane's directory
    /// is in, empty outside one.
    pub git_branch: String,
    /// What git last said of that repository (`crate::git::Status`), each
    /// empty when there is none of it or git has not said: its commit
    /// (short), files changed (new ones too), commits ahead of and behind
    /// its upstream, files in conflict, and all of it in marks (`●3 ↑2`).
    pub git_head: String,
    pub git_changed: String,
    pub git_ahead: String,
    pub git_behind: String,
    pub git_conflicts: String,
    pub git_marks: String,
    /// A newer keepane's version when the daily check found one
    /// (`update-check`), else empty.
    pub keepane_update: String,
    /// The address this machine reaches the network from, and the one the
    /// internet sees it at (asked only while a format uses it); empty when
    /// not known.
    pub local_ip: String,
    pub public_ip: String,
    /// The phones' page address (`keepane web`), empty while it is off;
    /// and how many phones are on it.
    pub web_url: String,
    pub web_clients: String,
    /// The pane's directory with the home directory as `~`.
    pub pane_path_short: String,
    /// The last line the pane printed (`Pane::last_line`).
    pub pane_last_line: String,
    /// The program running in the pane right now (its newest descendant),
    /// e.g. `cargo` during a build; the shell's own name when idle.
    pub pane_pid_command: String,
    /// The agent the pane runs (`claude`, `codex`, `pi`), empty when none;
    /// the rest of its figures as they read (server `agents`): its model,
    /// its cost so far (`$1.23`; `$1.23+` when a model it used is not priced;
    /// empty when not known), the tokens it has
    /// used (`1.2M`), how full its context is (`34%`, or its size when the
    /// window is not known), its processes' CPU (`12%`) and memory
    /// (`812M`), the tools it has called and the replies it has made.
    pub agent: String,
    pub agent_model: String,
    pub agent_cost: String,
    pub agent_tokens: String,
    pub agent_context: String,
    /// The plan's limits used, as the agent says (Codex): `34%/12%`.
    pub agent_limit: String,
    pub agent_cpu: String,
    pub agent_mem: String,
    pub agent_tools: String,
    pub agent_turns: String,
    /// What its agent still runs in the background (its turn may be over,
    /// the pane free for a message): how many, the oldest one on one line,
    /// since when (unix seconds; 0 when none).
    pub agent_background: usize,
    pub agent_background_text: String,
    pub agent_background_since: i64,
    /// Where the pane's `ssh` goes (`root@web1:2222`), empty when it runs
    /// none (server `sshhosts`).
    pub pane_ssh_host: String,
    /// The machine whose pane it is (`host:port`), for a session of another
    /// machine copied here; empty for this machine's own.
    pub pane_machine: String,
    /// The name of the machine whose pane it is: this one's, or that
    /// machine's as it said it (empty until it has).
    pub pane_host: String,
    /// What the pane's `keepane link watch` shows (`raqs@macbook`), empty
    /// when it runs none.
    pub pane_watch: String,
    /// For a pane of another machine: its id there (`%7`), the one its
    /// messages go to as `host:port/%7`; empty for this machine's own.
    pub pane_there_id: String,
    /// For a pane of another machine: its place there (`window.pane` by
    /// that machine's indexes); empty for this machine's own.
    pub pane_there_place: String,
}

/// A count as people read it: `950`, `1.2k`, `123k`, `4.5M`, `1.2G`.
pub fn human_count(n: u64) -> String {
    let f = n as f64;
    match n {
        0..=999 => n.to_string(),
        1_000..=9_999 => format!("{:.1}k", f / 1e3),
        10_000..=999_999 => format!("{}k", n / 1_000),
        1_000_000..=99_999_999 => format!("{:.1}M", f / 1e6),
        100_000_000..=999_999_999 => format!("{}M", n / 1_000_000),
        _ => format!("{:.1}G", f / 1e9),
    }
}

/// Dollars as people read them: `$0.42`, `$12.30`, `$123`.
pub fn human_dollars(d: f64) -> String {
    if d >= 100.0 { format!("${}", d.round() as u64) } else { format!("${d:.2}") }
}

/// A number of seconds as people say it: `42s`, `5m`, `2h13m`, `3d2h`.
pub fn human_duration(secs: i64) -> String {
    let s = secs.max(0);
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86399 => format!("{}h{:02}m", s / 3600, (s % 3600) / 60),
        _ => format!("{}d{}h", s / 86400, (s % 86400) / 3600),
    }
}

/// How long a command took, as precisely as is worth reading: `85ms`,
/// `3.2s`, `42s`, `4m05s`, `2h13m`.
pub fn command_duration(ms: i64) -> String {
    let ms = ms.max(0);
    match ms {
        0..=999 => format!("{ms}ms"),
        1000..=9999 => format!("{:.1}s", ms as f64 / 1000.0),
        10_000..=59_999 => format!("{}s", ms / 1000),
        60_000..=3_599_999 => format!("{}m{:02}s", ms / 60_000, (ms / 1000) % 60),
        _ => human_duration(ms / 1000),
    }
}

/// `#{=10:var}` (first 10), `#{=-10:var}` (last 10), `#{b:var}` (basename),
/// `#{d:var}` (dirname), `#{t:var}` (a time as a clock), `#{s/a/b/:var}`
/// (substitution). Anything else before a colon is not a modifier.
fn is_modifier(m: &str) -> bool {
    matches!(m, "b" | "d" | "t")
        || m.strip_prefix('=').is_some_and(|n| n.strip_prefix('-').unwrap_or(n).parse::<usize>().is_ok())
        || (m.starts_with("s/") && m.ends_with('/') && m.matches('/').count() >= 3)
}

fn apply_modifier(m: &str, v: String) -> String {
    if let Some(n) = m.strip_prefix('=') {
        return match n.strip_prefix('-') {
            Some(k) => {
                let k: usize = k.parse().unwrap_or(0);
                let total = v.chars().count();
                v.chars().skip(total.saturating_sub(k)).collect()
            }
            None => v.chars().take(n.parse().unwrap_or(0)).collect(),
        };
    }
    // A path may end in a separator (`std::env::temp_dir` does); the last
    // component is still the last component.
    let trimmed = v.trim_end_matches(['/', '\\']);
    match m {
        "b" => trimmed.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
        "d" => match trimmed.rfind(['/', '\\']) {
            Some(i) => trimmed[..i].to_string(),
            None => v,
        },
        "t" => match v.parse::<i64>() {
            Ok(secs) => chrono::DateTime::from_timestamp(secs, 0)
                .map(|t| t.with_timezone(&chrono::Local).format("%a %b %e %H:%M:%S %Y").to_string())
                .unwrap_or(v),
            Err(_) => v,
        },
        _ => {
            // s/from/to/
            let body = &m[2..m.len() - 1];
            match body.split_once('/') {
                Some((from, to)) if !from.is_empty() => v.replace(from, to),
                _ => v,
            }
        }
    }
}

impl Context {
    pub fn var(&self, name: &str) -> Option<String> {
        if let Some((m, rest)) = name.split_once(':')
            && is_modifier(m)
        {
            return self.var(rest).map(|v| apply_modifier(m, v));
        }
        let flag = |b: bool| if b { "1" } else { "0" }.to_string();
        Some(match name {
            "session_name" | "S" => self.session.clone(),
            "session_id" => format!("${}", self.session_id),
            "session_windows" => self.session_windows.to_string(),
            "session_attached" => self.session_attached.to_string(),
            "session_created" => self.session_created.to_string(),
            "window_name" | "W" => self.window.clone(),
            "window_id" => format!("@{}", self.window_id),
            "window_index" | "I" => self.window_index.to_string(),
            "window_panes" => self.window_panes.to_string(),
            "window_active" => flag(self.window_active),
            "window_last_flag" => flag(self.window_last),
            "window_zoomed_flag" => flag(self.window_zoomed),
            "window_width" => self.window_width.to_string(),
            "window_height" => self.window_height.to_string(),
            "window_bell_flag" => flag(self.window_bell),
            "window_activity_flag" => flag(self.window_activity),
            "window_silence_flag" => flag(self.window_silence),
            "window_flags" | "F" => self.flags.clone(),
            "pane_index" | "P" => self.pane_index.to_string(),
            "pane_id" | "D" => format!("%{}", self.pane_id),
            "pane_title" | "T" => self.pane_title.clone(),
            "pane_current_command" => self.pane_command.clone(),
            "pane_name" => self.pane_name.clone(),
            "pane_address" => self.pane_address.clone(),
            "pane_work_mode" => self.pane_work_mode.clone(),
            "pane_idle" => flag(self.pane_idle),
            "pane_state" => self.pane_state.clone(),
            "pane_unheard" => flag(self.pane_unheard),
            "pane_waiting" => self.pane_waiting.clone(),
            "pane_waiting_since" => self.pane_waiting_since.to_string(),
            "pane_inbox" => self.pane_inbox.to_string(),
            "pane_status" => self.pane_status.clone(),
            "pane_message" => self.pane_message.clone(),
            "pane_start_command" => self.pane_start_command.clone(),
            "pane_current_path" => self.pane_path.clone(),
            "pane_width" => self.pane_width.to_string(),
            "pane_height" => self.pane_height.to_string(),
            "pane_active" => flag(self.pane_active),
            "pane_dead" => flag(self.pane_dead),
            "alternate_on" => flag(self.alternate_on),
            "mouse_any_flag" => flag(self.mouse_any_flag),
            "pane_dead_status" => self.pane_dead_status.map(|c| c.to_string()).unwrap_or_default(),
            "pane_synchronized" => flag(self.pane_synchronized),
            "pane_in_mode" => flag(self.pane_in_mode),
            "pane_passthrough" => flag(self.pane_passthrough),
            "pane_pid" => self.pane_pid.map(|p| p.to_string()).unwrap_or_default(),
            "pane_start_time" => self.pane_start_time.to_string(),
            "pane_activity" => self.pane_activity.to_string(),
            "pane_output_count" => self.pane_output_count.to_string(),
            "pane_dead_time" => {
                if self.pane_dead_time == 0 {
                    String::new()
                } else {
                    self.pane_dead_time.to_string()
                }
            }
            "session_activity" => self.session_activity.to_string(),
            "session_last_attached" => self.session_last_attached.to_string(),
            "window_activity" => self.window_activity_time.to_string(),
            "window_start_flag" => flag(self.window_start),
            "window_end_flag" => flag(self.window_end),
            "window_layout" => self.window_layout.clone(),
            "pane_last" => flag(self.pane_last),
            "pane_top" => self.pane_top.to_string(),
            "pane_left" => self.pane_left.to_string(),
            "pane_bottom" => self.pane_bottom.to_string(),
            "pane_right" => self.pane_right.to_string(),
            "pane_at_top" => flag(self.pane_at_top),
            "pane_at_bottom" => flag(self.pane_at_bottom),
            "pane_at_left" => flag(self.pane_at_left),
            "pane_at_right" => flag(self.pane_at_right),
            "cursor_x" => self.cursor_x.to_string(),
            "cursor_y" => self.cursor_y.to_string(),
            "history_size" => self.history_size.to_string(),
            "history_limit" => self.history_limit.to_string(),
            "pane_mode" => self.pane_mode.clone(),
            "client_width" => self.client_width.to_string(),
            "client_height" => self.client_height.to_string(),
            "client_name" => self.client_name.clone(),
            "client_session" => self.client_session.clone(),
            "client_created" => self.client_created.to_string(),
            "client_activity" => self.client_activity.to_string(),
            "client_prefix" => flag(self.client_prefix),
            "host" | "H" => self.host.clone(),
            "host_short" | "h" => self.host.split('.').next().unwrap_or("").to_string(),
            "socket_path" => self.socket.clone(),
            "cpu_percentage" => self.cpu_percentage.clone(),
            "ram_percentage" => self.ram_percentage.clone(),
            "ram_used" => self.ram_used.clone(),
            "battery_percentage" => self.battery_percentage.clone(),
            "battery_charging" => flag(self.battery_charging),
            "uptime" => human_duration(self.uptime),
            "git_branch" => self.git_branch.clone(),
            "git_head" => self.git_head.clone(),
            "git_changed" => self.git_changed.clone(),
            "git_ahead" => self.git_ahead.clone(),
            "git_behind" => self.git_behind.clone(),
            "git_conflicts" => self.git_conflicts.clone(),
            "git_marks" => self.git_marks.clone(),
            "keepane_update" => self.keepane_update.clone(),
            "local_ip" => self.local_ip.clone(),
            "public_ip" => self.public_ip.clone(),
            "web_url" => self.web_url.clone(),
            "web_clients" => self.web_clients.clone(),
            "pane_current_path_short" => self.pane_path_short.clone(),
            "pane_last_line" => self.pane_last_line.clone(),
            "pane_pid_command" => self.pane_pid_command.clone(),
            "agent" => self.agent.clone(),
            "agent_model" => self.agent_model.clone(),
            "agent_cost" => self.agent_cost.clone(),
            "agent_tokens" => self.agent_tokens.clone(),
            "agent_context" => self.agent_context.clone(),
            "agent_limit" => self.agent_limit.clone(),
            "agent_cpu" => self.agent_cpu.clone(),
            "agent_mem" => self.agent_mem.clone(),
            "agent_tools" => self.agent_tools.clone(),
            "agent_turns" => self.agent_turns.clone(),
            "agent_background" => self.agent_background.to_string(),
            "agent_background_text" => self.agent_background_text.clone(),
            "agent_background_since" => self.agent_background_since.to_string(),
            "pane_ssh_host" => self.pane_ssh_host.clone(),
            "pane_machine" => self.pane_machine.clone(),
            "pane_host" => self.pane_host.clone(),
            "pane_watch" => self.pane_watch.clone(),
            "pane_there_id" => self.pane_there_id.clone(),
            "pane_there_place" => self.pane_there_place.clone(),
            "version" => env!("CARGO_PKG_VERSION").to_string(),
            "pid" => std::process::id().to_string(),
            _ => return None,
        })
    }
}

/// Output of `#(command)` pieces, keyed by the command text. The server
/// refreshes entries every `status-interval` seconds; a missing entry means
/// the command has not finished yet and expands to "".
#[derive(Default, Debug)]
pub struct ShellCache {
    pub results: HashMap<String, String>,
    /// Commands seen during the last expansion, so the server knows what to run.
    pub wanted: Vec<String>,
}

/// A run of text with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub style: Style,
}

/// Expand `fmt` into styled segments. `base` is the style in effect at the
/// start and after `#[default]`.
pub fn expand(
    fmt: &str,
    ctx: &Context,
    cache: &mut ShellCache,
    base: Style,
    now: chrono::DateTime<chrono::Local>,
) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut style = base;
    let mut text = String::new();
    let mut chars = fmt.chars().peekable();
    let flush = |out: &mut Vec<Segment>, text: &mut String, style: Style| {
        if !text.is_empty() {
            out.push(Segment { text: std::mem::take(text), style });
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '#' => match chars.next() {
                Some('#') => text.push('#'),
                Some('[') => {
                    let spec: String = chars.by_ref().take_while(|&c| c != ']').collect();
                    flush(&mut out, &mut text, style);
                    style = apply_style(style, base, &spec);
                }
                Some('(') => {
                    let cmd = take_balanced(&mut chars, '(', ')');
                    if !cache.wanted.contains(&cmd) {
                        cache.wanted.push(cmd.clone());
                    }
                    if let Some(r) = cache.results.get(&cmd) {
                        text.push_str(r);
                    }
                }
                Some('{') => {
                    let raw = take_balanced(&mut chars, '{', '}');
                    let name = raw.trim();
                    // A conditional's branches are text, kept as written
                    // (`…#[default]  }`: the spaces after it too); only a
                    // name is trimmed.
                    if let Some(rest) = raw.trim_start().strip_prefix('?') {
                        // The chosen branch is a format in its own right.
                        let branch = conditional(rest, ctx, cache, now);
                        flush(&mut out, &mut text, style);
                        out.append(&mut expand(&branch, ctx, cache, style, now));
                    } else if let Some(v) = compare(name, ctx, cache, now) {
                        text.push_str(&v);
                    } else if let Some(v) = ctx.var(name) {
                        text.push_str(&v);
                    }
                }
                Some(v) => match ctx.var(&v.to_string()) {
                    Some(val) => text.push_str(&val),
                    None => {
                        text.push('#');
                        text.push(v);
                    }
                },
                None => text.push('#'),
            },
            '%' => match chars.next() {
                Some('%') => text.push('%'),
                Some(f) => {
                    // chrono's Display fails (and `to_string` would panic) on
                    // an unknown specifier; keep such text verbatim instead.
                    use std::fmt::Write;
                    let mut s = String::new();
                    if write!(s, "{}", now.format(&format!("%{f}"))).is_ok() {
                        text.push_str(&s);
                    } else {
                        text.push('%');
                        text.push(f);
                    }
                }
                None => text.push('%'),
            },
            c => text.push(c),
        }
    }
    flush(&mut out, &mut text, style);
    out
}

/// `#{?cond,yes,no}`: `cond` is a variable name, or `var==value` /
/// `var!=value`. A bare name is true when it is neither empty nor "0".
/// Either branch may itself contain `#{...}` and `#[...]` pieces, which the
/// caller expands, so only the text is chosen here.
fn conditional(spec: &str, ctx: &Context, cache: &mut ShellCache, now: chrono::DateTime<chrono::Local>) -> String {
    let parts = split_top_level(spec);
    let cond = parts.first().map(String::as_str).unwrap_or("");
    let yes = parts.get(1).cloned().unwrap_or_default();
    let no = parts.get(2).cloned().unwrap_or_default();
    let truth = if cond.contains("#{") {
        // A format as the condition (`#{?#{==:#{host},box},…}`): its
        // expansion decides.
        truthy(&plain_text(cond, ctx, cache, now))
    } else if let Some((name, want)) = cond.split_once("==") {
        ctx.var(name.trim()).unwrap_or_default() == want.trim()
    } else if let Some((name, want)) = cond.split_once("!=") {
        ctx.var(name.trim()).unwrap_or_default() != want.trim()
    } else {
        truthy(&ctx.var(cond.trim()).unwrap_or_default())
    };
    if truth { yes } else { no }
}

/// tmux's idea of true for a format's value: something, and not "0".
fn truthy(v: &str) -> bool {
    !v.is_empty() && v != "0"
}

/// A format expanded to plain text.
fn plain_text(f: &str, ctx: &Context, cache: &mut ShellCache, now: chrono::DateTime<chrono::Local>) -> String {
    expand(f, ctx, cache, Style::default(), now).into_iter().map(|s| s.text).collect()
}

/// tmux's comparison and matching forms, each operand a format:
/// `#{==:a,b}` `#{!=:a,b}` `#{<:a,b}` `#{>:a,b}` `#{<=:a,b}` `#{>=:a,b}`
/// (numbers compared as numbers when both are), `#{&&:a,b}` `#{||:a,b}`
/// (by truth), `#{m:pattern,string}` (a glob with `*` and `?`; `m/i:`
/// ignores case). The answer is "1" or "0"; None for anything else.
fn compare(name: &str, ctx: &Context, cache: &mut ShellCache, now: chrono::DateTime<chrono::Local>) -> Option<String> {
    let (op, rest) = name.split_once(':')?;
    let (op, flags) = op.split_once('/').unwrap_or((op, ""));
    if !matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||" | "m") {
        return None;
    }
    let parts = split_top_level(rest);
    let a = plain_text(parts.first().map(String::as_str).unwrap_or(""), ctx, cache, now);
    let b = plain_text(parts.get(1).map(String::as_str).unwrap_or(""), ctx, cache, now);
    let numbers = a.trim().parse::<f64>().ok().zip(b.trim().parse::<f64>().ok());
    let answer = match op {
        "==" => a == b,
        "!=" => a != b,
        "<" | ">" | "<=" | ">=" => {
            let ord = match numbers {
                Some((x, y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
                None => a.cmp(&b),
            };
            match op {
                "<" => ord.is_lt(),
                ">" => ord.is_gt(),
                "<=" => ord.is_le(),
                _ => ord.is_ge(),
            }
        }
        "&&" => truthy(&a) && truthy(&b),
        "||" => truthy(&a) || truthy(&b),
        _ => glob_matches(&a, &b, flags.contains('i')),
    };
    Some(if answer { "1".into() } else { "0".into() })
}

/// `*` any run, `?` any one character, everything else itself.
fn glob_matches(pattern: &str, text: &str, ignore_case: bool) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = if ignore_case {
        (pattern.to_lowercase().chars().collect(), text.to_lowercase().chars().collect())
    } else {
        (pattern.chars().collect(), text.chars().collect())
    };
    fn go(p: &[char], t: &[char]) -> bool {
        match p.first() {
            None => t.is_empty(),
            Some('*') => (0..=t.len()).any(|i| go(&p[1..], &t[i..])),
            Some('?') => !t.is_empty() && go(&p[1..], &t[1..]),
            Some(c) => t.first() == Some(c) && go(&p[1..], &t[1..]),
        }
    }
    go(&p, &t)
}

/// Split on commas that are not inside `#{...}`, `#(...)` or `#[...]`. Each
/// of those is closed by its own bracket only: a `]` or `)` in the text
/// (`● [online]`) closes nothing.
fn split_top_level(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    // The brackets that close what is open, the innermost last.
    let mut open: Vec<char> = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '#' if matches!(chars.peek(), Some('{') | Some('(') | Some('[')) => {
                let o = chars.next().unwrap();
                open.push(match o {
                    '{' => '}',
                    '(' => ')',
                    _ => ']',
                });
                out.last_mut().unwrap().push(c);
                out.last_mut().unwrap().push(o);
            }
            '}' | ')' | ']' if open.last() == Some(&c) => {
                open.pop();
                out.last_mut().unwrap().push(c);
            }
            ',' if open.is_empty() && out.len() < 3 => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

fn take_balanced(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, open: char, close: char) -> String {
    let mut depth = 1;
    let mut s = String::new();
    for c in chars.by_ref() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        s.push(c);
    }
    s
}

/// Apply a `#[...]` style spec: `fg=`, `bg=`, `bold`, `nobold`, `dim`,
/// `italics`, `underscore`, `reverse`, `default`, `none`.
fn apply_style(mut cur: Style, base: Style, spec: &str) -> Style {
    for part in spec.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(c) = part.strip_prefix("fg=") {
            if let Ok(c) = parse_color(c) {
                cur.fg = c;
            }
        } else if let Some(c) = part.strip_prefix("bg=") {
            if let Ok(c) = parse_color(c) {
                cur.bg = c;
            }
        } else {
            match part {
                "default" | "none" => cur = base,
                "bold" | "bright" => cur.bold = true,
                "nobold" | "nobright" => cur.bold = false,
                "dim" => cur.dim = true,
                "nodim" => cur.dim = false,
                "italics" => cur.italic = true,
                "noitalics" => cur.italic = false,
                "underscore" => cur.underline = true,
                "nounderscore" => cur.underline = false,
                "reverse" => cur.inverse = true,
                "noreverse" => cur.inverse = false,
                _ => {}
            }
        }
    }
    cur
}

/// Plain text of a segment list (for width computations and tests).
pub fn plain(segs: &[Segment]) -> String {
    segs.iter().map(|s| s.text.as_str()).collect()
}

/// The plain-text colours a style spec would produce; used by tests and by
/// `set -g status-style`.
pub fn style_from_spec(spec: &str, base: Style) -> Style {
    apply_style(base, base, spec)
}

/// A count and its noun, singular for one: `count(1, "pane")` is `1 pane`,
/// `count(3, "pane")` is `3 panes`. For keepane's own words; output copied
/// from tmux (`list-sessions`' `1 windows`) keeps tmux's.
pub fn count<N: std::fmt::Display + PartialEq + From<u8>>(n: N, noun: &str) -> String {
    if n == N::from(1) { format!("1 {noun}") } else { format!("{n} {noun}s") }
}

#[allow(dead_code)]
fn _color_in_scope(_: Color) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_is_singular() {
        assert_eq!(count(0, "pane"), "0 panes");
        assert_eq!(count(1, "pane"), "1 pane");
        assert_eq!(count(2usize, "window"), "2 windows");
        assert_eq!(count(1u16, "pane"), "1 pane");
        assert_eq!(count(1u64, "line"), "1 line");
    }

    #[test]
    fn durations_read_like_speech() {
        assert_eq!(human_duration(-5), "0s");
        assert_eq!(human_duration(0), "0s");
        assert_eq!(human_duration(59), "59s");
        assert_eq!(human_duration(60), "1m");
        assert_eq!(human_duration(3599), "59m");
        assert_eq!(human_duration(3600), "1h00m");
        assert_eq!(human_duration(8013), "2h13m");
        assert_eq!(human_duration(86400), "1d0h");
        assert_eq!(human_duration(266400), "3d2h");
        let c = Context { pane_start_time: 1_700_000_000, pane_activity: 1_700_000_042, ..Default::default() };
        assert_eq!(c.var("pane_start_time").as_deref(), Some("1700000000"));
        assert_eq!(c.var("pane_activity").as_deref(), Some("1700000042"));
    }

    /// The default status line says the current pane's work mode when it is
    /// worth the eye: `ai` and `shell` marked out (bold, in the accent);
    /// `normal`, the usual one, not said at all (since 0.97).
    #[test]
    fn the_default_status_line_says_the_panes_mode() {
        let right = crate::config::Options::default().status_right;
        let mut cache = ShellCache::default();
        let segs_of = |mode: &str, cache: &mut ShellCache| {
            let mut c = ctx();
            c.pane_work_mode = mode.into();
            expand(&right, &c, cache, Style::default(), now())
        };
        let normal = plain(&segs_of("normal", &mut cache));
        assert!(!normal.contains("normal"), "{normal:?}");
        for mode in ["ai", "shell"] {
            let segs = segs_of(mode, &mut cache);
            let s =
                segs.iter().find(|s| s.text.trim() == mode).unwrap_or_else(|| panic!("{mode}: {}", plain(&segs))).style;
            assert!(s.bold && s.fg == Color::Rgb(0xdd, 0x62, 0x5e), "{mode}: {s:?}");
        }
        // Every mode apart from the branch after it, in each theme (a
        // conditional's last branch keeps its spaces: `shellmain` once).
        let themes = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/themes")).unwrap();
        let mut rights = vec![("default".to_string(), right)];
        for f in themes.map(|e| e.unwrap().path()) {
            let mut o = crate::config::Options::default();
            for (name, value) in crate::config::theme_settings(&std::fs::read_to_string(&f).unwrap()).unwrap() {
                o.set(&name, &value).unwrap();
            }
            rights.push((f.file_name().unwrap().to_string_lossy().into_owned(), o.status_right));
        }
        let mut checked = Vec::new();
        for (theme, right) in &rights {
            for mode in ["normal", "ai", "shell"] {
                let c = Context { pane_work_mode: mode.into(), git_branch: "main".into(), ..ctx() };
                let text = plain(&expand(right, &c, &mut cache, Style::default(), now()));
                // (A theme may show neither, or not the branch.)
                if !(text.contains(mode) && text.contains("main")) {
                    continue;
                }
                let apart = text.contains(&format!("{mode} ")) && !text.contains(&format!("{mode}main"));
                assert!(apart, "{theme}, {mode}: {text:?}");
                checked.push(theme.as_str());
            }
        }
        // The built-in themes say ai and shell (normal not at all); plain.conf,
        // tmux's look, says every mode.
        for theme in ["default", "paper.conf", "paper-dark.conf", "tokyo-day.conf", "nord.conf", "dracula.conf"] {
            assert_eq!(checked.iter().filter(|t| **t == theme).count(), 2, "{theme}: {checked:?}");
        }
        assert_eq!(checked.iter().filter(|t| **t == "plain.conf").count(), 3, "{checked:?}");
    }

    /// The default border line says what an `ai` or `shell` pane is up to,
    /// or that a pane's program exited, in the dashboard's colours; a
    /// `normal` pane still running (`-`) says nothing more.
    #[test]
    fn the_border_line_says_what_the_pane_is_up_to() {
        let f = crate::config::Options::default().pane_border_format;
        let mut cache = ShellCache::default();
        let line = |state: &str, cache: &mut ShellCache| {
            let c = Context { pane_state: state.into(), pane_title: "build".into(), ..ctx() };
            expand(&f, &c, cache, Style::default(), now())
        };
        assert_eq!(plain(&line("-", &mut cache)).trim_end(), " 1: build");
        for (state, colour) in [("busy", 3), ("idle", 2), ("exited", 1), ("typing", 6), ("no-agent", 8)] {
            let segs = line(state, &mut cache);
            assert!(plain(&segs).ends_with(&format!("build {state} ")), "{state}: {:?}", plain(&segs));
            let s = segs.iter().find(|s| s.text == state).unwrap().style;
            assert_eq!(s.fg, Color::Idx(colour), "{state}");
        }
    }

    /// A `]`, `)` or `}` in a branch's text closes nothing: only the
    /// bracket of what is open does (`#{`, `#(`, `#[`, nested).
    #[test]
    fn brackets_in_a_branch_s_text_close_nothing() {
        let mut cache = ShellCache::default();
        let mut t = |f: &str, active: bool| {
            let c = Context { pane_active: active, ..ctx() };
            plain(&expand(f, &c, &mut cache, Style::default(), now()))
        };
        assert_eq!(t("#{?pane_active,#{?pane_active,B [x],C},D}!", true), "B [x]!");
        assert_eq!(t("#{?pane_active,#{?pane_active,B [x],C},D}!", false), "D!");
        assert_eq!(t("#{?pane_active,#{?pane_active,(b) x,C},D}!", false), "D!");
        assert_eq!(t("#{?pane_active,#[fg=red,bold]a] b,c}", true), "a] b");
        assert_eq!(t("#{?#{==:#{session_name},main},yes (main),no}", true), "yes (main)");
        assert_eq!(t("#{?pane_active,#{?pane_active,a,b},c}", false), "c", "nested, no text brackets: as before");
    }

    /// The Y2K themes' status line says the pane's agent as a messenger
    /// says a friend: waiting on you, busy, else online, in each theme's
    /// words; nothing for a pane with no agent.
    #[test]
    fn the_y2k_themes_say_the_agent_as_a_friend_list_does() {
        let words = [
            ("y2k-sky.conf", ["[在线]", "[忙碌中]", "[等你回话]"]),
            ("y2k-candy.conf", ["[在线]", "[忙碌中]", "[等你回话]"]),
            ("y2k-netcafe.conf", ["[在线]", "[忙碌中]", "[等你回话]"]),
            ("y2k-goth.conf", ["[在線]", "[忙碌ф]", "[等伱囘話]"]),
        ];
        let mut cache = ShellCache::default();
        for (file, [online, busy, waiting]) in words {
            let path = format!("{}/themes/{file}", env!("CARGO_MANIFEST_DIR"));
            let mut o = crate::config::Options::default();
            for (name, value) in crate::config::theme_settings(&std::fs::read_to_string(path).unwrap()).unwrap() {
                o.set(&name, &value).unwrap();
            }
            let mut say = |agent: &str, state: &str, waits: &str| {
                let c = Context { agent: agent.into(), pane_state: state.into(), pane_waiting: waits.into(), ..ctx() };
                plain(&expand(&o.status_right, &c, &mut cache, Style::default(), now()))
            };
            let shown =
                |text: &str| [online, busy, waiting].into_iter().filter(|w| text.contains(w)).collect::<Vec<_>>();
            assert_eq!(shown(&say("", "-", "")), Vec::<&str>::new(), "{file}: no agent");
            assert_eq!(shown(&say("claude", "idle", "")), [online], "{file}: idle");
            assert_eq!(shown(&say("claude", "busy", "")), [busy], "{file}: busy");
            assert_eq!(shown(&say("claude", "busy", "waits for you")), [waiting], "{file}: waiting");
        }
    }

    /// A narrow client's status line leaves out what matters least: under
    /// 120 columns CPU / MEM / battery, under 100 the directory too; no
    /// client (a script's `status-line`, the phone page) leaves out nothing.
    #[test]
    fn a_narrow_status_line_leaves_out_what_matters_least() {
        let mut cache = ShellCache::default();
        let mut rights = vec![crate::config::Options::default().status_right];
        for (_, text) in crate::config::THEMES {
            let mut o = crate::config::Options::default();
            for (name, value) in crate::config::theme_settings(text).unwrap() {
                o.set(&name, &value).unwrap();
            }
            rights.push(o.status_right);
        }
        for right in &rights {
            let at = |width: u16, cache: &mut ShellCache| {
                let c = Context {
                    client_width: width,
                    pane_path_short: "~/src".into(),
                    cpu_percentage: "7%".into(),
                    ..ctx()
                };
                plain(&expand(right, &c, cache, Style::default(), now()))
            };
            for (width, path, cpu) in [
                (90, false, false),
                (99, false, false),
                (100, true, false),
                (110, true, false),
                (119, true, false),
                (120, true, true),
                (130, true, true),
                (1, false, false),
                (0, true, true),
            ] {
                let text = at(width, &mut cache);
                assert_eq!((text.contains("~/src"), text.contains("CPU")), (path, cpu), "{width}: {text:?}");
            }
        }
    }

    /// themes/plain.conf reverses the current window itself (the status
    /// line draws each label as its format says); the others it leaves.
    #[test]
    fn the_plain_theme_reverses_the_current_window() {
        let mut o = crate::config::Options::default();
        for (name, value) in crate::config::theme_settings(include_str!("../themes/plain.conf")).unwrap() {
            o.set(&name, &value).unwrap();
        }
        let mut cache = ShellCache::default();
        let label = |f: &str, cache: &mut ShellCache| expand(f, &ctx(), cache, Style::default(), now());
        let current = label(&o.window_status_current_format, &mut cache);
        assert_eq!(plain(&current), "2:shell*");
        assert!(current.iter().all(|s| s.style.inverse), "{current:?}");
        let other = label(&o.window_status_format, &mut cache);
        assert!(other.iter().all(|s| !s.style.inverse), "{other:?}");
    }

    fn ctx() -> Context {
        Context {
            session: "main".into(),
            window: "shell".into(),
            window_index: 2,
            pane_index: 1,
            pane_title: "pwsh".into(),
            pane_command: "pwsh".into(),
            pane_path: "C:\\src".into(),
            host: "BOX".into(),
            flags: "*".into(),
            ..Default::default()
        }
    }

    #[test]
    fn more_variables_and_modifiers() {
        let mut cache = ShellCache::default();
        let mut t = |f: &str, c: &Context| plain(&expand(f, c, &mut cache, Style::default(), now()));
        let mut c = ctx();
        c.session_id = 3;
        c.window_id = 7;
        c.pane_id = 12;
        c.window_panes = 2;
        c.pane_active = true;
        c.pane_dead_status = Some(3);
        c.alternate_on = true;
        c.pane_pid = Some(4242);
        c.client_width = 120;
        c.pane_path = r"C:\Users\me\src\keepane".into();
        c.host = "box.example.com".into();
        c.session_created = 0;
        assert_eq!(t("#{session_id} #{window_id} #{pane_id} #D", &c), "$3 @7 %12 %12");
        assert_eq!(t("#{window_panes}/#{pane_active}/#{pane_dead}", &c), "2/1/0");
        assert_eq!(t("#{pane_dead_status} #{pane_pid} #{client_width}", &c), "3 4242 120");
        assert_eq!(t("#{alternate_on} #{mouse_any_flag}", &c), "1 0");
        assert_eq!(t("#{host_short} #h", &c), "box box");
        assert_eq!(t("#{version}", &c), env!("CARGO_PKG_VERSION"));
        // Modifiers, nested and in conditionals.
        assert_eq!(t("#{b:pane_current_path}", &c), "keepane");
        assert_eq!(t("#{d:pane_current_path}", &c), r"C:\Users\me\src");
        c.pane_path = r"C:\Users\me\src\keepane\".into();
        assert_eq!(t("#{b:pane_current_path}", &c), "keepane", "a trailing separator is not a component");
        assert_eq!(t("#{d:pane_current_path}", &c), r"C:\Users\me\src");
        c.pane_path = r"C:\Users\me\src\keepane".into();
        assert_eq!(t("#{=4:pane_current_path}", &c), "C:\\U");
        assert_eq!(t("#{=-4:pane_current_path}", &c), "pane");
        assert_eq!(t("#{=2:b:pane_current_path}", &c), "ke");
        assert_eq!(t("#{s/src/SRC/:pane_current_path}", &c), r"C:\Users\me\SRC\keepane");
        assert_eq!(t("#{?pane_active,#{b:pane_current_path},-}", &c), "keepane");
        assert!(t("#{t:session_created}", &c).contains("1970") || t("#{t:session_created}", &c).contains("1969"));
        // Things that look like modifiers but are not stay unknown, and an
        // unknown variable is empty as before.
        assert_eq!(t("[#{x:pane_title}]", &c), "[]");
        assert_eq!(t("[#{nosuch}]", &c), "[]");
        c.pane_pid = None;
        assert_eq!(t("[#{pane_pid}]", &c), "[]");
    }

    fn now() -> chrono::DateTime<chrono::Local> {
        chrono::Local.with_ymd_and_hms(2026, 9, 12, 18, 30, 0).unwrap()
    }
    use chrono::TimeZone;

    #[test]
    fn the_newer_variables_answer_from_their_fields() {
        let c = Context {
            session_activity: 10,
            session_last_attached: 11,
            window_activity_time: 12,
            window_start: true,
            window_end: false,
            window_layout: "tiled".into(),
            pane_last: true,
            pane_top: 1,
            pane_left: 2,
            pane_bottom: 3,
            pane_right: 4,
            pane_at_top: false,
            pane_at_bottom: true,
            pane_at_left: true,
            pane_at_right: false,
            cursor_x: 5,
            cursor_y: 6,
            history_size: 7,
            history_limit: 8,
            pane_mode: "copy-mode".into(),
            client_name: "client-9".into(),
            client_session: "s".into(),
            client_created: 13,
            client_activity: 14,
            client_prefix: true,
            pane_passthrough: true,
            ..Default::default()
        };
        let want = [
            ("session_activity", "10"),
            ("session_last_attached", "11"),
            ("window_activity", "12"),
            ("window_start_flag", "1"),
            ("window_end_flag", "0"),
            ("window_layout", "tiled"),
            ("pane_last", "1"),
            ("pane_top", "1"),
            ("pane_left", "2"),
            ("pane_bottom", "3"),
            ("pane_right", "4"),
            ("pane_at_top", "0"),
            ("pane_at_bottom", "1"),
            ("pane_at_left", "1"),
            ("pane_at_right", "0"),
            ("cursor_x", "5"),
            ("cursor_y", "6"),
            ("history_size", "7"),
            ("history_limit", "8"),
            ("pane_mode", "copy-mode"),
            ("client_name", "client-9"),
            ("client_session", "s"),
            ("client_created", "13"),
            ("client_activity", "14"),
            ("client_prefix", "1"),
            ("pane_passthrough", "1"),
        ];
        for (name, value) in want {
            assert_eq!(c.var(name).as_deref(), Some(value), "{name}");
        }
        assert!(c.var("t:client_created").is_some(), "times take the t: modifier");
    }

    #[test]
    fn comparisons_answer_one_or_zero() {
        let mut cache = ShellCache::default();
        let c = Context { session: "work".into(), window_index: 3, host: "box.lan".into(), ..Default::default() };
        let mut t = |f: &str| plain_text(f, &c, &mut cache, now());
        assert_eq!(t("#{==:#{session_name},work}"), "1");
        assert_eq!(t("#{==:#{session_name},home}"), "0");
        assert_eq!(t("#{!=:#{session_name},home}"), "1");
        // Numbers as numbers, text as text.
        assert_eq!(t("#{<:#{window_index},10}"), "1");
        assert_eq!(t("#{>:#{window_index},10}"), "0");
        assert_eq!(t("#{>=:3,3}"), "1");
        assert_eq!(t("#{<:abc,abd}"), "1");
        assert_eq!(t("#{&&:1,#{==:a,a}}"), "1");
        assert_eq!(t("#{&&:1,0}"), "0");
        assert_eq!(t("#{||:0,#{session_name}}"), "1");
        assert_eq!(t("#{m:box*,#{host}}"), "1");
        assert_eq!(t("#{m:BOX*,#{host}}"), "0");
        assert_eq!(t("#{m/i:BOX?lan,#{host}}"), "1");
        assert_eq!(t("#{m:*.com,#{host}}"), "0");
        // Inside a conditional, and a comma inside the second operand.
        assert_eq!(t("#{?#{==:#{host},box.lan},yes,no}"), "yes");
        assert_eq!(t("#{?#{==:#{host},nope},yes,no}"), "no");
        assert_eq!(t("#{==:a,b,c}"), "0");
        assert_eq!(t("#{==:a}"), "0");
        // Not a comparison: left to the variables.
        assert_eq!(t("#{=3:session_name}"), "wor");
        assert_eq!(t("#{nonsense:x,y}"), "");
    }

    #[test]
    fn conditionals_pick_a_branch() {
        fn text(f: &str, c: &Context) -> String {
            let mut cache = ShellCache::default();
            expand(f, c, &mut cache, Style::default(), now()).into_iter().map(|s| s.text).collect()
        }
        let mut cache = ShellCache::default();
        let c = ctx();
        // A bare name is true when it is neither empty nor "0".
        assert_eq!(text("#{?window_flags,busy,idle}", &c), "busy");
        assert_eq!(text("#{?pane_current_path,has cwd,no cwd}", &c), "has cwd");
        // The branch, and git's marks after it only when there are some
        // (the default `status-right`); a figure of none is empty.
        let branch = "#{?git_branch,#{git_branch}#{?git_marks, #{git_marks},} ,}";
        let mut g = Context { git_branch: "main".into(), ..ctx() };
        assert_eq!(text(branch, &g), "main ");
        (g.git_marks, g.git_changed, g.git_ahead) = ("●3 ↑2".into(), "3".into(), "2".into());
        assert_eq!(text(branch, &g), "main ●3 ↑2 ");
        assert_eq!(text("#{git_changed}/#{git_ahead}/#{git_behind}", &g), "3/2/");
        assert_eq!(text(branch, &ctx()), "", "outside a repository: nothing");
        // Comparisons.
        assert_eq!(text("#{?session_name==main,yes,no}", &c), "yes");
        assert_eq!(text("#{?session_name==other,yes,no}", &c), "no");
        assert_eq!(text("#{?session_name!=other,yes,no}", &c), "yes");
        // The chosen branch is expanded too, styles included.
        assert_eq!(text("#{?window_flags,#{session_name}:#{window_index},-}", &c), "main:2");
        let styled = expand("#{?window_flags,#[bold]on,off}", &c, &mut cache, Style::default(), now());
        assert!(styled.iter().any(|s| s.text == "on" && s.style.bold), "{styled:?}");

        let mut empty = ctx();
        empty.flags = String::new();
        assert_eq!(text("#{?window_flags,busy,idle}", &empty), "idle");
        // The branches as written, spaces at either end of the last one too
        // (the work mode on the bar: `…#[default]  }`, then the branch); a
        // space before the `?` is not a branch's.
        assert_eq!(text("#{?window_flags,busy  , idle  }x", &empty), " idle  x");
        assert_eq!(text("#{?window_flags,busy  , idle  }x", &c), "busy  x");
        assert_eq!(text("#{ ?window_flags,a,b }", &c), "a");
        assert_eq!(text("#{?window_flags,#[bold]shell#[default]  ,}main", &c), "shell  main");
        assert_eq!(text("#{ session_name }", &c), "main", "a name is trimmed");
        // A missing branch is empty, an unknown variable is false.
        assert_eq!(text("#{?window_flags,only}", &empty), "");
        assert_eq!(text("#{?nosuchvar,yes,no}", &c), "no");
        // Commas inside a nested piece do not split the branches.
        assert_eq!(text("#{?window_flags,#[fg=red,bold]hot,cold}", &c), "hot");
    }

    #[test]
    fn variables_and_time() {
        let mut cache = ShellCache::default();
        let s = expand("[#S] #I:#W#F #{pane_title}/#P @#H %H:%M %%", &ctx(), &mut cache, Style::default(), now());
        assert_eq!(plain(&s), "[main] 2:shell* pwsh/1 @BOX 18:30 %");
        let s = expand("#{pane_current_path}", &ctx(), &mut cache, Style::default(), now());
        assert_eq!(plain(&s), "C:\\src");
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn styles_split_segments() {
        let mut cache = ShellCache::default();
        let s = expand("a#[fg=red,bold]b#[default]c#[bg=colour17]d", &ctx(), &mut cache, Style::default(), now());
        assert_eq!(plain(&s), "abcd");
        assert_eq!(s.len(), 4);
        assert_eq!(s[1].style.fg, Color::Idx(1));
        assert!(s[1].style.bold);
        assert_eq!(s[2].style, Style::default());
        assert_eq!(s[3].style.bg, Color::Idx(17));
    }

    #[test]
    fn malformed_formats_do_not_panic() {
        let mut cache = ShellCache::default();
        for f in ["%Q", "%中", "100%", "#[fg=red", "#(unclosed", "#{unclosed", "#", "%", "#[fg=notacolour]x", "#[]y"] {
            let _ = expand(f, &ctx(), &mut cache, Style::default(), now());
        }
        // Unknown strftime fields come out verbatim rather than blowing up.
        let s = expand("a%Qb", &ctx(), &mut cache, Style::default(), now());
        assert_eq!(plain(&s), "a%Qb");
    }

    #[test]
    fn shell_pieces_use_the_cache() {
        let mut cache = ShellCache::default();
        let s = expand("cpu #(pwsh -c (Get-Date)) end", &ctx(), &mut cache, Style::default(), now());
        assert_eq!(plain(&s), "cpu  end");
        assert_eq!(cache.wanted, vec!["pwsh -c (Get-Date)"]);
        cache.results.insert("pwsh -c (Get-Date)".into(), "42%".into());
        let s = expand("cpu #(pwsh -c (Get-Date)) end", &ctx(), &mut cache, Style::default(), now());
        assert_eq!(plain(&s), "cpu 42% end");
        // Unknown variables and a trailing '#' are left alone; ## is a literal.
        let s = expand("x#Qy ## z#", &ctx(), &mut cache, Style::default(), now());
        assert_eq!(plain(&s), "x#Qy # z#");
    }
}
