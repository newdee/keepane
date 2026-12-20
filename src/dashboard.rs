//! `keepane dashboard`: panels in the manner of lazygit
//! (docs/design/dashboard.md). On the left, [1] every pane (its mode,
//! whether it is free, its inbox, how long it has been quiet, its
//! program), [2] the chosen pane's inbox and [3] the tasks; on the right,
//! [4] the chosen pane: its screen live, its scrollback, its events, or one
//! message, task or file in full. Leftmost, from 150 columns, [0] the
//! chosen pane's directory (`files`) over how the machine is doing;
//! narrower, [0] takes the left column while focused. Opened by prefix v in
//! a popup, or run in any terminal.
//!
//! It can act as well as watch: send a pane a message, rename it, change
//! its work mode, mark it ready, go to it, close it, and delete or move
//! queued messages. What cannot be taken back lightly (deleting a message,
//! closing a pane, switching a pane to `shell`, where what it gets is run)
//! waits for a yes. Everything it asks the server is in `QUERIES`, and
//! everything it may change in `ACTIONS`. The board is kept apart from the
//! console, so it can be tested without one.

use crate::ipc::MouseRecord;
use crate::keys::{Key, KeyCode};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;

mod asker;
mod chat;
pub(crate) mod files;
pub(crate) mod gitview;
mod group_files;
mod machine;
mod pictures;
mod reader;
mod shares;
pub(crate) mod ut;

/// The only server commands the dashboard sends to look.
pub const QUERIES: &[&str] = &[
    "list-panes",
    "list-events",
    "list-messages",
    "list-tasks",
    "capture-pane",
    "trace-message",
    "trace-pane",
    // Another machine's pane: its directories, a file, its repository, read
    // there (`[0]`, `[4]`'s file and Git tab).
    "list-dir",
    "preview-file",
    "git-view",
    "show-task",
    "web-status",
    // `share -l -J`: the shares' page (3).
    "share",
    // `show-options -gv dashboard-icons`: what marks [0]'s entries;
    // `mode-style`: how a picked line is drawn; `@bar`: a picture frame's ground.
    "show-options",
    // `link-list -J`: the paired machines, while `L` lists them.
    "link-list",
    // The chat page: the channels, the picked one's members and lines; what the
    // person has not read of the one shown is read (`chat_seen`).
    "chat-list",
    "chat-who",
    "chat-read",
    // The chat page's `[0]`: the picked channel's group files.
    "chat-group-files",
    // `chat-pick`: the channel the person picked last, on a board or a page.
    "chat-pick",
    // `board-pick`: the page and row the last board was left on.
    "board-pick",
];
/// The only ones it sends to change anything.
pub const ACTIONS: &[&str] = &[
    "send-message",
    "rename-pane",
    "set-work-mode",
    "pane-ready",
    "focus-pane",
    "kill-pane",
    "drop-message",
    "move-message",
    // Page 2: stop, extend, again; `S` in [0] shares.
    "share",
    // The chat page: what the person says, a new channel, its topic and tags;
    // `d` in its `[0]` deletes a group file (asked first).
    "chat-say",
    "chat-group-file-rm",
    "chat-new",
    "chat-topic",
    "chat-tag",
    // `chat-pick CHAN`: the channel picked, for the next board or page.
    "chat-pick",
    // `board-pick PAGE ROW`: where this board is, for the next one.
    "board-pick",
    // `L`: a paired machine asked again, no longer, given nothing here
    // (`link-allow --none`), or forgotten.
    "link-connect",
    "link-disconnect",
    "link-allow",
    "link-remove",
];

/// Whether `argv` is a change that waits for a yes: deleting a queued
/// message, closing a pane, or letting a pane run what it is sent.
pub fn needs_yes(argv: &[String]) -> bool {
    match argv.first().map(String::as_str) {
        Some("kill-pane") => true,
        // Deleting asks; bringing back (`-u`, wherever it is) does not.
        Some("drop-message") => !argv.iter().any(|a| a == "-u"),
        Some("set-work-mode") => argv.last().is_some_and(|m| m == "shell"),
        // A link handed out (a new one, or one more), or one ended.
        Some("share") => !matches!(argv.get(1).map(String::as_str), Some("-l" | "extend")),
        // What a machine has here taken back, or its pairing forgotten:
        // both take more than a key to undo (connecting and disconnecting
        // are this machine's side only, each undone by the other key).
        Some("link-allow" | "link-remove") => true,
        // A group file deleted: its copy is gone, and its link.
        Some("chat-group-file-rm") => true,
        _ => false,
    }
}

/// `list-panes -F` for the board: one pane a line, tab-separated.
pub const PANE_FORMAT: &str = "#{pane_address}\t#{session_name}\t#{window_index}.#{pane_index}\t#{pane_id}\t#{pane_name}\t#{pane_work_mode}\t#{pane_idle}\t#{pane_inbox}\t#{pane_status}\t#{pane_current_command}\t#{pane_message}\t#{pane_dead}\t#{pane_current_path}\t#{pane_pid}\t#{pane_start_time}\t#{pane_activity}\t#{pane_width}\t#{pane_height}\t#{pane_dead_status}\t#{pane_unheard}\t#{agent}\t#{agent_model}\t#{agent_cost}\t#{agent_tokens}\t#{agent_context}\t#{agent_cpu}\t#{agent_mem}\t#{agent_tools}\t#{agent_turns}\t#{git_branch}\t#{git_marks}\t#{pane_state}\t#{pane_ssh_host}\t#{pane_machine}\t#{pane_host}\t#{pane_watch}\t#{pane_there_id}\t#{pane_there_place}\t#{agent_background}";

/// The agent a pane runs, its figures as the `agent_*` formats write them.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct AgentRow {
    pub kind: String,
    pub model: String,
    /// `$1.23` (`$1.23+`: some tokens unpriced), empty when not known.
    pub cost: String,
    pub tokens: String,
    pub context: String,
    pub cpu: String,
    pub mem: String,
    pub tools: String,
    pub turns: String,
}

impl AgentRow {
    /// From the fields after `pane_unheard`; None for a pane without an
    /// agent (or a line from a server that does not know them).
    fn parse(f: &[&str]) -> Option<AgentRow> {
        let g = |i: usize| f.get(i).copied().unwrap_or_default().to_string();
        let kind = g(0);
        (!kind.is_empty()).then(|| AgentRow {
            kind,
            model: g(1),
            cost: g(2),
            tokens: g(3),
            context: g(4),
            cpu: g(5),
            mem: g(6),
            tools: g(7),
            turns: g(8),
        })
    }

    /// In the pane table, where room is short: `claude $2.10 34%` (the
    /// share of its context window in use).
    fn short(&self) -> String {
        let mut s = paint("35", &self.kind);
        if !self.cost.is_empty() {
            s.push_str(&format!(" {}", paint("32", &self.cost)));
        }
        if !self.context.is_empty() {
            s.push_str(&format!(" {}", paint_context(&self.context)));
        }
        s
    }

    /// Over the chosen pane: everything, each figure after the word that
    /// says what it is (the words dim).
    fn line(&self) -> String {
        let sep = paint("2", " · ");
        let model = if self.model.is_empty() { String::new() } else { format!(" {}", paint("36", &self.model)) };
        let cost = if self.cost.is_empty() { String::new() } else { format!("{sep}{}", paint("32", &self.cost)) };
        let context = if self.context.is_empty() {
            String::new()
        } else {
            format!("{sep}{} {}", paint("2", "context"), paint_context(&self.context))
        };
        // A count not known (an agent whose transcripts are not read) is
        // left out, word and all.
        let count = |n: &str, word: &str| {
            if n.is_empty() { String::new() } else { format!("{sep}{n} {}", paint("2", word)) }
        };
        // What matters most first: a narrow panel cuts the end.
        format!(
            "{}{model}{cost}{context}{}{sep}{} {}{sep}{} {}{}{}",
            paint("35", &self.kind),
            count(&self.tokens, "tokens"),
            paint("2", "cpu"),
            self.cpu,
            paint("2", "mem"),
            self.mem,
            count(&self.tools, "tools"),
            count(&self.turns, "turns"),
        )
    }

    /// The cost in dollars, when known.
    fn dollars(&self) -> Option<f64> {
        self.cost.strip_prefix('$')?.trim_end_matches('+').parse().ok()
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PaneRow {
    pub address: String,
    pub session: String,
    pub place: String,
    pub id: String,
    pub name: String,
    pub mode: String,
    pub idle: bool,
    pub inbox: usize,
    pub status: String,
    pub command: String,
    pub message: String,
    pub dead: bool,
    pub path: String,
    pub pid: String,
    /// Unix seconds: when its program started, and when it last printed.
    pub started: i64,
    pub activity: i64,
    pub size: String,
    pub exit: String,
    /// An agent's pane whose agent has not said it is free since it started.
    pub unheard: bool,
    /// The agent it runs, if any (`list-agents`).
    pub agent: Option<AgentRow>,
    /// Its repository's branch and what git last said is changed there
    /// (`main ●3 ↑2`), empty outside one.
    pub git: String,
    /// What it is up to, in the server's word (`pane_state`); empty from a
    /// server too old to say.
    pub state_word: String,
    /// The machine whose pane it is, for one copied here (`#{pane_machine}`):
    /// its directory is there.
    pub machine: String,
    /// The name of the machine whose pane it is (`#{pane_host}`): this
    /// one's, or the other's once it said it.
    pub host: String,
    /// Another machine's pane: its id and place there (`#{pane_there_id}`,
    /// `#{pane_there_place}`); empty for this machine's own, or from a
    /// server too old to say.
    pub there_id: String,
    pub there_place: String,
    /// How many things its agent still runs in the background
    /// (`#{agent_background}`): its turn may be over, the work is not.
    pub background: usize,
}

impl PaneRow {
    pub fn parse(line: &str) -> Option<PaneRow> {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 19 {
            return None;
        }
        Some(PaneRow {
            address: f[0].into(),
            session: f[1].into(),
            place: f[2].into(),
            id: f[3].into(),
            name: f[4].into(),
            mode: f[5].into(),
            idle: f[6] == "1",
            inbox: f[7].parse().unwrap_or(0),
            status: f[8].into(),
            // A watch of another machine's pane says whose; an `ssh` in it
            // says where it goes (from a server that knows).
            command: match (f.get(35).filter(|w| !w.is_empty()), f.get(32).filter(|h| !h.is_empty())) {
                (Some(watched), _) => format!("watch {watched}"),
                (None, Some(host)) => format!("ssh {host}"),
                (None, None) => f[9].into(),
            },
            message: f[10].into(),
            dead: f[11] == "1",
            path: f[12].into(),
            pid: f[13].into(),
            started: f[14].parse().unwrap_or(0),
            activity: f[15].parse().unwrap_or(0),
            size: format!("{}x{}", f[16], f[17]),
            exit: f[18].into(),
            unheard: f.get(19) == Some(&"1"),
            agent: f.get(20..).and_then(AgentRow::parse),
            git: [f.get(29), f.get(30)]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" "),
            state_word: f.get(31).copied().unwrap_or_default().to_string(),
            machine: f.get(33).copied().unwrap_or_default().to_string(),
            host: f.get(34).copied().unwrap_or_default().to_string(),
            there_id: f.get(36).copied().unwrap_or_default().to_string(),
            there_place: f.get(37).copied().unwrap_or_default().to_string(),
            background: f.get(38).and_then(|s| s.parse().ok()).unwrap_or(0),
        })
    }

    /// Its id as its own machine gives it (another machine's: that one's).
    fn id_said(&self) -> &str {
        if self.there_id.is_empty() { &self.id } else { &self.there_id }
    }

    /// Its place (`window.pane`) as its own machine gives it.
    fn place_said(&self) -> &str {
        if self.there_place.is_empty() { &self.place } else { &self.there_place }
    }

    /// What names it in a command: another machine's pane as
    /// `host:port/%7`, the address its messages go to; this one's by its id.
    fn target(&self) -> String {
        if self.machine.is_empty() || self.there_id.is_empty() {
            self.id.clone()
        } else {
            format!("{}/{}", self.machine, self.there_id)
        }
    }

    /// What it is up to: the server's word (`Actor::state`), else, from a
    /// server too old to say, free or busy.
    fn state(&self) -> &str {
        if self.dead {
            "exited"
        } else if !self.state_word.is_empty() {
            &self.state_word
        } else if self.mode == "normal" {
            "-"
        } else if self.idle {
            "idle"
        } else {
            "busy"
        }
    }

    /// The state, coloured: free green, busy yellow, exited red, someone
    /// typing cyan, no agent or not known dim; a `normal` pane (never free
    /// or busy) nothing. Then, yellow, how many things its agent still runs
    /// in the background (`▶2`): free for a message, but not done.
    fn state_styled(&self) -> String {
        let colour = match self.state() {
            "idle" => "32",
            "busy" => "33",
            "exited" => "31",
            "typing" => "36",
            "no-agent" | "unknown" => "2",
            _ => return String::new(),
        };
        let mut s = paint(colour, self.state());
        if self.background > 0 && !self.dead {
            s.push_str(&format!(" {}", paint("33", &format!("▶{}", self.background))));
        }
        s
    }

    /// The work mode, coloured: `ai` magenta, `shell` (it runs what it
    /// gets) yellow; `normal` nothing.
    fn mode_styled(&self) -> String {
        match self.mode.as_str() {
            "normal" => String::new(),
            "ai" => paint("35", "ai"),
            "shell" => paint("33", "shell"),
            m => m.to_string(),
        }
    }

    /// What it is doing: what it said, else the message it works on, else
    /// its program. Before all that, messages waiting on an agent that has
    /// never said it is free: the hook it lacks.
    fn doing(&self) -> String {
        if self.unheard && self.inbox > 0 {
            "never said it is free: keepane setup".into()
        } else if !self.status.is_empty() {
            format!("\"{}\"", self.status)
        } else if !self.message.is_empty() {
            format!("working on #{}", self.message)
        } else {
            self.command.clone()
        }
    }

    fn matches(&self, filter: &str) -> bool {
        let f = filter.to_lowercase();
        let agent = self.agent.as_ref().map(|a| format!("{} {}", a.kind, a.model)).unwrap_or_default();
        // The machine's name and address too: `/macbook` keeps its panes.
        [
            &self.address,
            &self.session,
            &self.name,
            &self.mode,
            &self.status,
            &self.command,
            &self.path,
            &agent,
            &self.host,
            &self.machine,
        ]
        .iter()
        .any(|x| x.to_lowercase().contains(&f))
    }
}

/// One queued message, as `list-messages` gives it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Queued {
    pub id: String,
    pub from: String,
    pub waiting: String,
    pub text: String,
}

impl Queued {
    /// `  #5  from user  waiting 1s  the text`.
    fn parse(line: &str) -> Option<Queued> {
        let rest = line.strip_prefix("  #")?;
        let mut parts = rest.split("  ");
        let id = parts.next()?.trim().to_string();
        let from = parts.next()?.strip_prefix("from ")?.to_string();
        let waiting = parts.next()?.strip_prefix("waiting ")?.to_string();
        let text = parts.collect::<Vec<_>>().join("  ");
        Some(Queued { id, from: inert(&from), waiting, text: inert(&text) })
    }
}

/// One task, as `list-tasks` gives it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TaskRow {
    pub id: String,
    pub status: String,
    /// Where its first message went, as the pane's part of the address
    /// (`%4 (ai)`).
    pub at: String,
    pub took: String,
    pub steps: String,
    pub title: String,
}

impl TaskRow {
    /// `list-tasks` lines: fixed columns, where its heading puts them; a
    /// line without a heading goes by words (id, status, the rest).
    fn parse_all(lines: &[String]) -> Vec<TaskRow> {
        const HEADS: [&str; 6] = ["TASK", "STATUS", "AT", "TOOK", "STEPS", "TITLE"];
        let cols: Option<Vec<usize>> = lines.iter().find(|l| l.starts_with("TASK")).and_then(|head| {
            let mut from = 0;
            HEADS
                .iter()
                .map(|w| {
                    let at = from + head.get(from..)?.find(w)?;
                    from = at + w.len();
                    Some(at)
                })
                .collect()
        });
        lines
            .iter()
            .filter(|l| l.starts_with('#'))
            .map(|l| {
                let by_cols = cols.as_ref().and_then(|c| {
                    let cell = |i: usize| -> Option<String> {
                        let end = c.get(i + 1).copied().unwrap_or(l.len()).min(l.len());
                        Some(l.get(c[i].min(end)..end)?.trim().to_string())
                    };
                    Some(TaskRow {
                        id: cell(0)?.trim_start_matches('#').to_string(),
                        status: cell(1)?,
                        at: cell(2)?.rsplit('.').next().unwrap_or_default().to_string(),
                        took: cell(3)?,
                        steps: cell(4)?,
                        title: inert(&cell(5)?),
                    })
                });
                by_cols.unwrap_or_else(|| {
                    let mut w = l.split_whitespace();
                    TaskRow {
                        id: w.next().unwrap_or_default().trim_start_matches('#').to_string(),
                        status: w.next().unwrap_or_default().to_string(),
                        title: inert(&w.collect::<Vec<_>>().join(" ")),
                        ..Default::default()
                    }
                })
            })
            .collect()
    }

    fn line(&self) -> String {
        let colour = match self.status.as_str() {
            "running" => "33",
            "failed" => "31",
            "done" => "32",
            _ => "2",
        };
        // The title before where it went: in a narrow panel the title is
        // what is read.
        format!(
            "#{:<3} \x1b[{colour}m{:<8}\x1b[0m {:>5}  {}  \x1b[2m{}\x1b[0m",
            self.id, self.status, self.took, self.title, self.at
        )
    }
}

/// The panels, in the order Tab goes through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// `[0]`: the chosen pane's directory (`files`).
    Files,
    Panes,
    Inbox,
    Tasks,
    Main,
    /// Page 2's `[1]`: what this machine shares.
    Shares,
    /// Page 2's `[2]`: what happened to the shares.
    Activity,
    /// The chat page's `[1]`: the group chat's channels.
    Channels,
    /// The chat page's `[2]`: the picked channel's members.
    Members,
    /// The chat page's `[0]`: the picked channel's group files (in `[0] Files`'
    /// place: docs/design/chat.md §13).
    GroupFiles,
}

/// What the main panel shows of the chosen pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Screen,
    Scrollback,
    Events,
    /// The pane's agent, step by step: a waterfall of its turns.
    Trace,
    /// Its directory: the repository's branch, changes and commits, or the
    /// files of a directory that is in none.
    Git,
    Detail,
}

const TABS: [Tab; 6] = [Tab::Screen, Tab::Scrollback, Tab::Events, Tab::Trace, Tab::Git, Tab::Detail];

impl Tab {
    fn word(self) -> &'static str {
        match self {
            Tab::Screen => "Screen",
            Tab::Scrollback => "Scrollback",
            Tab::Events => "Events",
            Tab::Trace => "Trace",
            Tab::Git => "Git",
            Tab::Detail => "Detail",
        }
    }

    /// Its name where room is short: each its own.
    fn short(self) -> &'static str {
        match self {
            Tab::Screen => "Scr",
            Tab::Scrollback => "Back",
            Tab::Events => "Ev",
            Tab::Trace => "Trace",
            Tab::Git => "Git",
            Tab::Detail => "Det",
        }
    }

    /// Read from the bottom up (a screen, a log, the trace: the latest step
    /// stays in sight as more come) rather than from the top.
    fn read_up(self) -> bool {
        !matches!(self, Tab::Detail | Tab::Git)
    }
}

/// What Detail shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    Message(String),
    Task(String),
    /// A file or directory picked in `[0] Files`, read here.
    File(std::path::PathBuf),
}

/// A line being typed at the bottom.
#[derive(Clone, Debug, PartialEq)]
enum Input {
    Filter,
    Send {
        to: String,
    },
    Rename {
        to: String,
    },
    /// The chat page: what the person says in a channel, a new channel (its name,
    /// then its topic), a channel's topic, its tags (`+a -b`).
    ChatSay {
        id: String,
        name: String,
    },
    ChatNew,
    ChatTopic {
        id: String,
        name: String,
    },
    ChatTag {
        id: String,
        name: String,
    },
}

/// What waits for an answer at the bottom.
#[derive(Clone, Debug, PartialEq)]
enum Dialog {
    /// `y` runs it, anything else does not.
    Confirm { question: String, argv: Vec<String> },
    /// A work mode for a pane, picked with j/k.
    Mode { to: String, pick: usize },
    /// Every key, in the main panel.
    Help,
    /// How long to share a file or folder for (`S` in [0]), and once or not.
    ShareFor { path: String, pick: usize, once: bool },
    /// How long a share goes on for from now (`e` on the shares' page).
    Extend { id: u32, pick: usize },
    /// The paired machines (`L`): one picked with j/k, then `c` connect,
    /// `x` disconnect, `R` revoke what it has here, `D` forget.
    Machines { pick: usize },
}

/// A paired machine, as `link-list -J` gives it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MachineRow {
    pub addr: String,
    pub name: String,
    pub connected: bool,
    /// How many of its sessions are here.
    pub sessions: usize,
    /// What it has here, as the server says it (`full`, `all to see`, `2`
    /// `shared`, `nothing`; 1.1.0 on); before that, all of this machine or
    /// this many things shared (None: an older server's table, which does
    /// not say).
    pub has: Option<String>,
    pub full: bool,
    pub shared: Option<usize>,
}

/// The most columns of a machine's name in a line of text: the name is the
/// machine's own to say and can be any length, and what follows it in the
/// line (its address, the keys) is to stay in sight. A longer one ends `…`.
const NAME_MOST: usize = 24;

/// A machine's name as a line of text says it: at most `NAME_MOST` columns.
fn name_said(name: &str) -> String {
    if width_of(name) <= NAME_MOST { name.to_string() } else { format!("{}…", clip(name, NAME_MOST - 1).0) }
}

impl MachineRow {
    /// Its name and address, as the pane table's heading says a machine.
    fn said(&self) -> String {
        if self.name.is_empty() { self.addr.clone() } else { format!("{} ({})", name_said(&self.name), self.addr) }
    }

    /// Nothing here to take back: so the server says, or (before 1.1.0)
    /// neither `full` nor anything shared.
    fn has_nothing(&self) -> bool {
        match &self.has {
            Some(has) => has == "nothing",
            None => !self.full && self.shared == Some(0),
        }
    }
}

const MODES: [&str; 3] = ["normal", "shell", "ai"];

#[derive(Debug, PartialEq)]
pub enum Action {
    Redraw,
    Quit,
    /// A server command to run (a change; queries come with the refresh).
    Run(Vec<String>),
    /// Go to a pane: run it, and when in a popup, close the dashboard.
    Go(Vec<String>),
    /// Text to the clipboard, and what to say when it is there (the runner
    /// does it, so the board is tested without touching the clipboard).
    Copy {
        text: String,
        said: String,
    },
}

pub struct Board {
    pub rows: Vec<PaneRow>,
    /// The chosen pane, by id, so it stays chosen when others come and go.
    pub chosen: Option<String>,
    pub focus: Panel,
    /// The left panel focus goes back to from the main one.
    left: Panel,
    pub tab: Tab,
    pub inbox: Vec<Queued>,
    pub inbox_pick: usize,
    /// Why the inbox (`[2]`) or the tasks (`[3]`) are not shown, said in
    /// their place (another machine that cannot be asked, or refuses);
    /// None: shown.
    pub inbox_why: Option<String>,
    pub tasks_why: Option<String>,
    /// The other machine's pane the inbox and the tasks were read for (see
    /// `there`), None: this machine's. What is done to them goes there,
    /// though another pane was chosen since: their numbers are its.
    inbox_at: Option<String>,
    tasks_at: Option<String>,
    /// The tasks, and the one picked.
    pub tasks: Vec<TaskRow>,
    pub task_pick: usize,
    /// What the main panel's tab shows, as its query gave it.
    pub main: Vec<String>,
    pub detail: Option<Detail>,
    /// Detail shown because the cursor is on a message or task ([2], [3]):
    /// the tab to go back to on leaving, and what was followed last (a
    /// tab changed by hand stays changed until the cursor moves).
    tab_before: Tab,
    followed: bool,
    last_follow: Option<(Panel, Option<Detail>)>,
    /// Lines the main panel is scrolled by, away from where it is read from.
    pub scroll: usize,
    pub filter: String,
    input: Option<(Input, String)>,
    dialog: Option<Dialog>,
    pub note: Option<String>,
    pub cols: u16,
    pub height: u16,
    /// Unix seconds, from the refresh (how long ago panes started, went quiet).
    pub now: i64,
    /// Where the paired machines reach this one (`100.64.0.2:7681`), while
    /// the phones' page is served: said by this machine's heading.
    pub address: Option<String>,
    /// How many are connected to the phones' page, while it is served.
    pub web: Option<usize>,
    /// The Trace tab shows every turn open, not only the latest (`e`).
    pub trace_all: bool,
    /// How far the main panel scrolls: its lines beyond its rows, as the
    /// last frame drew it.
    scroll_most: std::cell::Cell<usize>,
    /// `[4]`'s cursor and mark (`reader`), and what it showed last.
    reader: reader::Reader,
    seen: std::cell::RefCell<reader::Seen>,
    /// How the machine is doing: the column on the left, when there is
    /// room for it.
    pub machine: machine::Machine,
    /// `[0]`: the directory browsed.
    pub files: files::Files,
    /// The page shown: 1 the panes, `CHAT_PAGE`, `SHARES_PAGE` (`<` / `>`;
    /// `PAGES` in all).
    pub page: u8,
    /// The shares' page: the shares (`share -l -J`), the one picked, whether
    /// the ended ones show, and how far [2] is scrolled.
    pub shares: Vec<shares::ShareRow>,
    pub share_pick: usize,
    pub shares_ended: bool,
    /// Page 3's [4]: everything of the share (`Details`) rather than its
    /// file (`Preview`, the first); `[` / `]` change it.
    pub share_details: bool,
    pub activity_top: usize,
    /// The paired machines, read while `L` lists them.
    pub machines: Vec<MachineRow>,
    /// The chat's page: the group chat.
    pub chat: chat::ChatPage,
    /// Other machines' group files fetched to be shown (the chat page's `[0]`).
    pub group_fetches: group_files::Fetches,
    /// Where the last board was left, as the server keeps it (`board-pick`),
    /// read at the start or told since: told again only when it moves.
    place_kept: Option<(u8, String)>,
    /// Whether the server keeps it: an older one does not, and is not told.
    pub keeps_place: bool,
    /// Opened where the last board was left: the pane it was asked from,
    /// chosen when the pane kept is gone; the share kept, picked when the
    /// shares are first read.
    fallback: Option<String>,
    share_wanted: Option<u32>,
    /// The picked lines of the last frame, each with its text, and the
    /// trail of one the pick left (`crate::trail`).
    trail_last: Vec<(crate::trail::Run, String)>,
    trail: Option<crate::trail::Fade<String>>,
    /// The last frame's rows, drawn again under a trail.
    trail_rows: Vec<String>,
    /// `animation-time`, 0 with `animation` off: how long a trail lasts.
    pub trail_ms: u64,
}

/// The board's pages: the panes, the group chat, the shares (the chat
/// second: it is looked at more often than what is shared).
const PAGES: u8 = 3;
const CHAT_PAGE: u8 = 2;
const SHARES_PAGE: u8 = 3;

/// Visible width of text that may hold SGR sequences.
pub(crate) fn width_of(s: &str) -> usize {
    clip(s, usize::MAX).1
}

/// `s` cut to `width` columns, escape sequences kept (a CSI whole, an OSC
/// up to its end), other control characters as spaces; with the width it
/// takes. A cut string ends its styles.
pub(crate) fn clip(s: &str, width: usize) -> (String, usize) {
    let mut out = String::new();
    let mut used = 0;
    let mut styled = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            let mut seq = String::from(c);
            match chars.peek() {
                Some('[') => {
                    seq.push(chars.next().unwrap());
                    for d in chars.by_ref() {
                        seq.push(d);
                        if ('\x40'..='\x7e').contains(&d) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    // An OSC (a title, a link): not for this board; dropped.
                    for d in chars.by_ref() {
                        if d == '\x07' {
                            break;
                        }
                        if d == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                    continue;
                }
                Some(_) => {
                    seq.push(chars.next().unwrap());
                }
                None => {}
            }
            styled = true;
            out.push_str(&seq);
            continue;
        }
        let (c, w) = if c.is_control() { (' ', 1) } else { (c, c.width().unwrap_or(0)) };
        if used + w > width {
            break;
        }
        out.push(c);
        used += w;
    }
    if styled {
        out.push_str("\x1b[0m");
    }
    (out, used)
}

/// `text` in the style `sgr` (`32` green, `1` bold, `2` dim...), then
/// plain again; nothing for no text. Colour says what a thing is, never
/// only decorates: the 16 colours the terminal's theme maps, so a light
/// theme reads as well as a dark one.
pub(crate) fn paint(sgr: &str, text: &str) -> String {
    if text.is_empty() { String::new() } else { format!("\x1b[{sgr}m{text}\x1b[0m") }
}

/// The most of a file read for its preview (`files::preview`); markdown
/// longer than it is left to the plain preview, not `ut md` (`ut`). Here,
/// above both, so neither needs the other for it.
pub const PREVIEW_MAX: u64 = 256 * 1024;

/// Reverse video: a picked line before `mode-style` is read, or when it
/// names no colour.
const REVERSE: &str = "\x1b[7m";

thread_local! {
    /// How a picked line is drawn (`pick_sgr` of `mode-style`), as the board
    /// last read it: the same highlight as keepane's own lists, so it
    /// follows the theme.
    static PICK: std::cell::RefCell<String> = std::cell::RefCell::new(REVERSE.to_string());
}

/// The picked line's look from `mode-style`: its colours and attributes;
/// reverse video when it names neither a colour nor `reverse` (empty,
/// `default`, unreadable).
pub(crate) fn pick_sgr(mode_style: &str) -> String {
    match crate::config::parse_ui_style(mode_style.trim()) {
        Ok(s) if s.fg != vt100::Color::Default || s.bg != vt100::Color::Default || s.inverse => s.sgr(),
        _ => REVERSE.to_string(),
    }
}

/// Draw picked lines with `sgr` from now on (`pick_sgr`).
pub(crate) fn set_pick(sgr: String) {
    PICK.with(|p| *p.borrow_mut() = sgr);
}

/// `text` as the picked line, then plain. Its own styles must be gone: a
/// reset inside it would end the highlight.
pub(crate) fn picked(text: &str) -> String {
    PICK.with(|p| format!("{}{text}\x1b[0m", p.borrow()))
}

/// Keys and what they do (`j/k pane  Enter screen`, two spaces between),
/// each key cyan and bold so the eye finds it, what it does plain.
pub(crate) fn key_hints(hints: &str) -> String {
    hints
        .split("  ")
        .map(|h| match h.split_once(' ') {
            Some((key, what)) => format!("{} {what}", paint("1;36", key)),
            None => paint("1;36", h),
        })
        .collect::<Vec<_>>()
        .join("  ")
}

/// Whether a wait as it reads (`85ms`, `7.3s`, `4m05s`, `2h13m`, `3d2h`) is
/// a minute or more: worth the eye.
fn waited_long(waiting: &str) -> bool {
    let w = waiting.trim_end_matches("ms");
    w.len() == waiting.len() && w.contains(['m', 'h', 'd'])
}

/// The pane table's lines, each with the pane it is (None: a heading).
type Rows = Vec<(Option<String>, String)>;

/// A column of the pane table: its heading, a cell a pane (styled),
/// whether it reads against its right edge (a number), and how much it is
/// kept when room is short (the lowest goes first; `u8::MAX` never).
struct Column {
    head: &'static str,
    cells: Vec<String>,
    right: bool,
    keep: u8,
    /// When room is short, cut to as few as this many columns (a cut cell
    /// ends in `…`) before it goes; 0: whole or not at all.
    least: usize,
    /// The width it was cut to.
    cut: Option<usize>,
}

impl Column {
    /// As wide as its widest cell or its heading, unless it was cut.
    fn width(&self) -> usize {
        let whole = self.cells.iter().map(|c| width_of(c)).max().unwrap_or(0).max(self.head.len());
        self.cut.map_or(whole, |w| w.min(whole))
    }

    fn cell(&self, text: &str) -> String {
        let width = self.width();
        let text = if width_of(text) > width { clip(text, width - 1).0 + "…" } else { text.to_string() };
        if self.right { fit_right(&text, width) } else { fit(&text, width) }
    }
}

/// A context's share in the colour of how full it is: green, yellow from
/// 60%, red from 80%; a size (no window known) plain.
fn paint_context(context: &str) -> String {
    match context.strip_suffix('%').and_then(|p| p.parse::<u32>().ok()) {
        Some(p) if p >= 80 => paint("31", context),
        Some(p) if p >= 60 => paint("33", context),
        Some(_) => paint("32", context),
        None => context.to_string(),
    }
}

/// `s` in `width` columns, against their right edge (a number).
pub(crate) fn fit_right(s: &str, width: usize) -> String {
    let (out, used) = clip(s, width);
    format!("{}{out}", " ".repeat(width - used))
}

/// `s` in exactly `width` columns: cut, or filled with spaces.
pub(crate) fn fit(s: &str, width: usize) -> String {
    let (mut out, used) = clip(s, width);
    out.push_str(&" ".repeat(width - used));
    out
}

/// Where each panel is on the screen: its top row, its height (borders
/// included), and its left column and width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rect {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) w: usize,
    pub(crate) h: usize,
}

impl Rect {
    pub(crate) fn holds(&self, x: usize, y: usize) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
    /// Rows inside the borders.
    pub(crate) fn inner_h(&self) -> usize {
        self.h.saturating_sub(2)
    }
    pub(crate) fn inner_w(&self) -> usize {
        self.w.saturating_sub(2)
    }
}

struct Layout {
    /// How the machine is doing, leftmost, when there is room, under
    /// `files`.
    machine: Option<Rect>,
    /// `[0]`: over the machine's column; without one, in place of the
    /// left column while it is focused.
    files: Option<Rect>,
    panes: Option<Rect>,
    inbox: Option<Rect>,
    tasks: Option<Rect>,
    main: Option<Rect>,
    /// Page 2's middle column, in place of panes, inbox and tasks.
    shares: Option<Rect>,
    activity: Option<Rect>,
    /// The chat page's: the channels over their members.
    channels: Option<Rect>,
    members: Option<Rect>,
}

/// Below this width, only the focused side is shown.
const NARROW: usize = 70;
/// From this width on, the machine's column is shown, this wide.
const MACHINE_AT: usize = 150;
const MACHINE_W: usize = 30;

impl Board {
    pub fn new(cols: u16, height: u16) -> Board {
        Board {
            rows: Vec::new(),
            chosen: None,
            focus: Panel::Panes,
            left: Panel::Panes,
            tab: Tab::Screen,
            inbox: Vec::new(),
            inbox_pick: 0,
            inbox_why: None,
            tasks_why: None,
            inbox_at: None,
            tasks_at: None,
            tasks: Vec::new(),
            task_pick: 0,
            main: Vec::new(),
            detail: None,
            tab_before: Tab::Screen,
            followed: false,
            last_follow: None,
            scroll: 0,
            filter: String::new(),
            input: None,
            dialog: None,
            note: None,
            cols,
            height,
            now: 0,
            web: None,
            address: None,
            trace_all: false,
            scroll_most: std::cell::Cell::new(0),
            reader: reader::Reader::default(),
            seen: std::cell::RefCell::new(reader::Seen::default()),
            machine: machine::Machine::default(),
            files: files::Files::default(),
            page: 1,
            machines: Vec::new(),
            chat: chat::ChatPage::default(),
            group_fetches: group_files::Fetches::default(),
            shares: Vec::new(),
            share_pick: 0,
            shares_ended: true,
            share_details: false,
            activity_top: 0,
            place_kept: None,
            keeps_place: false,
            fallback: None,
            share_wanted: None,
            trail_last: Vec::new(),
            trail: None,
            trail_rows: Vec::new(),
            trail_ms: 160,
        }
    }

    /// Where the board is: its page and the row picked there (a pane by its
    /// id, a share by its number; the chat's channel is `chat-pick`'s).
    pub fn place(&self) -> (u8, String) {
        let row = match self.page {
            1 => self.chosen_id().unwrap_or_default(),
            SHARES_PAGE => self.share_picked().map(|s| s.id.to_string()).unwrap_or_default(),
            _ => String::new(),
        };
        (self.page, row)
    }

    /// Opened where the last board was left: `kept` as `board-pick` printed
    /// it (`PAGE ROW`), `here` the pane it was asked from. That pane is
    /// chosen when the last was left on another page, or on a pane that is
    /// gone by now; a page this board does not have opens the first.
    pub fn open_at(&mut self, kept: &str, here: Option<String>) {
        self.chosen = here.clone();
        let mut words = kept.split_whitespace();
        let Some(page) = words.next().and_then(|p| p.parse::<u8>().ok()) else { return };
        let row = words.next().unwrap_or_default().to_string();
        self.place_kept = Some((page, row.clone()));
        if !(1..=PAGES).contains(&page) {
            return;
        }
        self.page = page;
        match page {
            1 if !row.is_empty() => {
                self.chosen = Some(row);
                self.fallback = here;
            }
            SHARES_PAGE => {
                self.share_wanted = row.parse().ok();
                self.focus_on(Panel::Shares);
            }
            CHAT_PAGE => self.focus_on(Panel::Channels),
            _ => {}
        }
    }

    /// `[0]` on screen: it follows the chosen pane (a new one, or a `cd`
    /// there) and reads its directory again.
    pub fn refresh_files(&mut self) {
        if self.layout().files.is_none() {
            return;
        }
        // A pane of another machine is in a directory there: browsed there,
        // asked of it (`files_query`) once the board is read again.
        match self.chosen_row().cloned() {
            Some(r) if r.machine.is_empty() => self.files.follow(&r.id, &r.path),
            Some(r) => {
                let machine = if r.host.is_empty() { r.machine.clone() } else { r.host.clone() };
                self.files.follow_remote(&r.id, &r.path, &machine);
            }
            None => {}
        }
        self.files.read();
        // What is under the cursor may have changed without a key (the
        // entry gone, the pane gone elsewhere): the right side with it.
        self.follow();
    }

    /// What another machine answered for `[0]`'s directory; what is under
    /// the cursor shown on the right as ever.
    pub fn set_files_listing(&mut self, code: i32, out: &str, err: &str) {
        self.files.set_listing(code, out, err);
        self.follow();
    }

    /// Whether the machine's column is on screen (it is read only then).
    pub fn shows_machine(&self) -> bool {
        self.layout().machine.is_some()
    }

    /// The file or directory the main panel shows, read here: on page 1
    /// only (the shares' page's main panel is the share picked), in the Detail tab.
    fn shown_file(&self) -> Option<&std::path::Path> {
        match (self.page, self.tab, &self.detail) {
            (1, Tab::Detail, Some(Detail::File(path))) => Some(path),
            _ => None,
        }
    }

    /// The main panel's lines when the board reads them itself, not from
    /// the server: a file's or a directory's (`shown_file`), the Git tab's
    /// (`git` the program to ask).
    pub fn local_main(&self, git: Option<&std::path::Path>) -> Option<Vec<String>> {
        // Another machine's file or repository is read there (`main_query`).
        if self.files.remote.is_some() && self.shown_file().is_some() {
            return None;
        }
        if self.tab == Tab::Git && self.chosen_row().is_some_and(|r| !r.machine.is_empty()) {
            return None;
        }
        if let Some(path) = self.shown_file() {
            let width = self.layout().main.map_or(80, |r| r.inner_w());
            return Some(files::preview(
                path,
                width,
                self.files.hidden,
                self.files.icons,
                self.files.ut.as_ref(),
                Some(&self.files.pictures),
            ));
        }
        if self.tab != Tab::Git {
            return None;
        }
        let row = self.chosen_row()?;
        let width = self.layout().main.map_or(80, |r| r.inner_w());
        Some(gitview::view(&row.path, &row.command, git, width, self.files.icons))
    }

    pub fn resize(&mut self, cols: u16, height: u16) {
        self.cols = cols;
        self.height = height;
    }

    /// The panes shown, after the filter.
    fn shown(&self) -> Vec<&PaneRow> {
        self.rows.iter().filter(|r| self.filter.is_empty() || r.matches(&self.filter)).collect()
    }

    pub fn chosen_row(&self) -> Option<&PaneRow> {
        let shown = self.shown();
        self.chosen.as_ref().and_then(|id| shown.iter().find(|r| &r.id == id).copied()).or(shown.first().copied())
    }

    fn chosen_id(&self) -> Option<String> {
        self.chosen_row().map(|r| r.id.clone())
    }

    /// New pane rows from the server; the chosen pane stays chosen.
    pub fn set_rows(&mut self, mut rows: Vec<PaneRow>) {
        // By machine: this one's first, then each other's in the order its
        // first pane came; the sessions in each as they came.
        let mut machines: Vec<String> = vec![String::new()];
        for r in &rows {
            if !machines.contains(&r.machine) {
                machines.push(r.machine.clone());
            }
        }
        rows.sort_by_key(|r| machines.iter().position(|m| *m == r.machine));
        self.rows = rows;
        // Opened on the pane the last board was left on: gone by now, the
        // pane it was asked from instead (first rows only).
        if let Some(here) = self.fallback.take()
            && !self.rows.iter().any(|r| self.chosen.as_ref() == Some(&r.id))
        {
            self.chosen = Some(here);
        }
        self.chosen = self.chosen_id();
    }

    /// The chosen pane's inbox, as `list-messages -t` gives it.
    pub fn set_inbox(&mut self, lines: &[String]) {
        self.inbox_at = self.there();
        self.inbox = lines.iter().filter_map(|l| Queued::parse(l)).collect();
        self.inbox_pick = self.inbox_pick.min(self.inbox.len().saturating_sub(1));
        self.follow();
    }

    /// The tasks, as `list-tasks` gives them (its heading left out).
    /// The answer to `inbox_query`: its messages, or why there are none
    /// to show (an error: said in the panel, never an empty inbox).
    pub fn set_inbox_answer(&mut self, (code, out, err): (i32, String, String)) {
        self.inbox_why = (code != 0).then(|| files::older_or(&err));
        let lines: Vec<String> = if code == 0 { out.lines().map(String::from).collect() } else { Vec::new() };
        self.set_inbox(&lines);
    }

    /// The answer to `tasks_query`, as `set_inbox_answer`.
    pub fn set_tasks_answer(&mut self, (code, out, err): (i32, String, String)) {
        self.tasks_why = (code != 0).then(|| files::older_or(&err));
        let lines: Vec<String> = if code == 0 { out.lines().map(String::from).collect() } else { Vec::new() };
        self.set_tasks(&lines);
    }

    pub fn set_tasks(&mut self, lines: &[String]) {
        self.tasks_at = self.there();
        self.tasks = TaskRow::parse_all(lines);
        self.task_pick = self.task_pick.min(self.tasks.len().saturating_sub(1));
        self.follow();
    }

    /// `web-status`'s first line: `serving <url> · ... · N connected`, or off.
    pub fn set_web(&mut self, status: &str) {
        let first = status.lines().next().unwrap_or("");
        self.web = first
            .starts_with("serving ")
            .then(|| first.rsplit(" · ").next()?.strip_suffix(" connected")?.parse().ok())
            .flatten();
        self.address = crate::web::status_url(status).and_then(crate::link::hostport_of_url).map(String::from);
    }

    /// Whether the paired machines are to be read (`L` lists them).
    pub fn wants_machines(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Machines { .. }))
    }

    /// The paired machines, as `link-list -J` gave them (anything else, an
    /// older server's table: none).
    pub fn set_machines(&mut self, json: &str) {
        let v: serde_json::Value = serde_json::from_str(json.trim()).unwrap_or_default();
        self.machines = v
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|m| MachineRow {
                        addr: m["addr"].as_str().unwrap_or_default().to_string(),
                        name: m["name"].as_str().unwrap_or_default().to_string(),
                        connected: m["connected"].as_bool().unwrap_or(true),
                        sessions: m["sessions"].as_u64().unwrap_or(0) as usize,
                        has: m["has"].as_str().map(str::to_string),
                        full: m["full"].as_bool().unwrap_or(false),
                        shared: m["shared"].as_u64().map(|n| n as usize),
                    })
                    .filter(|m| !m.addr.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if let Some(Dialog::Machines { pick }) = &mut self.dialog {
            *pick = (*pick).min(self.machines.len().saturating_sub(1));
        }
    }

    /// Page 2's list, as `share -l -J` gave it; the share picked stays
    /// picked (by its number) when others come and go.
    pub fn set_shares(&mut self, json: &str) {
        // The first read, opened where the last board was left: its share.
        let picked = self.share_wanted.take().or_else(|| self.share_picked().map(|s| s.id));
        self.shares = shares::parse(json);
        let shown = self.shares_shown();
        self.share_pick = picked
            .and_then(|id| shown.iter().position(|s| s.id == id))
            .unwrap_or(self.share_pick.min(shown.len().saturating_sub(1)));
        // [2] scrolled past what there is now (a shorter list): its last.
        self.activity_top = self.activity_top.min(shares::activity(&self.shares).len().saturating_sub(1));
    }

    /// The shares [1] lists: the ended ones too, unless `a` hid them.
    fn shares_shown(&self) -> Vec<&shares::ShareRow> {
        self.shares.iter().filter(|s| self.shares_ended || s.running()).collect()
    }

    fn share_picked(&self) -> Option<&shares::ShareRow> {
        self.shares_shown().get(self.share_pick).copied()
    }

    /// `>` the next page, `<` the one before (round). The focus stays on [0]
    /// or [4]; from a list it goes to the new page's first.
    fn turn_page(&mut self, back: bool) {
        self.reader = reader::Reader::default();
        self.page = if back { (self.page + PAGES - 2) % PAGES + 1 } else { self.page % PAGES + 1 };
        // [0] is the chat page's group files, the others' pane directory:
        // on [0] (or back from [4] to it), the new page's.
        let zero = if self.page == CHAT_PAGE { Panel::GroupFiles } else { Panel::Files };
        if matches!(self.left, Panel::Files | Panel::GroupFiles) {
            self.left = zero;
        }
        let to = match (self.page, self.focus) {
            (_, Panel::Files | Panel::GroupFiles) => zero,
            (_, Panel::Main) => Panel::Main,
            (SHARES_PAGE, _) => Panel::Shares,
            (CHAT_PAGE, _) => Panel::Channels,
            _ => Panel::Panes,
        };
        self.focus_on(to);
        self.scroll = 0;
        // Back on the chat's page later, the divider marks what is unread then.
        self.chat.divider = None;
    }

    /// Page 2's [1]: j/k pick, `x` stop (`X` all), `e` extend, `r` share
    /// again on a new link, `y` copy its link, `a` the ended ones shown or
    /// not, Enter its detail.
    fn share_key(&mut self, code: KeyCode) -> Action {
        let n = self.shares_shown().len();
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.share_pick = (self.share_pick + 1).min(n.saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => self.share_pick = self.share_pick.saturating_sub(1),
            KeyCode::Home | KeyCode::Char('g') => self.share_pick = 0,
            KeyCode::End | KeyCode::Char('G') => self.share_pick = n.saturating_sub(1),
            KeyCode::Enter => self.focus_on(Panel::Main),
            KeyCode::Char('a') => {
                self.shares_ended = !self.shares_ended;
                self.share_pick = 0;
            }
            KeyCode::Char('X') => {
                let running = self.shares.iter().filter(|s| s.running()).count();
                if running > 0 {
                    return self.act(
                        format!("stop all {running} share(s)? Their links stop working."),
                        owned(&["share", "stop", "--all"]),
                    );
                }
                self.note = Some("nothing is shared".into());
            }
            KeyCode::Char(c @ ('x' | 'e' | 'r' | 'y')) => {
                let Some(s) = self.share_picked().cloned() else { return Action::Redraw };
                let id = s.id.to_string();
                match c {
                    'x' if s.running() => {
                        return self.act(
                            format!("stop share {id} ({})? Its link stops working.", s.name),
                            owned(&["share", "stop", &id]),
                        );
                    }
                    'x' => self.note = Some(format!("share {id} has ended already")),
                    'e' if matches!(s.state.as_str(), "stopped" | "used") => {
                        self.note = Some(format!("share {id} has ended for good: r shares it on a new link"));
                    }
                    'e' => self.dialog = Some(Dialog::Extend { id: s.id, pick: 1 }),
                    'r' => {
                        let old = if s.running() { " Its old link stops working." } else { "" };
                        return self.act(
                            format!("share {} again on a new link?{old}", s.name),
                            owned(&["share", "again", &id]),
                        );
                    }
                    _ => match s.links.first() {
                        Some(link) => return Action::Copy { text: link.clone(), said: format!("copied: {link}") },
                        None => self.note = Some(format!("share {id} has no link now")),
                    },
                }
            }
            _ => {}
        }
        Action::Redraw
    }

    /// Page 2's [2]: j/k scroll what happened.
    fn activity_key(&mut self, code: KeyCode) -> Action {
        let n = shares::activity(&self.shares).len();
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.activity_top = (self.activity_top + 1).min(n.saturating_sub(1)),
            KeyCode::Up | KeyCode::Char('k') => self.activity_top = self.activity_top.saturating_sub(1),
            KeyCode::Home | KeyCode::Char('g') => self.activity_top = 0,
            KeyCode::End | KeyCode::Char('G') => self.activity_top = n.saturating_sub(1),
            _ => {}
        }
        Action::Redraw
    }
    pub fn set_main(&mut self, lines: Vec<String>) {
        let mut lines = lines;
        // A screen's blank rows below its last line say nothing.
        if matches!(self.tab, Tab::Screen | Tab::Scrollback) {
            while lines.last().is_some_and(|l| width_of(l) == 0 || clip(l, usize::MAX).0.trim().is_empty()) {
                lines.pop();
            }
        }
        self.main = lines;
    }

    /// What to ask for the chosen pane's inbox.
    pub fn inbox_query(&self) -> Option<Vec<String>> {
        self.chosen_id().map(|id| owned(&["list-messages", "-t", &id]))
    }

    pub fn tasks_query(&self) -> Vec<String> {
        match self.there() {
            Some(id) => owned(&["list-tasks", "-t", &id]),
            None => owned(&["list-tasks"]),
        }
    }

    /// The chosen pane when it is another machine's: what names it to ask
    /// that machine (its inbox, its tasks, a message's record are by that
    /// machine's numbers). None: this machine's.
    fn there(&self) -> Option<String> {
        self.chosen_row().filter(|r| !r.machine.is_empty()).map(|r| r.id.clone())
    }

    /// `cmd` about a message or a task read for `at` (`inbox_at`,
    /// `tasks_at`): with `-t` it when it is another machine's pane, then
    /// `rest`.
    fn about(at: &Option<String>, cmd: &str, rest: &[&str]) -> Vec<String> {
        let mut argv = vec![cmd.to_string()];
        if let Some(id) = at {
            argv.extend(["-t".to_string(), id.clone()]);
        }
        argv.extend(rest.iter().map(|s| s.to_string()));
        argv
    }

    /// What to ask for the main panel's tab.
    pub fn main_query(&self) -> Option<Vec<String>> {
        if self.tab == Tab::Detail {
            return match &self.detail {
                Some(Detail::Message(m)) => Some(Board::about(&self.inbox_at, "trace-message", &[m, "-J"])),
                Some(Detail::Task(t)) => Some(Board::about(&self.tasks_at, "show-task", &[t, "-J"])),
                // Another machine's: read there, as here.
                Some(Detail::File(path)) if self.files.remote.is_some() => {
                    let (id, _) = self.files.remote.as_ref()?;
                    let width = self.layout().main.map_or(80, |r| r.inner_w()).to_string();
                    let mut q = owned(&["preview-file", "-w", &width, "-i", self.files.icons.word()]);
                    if self.files.hidden {
                        q.push("-a".into());
                    }
                    q.extend(["-t".to_string(), id.clone(), path.to_string_lossy().into_owned()]);
                    Some(q)
                }
                // Read here (`local_main`).
                Some(Detail::File(_)) | None => None,
            };
        }
        let id = self.chosen_id()?;
        // Another machine's pane: its repository looked at there.
        if self.tab == Tab::Git
            && let Some(r) = self.chosen_row().filter(|r| !r.machine.is_empty())
        {
            let width = self.layout().main.map_or(80, |r| r.inner_w()).to_string();
            let mut q = owned(&["git-view", "-w", &width, "-i", self.files.icons.word(), "-t", &id, &r.path]);
            if !r.command.is_empty() {
                q.push(r.command.clone());
            }
            return Some(q);
        }
        Some(match self.tab {
            Tab::Screen => owned(&["capture-pane", "-p", "-e", "-t", &id]),
            Tab::Scrollback => owned(&["capture-pane", "-p", "-e", "-S", "-2000", "-t", &id]),
            Tab::Trace => owned(&["trace-pane", "-J", "-t", &id]),
            // Read here, not asked of the server (`local_main`).
            Tab::Git => return None,
            _ => owned(&["list-events", "-t", &id, "-n", "300"]),
        })
    }

    fn step_pane(&mut self, by: isize) {
        let shown = self.shown();
        if shown.is_empty() {
            return;
        }
        let at = self.chosen_row().and_then(|c| shown.iter().position(|r| r.id == c.id)).unwrap_or(0);
        let to = (at as isize + by).clamp(0, shown.len() as isize - 1) as usize;
        let id = shown[to].id.clone();
        if Some(&id) != self.chosen.as_ref() {
            self.chosen = Some(id);
            self.scroll = 0;
            self.inbox_pick = 0;
            if self.tab == Tab::Detail && matches!(self.detail, Some(Detail::Message(_))) {
                self.tab = Tab::Screen;
            }
        }
    }

    fn focus_on(&mut self, p: Panel) {
        // Another panel: [4]'s cursor starts afresh when it is back.
        if p != self.focus {
            self.reader = reader::Reader::default();
        }
        if p != Panel::Main {
            self.left = p;
        }
        self.focus = p;
    }

    fn cycle(&mut self, back: bool) {
        const ONE: [Panel; 5] = [Panel::Files, Panel::Panes, Panel::Inbox, Panel::Tasks, Panel::Main];
        const TWO: [Panel; 4] = [Panel::Files, Panel::Shares, Panel::Activity, Panel::Main];
        const THREE: [Panel; 4] = [Panel::GroupFiles, Panel::Channels, Panel::Members, Panel::Main];
        let order: &[Panel] = match self.page {
            SHARES_PAGE => &TWO,
            CHAT_PAGE => &THREE,
            _ => &ONE,
        };
        let at = order.iter().position(|p| *p == self.focus).unwrap_or(0);
        let to = if back { (at + order.len() - 1) % order.len() } else { (at + 1) % order.len() };
        self.focus_on(order[to]);
        if self.focus == Panel::Files {
            self.refresh_files();
        }
    }

    fn switch_tab(&mut self, by: isize) {
        self.reader = reader::Reader::default();
        // Page 3's [4] has two: the share's file, and everything of it.
        if self.page == SHARES_PAGE {
            self.share_details = !self.share_details;
            self.scroll = 0;
            return;
        }
        let at = TABS.iter().position(|t| *t == self.tab).unwrap_or(0) as isize;
        self.tab = TABS[(at + by).rem_euclid(TABS.len() as isize) as usize];
        self.scroll = 0;
        // Chosen by hand: it stays when the cursor leaves the list.
        self.followed = false;
    }

    fn scroll_by(&mut self, up: isize) {
        // Up is away from the bottom for what is read from the bottom, and
        // back towards the top for what is read from the top.
        let from_bottom = match self.page {
            1 => self.tab.read_up(),
            // The chat page's [4]: a channel, the latest at the bottom; a
            // group file shown there, from its top.
            CHAT_PAGE => self.left != Panel::GroupFiles,
            _ => false,
        };
        let by = if from_bottom { up } else { -up };
        // [4] scrolled by a page or the wheel: its cursor goes with the view
        // (where it is read from), unless a mark is being made.
        if self.focus == Panel::Main && self.reader.mark.is_none() {
            self.reader.at = None;
        }
        // As far as the last frame drawn has lines beyond its rows: at the
        // top (or the bottom) a page of lines still shows, never none.
        let most = self.scroll_most.get();
        self.scroll = (self.scroll as isize + by).clamp(0, most as isize) as usize;
    }

    fn page(&self) -> isize {
        (usize::from(self.height) / 2).max(1) as isize
    }

    fn picked_message(&self) -> Option<&Queued> {
        self.inbox.get(self.inbox_pick)
    }

    /// Ask before `argv` when it needs a yes; else run it.
    fn act(&mut self, question: String, argv: Vec<String>) -> Action {
        if needs_yes(&argv) {
            self.dialog = Some(Dialog::Confirm { question, argv });
            Action::Redraw
        } else {
            Action::Run(argv)
        }
    }

    /// The cursor on a message ([2]) or a task ([3]): it is shown on the
    /// right at once, no Enter. Back on the panes, the tab that was there.
    fn follow(&mut self) {
        let want = match self.focus {
            Panel::Files => self.files.picked().map(Detail::File),
            Panel::Inbox => self.picked_message().map(|m| Detail::Message(m.id.clone())),
            Panel::Tasks => {
                self.tasks.get(self.task_pick).filter(|t| !t.id.is_empty()).map(|t| Detail::Task(t.id.clone()))
            }
            Panel::Panes => {
                if self.followed {
                    self.followed = false;
                    self.tab = self.tab_before;
                    self.scroll = 0;
                }
                self.last_follow = None;
                return;
            }
            // (The chat page's [0] shows its file in [4] itself: `chat_box`.)
            Panel::Main | Panel::Shares | Panel::Activity | Panel::Channels | Panel::Members | Panel::GroupFiles => {
                return;
            }
        };
        let now = Some((self.focus, want.clone()));
        if self.last_follow == now {
            return;
        }
        self.last_follow = now;
        if want.is_none() {
            return;
        }
        if self.tab != Tab::Detail {
            self.tab_before = self.tab;
            self.followed = true;
            self.tab = Tab::Detail;
        }
        if self.detail != want {
            self.detail = want;
            self.scroll = 0;
        }
    }

    pub fn key(&mut self, k: Key) -> Action {
        let a = self.key_inner(k);
        self.follow();
        a
    }

    fn key_inner(&mut self, k: Key) -> Action {
        self.note = None;
        // Text being typed (a message, a name, the filter) is kept as typed;
        // a key of the board's own, `【` for `[` with a Chinese input method
        // on, is read as its ASCII form.
        if let Some(d) = self.dialog.take() {
            return self.answer(d, crate::keys::ascii_form(k));
        }
        if let Some((what, text)) = self.input.take() {
            return self.typed(what, text, k);
        }
        let k = crate::keys::ascii_form(k);
        let plain = !k.ctrl && !k.alt;
        // [4]'s cursor and marks first (`reader`): what it does not take
        // is the board's (the chat's s or i types its line).
        let typing_key = self.page == CHAT_PAGE && matches!(k.code, KeyCode::Char('s' | 'i'));
        if self.focus == Panel::Main
            && plain
            && !typing_key
            && let Some(a) = self.reader_key(k)
        {
            return a;
        }
        // Everywhere.
        match k.code {
            KeyCode::Char('q') if plain => return Action::Quit,
            KeyCode::Char('c') if k.ctrl => return Action::Quit,
            KeyCode::Escape => return Action::Quit,
            KeyCode::Tab => {
                self.cycle(k.shift);
                return Action::Redraw;
            }
            KeyCode::Char(c @ ('<' | '>')) if !k.ctrl && !k.alt => {
                self.turn_page(c == '<');
                return Action::Redraw;
            }
            // The paired machines: connect, disconnect, forget.
            KeyCode::Char('L') if !k.ctrl && !k.alt => {
                self.dialog = Some(Dialog::Machines { pick: 0 });
                return Action::Redraw;
            }
            KeyCode::Char(c @ ('0' | '1' | '2' | '3' | '4')) if plain => {
                self.focus_on(match (c, self.page) {
                    ('0', CHAT_PAGE) => Panel::GroupFiles,
                    ('0', _) => Panel::Files,
                    ('1', SHARES_PAGE) => Panel::Shares,
                    ('2' | '3', SHARES_PAGE) => Panel::Activity,
                    ('1', CHAT_PAGE) => Panel::Channels,
                    ('2' | '3', CHAT_PAGE) => Panel::Members,
                    ('1', _) => Panel::Panes,
                    ('2', _) => Panel::Inbox,
                    ('3', _) => Panel::Tasks,
                    _ => Panel::Main,
                });
                if c == '0' {
                    self.refresh_files();
                }
                return Action::Redraw;
            }
            // In [0], h and l walk the directories (`files_key`).
            KeyCode::Char('l') | KeyCode::Right if plain && self.focus != Panel::Files => {
                self.focus_on(Panel::Main);
                return Action::Redraw;
            }
            KeyCode::Char('h') | KeyCode::Left if plain && self.focus != Panel::Files => {
                self.focus_on(self.left);
                return Action::Redraw;
            }
            KeyCode::Char('[') if plain => {
                self.switch_tab(-1);
                return Action::Redraw;
            }
            KeyCode::Char(']') if plain => {
                self.switch_tab(1);
                return Action::Redraw;
            }
            // Straight to the chosen pane's agent, step by step.
            KeyCode::Char('T') if !k.ctrl && !k.alt => {
                let at = TABS.iter().position(|t| *t == self.tab).unwrap_or(0) as isize;
                let to = TABS.iter().position(|t| *t == Tab::Trace).unwrap_or(0) as isize;
                self.switch_tab(to - at);
                return Action::Redraw;
            }
            KeyCode::Char('?') if plain => {
                self.dialog = Some(Dialog::Help);
                return Action::Redraw;
            }
            KeyCode::Char('/') if plain => {
                // The chat page filters the channels (by a name or a tag).
                let now = if self.page == CHAT_PAGE { self.chat.filter.clone() } else { self.filter.clone() };
                self.input = Some((Input::Filter, now));
                return Action::Redraw;
            }
            // Paging as in vi and less: C-b / C-f a page, C-u / C-d half
            // (in the prefix-v popup, C-b is the prefix: C-b C-b sends it).
            KeyCode::PPage => {
                self.scroll_by(self.page());
                return Action::Redraw;
            }
            KeyCode::Char('b') if k.ctrl && !k.alt => {
                self.scroll_by(self.page());
                return Action::Redraw;
            }
            KeyCode::NPage => {
                self.scroll_by(-self.page());
                return Action::Redraw;
            }
            KeyCode::Char('f') if k.ctrl && !k.alt => {
                self.scroll_by(-self.page());
                return Action::Redraw;
            }
            KeyCode::Char('u') if k.ctrl && !k.alt => {
                self.scroll_by((self.page() / 2).max(1));
                return Action::Redraw;
            }
            KeyCode::Char('d') if k.ctrl && !k.alt => {
                self.scroll_by(-(self.page() / 2).max(1));
                return Action::Redraw;
            }
            _ => {}
        }
        if !plain {
            return Action::Redraw;
        }
        match self.focus {
            Panel::Files => self.files_key(k.code),
            Panel::Panes => self.pane_key(k.code),
            Panel::Inbox => self.inbox_key(k.code),
            Panel::Tasks => self.task_key(k.code),
            Panel::Main => self.main_key(k.code),
            Panel::Shares => self.share_key(k.code),
            Panel::Activity => self.activity_key(k.code),
            Panel::Channels => self.channel_key(k.code),
            Panel::Members => self.member_key(k.code),
            Panel::GroupFiles => self.group_file_key(k.code),
        }
    }

    /// `[0]`: j/k move, h up a directory, l into one (on a file: its
    /// preview, to scroll), `.` hidden entries, `-` back to the pane's
    /// directory.
    fn files_key(&mut self, code: KeyCode) -> Action {
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.files.step(1),
            KeyCode::Up | KeyCode::Char('k') => self.files.step(-1),
            KeyCode::Home | KeyCode::Char('g') => self.files.step(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => self.files.step(isize::MAX / 2),
            KeyCode::Char('h') | KeyCode::Left | KeyCode::BSpace => self.files.up(),
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => {
                if !self.files.enter() && self.files.picked().is_some() {
                    self.focus_on(Panel::Main);
                }
            }
            KeyCode::Char('.') => self.files.toggle_hidden(),
            KeyCode::Char('-') => self.files.back(),
            // Share what is under the cursor: for how long first.
            KeyCode::Char('S') if self.files.remote.is_some() => {
                self.note = Some("a file of another machine is shared there (keepane share on it)".into());
            }
            KeyCode::Char('S') => match self.files.picked() {
                Some(p) => {
                    self.dialog =
                        Some(Dialog::ShareFor { path: p.to_string_lossy().into_owned(), pick: 1, once: false })
                }
                None => self.note = Some("nothing here to share".into()),
            },
            _ => {}
        }
        Action::Redraw
    }

    fn pane_key(&mut self, code: KeyCode) -> Action {
        let Some(row) = self.chosen_row().cloned() else { return Action::Redraw };
        // Another machine's pane by its address there: what its messages
        // go to, and what that machine calls it.
        let id = row.target();
        let who = if row.name.is_empty() { id.clone() } else { format!("{id} ({})", row.name) };
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.step_pane(1),
            KeyCode::Up | KeyCode::Char('k') => self.step_pane(-1),
            // The first pane, the last (as vi, and Home / End).
            KeyCode::Home | KeyCode::Char('g') => self.step_pane(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => self.step_pane(isize::MAX / 2),
            KeyCode::Enter => {
                self.tab = Tab::Screen;
                self.scroll = 0;
                self.focus_on(Panel::Main);
            }
            KeyCode::Char('s') => self.input = Some((Input::Send { to: id }, String::new())),
            KeyCode::Char('r') => self.input = Some((Input::Rename { to: id }, row.name.clone())),
            KeyCode::Char('m') => {
                let pick = MODES.iter().position(|m| *m == row.mode).unwrap_or(0);
                self.dialog = Some(Dialog::Mode { to: id, pick });
            }
            KeyCode::Char('R') => return Action::Run(owned(&["pane-ready", "-t", &id])),
            KeyCode::Char('o') => return Action::Go(owned(&["focus-pane", &row.id])),
            KeyCode::Char('x') => {
                return self.act(
                    format!("close {who}? (prefix u within 10s brings it back)"),
                    owned(&["kill-pane", "-t", &id]),
                );
            }
            _ => {}
        }
        Action::Redraw
    }

    fn inbox_key(&mut self, code: KeyCode) -> Action {
        let last = self.inbox.len().saturating_sub(1);
        let picked = self.picked_message().cloned();
        match (code, picked) {
            (KeyCode::Down | KeyCode::Char('j'), _) => self.inbox_pick = (self.inbox_pick + 1).min(last),
            (KeyCode::Up | KeyCode::Char('k'), _) => self.inbox_pick = self.inbox_pick.saturating_sub(1),
            (KeyCode::Home | KeyCode::Char('g'), _) => self.inbox_pick = 0,
            (KeyCode::End | KeyCode::Char('G'), _) => self.inbox_pick = last,
            (KeyCode::Char('u'), _) => return Action::Run(Board::about(&self.inbox_at, "drop-message", &["-u"])),
            (KeyCode::Enter, Some(m)) => {
                self.detail = Some(Detail::Message(m.id));
                self.tab = Tab::Detail;
                self.scroll = 0;
                self.focus_on(Panel::Main);
            }
            (KeyCode::Char('d'), Some(m)) => {
                let question = format!("delete #{} from {} (\"{}\")? (u brings it back)", m.id, m.from, m.text);
                return self.act(question, Board::about(&self.inbox_at, "drop-message", &[&m.id]));
            }
            // The pick goes with the message it moves.
            (KeyCode::Char('K'), Some(m)) => {
                self.inbox_pick = self.inbox_pick.saturating_sub(1);
                return Action::Run(Board::about(&self.inbox_at, "move-message", &[&m.id, "up"]));
            }
            (KeyCode::Char('J'), Some(m)) => {
                self.inbox_pick = (self.inbox_pick + 1).min(last);
                return Action::Run(Board::about(&self.inbox_at, "move-message", &[&m.id, "down"]));
            }
            (KeyCode::Char('t'), Some(m)) => {
                self.inbox_pick = 0;
                return Action::Run(Board::about(&self.inbox_at, "move-message", &[&m.id, "top"]));
            }
            (KeyCode::Char('d' | 'K' | 'J' | 't') | KeyCode::Enter, None) => {
                self.note = Some("no queued message".into());
            }
            _ => {}
        }
        Action::Redraw
    }

    fn task_key(&mut self, code: KeyCode) -> Action {
        let last = self.tasks.len().saturating_sub(1);
        match code {
            KeyCode::Down | KeyCode::Char('j') => self.task_pick = (self.task_pick + 1).min(last),
            KeyCode::Up | KeyCode::Char('k') => self.task_pick = self.task_pick.saturating_sub(1),
            KeyCode::Home | KeyCode::Char('g') => self.task_pick = 0,
            KeyCode::End | KeyCode::Char('G') => self.task_pick = last,
            KeyCode::Enter => {
                let id = self.tasks.get(self.task_pick).map(|t| t.id.clone()).filter(|id| !id.is_empty());
                match id {
                    Some(id) => {
                        self.detail = Some(Detail::Task(id));
                        self.tab = Tab::Detail;
                        self.scroll = 0;
                        self.focus_on(Panel::Main);
                    }
                    None => self.note = Some("no task".into()),
                }
            }
            _ => {}
        }
        Action::Redraw
    }

    fn main_key(&mut self, code: KeyCode) -> Action {
        // The chat's [4]: s (or i) types into the line at its bottom.
        if self.page == CHAT_PAGE && matches!(code, KeyCode::Char('s' | 'i')) {
            return self.channel_key(KeyCode::Char('s'));
        }
        match code {
            KeyCode::Up | KeyCode::Char('k') => self.scroll_by(1),
            KeyCode::Down | KeyCode::Char('j') => self.scroll_by(-1),
            KeyCode::Home | KeyCode::Char('g') => self.scroll_by(isize::MAX / 2),
            KeyCode::End | KeyCode::Char('G') => self.scroll_by(-(isize::MAX / 2)),
            KeyCode::Enter => self.focus_on(self.left),
            KeyCode::Char('e') if self.tab == Tab::Trace => self.trace_all = !self.trace_all,
            _ => {}
        }
        Action::Redraw
    }

    fn typed(&mut self, what: Input, mut text: String, k: Key) -> Action {
        // A `@` being typed in the chat: ↑/↓ pick a member, Tab or Enter
        // puts its handle in (Enter sends only when no list is open).
        if matches!(what, Input::ChatSay { .. }) && !self.chat.naming_list(&text).is_empty() {
            let n = self.chat.naming_list(&text).len();
            match k.code {
                KeyCode::Up => {
                    self.chat.at_pick = self.chat.at_pick.min(n - 1).saturating_sub(1);
                    self.input = Some((what, text));
                    return Action::Redraw;
                }
                KeyCode::Down => {
                    self.chat.at_pick = (self.chat.at_pick + 1).min(n - 1);
                    self.input = Some((what, text));
                    return Action::Redraw;
                }
                KeyCode::Tab | KeyCode::Enter => {
                    let done = self.chat.complete_naming(&text).unwrap_or(text);
                    self.chat.at_pick = 0;
                    self.input = Some((what, done));
                    return Action::Redraw;
                }
                _ => {}
            }
        }
        if matches!(k.code, KeyCode::Char(_) | KeyCode::BSpace) {
            self.chat.at_pick = 0;
        }
        match k.code {
            KeyCode::Escape => {
                if what == Input::Filter {
                    if self.page == CHAT_PAGE {
                        self.chat.filter.clear();
                    } else {
                        self.filter.clear();
                    }
                }
                return Action::Redraw;
            }
            KeyCode::Enter => {
                return match what {
                    Input::Filter => Action::Redraw,
                    // A topic may be cleared; nothing else is sent empty.
                    Input::ChatTopic { .. } => Board::chat_typed(&what, &text).map_or(Action::Redraw, Action::Run),
                    _ if text.trim().is_empty() => Action::Redraw,
                    Input::Send { to } => Action::Run(owned(&["send-message", "-t", &to, "--", &text])),
                    Input::Rename { to } => Action::Run(owned(&["rename-pane", "-t", &to, "--", text.trim()])),
                    _ => Board::chat_typed(&what, &text).map_or(Action::Redraw, Action::Run),
                };
            }
            KeyCode::BSpace => {
                text.pop();
            }
            KeyCode::Char(c) if !k.ctrl && !k.alt => text.push(c),
            _ => {}
        }
        if what == Input::Filter {
            if self.page == CHAT_PAGE {
                self.chat.filter = text.clone();
                self.chat.pick_at(0);
            } else {
                self.filter = text.clone();
                self.chosen = self.chosen_id();
            }
        }
        self.input = Some((what, text));
        Action::Redraw
    }

    fn answer(&mut self, d: Dialog, k: Key) -> Action {
        match d {
            Dialog::Help => Action::Redraw,
            Dialog::Confirm { argv, .. } => {
                if k.code == KeyCode::Char('y') && !k.ctrl && !k.alt {
                    // Shared from [0]: the shares' page, where it is listed.
                    let shared = argv.first().is_some_and(|c| c == "share")
                        && !matches!(argv.get(1).map(String::as_str), Some("stop" | "again" | "extend" | "-l"));
                    if shared && self.page == 1 {
                        self.page = SHARES_PAGE;
                        self.scroll = 0;
                        self.chat.divider = None;
                        self.focus_on(Panel::Shares);
                    }
                    Action::Run(argv)
                } else {
                    self.note = Some("left as it was".into());
                    Action::Redraw
                }
            }
            Dialog::ShareFor { path, pick, once } => match k.code {
                KeyCode::Down | KeyCode::Char('j') => {
                    self.dialog = Some(Dialog::ShareFor { path, pick: (pick + 1).min(shares::FOR.len() - 1), once });
                    Action::Redraw
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.dialog = Some(Dialog::ShareFor { path, pick: pick.saturating_sub(1), once });
                    Action::Redraw
                }
                KeyCode::Char('o') => {
                    self.dialog = Some(Dialog::ShareFor { path, pick, once: !once });
                    Action::Redraw
                }
                KeyCode::Enter => {
                    let (said, value) = shares::FOR[pick];
                    let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_string();
                    let mut argv = owned(&["share", &path, "--for", value]);
                    if once {
                        argv.push("--once".into());
                    }
                    let once = if once { ", once" } else { "" };
                    self.act(format!("share {name} for {said}{once}? Anyone with the link can download it."), argv)
                }
                _ => {
                    self.note = Some("not shared".into());
                    Action::Redraw
                }
            },
            Dialog::Extend { id, pick } => match k.code {
                KeyCode::Down | KeyCode::Char('j') => {
                    self.dialog = Some(Dialog::Extend { id, pick: (pick + 1).min(shares::FOR.len() - 1) });
                    Action::Redraw
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.dialog = Some(Dialog::Extend { id, pick: pick.saturating_sub(1) });
                    Action::Redraw
                }
                KeyCode::Enter => {
                    Action::Run(owned(&["share", "extend", &id.to_string(), "--for", shares::FOR[pick].1]))
                }
                _ => Action::Redraw,
            },
            Dialog::Machines { pick } => {
                let Some(m) = self.machines.get(pick).cloned() else {
                    // None paired (or not read yet): any key closes it.
                    return Action::Redraw;
                };
                match k.code {
                    KeyCode::Down | KeyCode::Right | KeyCode::Char('j' | 'l') => {
                        self.dialog = Some(Dialog::Machines { pick: (pick + 1).min(self.machines.len() - 1) });
                        Action::Redraw
                    }
                    KeyCode::Up | KeyCode::Left | KeyCode::Char('k' | 'h') => {
                        self.dialog = Some(Dialog::Machines { pick: pick.saturating_sub(1) });
                        Action::Redraw
                    }
                    KeyCode::Char('c') if m.connected => {
                        self.note = Some(format!("{} is connected already", m.said()));
                        Action::Redraw
                    }
                    KeyCode::Char('c') => Action::Run(owned(&["link-connect", &m.addr])),
                    KeyCode::Char('x') if !m.connected => {
                        self.note = Some(format!("{} is disconnected already", m.said()));
                        Action::Redraw
                    }
                    KeyCode::Char('x') => Action::Run(owned(&["link-disconnect", &m.addr])),
                    KeyCode::Char('R') if m.has_nothing() => {
                        self.note = Some(format!("{} has nothing here already", m.said()));
                        Action::Redraw
                    }
                    KeyCode::Char('R') => self.act(
                        format!("take back all {} has here? Still paired.", m.said()),
                        owned(&["link-allow", &m.addr, "--none"]),
                    ),
                    KeyCode::Char('D') | KeyCode::DC => self.act(
                        format!("forget {}? Pairing again takes `keepane link add`.", m.said()),
                        owned(&["link-remove", &m.addr]),
                    ),
                    _ => Action::Redraw,
                }
            }
            Dialog::Mode { to, pick } => match k.code {
                KeyCode::Down | KeyCode::Char('j') => {
                    self.dialog = Some(Dialog::Mode { to, pick: (pick + 1).min(MODES.len() - 1) });
                    Action::Redraw
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.dialog = Some(Dialog::Mode { to, pick: pick.saturating_sub(1) });
                    Action::Redraw
                }
                KeyCode::Enter => self.act(
                    format!("switch {to} to shell? What it is sent will be run as commands."),
                    owned(&["set-work-mode", "-t", &to, MODES[pick]]),
                ),
                _ => Action::Redraw,
            },
        }
    }

    /// A mouse event: a click focuses a panel and picks the row under it,
    /// the wheel scrolls the panel under the pointer.
    pub fn mouse(&mut self, m: &MouseRecord) -> Action {
        let a = self.mouse_inner(m);
        self.follow();
        a
    }

    fn mouse_inner(&mut self, m: &MouseRecord) -> Action {
        const MOVED: u32 = 0x1;
        const WHEELED: u32 = 0x4;
        let (x, y) = (m.x.max(0) as usize, m.y.max(0) as usize);
        let layout = self.layout();
        // The chat page's [0] is its group files, in the same place.
        let zero = if self.page == CHAT_PAGE { Panel::GroupFiles } else { Panel::Files };
        let at = [
            (zero, layout.files),
            (Panel::Panes, layout.panes),
            (Panel::Inbox, layout.inbox),
            (Panel::Tasks, layout.tasks),
            (Panel::Main, layout.main),
            (Panel::Shares, layout.shares),
            (Panel::Activity, layout.activity),
            (Panel::Channels, layout.channels),
            (Panel::Members, layout.members),
        ]
        .into_iter()
        .find_map(|(p, r)| r.filter(|r| r.holds(x, y)).map(|r| (p, r)));
        let Some((panel, rect)) = at else { return Action::Redraw };
        if m.flags & WHEELED != 0 {
            let up = (m.buttons >> 16) as i16 > 0;
            match panel {
                Panel::Files => self.files.step(if up { -1 } else { 1 }),
                Panel::Main => self.scroll_by(if up { 3 } else { -3 }),
                Panel::Panes => self.step_pane(if up { -1 } else { 1 }),
                Panel::Inbox => {
                    self.inbox_pick = if up {
                        self.inbox_pick.saturating_sub(1)
                    } else {
                        (self.inbox_pick + 1).min(self.inbox.len().saturating_sub(1))
                    }
                }
                Panel::Tasks => {
                    self.task_pick = if up {
                        self.task_pick.saturating_sub(1)
                    } else {
                        (self.task_pick + 1).min(self.tasks.len().saturating_sub(1))
                    }
                }
                Panel::Shares => {
                    self.share_key(if up { KeyCode::Up } else { KeyCode::Down });
                }
                Panel::Activity => {
                    self.activity_key(if up { KeyCode::Up } else { KeyCode::Down });
                }
                Panel::Channels => {
                    self.channel_key(if up { KeyCode::Up } else { KeyCode::Down });
                }
                Panel::Members => {
                    self.member_key(if up { KeyCode::Up } else { KeyCode::Down });
                }
                Panel::GroupFiles => {
                    self.group_file_key(if up { KeyCode::Up } else { KeyCode::Down });
                }
            }
            return Action::Redraw;
        }
        if m.flags & MOVED != 0 || m.buttons & 1 == 0 {
            return Action::Redraw;
        }
        self.focus_on(panel);
        let row = y.checked_sub(rect.y + 1).filter(|r| *r < rect.inner_h());
        let Some(row) = row else { return Action::Redraw };
        match panel {
            Panel::Files => {
                let room = rect.inner_h().saturating_sub(usize::from(self.files.more > 0));
                let start = window_start(self.files.pick, self.files.entries.len(), room);
                if start + row < self.files.entries.len().min(start + room) {
                    self.files.pick = start + row;
                }
            }
            Panel::Panes => {
                let (start, heading, table) = self.pane_table(rect.inner_h(), rect.inner_w());
                // The heading row is not a pane.
                let row = row.checked_sub(usize::from(heading.is_some()));
                if let Some((Some(id), _)) = row.and_then(|row| table.get(start + row)) {
                    let id = id.clone();
                    if Some(&id) != self.chosen.as_ref() {
                        self.chosen = Some(id);
                        self.scroll = 0;
                        self.inbox_pick = 0;
                    }
                }
            }
            Panel::Inbox => {
                let start = window_start(self.inbox_pick, self.inbox.len(), rect.inner_h());
                if start + row < self.inbox.len() {
                    self.inbox_pick = start + row;
                }
            }
            Panel::Tasks => {
                let start = window_start(self.task_pick, self.tasks.len(), rect.inner_h());
                if start + row < self.tasks.len() {
                    self.task_pick = start + row;
                }
            }
            Panel::Shares => {
                let n = self.shares_shown().len();
                let start = window_start(self.share_pick, n, rect.inner_h());
                if start + row < n {
                    self.share_pick = start + row;
                }
            }
            Panel::Channels => {
                let n = self.chat.shown().len();
                let per = chat::channel_rows(rect.inner_h());
                let start = window_start(self.chat.pick, n, (rect.inner_h() / per).max(1));
                if start + row / per < n {
                    self.chat.pick_at(start + row / per);
                }
            }
            Panel::GroupFiles => {
                let n = self.chat.files_shown().len();
                let start = window_start(self.chat.file_pick, n, rect.inner_h());
                if start + row < n && self.chat.file_pick != start + row {
                    self.chat.file_pick = start + row;
                    self.scroll = 0;
                }
            }
            Panel::Members => {
                let n = self.chat.members.len();
                let start = window_start(self.chat.member_pick, n, rect.inner_h());
                if start + row < n {
                    self.chat.member_pick = start + row;
                }
            }
            Panel::Main | Panel::Activity => {}
        }
        Action::Redraw
    }

    fn layout(&self) -> Layout {
        let (w, h) = (usize::from(self.cols), usize::from(self.height));
        let body = h.saturating_sub(1);
        if w < 12 || body < 6 {
            return Layout {
                machine: None,
                files: None,
                panes: None,
                inbox: None,
                tasks: None,
                main: None,
                shares: None,
                activity: None,
                channels: None,
                members: None,
            };
        }
        // The machine's column first, when there is room: the rest is laid
        // out beside it as it would be without.
        let mx = if w >= MACHINE_AT { MACHINE_W } else { 0 };
        // Files over the machine's rows: those as many as it has (each core
        // block row is one), up to half the height; Files the rest.
        let (files, machine) = if mx > 0 {
            let need = self.machine.lines(MACHINE_W - 2).len() + 2;
            let sys_h = need.clamp(3, (body / 2).max(3)).min(body.saturating_sub(3));
            let files_h = body - sys_h;
            (Some(Rect { x: 0, y: 0, w: mx, h: files_h }), Some(Rect { x: 0, y: files_h, w: mx, h: sys_h }))
        } else {
            (None, None)
        };
        let w = w - mx;
        let narrow = w < NARROW;
        let (left_w, main) = if narrow {
            (w, (self.focus == Panel::Main).then_some(Rect { x: mx, y: 0, w, h: body }))
        } else {
            // Half, up to 64: the pane list needs the room more than the
            // screen beside it, in a popup above all. The chat page's channels and
            // members are short lines: three tenths, the chat the rest.
            let lw =
                if self.page == CHAT_PAGE { (w * 3 / 10).clamp(32, 44) } else { (w / 2).clamp(30, 64) }.min(w - 20);
            (lw, Some(Rect { x: mx + lw, y: 0, w: w - lw, h: body }))
        };
        if narrow && self.focus == Panel::Main {
            return Layout {
                machine,
                files,
                panes: None,
                inbox: None,
                tasks: None,
                main,
                shares: None,
                activity: None,
                channels: None,
                members: None,
            };
        }
        // No machine's column to be over: [0] (Files, or the chat page's
        // group files) takes the left column while it is focused.
        if files.is_none() && matches!(self.focus, Panel::Files | Panel::GroupFiles) {
            let files = Some(Rect { x: mx, y: 0, w: left_w, h: body });
            return Layout {
                machine,
                files,
                panes: None,
                inbox: None,
                tasks: None,
                main,
                shares: None,
                activity: None,
                channels: None,
                members: None,
            };
        }
        // Inbox and tasks a quarter each (3 rows at least), the panes the rest.
        let small = (body / 4).max(3);
        let panes_h = body.saturating_sub(2 * small).max(3);
        let inbox_h = small.min(body.saturating_sub(panes_h));
        let tasks_h = body.saturating_sub(panes_h + inbox_h);
        let rect = |y, h| (h >= 3).then_some(Rect { x: mx, y, w: left_w, h });
        // The chat page: the channels half, the picked one's members the rest.
        if self.page == CHAT_PAGE {
            let channels_h = (body / 2).max(3).min(body);
            return Layout {
                machine,
                files,
                panes: None,
                inbox: None,
                tasks: None,
                main,
                shares: None,
                activity: None,
                channels: rect(0, channels_h),
                members: rect(channels_h, body - channels_h),
            };
        }
        // Page 2: the shares two thirds, what happened to them the rest.
        if self.page == SHARES_PAGE {
            let shares_h = (body * 2 / 3).max(3).min(body);
            return Layout {
                machine,
                files,
                panes: None,
                inbox: None,
                tasks: None,
                main,
                shares: rect(0, shares_h),
                activity: rect(shares_h, body - shares_h),
                channels: None,
                members: None,
            };
        }
        Layout {
            machine,
            files,
            panes: rect(0, panes_h),
            inbox: rect(panes_h, inbox_h),
            tasks: rect(panes_h + inbox_h, tasks_h),
            main,
            shares: None,
            activity: None,
            channels: None,
            members: None,
        }
    }

    /// The pane table in `width` columns: what each column is (a row that
    /// stays on top), the machine headings (panes of more than one machine
    /// only), the session headings and panes, each line with its
    /// pane, and the first line shown in the `rows` below the heading so
    /// the chosen pane is in view.
    ///
    /// Each column is as wide as what is in it. A column every row shows
    /// only its blank in (no pane named, every pane `normal` and running, no
    /// message waiting) is left out; when the rest do not fit, the ones
    /// least needed go first (quiet, mode, inbox, name, state), so what each
    /// pane runs, an agent's cost and context, keeps 16 columns.
    fn pane_table(&self, rows: usize, width: usize) -> (usize, Option<String>, Rows) {
        const RUNNING: usize = 16;
        let chosen = self.chosen_id();
        let shown = self.shown();
        let quiet_of = |r: &PaneRow| {
            if r.activity > 0 { crate::format::human_duration(self.now - r.activity) } else { String::new() }
        };
        let inbox_of = |r: &PaneRow| if r.inbox > 0 { paint("1;34", &r.inbox.to_string()) } else { String::new() };
        let col = |head, cells, right, keep| Column { head, cells, right, keep, least: 0, cut: None };
        let mut cols = vec![col(
            "pane",
            shown.iter().map(|r| format!("{} {}", r.place_said(), paint("2", r.id_said()))).collect(),
            false,
            u8::MAX,
        )];
        if shown.iter().any(|r| !r.name.is_empty()) {
            // One long name cuts the column, not every pane's name out.
            let names = col("name", shown.iter().map(|r| paint("1", &r.name)).collect(), false, 3);
            cols.push(Column { least: 8, ..names });
        }
        if shown.iter().any(|r| r.mode != "normal" || r.dead) {
            cols.push(col("mode", shown.iter().map(|r| r.mode_styled()).collect(), false, 1));
            cols.push(col("state", shown.iter().map(|r| r.state_styled()).collect(), false, 4));
        }
        if shown.iter().any(|r| r.inbox > 0) {
            cols.push(col("inbox", shown.iter().map(|r| inbox_of(r)).collect(), true, 2));
        }
        cols.push(col("quiet", shown.iter().map(|r| quiet_of(r)).collect(), true, 0));
        // The row's marker, then each column and a space; two before what
        // runs, which keeps what its widest needs, up to 16 columns.
        let what_of = |r: &PaneRow| r.agent.as_ref().map(AgentRow::short).unwrap_or_else(|| r.command.clone());
        let running = shown.iter().map(|r| width_of(&what_of(r))).max().unwrap_or(0).clamp(7, RUNNING);
        let used = |cols: &[Column]| 1 + cols.iter().map(|c| c.width() + 1).sum::<usize>() + 1;
        while used(&cols) + running > width {
            let Some(i) =
                cols.iter().enumerate().filter(|(_, c)| c.keep != u8::MAX).min_by_key(|(_, c)| c.keep).map(|(i, _)| i)
            else {
                break;
            };
            let over = used(&cols) + running - width;
            let c = &mut cols[i];
            if c.width() > c.least && c.least > 0 {
                c.cut = Some(c.width().saturating_sub(over).max(c.least));
            } else {
                cols.remove(i);
            }
        }
        // What each column is, over it, dim; a blank cell is nothing there,
        // not a sign standing for nothing.
        let heading = (!shown.is_empty()).then(|| {
            let mut head: String = cols.iter().map(|c| c.cell(c.head) + " ").collect();
            head.push_str(" running");
            paint("2", &head)
        });
        let mut table: Rows = Vec::new();
        // Panes of more than one machine: each machine's heading, its
        // sessions under it (their `@host:port` said by the heading).
        let grouped = shown.iter().any(|r| r.machine != shown[0].machine);
        let mut machine = None;
        let mut session = None;
        for (i, r) in shown.iter().enumerate() {
            if grouped && machine != Some(&r.machine) {
                machine = Some(&r.machine);
                session = None;
                table.push((None, self.machine_heading(r)));
            }
            if session != Some(&r.session) {
                session = Some(&r.session);
                let line = if grouped {
                    let name = r.session.strip_suffix(&format!("@{}", r.machine)).filter(|_| !r.machine.is_empty());
                    format!("  {}", paint("1;34", name.unwrap_or(&r.session)))
                } else {
                    paint("1;34", &r.session)
                };
                table.push((None, line));
            }
            let mut line: String = cols.iter().map(|c| c.cell(&c.cells[i]) + " ").collect();
            line.push_str(&format!(" {}", what_of(r)));
            table.push((Some(r.id.clone()), line));
        }
        let at = table.iter().position(|(id, _)| id.is_some() && *id == chosen).unwrap_or(0);
        let room = rows.saturating_sub(usize::from(heading.is_some()));
        (window_start(at, table.len(), room), heading, table)
    }

    /// A machine's heading in the pane table: its name, then its address;
    /// this machine's says so. A machine that has not said its name yet is
    /// its address.
    fn machine_heading(&self, r: &PaneRow) -> String {
        let (name, at) = if r.machine.is_empty() {
            let at =
                self.address.as_ref().map_or_else(|| "this machine".to_string(), |a| format!("{a} · this machine"));
            (r.host.as_str(), at)
        } else {
            (r.host.as_str(), r.machine.clone())
        };
        // (A long name is cut, so that its address stays in the heading.)
        if name.is_empty() {
            paint("1;35", &at)
        } else {
            format!("{} {}", paint("1;35", &name_said(name)), paint("2", &at))
        }
    }

    fn panes_box(&self, r: Rect) -> Vec<String> {
        let shown = self.shown();
        let busy = shown.iter().filter(|r| r.mode != "normal" && !r.idle && !r.dead).count();
        let queued: usize = shown.iter().map(|r| r.inbox).sum();
        let filtered = if self.filter.is_empty() { String::new() } else { format!(" · /{}", self.filter) };
        let web = self.web.map(|n| format!(" · web {n} connected")).unwrap_or_default();
        let costs: Vec<f64> = shown.iter().filter_map(|r| r.agent.as_ref()?.dollars()).collect();
        let spent = if costs.is_empty() {
            String::new()
        } else {
            format!(" · {}", crate::format::human_dollars(costs.iter().sum()))
        };
        let title = format!("[1] Panes  {}{spent} · {busy} busy · {queued} queued{web}{filtered}", shown.len());
        let (start, heading, table) = self.pane_table(r.inner_h(), r.inner_w());
        let chosen = self.chosen_id();
        let focused = self.focus == Panel::Panes;
        let mut lines: Vec<String> = heading.iter().map(|h| row_line(h, false, focused, r.inner_w())).collect();
        let room = r.inner_h().saturating_sub(lines.len());
        lines.extend(
            table
                .iter()
                .skip(start)
                .take(room)
                .map(|(id, line)| row_line(line, id.is_some() && *id == chosen, focused, r.inner_w())),
        );
        boxed(&title, "", lines, r, focused)
    }

    fn files_box(&self, r: Rect) -> Vec<String> {
        let focused = self.focus == Panel::Files;
        // The end of the path, which says where it is: its start goes first.
        // (Whether hidden entries show is on the keys' line: a 30 columns
        // title has no room for it beside the path.)
        let room = r.w.saturating_sub(5 + "[0] Files ".len());
        let title = format!("[0] Files {}", tail(&self.files.where_(), room));
        // The entry under the cursor while the main panel shows it: a
        // directory then is an open folder.
        let open = self.files.picked().is_some_and(|p| self.shown_file() == Some(p.as_path()));
        // A column for the row's marker (`row_line`).
        let lines = self
            .files
            .rows(r.inner_h(), r.inner_w().saturating_sub(1), open)
            .into_iter()
            .map(|(picked, l)| row_line(&l, picked, focused, r.inner_w()))
            .collect();
        boxed(&title, "", lines, r, focused)
    }

    /// Page 2's [1]: the shares, how each stands, how long each has left,
    /// how often each went.
    fn shares_box(&self, r: Rect) -> Vec<String> {
        let focused = self.focus == Panel::Shares;
        let shown = self.shares_shown();
        let running = self.shares.iter().filter(|s| s.running()).count();
        let ended = self.shares.len() - running;
        let title = if self.shares_ended {
            format!("[1] Shares  {running} active · {ended} ended")
        } else {
            format!("[1] Shares  {running} active · ended hidden")
        };
        let now_ms = self.now * 1000;
        let start = window_start(self.share_pick, shown.len(), r.inner_h());
        let mut lines: Vec<String> = shown
            .iter()
            .enumerate()
            .skip(start)
            .take(r.inner_h())
            .map(|(i, s)| {
                row_line(&s.line(now_ms, r.inner_w().saturating_sub(1)), i == self.share_pick, focused, r.inner_w())
            })
            .collect();
        if lines.is_empty() {
            lines.push(paint("2", "nothing shared: S in [0] shares a file or a folder"));
        }
        boxed(&title, "", lines, r, focused)
    }

    /// Page 2's [2]: what happened to the shares, the latest first.
    fn activity_box(&self, r: Rect) -> Vec<String> {
        let focused = self.focus == Panel::Activity;
        let mut lines: Vec<String> =
            shares::activity(&self.shares).into_iter().skip(self.activity_top).take(r.inner_h()).collect();
        if lines.is_empty() {
            lines.push(paint("2", "nothing yet"));
        }
        boxed("[2] Activity", "", lines, r, focused)
    }

    /// Page 2's [4]: the share picked, in full.
    fn share_box(&self, r: Rect) -> Vec<String> {
        let focused = self.focus == Panel::Main;
        let Some(s) = self.share_picked() else {
            let lines = vec![
                paint("2", "no share picked"),
                String::new(),
                paint("2", "S in [0] shares the file or folder there"),
            ];
            return boxed("[4] Share", "", lines, r, focused);
        };
        let title = format!("[4] share {} · {} ── {}", s.id, s.name, strip(&s.state_styled()));
        let (now, width) = (self.now * 1000, r.inner_w());
        // The tabs on a row of their own, as on page 1: the one shown bold green.
        let tab = |word: &str, on: bool| if on { paint("1;32", word) } else { paint("2", word) };
        let mut lines =
            vec![format!("{}  {}", tab("Preview", !self.share_details), tab("Details", self.share_details))];
        let room = r.inner_h().saturating_sub(1);
        // What scrolls (the file, or everything of the share), and what stays
        // at the bottom (under the file: how it stands and its link).
        let (body, foot) = if self.share_details {
            (s.detail(now, width), Vec::new())
        } else {
            let file = files::preview(
                std::path::Path::new(&s.path),
                width,
                false,
                self.files.icons,
                self.files.ut.as_ref(),
                Some(&self.files.pictures),
            );
            (file, s.summary(now, width))
        };
        let room = room.saturating_sub(foot.len());
        let shown = self.view_body(body, room, false, width);
        let gap = room - shown.len();
        lines.extend(shown);
        if !foot.is_empty() {
            lines.extend(std::iter::repeat_n(String::new(), gap));
            lines.extend(foot);
        }
        boxed(&title, "", lines, r, focused)
    }
    fn inbox_box(&self, r: Rect) -> Vec<String> {
        let who =
            self.chosen_row().map(|p| if p.name.is_empty() { p.id_said().to_string() } else { format!("%{}", p.name) });
        let title = format!("[2] Inbox {} · {}", who.unwrap_or_default(), self.inbox.len());
        let focused = self.focus == Panel::Inbox;
        let start = window_start(self.inbox_pick, self.inbox.len(), r.inner_h());
        let mut lines: Vec<String> = self
            .inbox
            .iter()
            .enumerate()
            .skip(start)
            .take(r.inner_h())
            .map(|(i, m)| {
                // From a pane: its part of the address (a name is short already).
                let from = m.from.split(' ').next().unwrap_or_default().rsplit('.').next().unwrap_or_default();
                let waiting = if waited_long(&m.waiting) { paint("33", &m.waiting) } else { m.waiting.clone() };
                let line = format!(
                    "{} {} {}{} {}{} {}",
                    paint("2", &format!("#{}", m.id)),
                    paint("2", "from"),
                    paint("36", from),
                    paint("2", " ·"),
                    waiting,
                    paint("2", " ·"),
                    m.text
                );
                row_line(&line, i == self.inbox_pick, focused, r.inner_w())
            })
            .collect();
        if let Some(why) = &self.inbox_why {
            lines = not_shown(why, r.inner_w());
        } else if lines.is_empty() {
            lines.push("\x1b[2mnothing queued\x1b[0m".into());
        }
        boxed(&title, "", lines, r, focused)
    }

    fn tasks_box(&self, r: Rect) -> Vec<String> {
        let focused = self.focus == Panel::Tasks;
        let start = window_start(self.task_pick, self.tasks.len(), r.inner_h());
        let mut lines: Vec<String> = self
            .tasks
            .iter()
            .enumerate()
            .skip(start)
            .take(r.inner_h())
            .map(|(i, t)| row_line(&t.line(), i == self.task_pick, focused, r.inner_w()))
            .collect();
        if let Some(why) = &self.tasks_why {
            lines = not_shown(why, r.inner_w());
        } else if lines.is_empty() {
            lines.push("\x1b[2mno tasks\x1b[0m".into());
        }
        // Another machine's pane chosen: its session's tasks there, said where.
        let whose = match self.chosen_row().filter(|p| !p.machine.is_empty()) {
            Some(p) if !p.host.is_empty() => format!(" · on {}", name_said(&p.host)),
            Some(p) => format!(" · on {}", p.machine),
            None => String::new(),
        };
        boxed(&format!("[3] Tasks{whose} · {}", self.tasks.len()), "", lines, r, focused)
    }

    fn main_box(&self, r: Rect) -> Vec<String> {
        let focused = self.focus == Panel::Main;
        // The tabs on a row of their own, the one shown bold green: each by
        // its full name, two spaces apart, else one, else the others by a
        // short name of their own; all of them always in sight.
        let row_of = |short: bool, gap: &str| {
            TABS.iter()
                .map(|t| match (*t == self.tab, short) {
                    (true, _) => paint("1;32", t.word()),
                    (false, true) => paint("2", t.short()),
                    (false, false) => paint("2", t.word()),
                })
                .collect::<Vec<_>>()
                .join(gap)
        };
        let tab_row = [row_of(false, "  "), row_of(false, " ")]
            .into_iter()
            .find(|row| width_of(row) <= r.inner_w())
            .unwrap_or_else(|| row_of(true, " "));
        let (title, mut head) = match self.chosen_row() {
            Some(p) => {
                let name = if p.name.is_empty() { String::new() } else { format!(" {}", p.name) };
                let up = if p.started > 0 { crate::format::human_duration(self.now - p.started) } else { "?".into() };
                let quiet =
                    if p.activity > 0 { crate::format::human_duration(self.now - p.activity) } else { "?".into() };
                let sep = paint("2", " · ");
                let exit =
                    if p.dead { format!("{sep}{}", paint("31", &format!("exited {}", p.exit))) } else { String::new() };
                let label = |w: &str| paint("2", w);
                let mut head = vec![
                    // Where it is as a person says it (session:window.pane),
                    // what runs, where; the full address last.
                    format!(
                        "{}  {}  {}  {}",
                        paint("1", &format!("{}:{}", p.session, p.place)),
                        p.command,
                        paint("36", &p.path),
                        paint("2", &p.address)
                    ),
                    format!(
                        "{} {}{sep}{} {up}{sep}{} {quiet}{sep}{}{exit}",
                        label("pid"),
                        p.pid,
                        label("up"),
                        label("quiet"),
                        p.size
                    ),
                ];
                head.extend(p.agent.as_ref().map(AgentRow::line));
                if !p.git.is_empty() {
                    head.push(format!("{} {}", label("git"), paint("35", &p.git)));
                }
                head.push(format!("{} {}", label("doing:"), p.doing()));
                // The mode and the state when they say something.
                let mut title = format!("[4] {}{name}", p.id);
                for word in [p.mode.as_str(), p.state()] {
                    if !matches!(word, "normal" | "-" | "") {
                        title.push_str(&format!(" · {word}"));
                    }
                }
                if p.background > 0 && !p.dead {
                    title.push_str(&format!(" · {} in the background", p.background));
                }
                (title, head)
            }
            None => ("[4] no panes".to_string(), Vec::new()),
        };
        if self.tab == Tab::Detail {
            // The view has its own heading.
            head = match &self.detail {
                Some(_) => Vec::new(),
                None => vec!["\x1b[2mPick a file ([0]), a message ([2]) or a task ([3]): it shows here\x1b[0m".into()],
            };
        }
        if self.tab == Tab::Trace {
            // The trace says whose it is on its first line: its rows for it.
            head = Vec::new();
        }
        if !(self.tab == Tab::Detail && self.detail.is_some()) && self.tab != Tab::Trace {
            head.push(format!("\x1b[2m{}\x1b[0m", "─".repeat(r.inner_w())));
        }
        head.insert(0, tab_row);
        let room = r.inner_h().saturating_sub(head.len());
        let body: Vec<String> = match (&self.dialog, self.tab) {
            (Some(Dialog::Help), _) => help_lines(),
            (_, Tab::Events) => self.main.iter().map(|l| event_line(l)).collect(),
            (_, Tab::Trace) => trace_view(&self.main.concat(), r.inner_w(), self.trace_all),
            // Read in full, laid out: a message's life, a task's steps.
            (_, Tab::Detail) => self.detail_view(r.inner_w()),
            _ => self.main.clone(),
        };
        // The keys from their top, unscrolled; the rest with [4]'s cursor.
        let shown: Vec<String> = if matches!(self.dialog, Some(Dialog::Help)) {
            self.scroll_most.set(body.len().saturating_sub(room));
            body.into_iter().take(room).collect()
        } else {
            self.view_body(body, room, self.tab.read_up(), r.inner_w())
        };
        let mut lines = head;
        lines.extend(shown.into_iter().map(|l| fit(&l, r.inner_w())));
        let title =
            if matches!(self.dialog, Some(Dialog::Help)) { "[?] Keys (any key closes)".to_string() } else { title };
        boxed(&title, "", lines, r, focused)
    }

    /// The bottom line: what is being typed, the question, a note, or the
    /// keys of the focused panel.
    fn foot(&self) -> String {
        // Typed in the chat's own line at the bottom of [4] (when it shows):
        // the keys only, not the text again.
        if let Some((Input::ChatSay { name, .. }, text)) = &self.input
            && self.page == CHAT_PAGE
            && self.layout().main.is_some_and(|r| r.inner_h() >= 4)
        {
            let pick = if self.chat.naming_list(text).is_empty() { "@ names a member" } else { "↑/↓ Tab pick" };
            return format!("\x1b[1msay in #{name}:\x1b[0m Enter sends · {pick} · Esc cancel");
        }
        if let Some((what, text)) = &self.input {
            let label = match what {
                Input::Filter if self.page == CHAT_PAGE => "filter channels (a name or a tag)".to_string(),
                Input::Filter => "filter panes".to_string(),
                Input::Send { to } => format!("message to {to}"),
                Input::Rename { to } => format!("name for {to}"),
                Input::ChatSay { name, .. } => format!("say in #{name}"),
                Input::ChatNew => "new channel (its name, then its topic)".to_string(),
                Input::ChatTopic { name, .. } => format!("topic of #{name}"),
                Input::ChatTag { name, .. } => format!("tags of #{name} (+a adds, -b takes off)"),
            };
            return format!("\x1b[1m{label}:\x1b[0m {text}\x1b[7m \x1b[0m   Enter ok · Esc cancel");
        }
        match &self.dialog {
            Some(Dialog::Confirm { question, .. }) => {
                return format!("\x1b[1;37;41m {question} \x1b[0m  y yes · any other key no");
            }
            Some(Dialog::Mode { to, pick }) => {
                let modes = MODES
                    .iter()
                    .enumerate()
                    .map(|(i, m)| if i == *pick { picked(&format!(" {m} ")) } else { format!(" {m} ") })
                    .collect::<String>();
                return format!("\x1b[1mwork mode for {to}:\x1b[0m{modes}  j/k · Enter · Esc");
            }
            Some(Dialog::ShareFor { path, pick, once }) => {
                let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
                let once = if *once { "\x1b[7m once \x1b[0m" } else { " once " };
                return format!(
                    "\x1b[1mshare {name} for:\x1b[0m{}  {once}  j/k · o once · Enter · Esc",
                    choices(*pick)
                );
            }
            Some(Dialog::Extend { id, pick }) => {
                return format!("\x1b[1mshare {id} goes on for:\x1b[0m{}  j/k · Enter · Esc", choices(*pick));
            }
            Some(Dialog::Machines { pick }) => {
                if self.machines.is_empty() {
                    return "\x1b[1mmachines:\x1b[0m none paired (`keepane link add <its web address>`)  any key"
                        .into();
                }
                let all = self
                    .machines
                    .iter()
                    .enumerate()
                    .map(|(i, m)| {
                        let state = if !m.connected {
                            "disconnected".to_string()
                        } else if m.sessions > 0 {
                            format!("{} sessions", m.sessions)
                        } else {
                            "connected".to_string()
                        };
                        let name = if m.name.is_empty() { m.addr.clone() } else { name_said(&m.name) };
                        // What it has here, whether connected or not (an
                        // older server does not say how much is shared).
                        let has = match (&m.has, m.full, m.shared) {
                            (Some(has), _, _) => format!(" · has {has}"),
                            (None, true, _) => " · has full".to_string(),
                            (None, false, Some(0)) => " · has nothing".to_string(),
                            (None, false, Some(n)) => format!(" · has {n} shared"),
                            (None, false, None) => String::new(),
                        };
                        let text = format!(" {name} · {state}{has} ");
                        if i == *pick { picked(&text) } else { text }
                    })
                    .collect::<String>();
                // The keys first: the machines, however many, are what the
                // screen's edge cuts.
                return format!(
                    "\x1b[1mmachines\x1b[0m  j/k · c connect · x disconnect · R revoke · D forget · Esc: {all}"
                );
            }
            _ => {}
        }
        if let Some(n) = &self.note {
            return format!("\x1b[1m {n}\x1b[0m");
        }
        let keys = match self.focus {
            Panel::Files if self.files.hidden => {
                "j/k move  h/l up/into  g/G first/last  . hide hidden  - pane's directory  S share"
            }
            Panel::Files => "j/k move  h/l up/into  g/G first/last  . show hidden  - pane's directory  S share",
            Panel::Shares => {
                "j/k pick  g/G first/last  Enter scroll it  [/] preview/details  x stop  X stop all  e extend  r again  y copy link  a ended"
            }
            Panel::Activity => "j/k scroll  g/G latest/oldest",
            Panel::Channels => "j/k pick  s say  n new  t topic  # tags  Enter its lines",
            Panel::Members => "j/k pick  s say to  o go there",
            Panel::GroupFiles => {
                "j/k pick (shown right)  g/G first/last  Enter scroll it  y copy path or link  d delete"
            }
            Panel::Panes => {
                "j/k pane  g/G first/last  Enter screen  s send  r rename  m mode  R ready  o go there  x close"
            }
            Panel::Inbox => {
                "j/k pick (shown right)  g/G first/last  Enter scroll it  d delete  K/J move  t to top  u undo delete"
            }
            Panel::Tasks => "j/k pick (shown right)  g/G first/last  Enter scroll it",
            Panel::Main if self.tab == Tab::Trace => {
                "j/k/h/l move  v/V mark  y copy  g/G top/bottom  e every turn  [/] tab  h back"
            }
            Panel::Main => "j/k/h/l move  v/V mark  y copy  g/G top/bottom  [/] tab  h back",
        };
        let all = if self.page == CHAT_PAGE {
            "Tab/0124 panel  / filter  ? keys  q quit"
        } else if self.page == SHARES_PAGE {
            "Tab/0124 panel  ? keys  q quit"
        } else {
            "Tab/01234 panel  T trace  L machines  / filter  ? keys  q quit"
        };
        // Which page of how many, by the key that turns it, the number bold.
        let page = format!("{} page {}/{PAGES}", paint("1;36", "</>"), paint("1", &self.page.to_string()));
        let bar = paint("2", "│");
        let full = format!(" {}  {bar}  {page}  {}", key_hints(keys), key_hints(all));
        let w = usize::from(self.cols);
        if width_of(&full) <= w {
            return full;
        }
        // Too narrow for it all: the page stays, at the right end.
        let tail = format!("  {bar}  {page}");
        let head = format!(" {}  {bar}  {}", key_hints(keys), key_hints(all));
        format!("{}{tail}", fit(&head, w.saturating_sub(width_of(&tail))))
    }

    /// Everything on screen, as the bytes that draw it: every row exactly
    /// the window's width, each put at its row (never a line feed, which on
    /// a window shorter than this board thinks would scroll it).
    pub fn frame(&self) -> String {
        self.frame_parts().0
    }

    /// The frame; the picked lines of its lists, where they are and their
    /// text (for the trail, `crate::trail`); and each row as drawn, the
    /// window's width.
    fn frame_parts(&self) -> (String, Vec<(crate::trail::Run, String)>, Vec<String>) {
        let (w, h) = (usize::from(self.cols), usize::from(self.height));
        let layout = self.layout();
        let body = h.saturating_sub(1);
        let mut rows: Vec<String> = vec![String::new(); body];
        let mut picks = Vec::new();
        let mut place = |r: Option<Rect>, lines: Vec<String>| {
            if let Some(r) = r {
                for (i, l) in lines.into_iter().enumerate().take(r.h) {
                    if let Some(row) = rows.get_mut(r.y + i) {
                        if let Some((x, text)) = picked_part(&l) {
                            let x = width_of(row) + x;
                            let cut = width_of(&text).min(w.saturating_sub(x));
                            if x < w && cut >= usize::from(crate::trail::SHORTEST) {
                                let run = crate::trail::Run { y: (r.y + i) as u16, x: x as u16, w: cut as u16 };
                                picks.push((run, text));
                            }
                        }
                        row.push_str(&l);
                    }
                }
            }
        };
        // The machine's column, then the left one, then the main panel: each
        // row is put together left to right.
        let (p, i, t, m) = (layout.panes, layout.inbox, layout.tasks, layout.main);
        let (mc, fr) = (layout.machine, layout.files);
        // The chat page's [0] is its group files.
        let zero = |r: Rect| if self.page == CHAT_PAGE { self.group_files_box(r) } else { self.files_box(r) };
        place(fr, fr.map(zero).unwrap_or_default());
        place(mc, mc.map(|r| boxed("System", "", self.machine.lines(r.inner_w()), r, false)).unwrap_or_default());
        place(p, p.map(|r| self.panes_box(r)).unwrap_or_default());
        place(i, i.map(|r| self.inbox_box(r)).unwrap_or_default());
        place(t, t.map(|r| self.tasks_box(r)).unwrap_or_default());
        place(layout.shares, layout.shares.map(|r| self.shares_box(r)).unwrap_or_default());
        place(layout.activity, layout.activity.map(|r| self.activity_box(r)).unwrap_or_default());
        place(layout.channels, layout.channels.map(|r| self.channels_box(r)).unwrap_or_default());
        place(layout.members, layout.members.map(|r| self.members_box(r)).unwrap_or_default());
        if self.page == CHAT_PAGE {
            // [0] has the group files: [4] the picked one; while a line is
            // typed (`s` in [4]), the chat, to see it.
            let typing = matches!(&self.input, Some((Input::ChatSay { .. }, _)));
            let file = self.left == Panel::GroupFiles && !typing;
            place(m, m.map(|r| if file { self.group_file_box(r) } else { self.chat_box(r) }).unwrap_or_default());
        } else if self.page == SHARES_PAGE {
            place(m, m.map(|r| self.share_box(r)).unwrap_or_default());
        } else {
            place(m, m.map(|r| self.main_box(r)).unwrap_or_default());
        }
        // The main panel shows a pane's screen, whose own reverse video is
        // not a pick.
        if let Some(m) = m {
            picks.retain(|(r, _)| !(m.y..m.y + m.h).contains(&usize::from(r.y)) || usize::from(r.x) < m.x);
        }
        let mut s = String::from("\x1b[?25l");
        let mut drawn = Vec::with_capacity(rows.len() + 1);
        for (y, row) in rows.iter().chain(std::iter::once(&self.foot())).enumerate() {
            let row = fit(row, w);
            s.push_str(&format!("\x1b[{};1H", y + 1));
            s.push_str(&row);
            drawn.push(row);
        }
        (s, picks, drawn)
    }

    /// After a frame: a trail starts when `moved` (keys were read) and a
    /// picked line of the last frame was left; `picks` and `rows` are
    /// the new frame's (`frame_parts`).
    fn trail_from(&mut self, moved: bool, picks: Vec<(crate::trail::Run, String)>, rows: Vec<String>, now: Instant) {
        if self.trail_ms == 0 {
            self.trail = None;
        } else if moved {
            let runs: Vec<crate::trail::Run> = picks.iter().map(|(r, _)| *r).collect();
            let at = |r: crate::trail::Run| {
                rows.get(usize::from(r.y))
                    .map(|row| cols_text(row, usize::from(r.x), usize::from(r.w)))
                    .unwrap_or_default()
            };
            let left = crate::trail::left_behind(&self.trail_last, &runs, at, |t: &String| t.clone());
            if let Some(f) = crate::trail::Fade::new(left, now) {
                self.trail = Some(f);
            }
        }
        self.trail_last = picks;
        self.trail_rows = rows;
    }

    /// The trail as it is at `now`: its rows of the last frame drawn again,
    /// then what is left of each line the pick left, in the highlight. When
    /// it is over, the rows alone (taking it off), and no trail after.
    fn trail_frame(&mut self, now: Instant) -> String {
        let Some(fade) = &self.trail else { return String::new() };
        let t = fade.at(now, self.trail_ms);
        let mut s = String::new();
        for (r, text) in &fade.runs {
            if let Some(row) = self.trail_rows.get(usize::from(r.y)) {
                s.push_str(&format!("\x1b[{};1H{row}", r.y + 1));
            }
            if let Some(t) = t {
                let (part, used) = clip(text, usize::from(crate::trail::kept(r.w, t)));
                if used > 0 {
                    s.push_str(&format!("\x1b[{};{}H{}", r.y + 1, r.x + 1, picked(&part)));
                }
            }
        }
        if t.is_none() {
            self.trail = None;
        }
        s
    }

    /// While a trail is drawn: how soon its next frame is due.
    fn trail_due(&self) -> Option<Duration> {
        self.trail.as_ref().map(|_| TRAIL_FRAME)
    }
}

/// How often a trail is drawn again: 60 a second, keepane's own rate.
const TRAIL_FRAME: Duration = Duration::from_millis(16);

/// Where in `line` (a panel's, with its styles) a picked line starts, in
/// columns, and its text: what `picked` drew.
fn picked_part(line: &str) -> Option<(usize, String)> {
    PICK.with(|p| {
        let p = p.borrow();
        let at = line.find(p.as_str())?;
        let after = &line[at + p.len()..];
        let text = &after[..after.find("\x1b[0m").unwrap_or(after.len())];
        Some((width_of(&line[..at]), strip(text)))
    })
}

/// The text of `row` (with its styles) in columns `x` to `x + w`.
fn cols_text(row: &str, x: usize, w: usize) -> String {
    let mut col = 0;
    let mut out = String::new();
    for c in strip(row).chars() {
        let cw = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if col >= x && col + cw <= x + w {
            out.push(c);
        }
        col += cw;
        if col >= x + w {
            break;
        }
    }
    out
}

impl Board {
    /// Where an address is, by the pane's name when it has one:
    /// `worker %4` (the name bold), else the address.
    fn who(&self, address: &str) -> String {
        if address == "user" {
            return "\x1b[36muser\x1b[0m".into();
        }
        match self.rows.iter().find(|r| r.address == address) {
            Some(r) if !r.name.is_empty() => format!("\x1b[1m{}\x1b[0m \x1b[2m{}\x1b[0m", r.name, r.id),
            Some(r) => format!("\x1b[1m{}\x1b[0m", r.id),
            None => address.to_string(),
        }
    }

    /// The Detail tab: the record (`-J`) laid out; anything else (an
    /// error) as it came.
    fn detail_view(&self, width: usize) -> Vec<String> {
        let raw = self.main.join("\n");
        let parsed = serde_json::from_str::<serde_json::Value>(&raw).ok();
        match (&self.detail, parsed) {
            (Some(Detail::Message(_)), Some(v)) if v.is_object() => message_view(&v, width, &|a| self.who(a)),
            (Some(Detail::Task(id)), Some(serde_json::Value::Array(steps))) => {
                let row = self.tasks.iter().find(|t| &t.id == id);
                task_view(&steps, row, width, &|a| self.who(a))
            }
            _ => self
                .main
                .iter()
                .flat_map(|l| envelope_fields(l).unwrap_or_else(|| vec![l.clone()]))
                .flat_map(|l| if width_of(&l) > width { wrap(&strip(&l), width) } else { vec![l] })
                .collect(),
        }
    }
}

/// A stage's or status's colour (an SGR number): done green, failed red,
/// on its way yellow, handed on cyan, waiting grey.
fn tone(word: &str) -> &'static str {
    match word {
        "done" => "32",
        "failed" | "rejected" | "dropped" | "abandoned" => "31",
        "running" | "delivered" | "read" => "33",
        "forwarded" => "36",
        _ => "90",
    }
}

/// The word on its colour: ` done ` black on green.
fn badge(word: &str) -> String {
    let bg = match tone(word) {
        "32" => "42",
        "31" => "41",
        "33" => "43",
        "36" => "46",
        _ => "100",
    };
    format!("\x1b[1;30;{bg}m {word} \x1b[0m")
}

/// A section's heading, ruled to the width: `Text ─────`.
fn section(title: &str, width: usize) -> String {
    format!("\x1b[1m{title}\x1b[0m \x1b[2m{}\x1b[0m", "─".repeat(width.saturating_sub(width_of(title) + 1)))
}

/// Text in a block: each line wrapped, set in by two columns.
fn block(text: &str, width: usize) -> Vec<String> {
    if text.is_empty() {
        return vec!["  \x1b[2m(nothing)\x1b[0m".into()];
    }
    text.lines().flat_map(|l| wrap(l, width.saturating_sub(2).max(1))).map(|l| format!("  {l}")).collect()
}

/// A message's life (`trace-message -J`): its number and stage, who sent
/// it where, when each step came, then what it said and what came of it.
fn message_view(v: &serde_json::Value, width: usize, who: &dyn Fn(&str) -> String) -> Vec<String> {
    let s = |k: &str| inert(v[k].as_str().unwrap_or_default());
    let stage = s("stage");
    let mut out = Vec::new();
    let re = v["re"].as_u64().map(|r| format!(" · answers #{r}")).unwrap_or_default();
    out.push(format!(
        "\x1b[1mMessage #{}\x1b[0m  {}  \x1b[2mtask #{} · hop {}{re}\x1b[0m",
        v["id"],
        badge(&stage),
        v["task"],
        v["hop"]
    ));
    let from = match v["name"].as_str() {
        Some(n) if s("from") != "user" => format!("{} \x1b[2m({n})\x1b[0m", who(&s("from"))),
        _ => who(&s("from")),
    };
    out.push(format!("\x1b[2mfrom\x1b[0m  {from}"));
    out.push(format!("\x1b[2mto  \x1b[0m  {}  \x1b[2mvia {}\x1b[0m", who(&s("to")), s("via")));
    out.push(String::new());
    // The steps it went through, the last in its colour.
    let mut steps: Vec<(String, String, String)> = vec![("sent".into(), s("sent"), String::new())];
    if let Some(d) = v["delivered"].as_str() {
        let how = if v["read"].as_bool() == Some(true) { "read" } else { "delivered" };
        steps.push((how.into(), d.into(), format!("queued {}", s("queued"))));
    }
    if let Some(e) = v["ended"].as_str() {
        let mut note = v["took"].as_str().map(|t| format!("took {t}")).unwrap_or_default();
        match v["ok"].as_bool() {
            Some(true) => note.push_str("  \x1b[32m✓ ok\x1b[0m"),
            Some(false) => note.push_str("  \x1b[31m✗ not ok\x1b[0m"),
            None => {}
        }
        steps.push((stage.clone(), e.into(), note));
    }
    let last = steps.len() - 1;
    for (i, (what, at, note)) in steps.iter().enumerate() {
        let dot = if i == last { format!("\x1b[{}m●\x1b[0m", tone(what)) } else { "\x1b[2m●\x1b[0m".into() };
        let word = if i == last { format!("\x1b[1m{what:<10}\x1b[0m") } else { format!("{what:<10}") };
        out.push(format!(" {dot} {word} {at}  \x1b[2m{note}\x1b[0m"));
    }
    if let Some(why) = v["why"].as_str() {
        out.push(format!("   \x1b[31mwhy\x1b[0m  {}", inert(why)));
    }
    out.push(String::new());
    out.push(section("Text", width));
    out.extend(block(&s("text"), width));
    if let Some(o) = v["output"].as_str() {
        out.push(String::new());
        let cut = if v["cut"].as_bool() == Some(true) { " (cut)" } else { "" };
        out.push(section(&format!("Output{cut}"), width));
        out.extend(block(&inert(o), width));
    }
    out
}

/// A task's steps (`show-task -J`), each message on a line of its own
/// with what came of it, joined down the left.
fn task_view(
    steps: &[serde_json::Value],
    row: Option<&TaskRow>,
    width: usize,
    who: &dyn Fn(&str) -> String,
) -> Vec<String> {
    let mut out = Vec::new();
    let task = steps.first().map(|v| v["task"].to_string()).unwrap_or_default();
    let (status, took) = row.map(|r| (r.status.clone(), r.took.clone())).unwrap_or_default();
    out.push(format!(
        "\x1b[1mTask #{task}\x1b[0m  {}  \x1b[2m{} step{} · {took}\x1b[0m",
        badge(if status.is_empty() { "?" } else { &status }),
        steps.len(),
        if steps.len() == 1 { "" } else { "s" }
    ));
    if let Some(title) = row.map(|r| r.title.as_str()).filter(|t| !t.is_empty()) {
        out.extend(wrap(title, width).into_iter().map(|l| format!("\x1b[1m{l}\x1b[0m")));
    }
    out.push(String::new());
    for (i, v) in steps.iter().enumerate() {
        let s = |k: &str| inert(v[k].as_str().unwrap_or_default());
        let stage = s("stage");
        let bar = if i + 1 < steps.len() { "\x1b[2m│\x1b[0m" } else { " " };
        out.push(format!(
            "\x1b[{}m●\x1b[0m {}  \x1b[1m#{}\x1b[0m  {} → {}  {}",
            tone(&stage),
            s("sent"),
            v["id"],
            who(&s("from")),
            who(&s("to")),
            badge(&stage)
        ));
        let mut facts: Vec<String> = Vec::new();
        if let Some(q) = v["queued"].as_str() {
            facts.push(format!("queued {q}"));
        }
        if let Some(t) = v["took"].as_str() {
            facts.push(format!("took {t}"));
        }
        match v["ok"].as_bool() {
            Some(true) => facts.push("\x1b[32m✓\x1b[0m\x1b[2m".into()),
            Some(false) => facts.push("\x1b[31m✗\x1b[0m\x1b[2m".into()),
            None => {}
        }
        facts.push(format!("via {}", s("via")));
        out.push(format!("{bar} \x1b[2m{}\x1b[0m", facts.join(" · ")));
        let room = width.saturating_sub(4).max(1);
        let text = s("text");
        for l in text.lines().take(3).flat_map(|l| wrap(l, room)).take(3) {
            out.push(format!("{bar}   {l}"));
        }
        if text.lines().count() > 3 {
            out.push(format!("{bar}   \x1b[2m…\x1b[0m"));
        }
        if let Some(o) = v["output"].as_str().map(inert).filter(|o| !o.trim().is_empty()) {
            let first = o.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
            out.push(format!("{bar}   \x1b[2m→ {}\x1b[0m", clip(first, room.saturating_sub(2)).0));
        }
        if let Some(why) = v["why"].as_str() {
            out.push(format!("{bar}   \x1b[31m{}\x1b[0m", inert(why)));
        }
        if i + 1 < steps.len() {
            out.push(bar.to_string());
        }
    }
    out
}

/// A message's header, in either of its forms (`[keepane id=3 from=… …]`,
/// or the JSON envelope), one field a line: the name, then the value. The
/// protocol's version (`keepane`) is left out; None for any other line.
fn envelope_fields(line: &str) -> Option<Vec<String>> {
    let line = line.trim();
    let pairs: Vec<(String, String)> =
        if let Some(inner) = line.strip_prefix("[keepane ").and_then(|l| l.strip_suffix(']')) {
            inner
                .split(' ')
                .map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
                .collect::<Option<_>>()?
        } else if line.starts_with('{') {
            let serde_json::Value::Object(map) = serde_json::from_str::<serde_json::Value>(line).ok()? else {
                return None;
            };
            map.into_iter()
                .filter(|(k, _)| k != "keepane")
                .map(|(k, v)| {
                    let value = match v {
                        serde_json::Value::String(s) => s,
                        other => other.to_string(),
                    };
                    (k, value)
                })
                .collect()
        } else {
            return None;
        };
    let width = pairs.iter().map(|(k, _)| k.len()).max().unwrap_or(0);
    Some(pairs.into_iter().map(|(k, v)| format!("\x1b[36m{k:<width$}\x1b[0m  {v}")).collect())
}

/// A plain line in rows of at most `width` columns.
/// What a panel says in place of what it cannot show: "not shown", and
/// why (another machine not reached, or refusing), over its lines.
fn not_shown(why: &str, width: usize) -> Vec<String> {
    wrap(&format!("not shown: {why}"), width.max(1)).into_iter().map(|l| paint("33", &l)).collect()
}

fn wrap(line: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![String::new()];
    }
    let mut rows = vec![String::new()];
    let mut used = 0;
    for c in line.chars() {
        let w = if c.is_control() { 1 } else { c.width().unwrap_or(0) };
        if used + w > width {
            rows.push(String::new());
            used = 0;
        }
        rows.last_mut().unwrap().push(c);
        used += w;
    }
    rows
}

fn owned(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|x| x.to_string()).collect()
}

/// The last `width` columns of `s`, a `…` first when that is not all of it.
fn tail(s: &str, width: usize) -> String {
    if width_of(s) <= width {
        return s.to_string();
    }
    let mut out: Vec<char> = Vec::new();
    let mut used = 1;
    for c in s.chars().rev() {
        let w = c.width().unwrap_or(0);
        if used + w > width {
            break;
        }
        out.push(c);
        used += w;
    }
    out.reverse();
    format!("…{}", out.into_iter().collect::<String>())
}

/// The first of `len` lines to show in `rows` so that line `at` is in view.
pub(crate) fn window_start(at: usize, len: usize, rows: usize) -> usize {
    if rows == 0 || len <= rows {
        return 0;
    }
    at.saturating_sub(rows - 1).min(len - rows)
}

/// The times a share is given for, as a menu line, `pick` highlighted.
fn choices(pick: usize) -> String {
    shares::FOR
        .iter()
        .enumerate()
        .map(|(i, (said, _))| if i == pick { picked(&format!(" {said} ")) } else { format!(" {said} ") })
        .collect()
}

/// A list line, marked when it is the one picked: highlighted
/// (`mode-style`) in the focused panel, bold with a marker otherwise.
fn row_line(line: &str, is_picked: bool, focused: bool, width: usize) -> String {
    let text = format!("{}{line}", if is_picked && !focused { ">" } else { " " });
    if is_picked && focused {
        // The highlight through the whole row; a reset inside the line
        // would end it, so the line's own styles go.
        picked(&fit(&strip(&text), width))
    } else if is_picked {
        format!("\x1b[1m{}\x1b[0m", fit(&text, width))
    } else {
        fit(&text, width)
    }
}

/// `s` without its escape sequences.
/// Text that came from a program (a message, its output, what was said in
/// a channel) as the board draws it: no escape sequence of its own (the
/// board's colours and cursor are the board's), other control characters
/// as spaces, its lines kept. Every such text goes through it where it
/// comes in; `clip` keeps escape sequences, for the board's own styles and
/// the pane's screen.
///
/// The zero-width format characters go (a joiner, a non-joiner, a word
/// joiner, a byte order mark...): keepane counts them no columns, as
/// Unicode does, but Windows' console (ConPTY, which the board's output
/// goes through) counts a joiner one, so every row after one stood a column
/// off. A family emoji reads as its people side by side.
fn inert(s: &str) -> String {
    strip(s)
        .chars()
        .filter(|c| !matches!(c, '\u{200B}'..='\u{200F}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}'))
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect()
}

pub(crate) fn strip(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for d in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&d) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// A panel: a border with its title (and, on the right, `right`), `lines`
/// inside, all in `r`. The focused panel's border is green, the others the
/// theme's faint ink (bright black): a colour of its own, where dim only
/// halves the text's and fades into a light page.
pub(crate) fn boxed(title: &str, right: &str, lines: Vec<String>, r: Rect, focused: bool) -> Vec<String> {
    let (w, inner) = (r.w, r.inner_w());
    let border = if focused { "\x1b[1;32m" } else { "\x1b[90m" };
    // The right-hand text (the tabs) only where the title keeps some room.
    let right_w = width_of(right);
    let with_right = right_w > 0 && inner >= right_w + 12;
    let title_room = if with_right { inner - right_w - 2 } else { inner };
    let (text, text_w) = clip(&format!("─{title} "), title_room);
    let fill = "─".repeat(title_room - text_w);
    // The title in full colour whatever the border: its number blue, the
    // rest bold.
    let text = match text.strip_prefix('─').and_then(|t| t.split_once(']')) {
        Some((num, rest)) => format!("─\x1b[0m{}{}{border}", paint("1;34", &format!("{num}]")), paint("1", rest)),
        None => text,
    };
    let top = if with_right {
        format!("{border}╭{text}{fill}\x1b[0m {right} {border}╮\x1b[0m")
    } else {
        format!("{border}╭{text}{fill}╮\x1b[0m")
    };
    let mut out = vec![fit(&top, w)];
    for i in 0..r.inner_h() {
        let l = lines.get(i).map(String::as_str).unwrap_or("");
        out.push(format!("{border}│\x1b[0m{}{border}│\x1b[0m", fit(l, inner)));
    }
    out.push(format!("{border}╰{}╯\x1b[0m", "─".repeat(inner)));
    out
}

fn help_lines() -> Vec<String> {
    [
        "Everywhere",
        "  Tab / Shift+Tab, 0-4, h / l       change panel (pages 2 and 3: 0 1 2 4)",
        "  > / <                             the next / last page: 1 the panes, 2 the group",
        "                                    chat, 3 what is shared",
        "  [ / ]                             change the tab on the right",
        "  T                                 the trace of the pane's agent",
        "  L                                 the paired machines: j / k one, then c connect,",
        "                                    x disconnect (this side only), R revoke what it",
        "                                    has here (asks), D forget (asks)",
        "  PgUp / PgDn, C-b / C-f            page the right panel (C-u / C-d half a page;",
        "                                    in the prefix-v popup, C-b C-b sends C-b)",
        "  g / G, Home / End                 the first / last row of a list; top / bottom on the right",
        "  /                                 filter the panes (page 2: the channels)",
        "  q, Esc                            quit (Esc first cancels a question)",
        "  mouse                             click a panel or a row; the wheel scrolls",
        "",
        "[1] Panes",
        "  j / k      pick a pane             Enter   its screen",
        "  s          send it a message       r       rename it",
        "  m          its work mode           R       mark it ready (unstick it)",
        "  o          go there                x       close it (asks; prefix u undoes)",
        "",
        "[2] Inbox (the chosen pane's queued messages)",
        "  j / k      pick one (shown right)  Enter   scroll it",
        "  d          delete it (asks)        u       bring the last deleted back",
        "  K / J      move it up / down       t       put it first",
        "",
        "[3] Tasks    j / k pick (its steps shown right), Enter scroll them",
        "",
        "[4] The chosen pane: Screen, Scrollback, Events, Trace, Git, Detail",
        "  a cursor on its line, as in vim (on every page's [4]):",
        "  j / k      a line                  g / G   top / bottom",
        "  h / l      a character (h at a line's start: back)   w / b  a word",
        "  ^ / $      the line's start / end  v / V   mark characters / lines",
        "  y          copy the mark, or the line                Esc    drop the mark",
        "  Git: its directory's branch, changes and commits; outside a repository, its files",
        "",
        "[0] Files: the chosen pane's directory (leftmost from 150 columns; narrower, it takes",
        "  the left column while focused); what is under the cursor shows on the right",
        "  j / k      move                    g / G   first / last",
        "  h          up a directory          l, Enter  into one (a file: scroll it)",
        "  .          hidden entries          -       back to the pane's directory",
        "  S          share it (how long, once or not; asks)",
        "",
        "Page 2 (< / >): the group chat (keepane chat); System as on page 1",
        "[0] Group files: the channel's, the newest first (kept until deleted)",
        "  j / k      pick one (shown right)  Enter   scroll it",
        "  y          copy its path or link   d       delete it (asks first)",
        "  another machine's: fetched by its link to be shown",
        "[1] Channels: name, members, what you have not read, tags, the last line and when",
        "  j / k      pick one (shown right)  Enter   scroll its lines",
        "  s          say something (as you)  n       a new channel: its name, then its topic",
        "  t          its topic               #       its tags: +a adds, -b takes off",
        "[2] Members: handle in its colour, role, where it is, busy (yellow) or idle (green)",
        "  j / k      pick one                o       go to its pane",
        "  s          say something to it (@ it)",
        "  offline (a faint ○): its pane went or the server started again; back when a pane of",
        "  its name is, or one joins with its handle; left (×): it left or was taken out",
        "[4] The channel picked, the latest at the bottom: each one's lines in a bubble in",
        "  its colour (yours on the right; a heavy left side: it names @you), a rule at each",
        "  day and where what you had not read begins; shown here, it counts as read",
        "  s / i      type in the line at its bottom; @ lists members to name: ↑/↓, Tab puts one in",
        "",
        "Page 3: what is shared; [0] and System as on page 1",
        "[1] Shares: what this machine shares, ended ones too (kept like the sessions)",
        "  j / k      pick one (shown right)  Enter   scroll it",
        "  x          stop it (asks)          X       stop them all (asks)",
        "  e          extend it, same link    r       share it again on a new link (asks)",
        "  y          copy its link           a       show / hide the ended ones",
        "  states: active, missing (its file is gone), stopped, expired, used (for once, it went)",
        "[2] Activity: what happened to the shares, the latest first; j / k scroll",
        "[4] The share picked, two tabs ([ / ]): Preview, its file (a picture in a frame the same",
        "  size for every one, a text's lines, a folder's list) over how it stands and its link;",
        "  Details, its link, time, who opened it, its story, the code to scan",
        "",
        "System (under [0], from 150 columns): CPU, each core, memory, swap, disk, network,",
        "  temperature, power, battery, processes: this machine, every second",
        "",
        "Asks first: deleting a message, closing a pane, switching a pane to shell, sharing,",
        "  stopping a share, sharing one again.",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// A step of the trace, as `trace-pane -J` gives it.
struct Step {
    id: String,
    parent: Option<String>,
    kind: String,
    name: String,
    detail: String,
    start: i64,
    end: Option<i64>,
    failed: bool,
    /// Why it failed (`denied`, `hook: …`, a background task's state).
    why: String,
    background: bool,
    tokens: u64,
}

impl Step {
    fn parse(v: &serde_json::Value) -> Step {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        Step {
            id: s("id"),
            parent: v["parent"].as_str().map(str::to_string),
            kind: s("kind"),
            name: s("name"),
            detail: s("detail"),
            start: v["start"].as_i64().unwrap_or(0),
            end: v["end"].as_i64(),
            failed: v["failed"].as_bool() == Some(true),
            why: s("why"),
            background: v["background"].as_bool() == Some(true),
            tokens: v["tokens"].as_u64().unwrap_or(0),
        }
    }
}

/// The kinds of steps, in the order the colours' key and a turn's sums
/// name them.
const STEP_KINDS: [&str; 11] =
    ["model", "read", "edit", "run", "agent", "net", "browser", "skill", "memory", "hook", "tool"];

/// A step's colour and the character its bar is drawn in, by its kind:
/// the model magenta, reading cyan, changing files yellow, running a
/// command blue, another agent green, the web and a browser in the bright
/// cyan and blue, a skill and a memory in the bright magenta and yellow, a
/// hook faint, any other tool plain; a step that failed red. The
/// characters differ too, for a terminal of one colour.
fn step_look(kind: &str, failed: bool) -> (&'static str, &'static str) {
    let (sgr, ch) = match kind {
        "model" => ("35", "█"),
        "read" => ("36", "▓"),
        "edit" => ("33", "▓"),
        "run" => ("34", "▓"),
        "agent" => ("32", "▒"),
        "net" => ("96", "▒"),
        "browser" => ("94", "▒"),
        "skill" => ("95", "▓"),
        "memory" => ("93", "▓"),
        "hook" => ("2", "·"),
        _ => ("37", "▓"),
    };
    (if failed { "31" } else { sgr }, ch)
}

/// The steps under `parent`, theirs too: every one of a turn, a subagent's
/// with its call's.
fn steps_under<'a>(steps: &'a [Step], parent: &str, out: &mut Vec<&'a Step>) {
    for s in steps.iter().filter(|s| s.parent.as_deref() == Some(parent)) {
        out.push(s);
        steps_under(steps, &s.id, out);
    }
}

/// A turn's steps summed by kind, the most first: `read 12 · run 4`; the
/// model's calls left out (every turn has them).
fn turn_sums(steps: &[Step], turn: &str) -> String {
    let mut under = Vec::new();
    steps_under(steps, turn, &mut under);
    let mut sums: Vec<(&str, usize)> = STEP_KINDS
        .iter()
        .filter(|k| **k != "model")
        .map(|k| (*k, under.iter().filter(|s| s.kind == *k).count()))
        .filter(|(_, n)| *n > 0)
        .collect();
    sums.sort_by_key(|s| std::cmp::Reverse(s.1));
    sums.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(" · ")
}

/// The Trace tab: the pane's agent's latest turns as a waterfall, from
/// `trace-pane -J`. A line of figures (calls of the model, tools, those
/// that failed, cost), the colours' key; then each turn, the latest open
/// (every one with `all`), its steps a row each: what it was, how long,
/// and a bar where it ran in the turn's time; a subagent's steps under its
/// call; a step not over drawn bold with `▶`. Under the last turn, when it
/// is over, how long the agent has waited for you.
pub fn trace_view(json: &str, width: usize, all: bool) -> Vec<String> {
    use crate::server::trace::took;
    let dim = |s: &str| paint("2", s);
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![dim("reading the trace…")] };
    if v["agent"].is_null() {
        return vec![dim("No agent in this pane. Claude Code, Codex and pi show here what they do, step by step.")];
    }
    let now = v["now"].as_i64().unwrap_or(0);
    let steps: Vec<Step> = v["spans"].as_array().map(|a| a.iter().map(Step::parse).collect()).unwrap_or_default();
    let calls = steps.iter().filter(|s| s.kind == "model").count();
    let tools = steps.iter().filter(|s| !matches!(s.kind.as_str(), "model" | "turn" | "hook")).count();
    // What failed in the latest turn: kept till your next message. A hook
    // that failed is counted apart: one broken hook fails at every tool,
    // and would bury what the agent's own steps did.
    let (failed, hooks_failed) = steps.iter().rfind(|s| s.kind == "turn").map_or((0, 0), |t| {
        let mut under = Vec::new();
        steps_under(&steps, &t.id, &mut under);
        let hooks = under.iter().filter(|s| s.failed && s.kind == "hook").count();
        (under.iter().filter(|s| s.failed).count() - hooks, hooks)
    });
    let cost = v["cost"].as_f64().map(crate::format::human_dollars).unwrap_or_default();
    let mut out = vec![format!(
        "{}  {}  {}  {} {}  {} {calls}  {} {tools}{}",
        paint("1", v["agent"].as_str().unwrap_or_default()),
        paint("35", v["model"].as_str().unwrap_or_default()),
        paint("1", &cost),
        crate::format::human_count(v["tokens"].as_u64().unwrap_or(0)),
        dim("tokens"),
        dim("model calls"),
        dim("tools"),
        if failed > 0 { format!("  {}", paint("31", &format!("✗ {failed} failed"))) } else { String::new() },
    )];
    if hooks_failed > 0 {
        out[0].push_str(&format!("  {}", paint("2;31", &format!("hooks ✗ {hooks_failed}"))));
    }
    // The colours' key: the kinds these turns hold (the model always).
    let key: Vec<String> = STEP_KINDS
        .iter()
        .filter(|k| **k == "model" || steps.iter().any(|s| s.kind == **k))
        .map(|k| {
            let (sgr, ch) = step_look(k, false);
            format!("{} {k}", paint(sgr, ch))
        })
        .chain([format!("{} waiting", dim("░")), format!("{} failed", paint("31", "✗"))])
        .collect();
    out.push(key.join("  "));
    // What it waits on you for (a permission it asks): first, it is why
    // nothing moves.
    if let Some(w) = v["waiting"]["text"].as_str() {
        let since = v["waiting"]["at"].as_i64().map(|at| format!(" · {}", took(now - at))).unwrap_or_default();
        out.push(paint("1;33", &format!("⏸ {w}{since}")));
    }
    // What still runs in the background, whichever turn began it.
    for s in steps.iter().filter(|s| s.background && s.end.is_none()) {
        let (sgr, _) = step_look(&s.kind, false);
        let what = if s.detail.is_empty() { s.name.as_str() } else { s.detail.as_str() };
        let label = format!("{} {} {}", dim("in the background"), paint(&format!("1;{sgr}"), "▶"), what);
        out.push(format!("{} {}", fit(&label, width.saturating_sub(8)), fit_right(&took(now - s.start), 7)));
    }
    let turns: Vec<&Step> = steps.iter().filter(|s| s.kind == "turn").collect();
    if turns.is_empty() {
        out.push(dim("No turn yet."));
        return out;
    }
    // What each step was before where it ran: a command, a file, read;
    // narrow, the bars keep 15 columns first.
    let dur_w = 7;
    let label_w = (width * 11 / 20).clamp(16, 64).min(width.saturating_sub(dur_w + 3 + 15)).max(16);
    let model = v["model"].as_str().unwrap_or_default();
    // The label, a space, the time, two spaces: the bar to the edge.
    let bar_w = width.saturating_sub(label_w + dur_w + 3);
    for (i, turn) in turns.iter().enumerate() {
        let open = all || i + 1 == turns.len();
        let total = (turn.end.unwrap_or(now) - turn.start).max(1);
        let state = match (turn.end, turn.detail.as_str()) {
            (None, _) => format!(" {}", paint("1;32", "running")),
            (_, "interrupted") => format!(" {}", paint("33", "interrupted")),
            _ => String::new(),
        };
        let name = if turn.name.is_empty() { "(a turn)" } else { turn.name.as_str() };
        let sums = turn_sums(&steps, &turn.id);
        let sums = if sums.is_empty() { String::new() } else { format!("  {}", dim(&sums)) };
        let head = format!("{} {}{state}{sums}", if open { "▾" } else { "▸" }, paint("1", name));
        out.push(format!("{} {}", fit(&head, width.saturating_sub(dur_w + 1)), fit_right(&took(total), dur_w)));
        if !open {
            continue;
        }
        if bar_w >= 10 {
            let (mid, end) = (took(total / 2), took(total));
            let mut ruler = format!("0{}", " ".repeat(bar_w));
            ruler.replace_range(bar_w / 2..bar_w / 2 + mid.len(), &mid);
            let at = bar_w.saturating_sub(end.len());
            ruler.replace_range(at..at + end.len(), &end);
            ruler.truncate(bar_w);
            out.push(format!("{}{}", " ".repeat(label_w + dur_w + 3), dim(&ruler)));
        }
        let mut rows = Vec::new();
        trace_rows(&steps, &turn.id, 1, (turn.start, total), (now, model), (label_w, dur_w, bar_w), &mut rows);
        out.extend(rows);
    }
    if let Some(end) = turns.last().and_then(|t| t.end) {
        out.push(format!("{} {}", dim("░"), dim(&format!("waiting for you · {}", took(now - end)))));
    }
    out
}

/// A path as much of its end as fits in `width` columns: `…\src\main.rs`.
fn path_tail(path: &str, width: usize) -> String {
    if width_of(path) <= width {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    let sep = if path.contains('\\') { "\\" } else { "/" };
    let mut tail = parts.last().copied().unwrap_or_default().to_string();
    for p in parts.iter().rev().skip(1) {
        let longer = format!("{p}{sep}{tail}");
        if width_of(&longer) + 2 > width {
            break;
        }
        tail = longer;
    }
    format!("…{sep}{tail}")
}

/// A model's name, short: `opus-5-5` for `claude-opus-5-5`, no date.
fn model_short(name: &str) -> &str {
    let name = name.strip_prefix("claude-").unwrap_or(name);
    match name.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => name,
    }
}

/// The rows of the steps under `parent`, `depth` deep, each the next ones
/// under it after it; bars across `bar_w` columns for the turn's
/// `(start, length)`. A model call that does not name its model (one
/// running) is on the agent's `model`.
fn trace_rows(
    steps: &[Step],
    parent: &str,
    depth: usize,
    (t0, total): (i64, i64),
    (now, model): (i64, &str),
    (label_w, dur_w, bar_w): (usize, usize, usize),
    out: &mut Vec<String>,
) {
    use crate::server::trace::took;
    let kids: Vec<&Step> = steps.iter().filter(|s| s.parent.as_deref() == Some(parent)).collect();
    // One a row may stand for others like it: over, not failed, nothing
    // under it, not the model's nor an agent's (those say most).
    let folds = |s: &Step| {
        s.end.is_some()
            && !s.failed
            && !s.background
            && !matches!(s.kind.as_str(), "model" | "turn" | "agent")
            && !steps.iter().any(|x| x.parent.as_deref() == Some(s.id.as_str()))
    };
    let mut i = 0;
    while i < kids.len() {
        // Three or more of a kind in a row: one row, the last of them.
        let mut j = i + 1;
        if folds(kids[i]) {
            while j < kids.len() && folds(kids[j]) && kids[j].kind == kids[i].kind {
                j += 1;
            }
        }
        let group = if j - i >= 3 { &kids[i..j] } else { &kids[i..=i] };
        let (first, s) = (group[0], group[group.len() - 1]);
        // All begun at once (one reply's calls): `×N`; one after another:
        // `+N` more than the one shown.
        let more = match group.len() {
            1 => String::new(),
            n if group.iter().all(|g| g.start == first.start) => format!(" ×{n}"),
            n => format!(" +{}", n - 1),
        };
        let (sgr, ch) = step_look(&s.kind, s.failed);
        let end = s.end.unwrap_or(now);
        // Which model (and the one before it, on a switch); a command as a
        // prompt shows it (whichever shell).
        let switched = s.detail.strip_prefix("from ").filter(|_| s.kind == "model");
        let name = match s.kind.as_str() {
            "model" => {
                let m = model_short(if s.name.is_empty() { model } else { &s.name });
                let m = if m.is_empty() { "model" } else { m };
                match switched {
                    Some(from) => format!("◆ {} → {m}", model_short(from)),
                    None => m.to_string(),
                }
            }
            "run" => "$".to_string(),
            _ => s.name.clone(),
        };
        let what = match s.kind.as_str() {
            "model" if s.end.is_none() => "thinking".to_string(),
            "model" if s.tokens > 0 => format!("{} tokens", crate::format::human_count(s.tokens)),
            "model" => String::new(),
            // A file: its end, which says which.
            "read" | "edit" if !s.detail.contains([' ', '*', '?']) && s.detail.contains(['/', '\\']) => {
                path_tail(&s.detail, label_w.saturating_sub(2 * depth + width_of(&name) + 2 + width_of(&more)))
            }
            // A command run with nothing said of it: the tool.
            "run" if s.detail.is_empty() => s.name.clone(),
            _ => s.detail.clone(),
        };
        let mut mark = String::new();
        if s.failed {
            let why = if s.why.is_empty() { String::new() } else { format!(" {}", s.why) };
            mark = format!(" {}", paint("31", &format!("✗{why}")));
        }
        if s.background {
            mark.push_str(&format!(" {}", paint("2", "bg")));
        }
        let name = if switched.is_some() { paint("33", &name) } else { paint(sgr, &name) };
        let label = format!("{}{name}{mark} {}{}", "  ".repeat(depth), paint("2", &what), paint("1", &more));
        let mut row = format!("{} {}", fit(&label, label_w), fit_right(&took(end - first.start), dur_w));
        if bar_w >= 10 {
            let at = |t: i64| ((t - t0).clamp(0, total) as f64 / total as f64 * bar_w as f64) as usize;
            let from = at(first.start).min(bar_w - 1);
            let to = at(end).max(from + 1).min(bar_w);
            let running = s.end.is_none();
            let bar = ch.repeat(to - from);
            let tip = if running && to < bar_w { paint(&format!("1;{sgr}"), "▶") } else { String::new() };
            let drawn = if running { paint(&format!("1;{sgr}"), &bar) } else { paint(sgr, &bar) };
            row.push_str(&format!("  {}{drawn}{tip}", " ".repeat(from)));
        }
        out.push(row);
        trace_rows(steps, &s.id, depth + 1, (t0, total), (now, model), (label_w, dur_w, bar_w), out);
        i += group.len();
    }
}
/// An event log line, short: time, what, the gist.
pub fn event_line(json: &str) -> String {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return json.to_string() };
    let at = v["at"]
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
        .unwrap_or_default();
    let ev = v["ev"].as_str().unwrap_or_default();
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let gist = match ev {
        "sent" | "rejected" => {
            let m = &v["msg"];
            let from = m["name"]
                .as_str()
                .map(|n| format!("%{n}"))
                .unwrap_or_else(|| m["from"].as_str().unwrap_or("").to_string());
            let text = s("text");
            let first = text.lines().next().unwrap_or_default();
            let why = if ev == "rejected" { format!("  ({})", s("why")) } else { String::new() };
            format!(
                "#{} {from} → {} ({}): {first}{why}",
                m["id"],
                m["to"].as_str().unwrap_or(""),
                m["via"].as_str().unwrap_or("")
            )
        }
        "pane" => {
            let what = s("what");
            let value = [s("value"), s("text")].into_iter().find(|x| !x.is_empty()).unwrap_or_default();
            let by = s("by");
            format!("{what} {value}{}", if by.is_empty() { String::new() } else { format!("  by {by}") })
        }
        _ => {
            let mut g = format!("#{}", v["id"]);
            if let Some(ok) = v["ok"].as_bool() {
                g.push_str(if ok { " ok" } else { " failed" });
            }
            for k in ["why", "by"] {
                if !s(k).is_empty() {
                    g.push_str(&format!("  {}", s(k)));
                }
            }
            g
        }
    };
    let colour = match ev {
        "failed" | "rejected" | "dropped" | "abandoned" => "\x1b[31m",
        "done" => "\x1b[32m",
        "sent" | "delivered" => "\x1b[36m",
        _ => "",
    };
    let reset = if colour.is_empty() { "" } else { "\x1b[0m" };
    format!("{at}  {colour}{ev:<9}{reset} {gist}")
}

/// The chat channel picked, told to the server (`chat-pick`) when it
/// changed, so the next board or page opened picks it; not taken, said
/// once (it is not tried again until another is picked).
fn keep_pick(board: &mut Board, ask: impl Fn(&[String]) -> (i32, String, String)) {
    let Some(id) = board.chat.to_keep() else { return };
    let (code, _, err) = ask(&owned(&["chat-pick", &id]));
    if code != 0 {
        board.note = Some(format!("the channel picked is not kept for next time: {}", err.trim()));
    }
    board.chat.kept = Some(id);
}

/// Where the board is, told to the server (`board-pick`) when it moved, so
/// the next board opens there. Not to a server that keeps none (an older
/// one); refused, said once and not told again.
fn keep_place(board: &mut Board, ask: impl Fn(&[String]) -> (i32, String, String)) {
    if !board.keeps_place {
        return;
    }
    let (page, row) = board.place();
    if board.place_kept.as_ref().is_some_and(|(p, r)| *p == page && *r == row) {
        return;
    }
    let mut argv = vec!["board-pick".to_string(), page.to_string()];
    if !row.is_empty() {
        argv.push(row.clone());
    }
    let (code, _, err) = ask(&argv);
    if code != 0 {
        board.keeps_place = false;
        board.note = Some(format!("where the board is is not kept for next time: {}", err.trim()));
    }
    board.place_kept = Some((page, row));
}

/// How long a round of the board waits, in all, for what it looks at: this
/// machine's answers come within it; another machine's that do not are shown
/// when they come.
const LOOK_WAIT: Duration = Duration::from_millis(40);
/// What each question asked anew may wait when the round's time is up (this
/// machine's answer, a millisecond, still taken fresh).
const LOOK_FLOOR: Duration = Duration::from_millis(10);
/// How long a key's action is waited for before the board goes on.
const ACT_WAIT: Duration = Duration::from_millis(500);
/// While answers are still to come, how often the board looks for them.
const ANSWER_POLL: Duration = Duration::from_millis(50);

/// Draws the board, the pictures it shows for the first time before it,
/// and the trail of a line the pick left (`moved`: after keys).
fn draw(board: &mut Board, console: &crate::console::Console, moved: bool) {
    let (frame, picks, rows) = board.frame_parts();
    let sent = board.files.pictures.take();
    if !sent.is_empty() {
        console.write_bytes(&sent);
    }
    let now = Instant::now();
    board.trail_from(moved, picks, rows, now);
    console.write_str(&(frame + &board.trail_frame(now)));
}

/// What a panel says while its first answer is still to come.
fn waiting() -> asker::Answer {
    (1, String::new(), "waiting for the answer…".to_string())
}

/// An action's answer, as the board's note says it.
fn said(argv: &[String], (code, out, err): asker::Answer) -> String {
    if code != 0 {
        return files::older_or(&err);
    }
    let out = out.trim();
    if out.is_empty() { format!("done: {}", argv.join(" ")) } else { out.lines().next().unwrap_or(out).to_string() }
}

/// `keepane dashboard [--popup -t %N]` (`--popup`: opened by prefix v, so
/// going to a pane closes it). Pane `here` is chosen first.
pub fn run(socket: &str, rt: &tokio::runtime::Runtime, popup: bool, here: Option<u32>) -> anyhow::Result<i32> {
    use crate::console::{Console, InputEvent};
    let mut console = Console::open()?;
    console.enter_raw()?;
    console.set_mouse(true);
    let console = std::sync::Arc::new(console);
    let (tx, rx) = std::sync::mpsc::channel::<InputEvent>();
    {
        let c = console.clone();
        std::thread::spawn(move || {
            while let Ok(events) = c.read_events() {
                for e in events {
                    if tx.send(e).is_err() {
                        return;
                    }
                }
            }
        });
    }
    let ask = |argv: &[String]| -> (i32, String, String) {
        debug_assert!(argv.first().is_some_and(|c| QUERIES.contains(&c.as_str()) || ACTIONS.contains(&c.as_str())));
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        rt.block_on(crate::client::query(socket, &argv)).unwrap_or_else(|e| (1, String::new(), format!("{e:#}")))
    };
    // What is looked at each round, asked behind the board: a key never
    // waits for another machine (docs/design/link.md).
    let mut asker = {
        let (handle, socket) = (rt.handle().clone(), socket.to_string());
        asker::Asker::new(std::sync::Arc::new(move |argv: &[String]| {
            let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
            handle
                .block_on(crate::client::query(&socket, &argv))
                .unwrap_or_else(|e| (1, String::new(), format!("{e:#}")))
        }))
    };
    // An error said as it is; one of another machine's keepane too old for a
    // look (`list-dir`, `git-view`…) said so.
    let lines = |(code, out, err): (i32, String, String)| -> Vec<String> {
        let err = if code != 0 { files::older_or(&err) } else { err };
        (if out.is_empty() { err } else { out }).lines().map(String::from).collect()
    };
    let (cols, rows) = console.size();
    let mut board = Board::new(cols, rows);
    // Where the last board was left (an older server keeps none: the pane
    // it was asked from, page 1).
    let (code, kept, _) = ask(&owned(&["board-pick"]));
    board.keeps_place = code == 0;
    board.open_at(if code == 0 { &kept } else { "" }, here.map(|n| format!("%{n}")));
    // The chat's channel the person picked last, on a board or a page,
    // picked again.
    board.chat.kept = chat::parse_kept(&ask(&owned(&["chat-pick"])).1);
    board.chat.wanted = board.chat.kept.clone();
    // UnifyTerm's `ut`, when this machine has it: pictures and markdown in
    // the preview. Looked for behind the board (`ut --version`, 50 ms and
    // more): it opens at once, and previews with it once it is found.
    let found_ut = {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(ut::find().map(ut::Ut::new));
        });
        rx
    };
    // kitty's pictures, when this board's pane takes them.
    board.files.pictures = pictures::Pictures::from_env();
    // The machine's readings, taken behind the board each second while its
    // column shows (the first, PDH's, takes 300 ms and more on Windows).
    let reading = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let readings = {
        let (tx, rx) = std::sync::mpsc::channel();
        let reading = reading.clone();
        std::thread::spawn(move || {
            loop {
                if reading.load(std::sync::atomic::Ordering::Relaxed) {
                    let r = (
                        crate::sysinfo::counters(),
                        Instant::now(),
                        crate::sysinfo::system(),
                        crate::sysinfo::hostname(),
                    );
                    if tx.send(r).is_err() {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(1));
                } else {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        });
        rx
    };
    // The Git tab asks git on this machine, as the pane's shell would.
    let git = crate::git::command("");
    let result = (|| -> anyhow::Result<()> {
        loop {
            let (code, out, err) = ask(&owned(&["list-panes", "-a", "-F", PANE_FORMAT]));
            if code != 0 {
                anyhow::bail!("{}", err.trim());
            }
            board.now = chrono::Utc::now().timestamp();
            board.set_rows(out.lines().filter_map(PaneRow::parse).collect());
            if let Ok(ut) = found_ut.try_recv() {
                board.files.ut = ut;
            }
            // Actions answered since they were left running.
            for (argv, answer) in asker.take_ran() {
                board.note = Some(said(&argv, answer));
            }
            // The rest of the round waits LOOK_WAIT in all at most.
            let round = Instant::now() + LOOK_WAIT;
            let mut look =
                |q: &[String]| asker.look(q, round.saturating_duration_since(Instant::now()).max(LOOK_FLOOR));
            match board.inbox_query() {
                Some(q) => board.set_inbox_answer(look(&q).unwrap_or_else(waiting)),
                None => board.set_inbox_answer((0, String::new(), String::new())),
            }
            board.set_tasks_answer(look(&board.tasks_query()).unwrap_or_else(waiting));
            if let Some((_, web, _)) = look(&owned(&["web-status"])) {
                board.set_web(&web);
            }
            if board.wants_machines()
                && let Some((_, list, _)) = look(&owned(&["link-list", "-J"]))
            {
                board.set_machines(&list);
            }
            // The chat page: the channels, then the picked one's members and lines;
            // what the person had not read of the one shown is read.
            if board.page == CHAT_PAGE {
                if let Some((_, channels, _)) = look(&owned(&["chat-list", "--machines", "-J"])) {
                    board.chat.set_channels(&channels);
                }
                let q = board.chat_queries();
                if let [_, who, read, files] = q.as_slice() {
                    if let Some((_, members, _)) = look(who) {
                        board.chat.set_members(&members);
                    }
                    if let Some((_, lines, _)) = look(read) {
                        board.chat.set_lines(&lines);
                    }
                    if let Some((_, group, _)) = look(files) {
                        board.chat.set_group_files(&group);
                    }
                } else {
                    board.chat.members.clear();
                    board.chat.lines.clear();
                    board.chat.group_files.clear();
                }
                if let Some(seen) = board.chat_seen() {
                    look(&seen);
                }
                keep_pick(&mut board, ask);
            }
            // Asked each time, so a `set` (a theme) while the board is open shows.
            if let Some((_, icons, _)) = look(&owned(&["show-options", "-gv", "dashboard-icons"])) {
                board.files.icons = files::Icons::parse(&icons);
            }
            if let Some((_, layout, _)) = look(&owned(&["show-options", "-gv", "chat-layout"])) {
                board.chat.im = layout.trim() == "im";
            }
            // The picked line as keepane's lists draw it, and the ground of a
            // picture's frame: the theme's (an older server: reverse, none).
            if let Some((code, mode, _)) = look(&owned(&["show-options", "-gv", "mode-style"])) {
                set_pick(if code == 0 { pick_sgr(&mode) } else { REVERSE.to_string() });
            }
            // How long the trail of a line the pick left lasts, as keepane's lists.
            if let Some((0, on, _)) = look(&owned(&["show-options", "-gv", "animation"]))
                && let Some((0, ms, _)) = look(&owned(&["show-options", "-gv", "animation-time"]))
            {
                board.trail_ms = if on.trim() == "on" { ms.trim().parse().unwrap_or(0) } else { 0 };
            }
            if let Some((code, bar, _)) = look(&owned(&["show-options", "-gv", "@bar"])) {
                board.files.pictures.fill = if code == 0 { pictures::ground(&bar) } else { String::new() };
            }
            // The window's size, every time: a resize can pass unannounced
            // (a popup laid out again).
            let (cols, rows) = console.size();
            if (cols, rows) != (board.cols, board.height) {
                board.resize(cols, rows);
                console.write_str("\x1b[2J");
            }
            reading.store(board.shows_machine(), std::sync::atomic::Ordering::Relaxed);
            for (now, at, system, host) in readings.try_iter() {
                board.machine.sample(now, at, system, host);
            }
            board.refresh_files();
            // Another machine's directory: asked of it.
            if let Some(q) = board.files.query()
                && let Some((code, out, err)) = look(&q)
            {
                board.set_files_listing(code, &out, &err);
            }
            // Page 2 reads the shares; its [4] is drawn from them, asked of nothing.
            if board.page == SHARES_PAGE {
                if let Some((_, shares, _)) = look(&owned(&["share", "-l", "-J"])) {
                    board.set_shares(&shares);
                }
            } else {
                match (board.local_main(git.as_deref()), board.main_query()) {
                    (Some(l), _) => board.set_main(l),
                    (None, Some(q)) => board.set_main(lines(look(&q).unwrap_or_else(waiting))),
                    (None, None) => board.set_main(Vec::new()),
                }
            }
            keep_place(&mut board, ask);
            draw(&mut board, &console, false);
            // A key, or a second without one, or an answer that was still to
            // come: then the board is read again. While a trail is drawn,
            // its frames in the wait.
            let first = loop {
                match board.trail_due() {
                    Some(step) => match rx.recv_timeout(step) {
                        Ok(e) => break Some(e),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            console.write_str(&board.trail_frame(Instant::now()))
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                    },
                    None => match asker.wait_input(&rx, Duration::from_secs(1), ANSWER_POLL) {
                        Ok(first) => break first,
                        Err(()) => return Ok(()),
                    },
                }
            };
            // A record of a held key the console merged is that many presses.
            let events = first.into_iter().chain(rx.try_iter()).flat_map(|ev| match ev {
                InputEvent::Key(k) => crate::keys::each_press(k).map(InputEvent::Key).collect::<Vec<_>>(),
                other => vec![other],
            });
            for ev in events {
                let action = match ev {
                    InputEvent::Key(k) => match crate::keys::key_from_record(&k) {
                        Some(key) => board.key(key),
                        None => continue,
                    },
                    InputEvent::Mouse(m) => board.mouse(&m),
                    InputEvent::Resize => {
                        let (cols, rows) = console.size();
                        board.resize(cols, rows);
                        console.write_str("\x1b[2J");
                        Action::Redraw
                    }
                };
                match action {
                    Action::Quit => {
                        // A pick and a quit read together: the pick is kept too.
                        keep_pick(&mut board, ask);
                        keep_place(&mut board, ask);
                        return Ok(());
                    }
                    Action::Run(argv) | Action::Go(argv) if !popup || argv[0] != "focus-pane" => {
                        // Not waited for past ACT_WAIT (one on another
                        // machine's pane): said when it is answered.
                        board.note = Some(match asker.run(&argv, ACT_WAIT) {
                            Some(answer) => said(&argv, answer),
                            None => format!("asked: {}", argv.join(" ")),
                        });
                    }
                    Action::Run(argv) | Action::Go(argv) => {
                        // From the popup: go there, and out of the way.
                        let (code, _, err) = ask(&argv);
                        if code == 0 {
                            keep_place(&mut board, ask);
                            return Ok(());
                        }
                        board.note = Some(err.trim().to_string());
                    }
                    Action::Copy { text, said } => {
                        board.note = Some(match crate::clipboard::set_text(&text) {
                            Ok(()) => said,
                            Err(e) => format!("could not copy: {e:#}"),
                        });
                    }
                    Action::Redraw => {}
                }
            }
            // Where the keys left it, kept first (this machine's server, a
            // millisecond: a board closed right after is opened there); then
            // what they did, shown at once from what the board has, and the
            // board read again.
            keep_place(&mut board, ask);
            if board.page == CHAT_PAGE {
                keep_pick(&mut board, ask);
            }
            draw(&mut board, &console, true);
        }
    })();
    console.restore();
    result.map(|()| 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A panel's border: green when it has the keys, else bright black (a
    /// colour the theme gives, not dim, which fades into a light page).
    #[test]
    fn a_panel_border_is_green_or_faint_ink() {
        let r = Rect { x: 0, y: 0, w: 20, h: 4 };
        let on = boxed("[1] Panes", "", vec!["a".into()], r, true);
        let off = boxed("[1] Panes", "", vec!["a".into()], r, false);
        assert!(on.iter().all(|l| l.starts_with("\x1b[1;32m")), "{on:?}");
        assert!(off.iter().all(|l| l.starts_with("\x1b[90m")), "{off:?}");
        assert!(!off.concat().contains("\x1b[2m"), "no dim: {off:?}");
    }

    fn row(id: &str, session: &str, name: &str, mode: &str, idle: bool, inbox: usize) -> PaneRow {
        PaneRow {
            address: format!("$1:@1.{id}"),
            session: session.into(),
            place: "0.0".into(),
            id: id.into(),
            name: name.into(),
            mode: mode.into(),
            idle,
            inbox,
            command: "pwsh".into(),
            path: "/home/me/src".into(),
            pid: "4242".into(),
            started: 1_000,
            activity: 1_900,
            size: "80x24".into(),
            ..Default::default()
        }
    }

    fn board() -> Board {
        let mut b = Board::new(120, 32);
        b.now = 2_000;
        b.set_rows(vec![
            row("%1", "work", "lead", "ai", false, 0),
            row("%2", "work", "tester", "ai", true, 2),
            row("%3", "ops", "", "normal", false, 0),
        ]);
        b
    }

    /// `j` in the panes' list: the next pane is picked at once; the line
    /// left keeps the highlight, drawn back from its right over
    /// `animation-time`, then its row is drawn plain and the trail is over.
    /// No trail without keys (a round's redraw), nor with `animation` off.
    #[test]
    fn the_line_the_pick_left_in_a_panel_is_drawn_back() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let shown = |b: &mut Board, moved: bool| {
            let (_, picks, rows) = b.frame_parts();
            let texts: Vec<String> = picks.iter().map(|(_, t)| t.clone()).collect();
            b.trail_from(moved, picks, rows, t0);
            texts
        };
        let mut b = board();
        b.trail_ms = 160;
        let first = shown(&mut b, false);
        assert!(first.iter().any(|t| t.contains("lead")), "{first:?}");
        b.key(Key::ch('j'));
        let now = shown(&mut b, true);
        assert!(now.iter().any(|t| t.contains("tester")), "{now:?}");
        let start = strip(&b.trail_frame(at(0)).replace(REVERSE, "[R]"));
        assert!(start.contains("[R]") && start.contains("lead"), "the line left, lit: {start}");
        let half = b.trail_frame(at(80));
        let lit = half.split(REVERSE).nth(1).map(|s| width_of(s.split("\x1b[0m").next().unwrap_or(""))).unwrap();
        let whole = width_of(&first.iter().find(|t| t.contains("lead")).unwrap().clone());
        assert!(lit < whole && lit >= whole / 2 - 1, "half drawn back: {lit} of {whole}");
        let end = b.trail_frame(at(160));
        assert!(!end.contains(REVERSE) && strip(&end).contains("lead"), "its row plain again: {end:?}");
        assert!(b.trail_due().is_none(), "over");
        // A redraw without keys, or with the animation off: no trail.
        b.key(Key::ch('j'));
        shown(&mut b, false);
        assert!(b.trail_due().is_none(), "no keys read: no trail");
        b.trail_ms = 0;
        b.key(Key::ch('k'));
        shown(&mut b, true);
        assert!(b.trail_due().is_none(), "animation off");
        // The window resized, then the pick moved: the panels are of
        // another width, the line left reads otherwise where it was, so
        // no trail of it.
        b.trail_ms = 160;
        shown(&mut b, false);
        b.cols -= 10;
        b.key(Key::ch('j'));
        shown(&mut b, true);
        assert!(b.trail_due().is_none(), "resized: no trail");
        b.key(Key::ch('k'));
        shown(&mut b, true);
        assert!(b.trail_due().is_some(), "same size again: a trail");
    }

    /// Another machine's pane: shown by its numbers there, a message to it
    /// sent to its address there, and its inbox, its tasks, a message's
    /// record and the inbox's keys asked of that machine (`-t` the pane);
    /// this machine's pane as ever. What cannot be read there is said in
    /// the panel, never an empty list.
    #[test]
    fn another_machines_pane_is_named_and_asked_there() {
        let mut b = board();
        let mut rows = b.rows.clone();
        rows[0].machine = "10.0.0.2:7681".into();
        rows[0].host = "mac".into();
        (rows[0].there_id, rows[0].there_place) = ("%7".into(), "3.1".into());
        b.set_rows(rows);
        b.chosen = Some("%1".into());
        let table: Vec<String> = b.pane_table(30, 120).2.iter().map(|(_, l)| strip(l)).collect();
        assert!(table.iter().any(|l| l.contains("3.1 %7")), "its numbers there: {table:?}");
        assert!(!table.iter().any(|l| l.contains("0.0 %1")), "{table:?}");
        assert!(table.iter().any(|l| l.contains("0.0 %2")), "this machine's own: {table:?}");
        assert_eq!(b.tasks_query(), owned(&["list-tasks", "-t", "%1"]));
        b.key(Key::ch('s'));
        b.key(Key::ch('h'));
        b.key(Key::ch('i'));
        assert_eq!(
            b.key(Key::plain(KeyCode::Enter)),
            Action::Run(owned(&["send-message", "-t", "10.0.0.2:7681/%7", "--", "hi"]))
        );
        b.set_inbox(&["  #5  from user  waiting 3s  two".into(), "  #6  from user  waiting 1s  three".into()]);
        b.key(Key::ch('2'));
        assert_eq!(b.main_query().unwrap(), owned(&["trace-message", "-t", "%1", "5", "-J"]));
        assert_eq!(b.key(Key::ch('t')), Action::Run(owned(&["move-message", "-t", "%1", "5", "top"])));
        assert_eq!(b.key(Key::ch('d')), Action::Redraw, "a delete asks");
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["drop-message", "-t", "%1", "5"])));
        let undo = b.key(Key::ch('u'));
        assert_eq!(undo, Action::Run(owned(&["drop-message", "-t", "%1", "-u"])));
        assert!(!needs_yes(&owned(&["drop-message", "-t", "%1", "-u"])), "bringing back asks nothing");
        assert!(needs_yes(&owned(&["drop-message", "-t", "%1", "5"])));
        // Not read there: why, in the panel's place.
        b.set_inbox_answer((1, String::new(), "not a command another machine runs here: list-messages".into()));
        b.set_tasks_answer((1, String::new(), "no connection to 10.0.0.2:7681 now".into()));
        let text = screen(&b).join("\n");
        assert!(text.contains("not shown: that machine's keepane is older"), "{text}");
        assert!(text.contains("not shown: no connection to") && text.contains("Tasks · on mac"), "{text}");
        assert!(!text.contains("nothing queued") && !text.contains("no tasks"), "{text}");
        // Read again: the list, the reason gone.
        b.set_inbox_answer((0, "  #5  from user  waiting 3s  two\n".into(), String::new()));
        assert!(b.inbox_why.is_none() && b.inbox.len() == 1);
        // Another pane chosen before the inbox is read again: what is done
        // to the message read goes where it was read, its number that machine's.
        b.chosen = Some("%2".into());
        b.key(Key::ch('2'));
        assert_eq!(b.key(Key::ch('t')), Action::Run(owned(&["move-message", "-t", "%1", "5", "top"])));
        // This machine's pane, read again: asked here, by its own id.
        b.set_inbox(&["  #5  from user  waiting 3s  two".into()]);
        b.key(Key::ch('1'));
        assert_eq!(b.tasks_query(), owned(&["list-tasks"]));
        b.key(Key::ch('2'));
        assert_eq!(b.key(Key::ch('t')), Action::Run(owned(&["move-message", "5", "top"])));
    }
    /// Opened from a pane (prefix v), that pane is the chosen one at once;
    /// one that is gone by then leaves the first.
    #[test]
    fn it_opens_on_the_pane_it_was_asked_from() {
        let rows = || {
            vec![
                row("%1", "work", "lead", "ai", false, 0),
                row("%2", "work", "tester", "ai", true, 2),
                row("%3", "ops", "", "normal", false, 0),
            ]
        };
        for (here, want) in [(Some("%2"), "%2"), (Some("%9"), "%1"), (None, "%1")] {
            let mut b = Board::new(120, 32);
            b.chosen = here.map(String::from);
            b.set_rows(rows());
            assert_eq!(b.chosen_row().unwrap().id, want, "{here:?}");
            // The reversed row in the focused list.
            let frame = b.frame();
            let picked = frame.split("\x1b[7m").nth(1).and_then(|s| s.split("\x1b[0m").next()).unwrap_or_default();
            assert!(picked.contains(if want == "%2" { "tester" } else { "lead" }), "{here:?}: {picked:?}");
        }
    }

    /// [4]'s cursor: drawn on its line while [4] is focused; moved with
    /// vim's keys; `v`/`V` mark, Esc drops a mark before it would close the
    /// board, `y` copies and drops it; `h` at a line's start goes back, and
    /// `0` is still the board's.
    #[test]
    fn four_has_a_cursor_that_marks_and_copies() {
        let mut b = board();
        b.set_main(vec!["first line".into(), "second line".into(), "third".into()]);
        b.key(Key::ch('4'));
        assert_eq!(b.focus, Panel::Main);
        // Unplaced, the screen's cursor stands on the last line (read from
        // the bottom), bold, its first cell reversed.
        assert!(b.frame().contains("\x1b[0;7mt\x1b[0;1mhird\x1b[0m"), "{:?}", b.frame());
        b.key(Key::ch('k'));
        b.key(Key::ch('w'));
        assert_eq!(b.reader.at, Some((1, 7)), "a line up, a word on");
        b.key(Key::ch('v'));
        b.key(Key::ch('$'));
        assert_eq!(b.reader.mark, Some(((1, 7), reader::Mark::Chars)));
        assert_eq!(reader::copied(&b.seen.borrow().lines, b.reader.at.unwrap(), b.reader.mark), "line");
        // Esc drops the mark; the board stays.
        assert_eq!(b.key(Key::plain(KeyCode::Escape)), Action::Redraw);
        assert_eq!(b.reader.mark, None);
        b.key(Key::ch('V'));
        b.key(Key::ch('k'));
        assert_eq!(
            reader::copied(&b.seen.borrow().lines, b.reader.at.unwrap(), b.reader.mark),
            "first line\nsecond line"
        );
        // Copied by the runner (the clipboard is not touched here).
        let copy = Action::Copy { text: "first line\nsecond line".into(), said: "copied 2 lines".into() };
        assert_eq!(b.key(Key::ch('y')), copy);
        assert_eq!(b.reader.mark, None, "copied, the mark goes");
        assert_eq!(
            b.key(Key::ch('y')),
            Action::Copy { text: "first line".into(), said: "copied 1 line".into() },
            "no mark: the line"
        );
        // h to the line's start, then back to the left; Esc there closes.
        b.key(Key::ch('^'));
        b.key(Key::ch('h'));
        assert_eq!(b.focus, Panel::Panes, "back from a line's start");
        b.key(Key::ch('4'));
        assert_eq!(b.reader.at, None, "afresh when [4] is back");
        b.key(Key::ch('0'));
        assert_eq!(b.focus, Panel::Files, "0 is the board's");
        assert_eq!(b.key(Key::plain(KeyCode::Escape)), Action::Quit);
    }
    /// A line wider than [4] is cut where it is drawn: `$` and `l` stop at
    /// the last character shown, and `V` still copies all of it.
    #[test]
    fn four_keeps_its_cursor_where_it_is_drawn() {
        let mut b = board();
        let long = "x".repeat(300);
        b.set_main(vec![long.clone()]);
        b.key(Key::ch('4'));
        screen(&b);
        b.key(Key::ch('$'));
        let (_, col) = b.reader.at.unwrap();
        let cols = b.seen.borrow().cols;
        assert!(cols > 0 && col + 1 == cols, "on the last column drawn: {col} of {cols}");
        b.key(Key::ch('l'));
        assert_eq!(b.reader.at.unwrap().1, col, "no further");
        b.key(Key::ch('V'));
        assert_eq!(b.key(Key::ch('y')), Action::Copy { text: long, said: "copied 1 line".into() });
    }
    fn inbox(b: &mut Board) {
        b.set_inbox(&[
            "$1:@1.%2 tester (ai, idle) · 2 queued".into(),
            "  #5  from user  waiting 1s  first".into(),
            "  #6  from %lead  waiting 3s  second  with  gaps".into(),
        ]);
    }

    fn every_key() -> Vec<Key> {
        let mut keys: Vec<Key> = (' '..='~').map(Key::ch).collect();
        for code in [
            KeyCode::Enter,
            KeyCode::Escape,
            KeyCode::Tab,
            KeyCode::Up,
            KeyCode::Down,
            KeyCode::Left,
            KeyCode::Right,
            KeyCode::PPage,
            KeyCode::NPage,
            KeyCode::BSpace,
            KeyCode::Home,
            KeyCode::End,
        ] {
            keys.push(Key::plain(code));
        }
        keys.push(Key::with_shift(KeyCode::Tab));
        keys.extend(['b', 'f', 'u', 'd'].map(Key::ctrl));
        keys
    }

    /// Every row of a frame, without its escape sequences.
    fn screen(b: &Board) -> Vec<String> {
        let f = b.frame();
        // Rows start where the frame puts the cursor: ESC [ row ; 1 H, in order.
        let mut rows = Vec::new();
        let mut rest = f.trim_start_matches("\x1b[?25l");
        let mut n = 1;
        while let Some(r) = rest.strip_prefix(&format!("\x1b[{n};1H")) {
            let end = r.find(&format!("\x1b[{};1H", n + 1)).unwrap_or(r.len());
            rows.push(strip(&r[..end]));
            rest = &r[end..];
            n += 1;
        }
        assert!(rest.is_empty(), "every row put at its place: {rest:?}");
        assert!(!f.contains('\n'), "no line feed");
        rows
    }

    /// The chosen pane in a repository: a line with its branch and git's
    /// marks over the screen; outside one, no such line.
    #[test]
    fn the_chosen_panes_repository_shows_over_it() {
        let mut b = board();
        let mut rows = b.rows.clone();
        rows[0].git = "main ●3 ↑2".into();
        b.set_rows(rows);
        let shown = strip(&b.frame());
        assert!(shown.contains("git main ●3 ↑2"), "{shown}");
        b.key(Key::ch('j'));
        assert!(!strip(&b.frame()).contains("git main"), "the next pane is in none");
    }

    #[test]
    fn a_pane_line_reads_back() {
        let line =
            "$1:@2.%7\twork\t1.0\t%7\ttester\tai\t1\t2\trunning 3/10\tclaude\t12\t0\t/src\t99\t100\t150\t80\t24\t";
        let r = PaneRow::parse(line).unwrap();
        assert_eq!((r.id.as_str(), r.idle, r.inbox, r.doing().as_str()), ("%7", true, 2, "\"running 3/10\""));
        assert_eq!(
            (r.path.as_str(), r.pid.as_str(), r.started, r.activity, r.size.as_str()),
            ("/src", "99", 100, 150, "80x24")
        );
        assert!(!r.unheard, "a line from an older server has no such field");
        // Messages waiting on an agent never heard from: the hook it lacks,
        // before what it said; with none waiting, as before.
        let unheard = format!("{line}\t1");
        let r = PaneRow::parse(&unheard).unwrap();
        assert_eq!(r.doing(), "never said it is free: keepane setup");
        let r = PaneRow::parse(&unheard.replace("\t1\t2\t", "\t1\t0\t")).unwrap();
        assert_eq!(r.doing(), "\"running 3/10\"");
        assert_eq!(PaneRow::parse("too\tshort"), None);
        // Its repository: the branch and git's marks, after the agent's
        // nine figures; in a repository with nothing changed, the branch;
        // outside one, or from an older server, nothing.
        let agent = "\tclaude\tsonnet\t$1.20\t12k\t34%\t2.1%\t80M\t9\t3";
        let r = PaneRow::parse(&format!("{line}\t0{agent}\tmain\t●3 ↑2")).unwrap();
        assert_eq!((r.git.as_str(), r.agent.map(|a| a.model)), ("main ●3 ↑2", Some("sonnet".to_string())));
        assert_eq!(PaneRow::parse(&format!("{line}\t0{agent}\tmain\t")).unwrap().git, "main");
        assert_eq!(PaneRow::parse(&format!("{line}\t0{agent}\t\t")).unwrap().git, "");
        assert_eq!(PaneRow::parse(&format!("{line}\t0{agent}")).unwrap().git, "");
        // The server's word for what it is up to, coloured; from an older
        // server, free or busy as before.
        let r = PaneRow::parse(&format!("{line}\t0{agent}\tmain\t\ttyping")).unwrap();
        assert_eq!((r.state(), r.state_styled()), ("typing", paint("36", "typing")));
        let r = PaneRow::parse(&format!("{line}\t0{agent}\tmain\t\tno-agent")).unwrap();
        assert_eq!(r.state_styled(), paint("2", "no-agent"));
        assert_eq!(PaneRow::parse(line).unwrap().state(), "idle", "an older server: by pane_idle");
        // What its agent still runs in the background, after the state:
        // free, not done; none, or an older server: the state alone.
        let tail = "\troot@web1:2222\t\tdfine\t\t\t";
        let r = PaneRow::parse(&format!("{line}\t0{agent}\tmain\t\tidle{tail}\t2")).unwrap();
        assert_eq!((r.background, r.state_styled()), (2, format!("{} {}", paint("32", "idle"), paint("33", "▶2"))));
        let r = PaneRow::parse(&format!("{line}\t0{agent}\tmain\t\tidle{tail}\t0")).unwrap();
        assert_eq!(r.state_styled(), paint("32", "idle"));
        assert_eq!(PaneRow::parse(&format!("{line}\t0{agent}\tmain\t\tidle")).unwrap().background, 0);
        // An `ssh` in it: where it goes, in place of the program's name;
        // none, or an older server: the program.
        let ssh = PaneRow::parse(&format!("{line}\t0{agent}\tmain\t\ttyping\troot@web1:2222")).unwrap();
        assert_eq!(ssh.command, "ssh root@web1:2222");
        let none = PaneRow::parse(&format!("{line}\t0{agent}\tmain\t\ttyping\t")).unwrap();
        assert_eq!(none.command, "claude");
        assert_eq!(PaneRow::parse(line).unwrap().command, "claude");
        let q = Queued::parse("  #6  from %lead  waiting 3s  second  with  gaps").unwrap();
        assert_eq!(
            (q.id.as_str(), q.from.as_str(), q.waiting.as_str(), q.text.as_str()),
            ("6", "%lead", "3s", "second  with  gaps")
        );
        assert_eq!(Queued::parse("$1:@1.%2 tester (ai) · 2 queued"), None);
    }

    /// The one rule of what it may send: only its queries and actions, and
    /// what needs a yes never without one, whatever is pressed.
    #[test]
    fn nothing_leaves_but_its_actions_and_nothing_harmful_without_a_yes() {
        for focus in [Panel::Panes, Panel::Inbox, Panel::Tasks, Panel::Main] {
            for k in every_key() {
                let mut b = board();
                inbox(&mut b);
                b.set_tasks(&["TASK  STATUS".into(), "#5  running  x".into()]);
                b.focus = focus;
                match b.key(k) {
                    Action::Run(argv) | Action::Go(argv) => {
                        assert!(ACTIONS.contains(&argv[0].as_str()), "{focus:?} {k:?} -> {argv:?}");
                        assert!(!needs_yes(&argv), "{focus:?} {k:?} ran {argv:?} without asking");
                    }
                    _ => {}
                }
                // Whatever question it asked: only `y` goes on.
                for answer in every_key().into_iter().filter(|a| *a != Key::ch('y')) {
                    let mut again = board();
                    inbox(&mut again);
                    again.focus = focus;
                    again.key(k);
                    if again.dialog.is_some() && matches!(again.dialog, Some(Dialog::Confirm { .. })) {
                        assert_eq!(again.key(answer), Action::Redraw, "{k:?} then {answer:?}");
                    }
                }
            }
        }
        for q in [board().main_query().unwrap(), board().inbox_query().unwrap(), board().tasks_query()] {
            assert!(QUERIES.contains(&q[0].as_str()), "{q:?}");
        }
        // The chat page's [0], a group file picked: the same rule, and what
        // the page asks is all queries.
        let chat = || {
            let mut b = board();
            b.key(Key::ch('>'));
            b.chat.set_channels(r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0}]"#);
            b.chat.set_group_files(
                r#"{"group_files":[{"file":"2026-11-27/3/a.txt","name":"a.txt","size":1,"from":"lead","seq":3,"at":"","missing":"gone"}]}"#,
            );
            b.focus_on(Panel::GroupFiles);
            b
        };
        for q in chat().chat_queries() {
            assert!(QUERIES.contains(&q[0].as_str()), "{q:?}");
        }
        // (Not judged by `needs_yes` alone: a group file deleted needs one.)
        assert!(needs_yes(&owned(&["chat-group-file-rm", "general", "2026-11-27/3/a.txt"])));
        let mut asked = chat();
        assert_eq!(asked.key(Key::ch('d')), Action::Redraw, "nothing sent before the yes");
        assert!(matches!(asked.dialog, Some(Dialog::Confirm { .. })));
        for k in every_key() {
            let mut b = chat();
            match b.key(k) {
                Action::Run(argv) | Action::Go(argv) => {
                    assert!(ACTIONS.contains(&argv[0].as_str()), "{k:?} -> {argv:?}");
                    assert!(!needs_yes(&argv), "{k:?} ran {argv:?} without asking");
                }
                _ => {}
            }
            if let Some(Dialog::Confirm { argv, .. }) = &b.dialog {
                assert!(ACTIONS.contains(&argv[0].as_str()), "{k:?} asks for {argv:?}");
            }
        }
    }

    #[test]
    fn a_pane_is_sent_renamed_moded_readied_and_closed() {
        let mut b = board();
        b.key(Key::ch('j'));
        assert_eq!(b.chosen.as_deref(), Some("%2"));
        // A message, typed at the bottom.
        b.key(Key::ch('s'));
        for c in "run tests".chars() {
            b.key(Key::ch(c));
        }
        assert!(strip(&b.frame()).contains("message to %2: run tests"));
        assert_eq!(
            b.key(Key::plain(KeyCode::Enter)),
            Action::Run(owned(&["send-message", "-t", "%2", "--", "run tests"]))
        );
        // A name, starting from the one it has; Esc changes nothing.
        b.key(Key::ch('r'));
        b.key(Key::plain(KeyCode::BSpace));
        assert_eq!(b.key(Key::plain(KeyCode::Escape)), Action::Redraw);
        b.key(Key::ch('r'));
        b.key(Key::ch('2'));
        assert_eq!(
            b.key(Key::plain(KeyCode::Enter)),
            Action::Run(owned(&["rename-pane", "-t", "%2", "--", "tester2"]))
        );
        // A mode: ai at once; shell only after a yes.
        b.key(Key::ch('m'));
        assert_eq!(b.key(Key::plain(KeyCode::Enter)), Action::Run(owned(&["set-work-mode", "-t", "%2", "ai"])));
        b.key(Key::ch('m'));
        b.key(Key::ch('k'));
        assert_eq!(b.key(Key::plain(KeyCode::Enter)), Action::Redraw, "shell asks first");
        assert!(strip(&b.frame()).contains("switch %2 to shell?"));
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["set-work-mode", "-t", "%2", "shell"])));
        assert_eq!(b.key(Key::ch('R')), Action::Run(owned(&["pane-ready", "-t", "%2"])));
        assert_eq!(b.key(Key::ch('o')), Action::Go(owned(&["focus-pane", "%2"])));
        // Closing asks; no leaves it.
        assert_eq!(b.key(Key::ch('x')), Action::Redraw);
        assert!(strip(&b.frame()).contains("close %2 (tester)?"));
        assert_eq!(b.key(Key::ch('n')), Action::Redraw);
        assert_eq!(b.note.as_deref(), Some("left as it was"));
        b.key(Key::ch('x'));
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["kill-pane", "-t", "%2"])));
    }

    #[test]
    fn queued_messages_are_read_moved_and_deleted_with_a_yes() {
        let mut b = board();
        b.key(Key::ch('j'));
        assert_eq!(b.inbox_query().unwrap(), owned(&["list-messages", "-t", "%2"]));
        inbox(&mut b);
        b.key(Key::ch('2'));
        assert_eq!(b.focus, Panel::Inbox);
        b.key(Key::ch('j'));
        assert_eq!(b.key(Key::ch('t')), Action::Run(owned(&["move-message", "6", "top"])));
        assert_eq!(b.inbox_pick, 0, "the pick goes with the message to the top");
        b.inbox_pick = 1;
        assert_eq!(b.key(Key::ch('K')), Action::Run(owned(&["move-message", "6", "up"])));
        assert_eq!(b.key(Key::ch('J')), Action::Run(owned(&["move-message", "5", "down"])));
        assert_eq!(b.key(Key::ch('d')), Action::Redraw);
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["drop-message", "6"])));
        assert_eq!(b.key(Key::ch('u')), Action::Run(owned(&["drop-message", "-u"])));
        // On it: shown on the right; Enter goes there, to scroll it.
        b.inbox_pick = 0;
        b.key(Key::plain(KeyCode::Enter));
        assert_eq!((b.focus, b.tab), (Panel::Main, Tab::Detail));
        assert_eq!(b.main_query().unwrap(), owned(&["trace-message", "5", "-J"]));
        // A task likewise.
        b.set_tasks(&["TASK  STATUS   AT".into(), "#12   running  $1:@1.%2 (ai)  2s  2  run".into()]);
        b.key(Key::ch('3'));
        b.key(Key::plain(KeyCode::Enter));
        assert_eq!(b.main_query().unwrap(), owned(&["show-task", "12", "-J"]));
    }

    /// The cursor on a message or a task shows it on the right at once;
    /// back on the panes, the tab that was there. A tab picked by hand stays.
    #[test]
    fn the_cursor_shows_its_message_or_task_on_the_right() {
        let mut b = board();
        b.key(Key::ch('j'));
        inbox(&mut b);
        assert_eq!(b.tab, Tab::Screen);
        b.key(Key::ch('2'));
        assert_eq!((b.focus, b.tab), (Panel::Inbox, Tab::Detail), "no Enter needed");
        assert_eq!(b.main_query().unwrap(), owned(&["trace-message", "5", "-J"]));
        b.key(Key::ch('j'));
        assert_eq!(b.main_query().unwrap(), owned(&["trace-message", "6", "-J"]), "it follows the cursor");
        b.key(Key::ch('1'));
        assert_eq!((b.focus, b.tab), (Panel::Panes, Tab::Screen), "back to the screen");
        // A tab changed by hand while on the list stays.
        b.key(Key::ch('2'));
        assert_eq!(b.tab, Tab::Detail);
        b.key(Key::ch(']'));
        b.key(Key::ch(']'));
        assert_eq!(b.tab, Tab::Scrollback);
        b.key(Key::ch('1'));
        assert_eq!(b.tab, Tab::Scrollback);
        // Tasks likewise.
        b.set_tasks(&[
            "TASK  STATUS   AT".into(),
            "#12   running  $1:@1.%2 (ai)  2s  2  run".into(),
            "#9    done     -  1s  1  ls".into(),
        ]);
        b.key(Key::ch('3'));
        assert_eq!(b.main_query().unwrap(), owned(&["show-task", "12", "-J"]));
        b.key(Key::ch('j'));
        assert_eq!(b.main_query().unwrap(), owned(&["show-task", "9", "-J"]));
        // An inbox emptied under the cursor: nothing to follow, nothing breaks.
        b.key(Key::ch('2'));
        b.set_inbox(&[]);
        assert!(strip(&b.frame()).contains("nothing queued"));
    }

    /// The Detail tab lays a record out: a message's stage, who to whom, its
    /// steps, then Text and Output apart (a line `output:` in the text stays
    /// text); a task's steps, joined.
    #[test]
    fn a_message_and_a_task_read_as_laid_out() {
        let mut b = board();
        b.key(Key::ch('j'));
        inbox(&mut b);
        b.key(Key::ch('2'));
        let msg = serde_json::json!({
            "id": 5, "task": 5, "hop": 0, "stage": "done", "from": "user", "name": null,
            "to": "$1:@1.%2", "via": "shell", "re": null, "sent": "12:00:01", "delivered": "12:00:02",
            "read": false, "ended": "12:00:03", "queued": "1s", "took": "1s", "ok": true, "why": null,
            "text": "echo one\noutput:\necho two", "output": "one\ntwo", "cut": false
        });
        b.set_main(vec![msg.to_string()]);
        let screen = strip(&b.frame());
        for want in [
            "Message #5",
            " done ",
            "task #5",
            "from  user",
            "tester %2",
            "via shell",
            "● sent",
            "● delivered",
            "● done",
            "took 1s",
            "✓ ok",
            "Text ─",
            "Output ─",
        ] {
            assert!(screen.contains(want), "{want}:\n{screen}");
        }
        let text_at = screen.find("Text ─").unwrap();
        let out_at = screen.find("Output ─").unwrap();
        let inside = &screen[text_at..out_at];
        assert!(inside.contains("output:") && inside.contains("echo two"), "the text whole, before Output:\n{screen}");
        assert!(screen[out_at..].contains("two"));
        // Colour: the stage on green, nothing raw left.
        assert!(b.frame().contains("\x1b[1;30;42m done "));
        assert!(!screen.contains("{\"id\""), "no JSON shown");
        // A task.
        b.set_tasks(&["TASK  STATUS   AT".into(), "#12   failed   -  2s  2  review it".into()]);
        b.key(Key::ch('3'));
        let step = |id: u64, stage: &str, ok: bool| {
            serde_json::json!({
                "id": id, "task": 12, "hop": 0, "stage": stage, "from": "user", "name": null, "to": "$1:@1.%2",
                "via": "shell", "re": null, "sent": "12:00:01", "delivered": "12:00:01", "read": false,
                "ended": "12:00:02", "queued": "0ms", "took": "1s", "ok": ok, "why": null,
                "text": format!("step {id}"), "output": "first line\nsecond", "cut": false
            })
        };
        b.set_main(vec![serde_json::Value::Array(vec![step(12, "done", true), step(13, "failed", false)]).to_string()]);
        let screen = strip(&b.frame());
        for want in [
            "Task #12",
            " failed ",
            "2 steps",
            "review it",
            "#12",
            "#13",
            "user → tester %2",
            "step 12",
            "→ first line",
            "✗",
        ] {
            assert!(screen.contains(want), "{want}:\n{screen}");
        }
        // An error instead of a record: shown as it came.
        b.set_main(vec!["no task #99".into()]);
        assert!(strip(&b.frame()).contains("no task #99"));
    }

    /// `g` / `G` (and Home / End) go to the first / last row of whichever
    /// list has the focus, as they go to the top / bottom on the right.
    #[test]
    fn g_and_shift_g_go_to_the_first_and_last_row() {
        let mut b = board();
        inbox(&mut b);
        b.set_tasks(&["#1  running  one".into(), "#2  done  two".into(), "#3  failed  three".into()]);
        for (last, first) in [(Key::ch('G'), Key::ch('g')), (Key::plain(KeyCode::End), Key::plain(KeyCode::Home))] {
            b.focus = Panel::Panes;
            b.key(last);
            assert_eq!(b.chosen_row().unwrap().id, "%3", "{last:?}");
            b.key(first);
            assert_eq!(b.chosen_row().unwrap().id, "%1", "{first:?}");
            b.focus = Panel::Tasks;
            b.key(last);
            assert_eq!(b.task_pick, 2);
            b.key(first);
            assert_eq!(b.task_pick, 0);
        }
        // The inbox is the chosen pane's: %2 has the two messages.
        b.focus = Panel::Panes;
        b.key(Key::ch('j'));
        inbox(&mut b);
        b.focus = Panel::Inbox;
        b.key(Key::ch('Ｇ'));
        assert_eq!(b.inbox_pick, 1, "Ｇ from an input method is G");
        b.key(Key::ch('g'));
        assert_eq!(b.inbox_pick, 0);
        assert!(strip(&b.frame()).contains("g/G first/last"), "the bottom line says so");
    }

    /// With a Chinese input method on: `】` is `]` (the next tab), `ｑ` is
    /// `q`; a message being typed keeps its `【` as typed.
    #[test]
    fn full_width_keys_are_the_boards_keys_but_text_stays() {
        let mut b = board();
        b.focus = Panel::Main;
        b.key(Key::ch('】'));
        assert_eq!(b.tab, Tab::Scrollback, "】 went to the next tab");
        b.focus = Panel::Panes;
        b.key(Key::ch('ｓ'));
        for c in "【急】ｔｅｓｔ".chars() {
            b.key(Key::ch(c));
        }
        let sent = b.key(Key::plain(KeyCode::Enter));
        assert!(
            matches!(&sent, Action::Run(argv) if argv.last().map(String::as_str) == Some("【急】ｔｅｓｔ")),
            "the message as typed: {sent:?}"
        );
        assert!(matches!(b.key(Key::ch('ｑ')), Action::Quit));
    }

    #[test]
    fn panels_and_tabs_are_gone_through() {
        let mut b = board();
        let order: Vec<Panel> = (0..5)
            .map(|_| {
                b.key(Key::plain(KeyCode::Tab));
                b.focus
            })
            .collect();
        assert_eq!(order, [Panel::Inbox, Panel::Tasks, Panel::Main, Panel::Files, Panel::Panes]);
        b.key(Key::with_shift(KeyCode::Tab));
        assert_eq!(b.focus, Panel::Files);
        b.key(Key::ch('1'));
        b.key(Key::ch('4'));
        assert_eq!(b.focus, Panel::Main);
        b.key(Key::ch('h'));
        assert_eq!(b.focus, Panel::Panes, "h goes back to the left panel it came from");
        b.key(Key::ch('3'));
        b.key(Key::ch('l'));
        b.key(Key::ch('h'));
        assert_eq!(b.focus, Panel::Tasks);
        for (k, want) in [(']', "capture-pane"), (']', "list-events"), ('[', "capture-pane"), ('[', "capture-pane")] {
            b.key(Key::ch(k));
            assert_eq!(b.main_query().unwrap()[0], want, "{:?}", b.tab);
        }
        assert_eq!(b.tab, Tab::Screen);
        assert!(b.main_query().unwrap().contains(&"-e".to_string()), "the screen with its colours");
        // The filter narrows the panes; the chosen one follows.
        b.key(Key::ch('/'));
        for c in "ops".chars() {
            b.key(Key::ch(c));
        }
        b.key(Key::plain(KeyCode::Enter));
        assert_eq!(b.chosen_row().unwrap().id, "%3");
        assert!(strip(&b.frame()).contains("[1] Panes  1 · 0 busy"));
    }

    /// Whatever the size, every row is exactly the window's width, nothing
    /// panics, and what fits is there.
    #[test]
    fn every_size_draws_rows_of_the_window_width() {
        for (cols, rows) in [(120, 32), (80, 24), (69, 20), (40, 10), (12, 7), (11, 5), (1, 1), (0, 0), (300, 90)] {
            for focus in [Panel::Panes, Panel::Main] {
                let mut b = board();
                inbox(&mut b);
                b.set_tasks(&["#1  running  a very long title ".repeat(8)]);
                b.set_main(vec!["\x1b[31mred\x1b[0m 中文字符 wide".repeat(10), "\x1b]0;title\x07plain".into()]);
                b.resize(cols, rows);
                b.focus = focus;
                // The same board, the same bytes.
                assert_eq!(b.frame(), b.frame());
                let lines = screen(&b);
                assert_eq!(lines.len(), usize::from(rows).max(1), "{cols}x{rows}");
                for l in &lines {
                    assert_eq!(width_of(l), usize::from(cols), "{cols}x{rows} {focus:?}: {l:?}");
                }
            }
        }
        let b = board();
        let text = screen(&b).join("\n");
        for want in [
            "[1] Panes  3 · 1 busy · 2 queued",
            "[2] Inbox %lead",
            "[3] Tasks",
            "[4] %1 lead · ai · busy",
            "Screen  Scrollback  Events  Trace  Git  Detail",
            "pid 4242 · up 16m · quiet 1m",
            "tester",
        ] {
            assert!(text.contains(want), "{want}:\n{text}");
        }
        // Narrower: the title whole on the border, every tab on the row
        // under it, closer, then by short names.
        let at = |w: usize| b.main_box(Rect { x: 0, y: 0, w, h: 8 }).iter().map(|l| strip(l)).collect::<Vec<_>>();
        assert!(at(40)[0].contains("[4] %1 lead · ai · busy"), "{:?}", at(40));
        assert!(at(120)[1].contains("Screen  Scrollback  Events  Trace  Git  Detail"), "{:?}", at(120));
        assert!(at(43)[1].contains("Screen Scrollback Events Trace Git Detail"), "{:?}", at(43));
        assert!(at(42)[1].contains("Screen Back Ev Trace Git Det"), "{:?}", at(42));
        assert!(at(30)[1].contains("Screen Back Ev Trace Git Det"), "{:?}", at(30));
    }

    /// A pane's agent: its cost and context in the table, all of it over
    /// the chosen pane, the costs summed in the title; a line without the
    /// fields (an older server) or with none (no agent) has no agent.
    #[test]
    fn agents_show_their_cost_and_context() {
        let line = "$1:@2.%7\twork\t1.0\t%7\ttester\tai\t1\t0\t\tclaude\t\t0\t/src\t99\t100\t150\t80\t24\t\t0";
        assert_eq!(PaneRow::parse(line).unwrap().agent, None, "an older server");
        let none = format!("{line}\t\t\t\t\t\t\t\t\t");
        assert_eq!(PaneRow::parse(&none).unwrap().agent, None, "no agent");
        let with = format!("{line}\tclaude\tclaude-opus-5-5\t$2.10\t1.2M\t34%\t12%\t812M\t42\t10");
        let a = PaneRow::parse(&with).unwrap().agent.unwrap();
        assert_eq!((a.kind.as_str(), a.cost.as_str(), a.dollars()), ("claude", "$2.10", Some(2.1)));
        assert_eq!(strip(&a.short()), "claude $2.10 34%");
        let unknown = AgentRow { kind: "codex".into(), ..AgentRow::default() };
        assert_eq!(
            (strip(&unknown.short()).as_str(), unknown.dollars()),
            ("codex", None),
            "nothing known, nothing said"
        );
        let partial = AgentRow { cost: "$1.25+".into(), ..AgentRow::default() };
        assert_eq!(partial.dollars(), Some(1.25), "at least: counted in the total");
        let mut b = board();
        b.resize(200, 30);
        let mut rows = b.rows.clone();
        rows[0].agent = Some(a.clone());
        rows[1].agent = Some(AgentRow { cost: "$0.40".into(), ..a.clone() });
        rows[2].agent = Some(unknown);
        b.set_rows(rows);
        let text = screen(&b).join("\n");
        for want in [
            "[1] Panes  3 · $2.50 · 1 busy · 2 queued",
            "claude $2.10 34%",
            "claude claude-opus-5-5 · $2.10 · context 34% · 1.2M tokens · cpu 12% · mem 812M · 42 tools · 10 turns",
        ] {
            assert!(text.contains(want), "{want}:\n{text}");
        }
        assert!(b.rows[2].matches("codex") && b.rows[0].matches("opus"), "found by agent and model");
    }

    /// Panes all unnamed and `normal`: those columns are left out, and in
    /// a narrow popup each agent's cost and context still show.
    #[test]
    fn a_narrow_board_keeps_room_for_the_agents() {
        let mut b = board();
        let agent =
            AgentRow { kind: "claude".into(), cost: "$0.58".into(), context: "9%".into(), ..AgentRow::default() };
        let mut rows = b.rows.clone();
        for r in &mut rows {
            r.name.clear();
            r.mode = "normal".into();
            r.agent = Some(agent.clone());
        }
        b.set_rows(rows);
        // The popup in a 96x26 terminal: prefix v opens it at 90%, inside
        // its own border (86 - 2 by 23 - 2).
        b.resize(84, 21);
        let text = screen(&b).join("\n");
        assert_eq!(text.matches("claude $0.58 9%").count(), 3, "{text}");
        // Named or moded panes keep their columns, as before.
        let b = board();
        let text = screen(&b).join("\n");
        assert!(text.contains("lead") && text.contains(" ai "), "{text}");
    }

    /// Readable at a glance: the columns are named over them, a blank is a
    /// blank (no `·` or `-` standing for nothing), and each colour says one
    /// thing: free, busy, the mode, messages waiting, how full a context is.
    #[test]
    fn the_board_says_what_its_columns_and_colours_are() {
        let mut b = board();
        b.resize(200, 30);
        let text = screen(&b).join("\n");
        assert!(text.contains("pane   name   mode state inbox quiet  running"), "{text}");
        // The pane rows of the left panel (between its borders).
        // (The machine's column is left of them at this width.)
        let rows: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with('│'))
            .filter_map(|l| l.split('│').find(|s| s.contains(" %") && !s.contains('─')))
            .collect();
        assert_eq!(rows.len(), 3, "{text}");
        assert!(rows.iter().all(|l| !l.contains(" · ") && !l.contains(" - ")), "{rows:#?}");
        // The picked row is reversed, its colours gone: pick one that has none.
        b.chosen = Some("%3".into());
        let f = b.frame();
        for (sgr, what) in [
            ("32m", "idle"),
            ("33m", "busy"),
            ("35m", "ai"),
            ("1;34m", "2"),
            ("1;34m", "[1]"),
            ("1;34m", "work"),
            ("1;36m", "j/k"),
            ("1;36m", "Tab/01234"),
        ] {
            assert!(f.contains(&format!("\x1b[{sgr}{what}\x1b[0m")), "{what} in \\x1b[{sgr}");
        }
        assert_eq!(paint_context("12%"), "\x1b[32m12%\x1b[0m");
        assert_eq!(paint_context("60%"), "\x1b[33m60%\x1b[0m");
        assert_eq!(paint_context("80%"), "\x1b[31m80%\x1b[0m");
        assert_eq!(paint_context("340k"), "340k", "a size, not a share: plain");
        assert_eq!(paint("1", ""), "", "no text, no codes");
        for (w, long) in [
            ("85ms", false),
            ("7.3s", false),
            ("59s", false),
            ("1m", true),
            ("4m05s", true),
            ("2h13m", true),
            ("3d2h", true),
        ] {
            assert_eq!(waited_long(w), long, "{w}");
        }
        // The inbox says which field is which.
        inbox(&mut b);
        let text = screen(&b).join("\n");
        assert!(text.contains("#5 from user · 1s · first"), "{text}");
    }

    /// Named agent panes in `ai` mode with messages waiting, in the popup
    /// of a 96x26 terminal: the least needed columns go, each agent's cost
    /// and context stay whole.
    #[test]
    fn a_popup_drops_columns_before_the_agents_figures() {
        let mut b = board();
        let agent =
            AgentRow { kind: "claude".into(), cost: "$2.10".into(), context: "34%".into(), ..AgentRow::default() };
        let mut rows = b.rows.clone();
        for r in &mut rows {
            r.agent = Some(agent.clone());
        }
        b.set_rows(rows);
        b.resize(84, 21);
        let text = screen(&b).join("\n");
        assert_eq!(text.matches("claude $2.10 34%").count(), 3, "{text}");
        assert!(text.contains("pane   name   state  running"), "quiet, mode and inbox go first: {text}");
        assert!(text.contains("lead") && text.contains("busy"), "name and state stay: {text}");
        // Wide: every column.
        b.resize(200, 30);
        assert!(screen(&b).join("\n").contains("quiet  running"));
        // Panes running short things (`pwsh`) leave the room to the other
        // columns: messages waiting still show in the popup.
        let mut b = board();
        b.resize(84, 21);
        let text = screen(&b).join("\n");
        assert!(text.contains("inbox") && text.contains("running"), "{text}");
        // A `normal` pane's title has no placeholders for its mode and state.
        b.chosen = Some("%3".into());
        let text = screen(&b).join("\n");
        assert!(text.contains("[4] %3 ─") && !text.contains("normal ·"), "{text}");
    }

    /// From 150 columns the machine's column is leftmost, 30 wide, the rest
    /// laid out beside it as it would be without; below, none. Its lines
    /// once read; every row still the window's width.
    #[test]
    fn the_machine_column_is_leftmost_when_there_is_room() {
        let mut b = board();
        b.resize(149, 30);
        assert!(b.layout().machine.is_none() && !b.shows_machine());
        assert_eq!(b.layout().panes.map(|r| r.x), Some(0));
        b.resize(150, 30);
        let l = b.layout();
        // [0] Files over it, the machine as tall as its lines (one, before
        // it is read: 3 with its borders).
        assert_eq!(l.files, Some(Rect { x: 0, y: 0, w: 30, h: 26 }));
        assert_eq!(l.machine, Some(Rect { x: 0, y: 26, w: 30, h: 3 }));
        assert_eq!((l.panes.map(|r| r.x), l.main.map(|r| r.x)), (Some(30), Some(30 + 60)));
        let t0 = std::time::Instant::now();
        let reading = |busy: u64| crate::sysinfo::Counters {
            cores: vec![(busy, busy * 2 + 1000)],
            memory: Some((8 << 30, 2 << 30)),
            ..Default::default()
        };
        let sys = crate::sysinfo::System { uptime: 3600, ..Default::default() };
        b.machine.sample(reading(0), t0, sys.clone(), "box".into());
        b.machine.sample(reading(500), t0 + Duration::from_secs(1), sys, "box".into());
        let text = screen(&b).join("\n");
        assert!(text.contains("╭─System") && text.contains("box up 1h") && text.contains("MEM"), "{text}");
        assert!(text.contains("╭─[0] Files"), "{text}");
        // Read, it takes the rows its lines want, Files the rest.
        let (f, m) = (b.layout().files.unwrap(), b.layout().machine.unwrap());
        assert_eq!((f.h + m.h, m.y), (29, f.h));
        assert_eq!(m.h, b.machine.lines(28).len() + 2, "as many rows as it has lines");
        for cols in [150u16, 151, 180, 240] {
            b.resize(cols, 30);
            assert!(screen(&b).iter().all(|l| width_of(l) == usize::from(cols)), "{cols}");
        }
        // Narrow and the main panel focused: the machine's column stays out
        // of the way below 150, beside it from 150.
        b.focus = Panel::Main;
        b.resize(60, 20);
        assert!(b.layout().machine.is_none());
    }

    /// The Git tab is read by the board itself, not asked of the server;
    /// it is between Trace and Detail, read from the top.
    #[test]
    fn the_git_tab_is_read_here_from_the_top() {
        let mut b = board();
        b.tab = Tab::Trace;
        b.switch_tab(1);
        assert_eq!(b.tab, Tab::Git);
        assert_eq!(b.main_query(), None, "nothing asked of the server");
        assert!(!b.tab.read_up());
        let dir = std::env::temp_dir().join(format!("keepane-board-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let mut rows = b.rows.clone();
        rows[0].path = dir.to_string_lossy().into_owned();
        b.set_rows(rows);
        b.chosen = Some("%1".into());
        let lines: Vec<String> = b.local_main(None).unwrap().iter().map(|l| strip(l)).collect();
        assert!(lines[0].contains("not in a git repository") && lines.iter().any(|l| l.contains("sub/")), "{lines:?}");
        b.switch_tab(1);
        assert_eq!((b.tab, b.local_main(None)), (Tab::Detail, None), "another tab: the server's");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One pane with a long name, in a panel too narrow for it: the name
    /// column is cut (the long one ends in `…`), not dropped, so the other
    /// panes' names still show whole. The long name costs the names at
    /// most what 8 columns cost: they show from 2 columns wider at most.
    #[test]
    fn a_long_name_cuts_the_name_column_not_every_name() {
        let long = "a-very-long-name-for-the-tester-pane";
        let mut b = board();
        let mut rows = b.rows.clone();
        rows[1].name = long.into();
        b.set_rows(rows);
        b.resize(84, 21);
        let text = screen(&b).join("\n");
        assert!(text.contains("lead") && text.contains("a-very-") && text.contains('…'), "{text}");
        assert!(!text.contains(long), "{text}");
        // Wide: the whole name, nothing cut.
        b.resize(220, 30);
        let text = screen(&b).join("\n");
        assert!(text.contains(long) && !text.lines().any(|l| l.contains("a-very") && l.contains('…')), "{text}");
        // The narrowest table that still has the names, with the long name
        // and without it.
        let narrowest = |b: &Board| {
            (0..=200).find(|w| {
                let (_, heading, table) = b.pane_table(30, *w);
                let named = heading.is_some_and(|h| strip(&h).contains("name"));
                assert_eq!(named, table.iter().any(|(_, l)| strip(l).contains("lead")), "{w}: heading and names");
                named
            })
        };
        let with_long = narrowest(&b).expect("the names show at some width");
        let short = narrowest(&board()).expect("the names show at some width");
        assert!(with_long <= short + 2, "long {with_long}, short {short}");
    }

    /// The board's own format, as the server fills it, reads back: the
    /// agent's figures land in their fields.
    #[test]
    fn its_format_reads_back_with_the_agent() {
        let ctx = crate::format::Context {
            pane_id: 7,
            agent: "codex".into(),
            agent_model: "gpt-5.5".into(),
            agent_cost: "$0.06".into(),
            agent_tokens: "27k".into(),
            agent_context: "5%".into(),
            agent_cpu: "3%".into(),
            agent_mem: "120M".into(),
            agent_tools: "4".into(),
            agent_turns: "2".into(),
            pane_machine: "10.0.0.2:7681".into(),
            pane_host: "macbook.local".into(),
            pane_watch: "raqs@desk".into(),
            pane_ssh_host: "web1".into(),
            ..Default::default()
        };
        let segs = crate::format::expand(
            PANE_FORMAT,
            &ctx,
            &mut crate::format::ShellCache::default(),
            Default::default(),
            chrono::Local::now(),
        );
        let r = PaneRow::parse(&crate::format::plain(&segs)).unwrap();
        assert_eq!((r.id.as_str(), r.machine.as_str(), r.host.as_str()), ("%7", "10.0.0.2:7681", "macbook.local"));
        assert_eq!(r.command, "watch raqs@desk", "a watch says whose pane it shows");
        let a = r.agent.unwrap();
        let got = [&a.kind, &a.model, &a.cost, &a.tokens, &a.context, &a.cpu, &a.mem, &a.tools, &a.turns];
        assert_eq!(got, ["codex", "gpt-5.5", "$0.06", "27k", "5%", "3%", "120M", "4", "2"]);
        let line = strip(&a.line());
        assert_eq!(line, "codex gpt-5.5 · $0.06 · context 5% · 27k tokens · cpu 3% · mem 120M · 4 tools · 2 turns");
        // An agent whose counts are not known (Cursor): its line leaves
        // them out, word and all.
        let cursor = AgentRow { kind: "cursor".into(), cpu: "0%".into(), mem: "6M".into(), ..AgentRow::default() };
        assert_eq!(strip(&cursor.line()), "cursor · cpu 0% · mem 6M");
        let none = crate::format::Context { pane_id: 8, ..Default::default() };
        let segs = crate::format::expand(
            PANE_FORMAT,
            &none,
            &mut crate::format::ShellCache::default(),
            Default::default(),
            chrono::Local::now(),
        );
        assert_eq!(PaneRow::parse(&crate::format::plain(&segs)).unwrap().agent, None);
    }

    /// Panes of other machines (sessions copied here): the table is by
    /// machine, this one first, each heading its name and address, its
    /// sessions under it without their `@host:port`; one machine alone has
    /// the table as before.
    #[test]
    fn the_panes_are_by_machine_when_there_are_more_than_one() {
        let on = |r: PaneRow, machine: &str, host: &str| PaneRow { machine: machine.into(), host: host.into(), ..r };
        let mac = "10.0.0.2:7681";
        let mut b = Board::new(160, 40);
        b.now = 2_000;
        b.set_web("serving http://100.64.0.1:7681/#k=abc · since 14:02 · 0 connected");
        assert_eq!(b.address.as_deref(), Some("100.64.0.1:7681"));
        // Copied sessions come where the server has them: among this
        // machine's.
        b.set_rows(vec![
            on(row("%1", "work", "lead", "ai", false, 0), "", "desk"),
            on(row("%9", &format!("Dfine@{mac}"), "raqs", "normal", false, 0), mac, "macbook.local"),
            on(row("%3", "ops", "", "normal", false, 0), "", "desk"),
            on(row("%12", "x@10.0.0.3:7681", "", "normal", false, 0), "10.0.0.3:7681", ""),
        ]);
        let (_, _, table) = b.pane_table(30, 160);
        let lines: Vec<String> = table.iter().map(|(_, l)| strip(l).trim_end().to_string()).collect();
        let heads: Vec<&str> =
            table.iter().zip(&lines).filter(|((id, _), _)| id.is_none()).map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            heads,
            [
                "desk 100.64.0.1:7681 · this machine",
                "  work",
                "  ops",
                "macbook.local 10.0.0.2:7681",
                "  Dfine",
                // Its name not said yet: its address.
                "10.0.0.3:7681",
                "  x",
            ],
            "{lines:#?}"
        );
        let ids: Vec<&str> = table.iter().filter_map(|(id, _)| id.as_deref()).collect();
        assert_eq!(ids, ["%1", "%3", "%9", "%12"], "each pane under its machine");
        // j goes down the table as drawn.
        b.chosen = Some("%3".into());
        b.key(Key::ch('j'));
        assert_eq!(b.chosen_row().unwrap().id, "%9");
        // Not served: this machine's heading says only that it is this one.
        b.set_web("");
        let (_, _, table) = b.pane_table(30, 160);
        assert_eq!(strip(&table[0].1), "desk this machine");
        // A long name is cut in a heading, so that its address stays in it.
        let long = "sat12-bq155-608590f5-b79a-4c93-a7e7-4b9a4862ec22-865F5B681961.local";
        b.rows[2] = on(b.rows[2].clone(), mac, long);
        let (_, _, table) = b.pane_table(30, 160);
        let heads: Vec<String> =
            table.iter().filter(|(id, _)| id.is_none()).map(|(_, l)| strip(l).trim_end().to_string()).collect();
        assert!(heads.contains(&"sat12-bq155-608590f5-b7… 10.0.0.2:7681".to_string()), "{heads:#?}");
        b.rows[2] = on(b.rows[2].clone(), mac, "macbook.local");
        // A filter by the machine's name keeps its panes, which are then one
        // machine's: no headings.
        b.filter = "macbook".into();
        let (_, _, table) = b.pane_table(30, 160);
        let lines: Vec<String> = table.iter().map(|(_, l)| strip(l).trim_end().to_string()).collect();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], format!("Dfine@{mac}"));
        // One machine alone: the table as before, no heading.
        let (_, _, table) = board().pane_table(30, 160);
        assert_eq!(strip(&table[0].1), "work");
    }

    /// While the phones' page is served, the pane panel says how many are
    /// on it; off, nothing.
    #[test]
    fn the_phones_on_the_web_page_are_counted() {
        let mut b = board();
        b.resize(200, 30);
        b.set_web("serving http://192.168.1.5:7681/#k=abc · read-only · since 14:02 · 2 connected\n  192.168.1.20 ...");
        assert_eq!(b.web, Some(2));
        let text = screen(&b).join("\n");
        assert!(text.contains("[1] Panes  3 · 1 busy · 2 queued · web 2 connected"), "{text}");
        for off in ["off: `keepane web` starts it", "", "serving nonsense"] {
            b.set_web(off);
            assert_eq!(b.web, None, "{off}");
        }
        assert!(!screen(&b).join("\n").contains("web "));
    }

    #[test]
    fn narrow_windows_show_one_side() {
        let mut b = board();
        b.resize(60, 20);
        assert!(screen(&b).join("\n").contains("[1] Panes") && !screen(&b).join("\n").contains("[0] "));
        b.key(Key::ch('4'));
        let text = screen(&b).join("\n");
        assert!(text.contains("[4] %1") && !text.contains("[1] Panes"), "{text}");
        // [0]: in place of the left column, while focused.
        b.key(Key::ch('0'));
        let text = screen(&b).join("\n");
        assert!(text.contains("[0] Files") && !text.contains("[1] Panes"), "{text}");
        b.key(Key::ch('1'));
        assert!(!screen(&b).join("\n").contains("[0] Files"));
    }

    /// `[0] Files`: the chosen pane's directory, walked with h/j/k/l; what
    /// is under the cursor shows on the right (a directory's entries, a
    /// file's lines), read here; on a file, l scrolls it, h comes back;
    /// leaving, the tab that was there comes back. The mouse picks too.
    #[test]
    fn files_walk_the_chosen_panes_directory_and_show_what_is_picked() {
        assert_eq!(tail("~/a/long/path/here", 9), "…ath/here");
        assert_eq!(tail("short", 9), "short");
        assert_eq!(tail("/中文/目录", 6), "…/目录");
        let dir = std::env::temp_dir().join(format!("keepane-board-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), "hello there\n").unwrap();
        std::fs::write(dir.join(".dot"), "").unwrap();
        let mut b = board();
        b.resize(160, 30);
        b.rows[0].path = dir.to_string_lossy().into_owned();
        b.chosen = Some("%1".into());
        let tab = b.tab;
        b.key(Key::ch('0'));
        assert_eq!((b.focus, b.files.dir.as_deref()), (Panel::Files, Some(dir.as_path())));
        let text = screen(&b).join("\n");
        assert!(text.contains("sub/"), "listed on the left");
        // Marked by its kind: the directory under the cursor, its entries
        // on the right, an open folder.
        assert!(text.contains("📂 sub/") && text.contains("📄 a.txt"), "{text}");
        // A file's size whole beside it (the row's marker takes a column).
        assert!(text.contains("12B│"), "{text}");
        // The end of the path in the title, which says where: its start goes.
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let title = screen(&b)[0].chars().take(30).collect::<String>();
        assert!(title.contains("[0] Files …") && title.contains(&name[name.len() - 8..]), "{title}");
        // The directory under the cursor, on the right.
        assert_eq!((b.tab, b.detail.clone()), (Tab::Detail, Some(Detail::File(dir.join("sub")))));
        assert_eq!(b.main_query(), None, "read here, not asked of the server");
        let shown = b.local_main(None).unwrap().iter().map(|l| strip(l)).collect::<Vec<_>>();
        assert!(shown[1].contains("0 directories, 0 files"), "{shown:?}");
        // A file: its lines.
        b.key(Key::ch('j'));
        b.set_main(b.local_main(None).unwrap());
        assert!(screen(&b).join("\n").contains("1 hello there"), "{}", screen(&b).join("\n"));
        assert!(screen(&b).join("\n").contains("📁 sub/"), "off the cursor, shut again");
        // `dashboard-icons nerd`: a Nerd Font's.
        b.files.icons = files::Icons::Nerd;
        b.key(Key::ch('k'));
        let text = screen(&b).join("\n");
        assert!(text.contains("\u{f07c} sub/") && text.contains("\u{f15c} a.txt"), "{text}");
        b.files.icons = files::Icons::Emoji;
        // Page 2 (the chat): its [0] is the group files (on [0], the focus
        // goes to them), so no folder is listed; back on page 1, [0] is the
        // pane's directory again, the folder open.
        b.key(Key::ch('>'));
        assert_eq!((b.page, b.focus), (2, Panel::GroupFiles));
        let text = screen(&b).join("\n");
        assert!(text.contains("[0] Group files") && !text.contains("sub/"), "{text}");
        assert_eq!(b.local_main(None), None, "page 2 reads no file");
        b.key(Key::ch('<'));
        assert_eq!(b.focus, Panel::Files);
        assert!(screen(&b).join("\n").contains("📂 sub/"));
        b.key(Key::ch('j'));
        // l on a file: its preview takes the keys; h comes back.
        b.key(Key::ch('l'));
        assert_eq!((b.focus, b.tab), (Panel::Main, Tab::Detail));
        b.key(Key::ch('h'));
        assert_eq!(b.focus, Panel::Files);
        // Into the directory and back up, the cursor on it.
        b.key(Key::ch('k'));
        b.key(Key::ch('l'));
        assert_eq!((b.focus, b.files.dir.as_deref()), (Panel::Files, Some(dir.join("sub").as_path())));
        b.key(Key::ch('h'));
        assert_eq!(b.files.picked(), Some(dir.join("sub")));
        // Hidden entries, by hand; the keys' line says which way it is.
        assert!(!b.files.entries.iter().any(|e| e.name == ".dot"));
        assert!(strip(&b.foot()).contains(". show hidden"));
        b.key(Key::ch('.'));
        assert!(b.files.entries.iter().any(|e| e.name == ".dot"));
        assert!(strip(&b.foot()).contains(". hide hidden"));
        let title = screen(&b)[0].chars().take(30).collect::<String>();
        assert!(title.contains(&name[name.len() - 8..]), "the path still in the title: {title}");
        // The mouse: a click on the third row picks it.
        let r = b.layout().files.unwrap();
        b.mouse(&MouseRecord { x: (r.x + 2) as i16, y: (r.y + 3) as i16, buttons: 1, ctrl: 0, flags: 0 });
        assert_eq!((b.focus, b.files.pick), (Panel::Files, 2));
        // The entry under the cursor gone (no key since): the right side
        // follows the cursor where it is now.
        b.files.pick = b.files.entries.iter().position(|e| e.name == "a.txt").unwrap();
        b.key(Key::ch('k'));
        b.key(Key::ch('j'));
        assert_eq!(b.detail, Some(Detail::File(dir.join("a.txt"))));
        std::fs::remove_file(dir.join("a.txt")).unwrap();
        b.refresh_files();
        assert!(matches!(&b.detail, Some(Detail::File(p)) if p != &dir.join("a.txt")), "{:?}", b.detail);
        // A pane of another machine (`#{pane_machine}`) is in a directory
        // there: browsed there, asked of it; nothing here is read (its path
        // here is another directory, with a file this machine has).
        b.rows[0].machine = "10.0.0.2:7681".into();
        b.rows[0].host = "mac".into();
        b.rows[0].path = r"D:\there".into();
        b.refresh_files();
        assert_eq!(b.files.query().unwrap(), owned(&["list-dir", "-a", "-t", &b.rows[0].id.clone(), r"D:\there"]));
        assert!(b.files.entries.is_empty(), "not read here");
        b.set_files_listing(0, r#"{"entries":[{"name":"notes.md","dir":false,"size":9}],"more":0}"#, "");
        assert_eq!(b.files.entries[0].name, "notes.md");
        assert_eq!(b.detail, Some(Detail::File(r"D:\there\notes.md".into())), "the right side follows it");
        // Its file and its repository, read there too.
        let q = b.main_query().unwrap();
        assert_eq!((q[0].as_str(), q.last().unwrap().as_str()), ("preview-file", r"D:\there\notes.md"));
        assert!(q.contains(&"-t".to_string()) && b.local_main(None).is_none(), "{q:?}");
        b.key(Key::ch('S'));
        assert!(b.dialog.is_none() && b.note.as_deref().unwrap_or_default().contains("shared there"));
        b.key(Key::ch('1'));
        b.tab = Tab::Git;
        let q = b.main_query().unwrap();
        assert!(q[0] == "git-view" && q.contains(&"-t".to_string()), "{q:?}");
        assert!(q.contains(&r"D:\there".to_string()) && b.local_main(None).is_none(), "{q:?}");
        b.tab = Tab::Screen;
        b.key(Key::ch('0'));
        // Back to this machine's: read here, nothing asked.
        b.rows[0].machine.clear();
        b.rows[0].path = dir.join("sub").to_string_lossy().into_owned();
        b.refresh_files();
        assert!(b.files.query().is_none());
        assert_eq!(b.files.dir.as_deref(), Some(dir.join("sub").as_path()), "this machine's: followed");
        // Away to the panes: the tab that was there.
        b.key(Key::ch('1'));
        assert_eq!((b.focus, b.tab), (Panel::Panes, tab));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Text a program wrote (a message, its output, why it failed) is drawn
    /// as text in the inbox, the message's record and the task's steps: an
    /// escape sequence in it (a clear screen, a cursor move) never reaches
    /// the terminal; the board's own colours stay.
    #[test]
    fn text_from_programs_cannot_draw_on_the_board() {
        let bad = "a\x1b[2J\x1b[1;1Hb";
        let q = Queued::parse(&format!("  #5  from $1:@0.%1 (ai)  waiting 1s  {bad}")).unwrap();
        assert_eq!(q.text, "ab");
        let rows = TaskRow::parse_all(&[format!("#7 done {bad}")]);
        assert_eq!(rows[0].title, "ab");
        let v = serde_json::json!({"id": 5, "task": 5, "hop": 0, "stage": "failed", "from": "user",
            "to": "$1:@0.%1", "via": "shell", "sent": "14:00", "text": bad, "output": bad, "why": bad});
        let shown = message_view(&v, 60, &|a| a.to_string()).join("\n");
        assert!(!shown.contains("\x1b[2J") && !shown.contains("\x1b[1;1H"), "{shown:?}");
        assert!(shown.contains("\x1b[1mMessage #5"), "the board's own style kept");
        let steps = task_view(&[v], None, 60, &|a| a.to_string()).join("\n");
        assert!(!steps.contains("\x1b[2J") && !steps.contains("\x1b[1;1H"), "{steps:?}");
        assert_eq!(inert("x\ty\nz"), "x y\nz", "lines kept, tabs a space");
    }
    /// The chat page: the channels over the picked one's members, its lines on the
    /// right with the latest at the bottom; `<` goes back a page, `>` on;
    /// Another machine's channel on page 2 (docs/design/chat.md §10): listed
    /// after these, its machine's name after its own; picked, its members
    /// and lines asked as last heard (`--cached`), by its `MACHINE/ID`; never
    /// marked read (the person here has no read position there); said in as
    /// the person, by the same id.
    #[test]
    fn another_machines_channel_is_listed_with_its_machine_and_asked_cached() {
        let mut b = board();
        b.resize(160, 30);
        b.key(Key::ch('>'));
        b.chat.set_channels(
            r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0,"unread":0},
                {"id":"10.0.0.2:7681/0190a-33333333","name":"review","topic":"","tags":[],"members":2,"unread":4,"machine":"mac"}]"#,
        );
        assert!(screen(&b).join("\n").contains("#review@mac"), "{}", screen(&b).join("\n"));
        b.key(Key::ch('j'));
        let q = b.chat_queries();
        assert_eq!(q[1], owned(&["chat-who", "10.0.0.2:7681/0190a-33333333", "-J", "--cached"]));
        assert_eq!(q[2].last().map(String::as_str), Some("--cached"));
        assert_eq!(b.chat_seen(), None, "not marked read there");
        b.key(Key::ch('s'));
        for c in "hi".chars() {
            b.key(Key::ch(c));
        }
        match b.key(Key::plain(KeyCode::Enter)) {
            Action::Run(argv) => assert_eq!(argv, owned(&["chat-say", "10.0.0.2:7681/0190a-33333333", "--", "hi"])),
            other => panic!("{other:?}"),
        }
    }

    /// A board opens where the last was left (`board-pick`): its page and the
    /// pane or share picked there. The pane it was asked from instead when
    /// that pane is gone, when the last was left on another page, or when
    /// nothing (or nothing readable) is kept.
    #[test]
    fn a_board_opens_on_the_page_and_row_the_last_was_left_on() {
        let rows = || {
            vec![
                row("%1", "work", "lead", "ai", false, 0),
                row("%2", "work", "tester", "ai", true, 2),
                row("%3", "ops", "", "normal", false, 0),
            ]
        };
        let open = |kept: &str| {
            let mut b = Board::new(120, 32);
            b.open_at(kept, Some("%2".into()));
            b.set_rows(rows());
            b
        };
        let at = |b: &Board| (b.page, b.focus, b.chosen.clone().unwrap_or_default());
        assert_eq!(at(&open("1 %3")), (1, Panel::Panes, "%3".into()), "the pane kept");
        assert_eq!(at(&open("1 %9")), (1, Panel::Panes, "%2".into()), "gone: the one asked from");
        assert_eq!(at(&open("1")), (1, Panel::Panes, "%2".into()), "no row kept");
        assert_eq!(at(&open("")), (1, Panel::Panes, "%2".into()), "nothing kept");
        assert_eq!(at(&open("7 x")), (1, Panel::Panes, "%2".into()), "a page this board has not");
        assert_eq!(at(&open("2")), (2, Panel::Channels, "%2".into()), "the chat's page");
        // Gone later, while open: the first, as before (the one asked from
        // was for opening only).
        let mut b = open("1 %3");
        b.set_rows(rows().into_iter().filter(|r| r.id != "%3").collect());
        assert_eq!(b.chosen.as_deref(), Some("%1"));

        // The shares' page: the share kept, picked when they are read.
        let json = r#"{"served":true,"shares":[
            {"id":3,"state":"active","kind":"file","name":"a","path":"/a","created":1,"until":9,"once":false,"sent":0,
             "seen":[],"from":null,"links":[],"port":0,"port_moved":false,"ended":null,"events":[]},
            {"id":5,"state":"active","kind":"file","name":"b","path":"/b","created":2,"until":9,"once":false,"sent":0,
             "seen":[],"from":null,"links":[],"port":0,"port_moved":false,"ended":null,"events":[]}]}"#;
        let mut b = open("3 5");
        assert_eq!((b.page, b.focus), (3, Panel::Shares));
        b.set_shares(json);
        assert_eq!(b.place(), (3, "5".into()));
        b.key(Key::ch('k'));
        b.set_shares(json);
        assert_eq!(b.place(), (3, "3".into()), "the person's pick stays after the first read");
        let mut b = open("3 8");
        b.set_shares(json);
        assert_eq!(b.place(), (3, "3".into()), "a share gone: the first");

        // Where it is: the page and the pane by its id; the chat's page has
        // no row here (its channel is chat-pick's).
        let mut b = open("1 %3");
        assert_eq!(b.place(), (1, "%3".into()));
        b.key(Key::ch('k'));
        assert_eq!(b.place(), (1, "%2".into()));
        b.key(Key::ch('>'));
        assert_eq!(b.place(), (2, String::new()));
    }

    /// Where the board is goes to the server only when it moved, and not at
    /// all to one that keeps none; refused, it is said once and not told
    /// again.
    #[test]
    fn where_the_board_is_is_told_when_it_moves() {
        let told = std::cell::RefCell::new(Vec::<Vec<String>>::new());
        let answer = std::cell::Cell::new(0);
        let ask = |argv: &[String]| {
            told.borrow_mut().push(argv.to_vec());
            let code = answer.get();
            (code, String::new(), if code == 0 { String::new() } else { "board-pick: no\n".into() })
        };
        let mut b = Board::new(120, 32);
        b.keeps_place = true;
        b.open_at("1 %1", None);
        b.set_rows(board().rows);
        keep_place(&mut b, ask);
        assert!(told.borrow().is_empty(), "where the server has it already");
        b.key(Key::ch('j'));
        keep_place(&mut b, ask);
        keep_place(&mut b, ask);
        assert_eq!(*told.borrow(), vec![owned(&["board-pick", "1", "%2"])], "once per move");
        b.key(Key::ch('>'));
        keep_place(&mut b, ask);
        assert_eq!(told.borrow().last(), Some(&owned(&["board-pick", "2"])), "no row on the chat's page");

        // Refused: said, and not asked again.
        answer.set(1);
        b.key(Key::ch('<'));
        keep_place(&mut b, ask);
        assert_eq!(b.note.as_deref(), Some("where the board is is not kept for next time: board-pick: no"));
        let n = told.borrow().len();
        b.key(Key::ch('j'));
        keep_place(&mut b, ask);
        assert_eq!(told.borrow().len(), n);

        // A server that keeps none: never told.
        told.borrow_mut().clear();
        let mut b = board();
        b.key(Key::ch('j'));
        keep_place(&mut b, ask);
        assert!(told.borrow().is_empty());
    }

    /// The channel the server says was picked last is picked again, also
    /// another machine's that comes a list later; nothing is told while it
    /// is waited for, and a pick of the person's ends the wait.
    #[test]
    fn the_channel_picked_last_time_is_picked_again() {
        let here = r#"{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0,"unread":0},
            {"id":"0190a-22222222","name":"ops","topic":"","tags":[],"members":0,"unread":0}"#;
        let there = r#"{"id":"10.0.0.2:7681/0190a-33333333","name":"review","topic":"","tags":[],"members":0,"unread":0,"machine":"mac"}"#;
        let remote = "10.0.0.2:7681/0190a-33333333".to_string();
        let open = |kept: Option<&str>| {
            let mut b = board();
            b.resize(160, 30);
            b.key(Key::ch('>'));
            b.chat.kept = kept.map(String::from);
            b.chat.wanted = b.chat.kept.clone();
            b
        };
        let picked = |b: &Board| b.chat.picked().map(|c| c.id.clone());

        // Never kept: the first, written.
        let mut b = open(None);
        b.chat.set_channels(&format!("[{here}]"));
        assert_eq!(picked(&b).as_deref(), Some("0190a-11111111"));
        assert_eq!(b.chat.to_keep().as_deref(), Some("0190a-11111111"));

        // Kept, here: picked at once; nothing to write.
        let mut b = open(Some("0190a-22222222"));
        b.chat.set_channels(&format!("[{here}]"));
        assert_eq!(picked(&b).as_deref(), Some("0190a-22222222"));
        assert_eq!(b.chat.to_keep(), None);
        b.key(Key::ch('k'));
        assert_eq!(b.chat.to_keep().as_deref(), Some("0190a-11111111"), "another picked: written");

        // Kept, another machine's: waited for, not written over meanwhile.
        let mut b = open(Some(&remote));
        b.chat.set_channels(&format!("[{here}]"));
        assert_eq!(b.chat.to_keep(), None, "the first shown is not written over the one waited for");
        b.chat.set_channels(&format!("[{here},{there}]"));
        assert_eq!(picked(&b), Some(remote.clone()));
        assert_eq!(b.chat.wanted, None);

        // The person picks before it comes: it is no longer waited for.
        let mut b = open(Some(&remote));
        b.chat.set_channels(&format!("[{here}]"));
        b.key(Key::ch('j'));
        assert_eq!(b.chat.to_keep().as_deref(), Some("0190a-22222222"));
        b.chat.set_channels(&format!("[{here},{there}]"));
        assert_eq!(picked(&b).as_deref(), Some("0190a-22222222"), "the person's pick stays");

        // Kept but gone: the first, and that written.
        let mut b = open(Some("0190a-99999999"));
        b.chat.set_channels(&format!("[{here}]"));
        assert_eq!(picked(&b).as_deref(), Some("0190a-11111111"));
        assert_eq!(b.chat.to_keep(), None, "still waited for: it may be another machine's not heard yet");

        // The server: what `chat-pick` printed is the one kept; empty or
        // not one word, none.
        assert_eq!(chat::parse_kept(&format!("{remote}\n")), Some(remote.clone()));
        assert_eq!(chat::parse_kept(" \n"), None);
        assert_eq!(chat::parse_kept("not one"), None);

        // Told once a pick changes, not again for the same one; refused,
        // said once on the board.
        let told = std::cell::RefCell::new(Vec::new());
        let ask = |code: i32| {
            let told = &told;
            move |argv: &[String]| {
                told.borrow_mut().push(argv.to_vec());
                (code, String::new(), if code == 0 { String::new() } else { "chat-pick: no channel x\n".into() })
            }
        };
        let mut b = open(Some("0190a-22222222"));
        b.chat.set_channels(&format!("[{here}]"));
        keep_pick(&mut b, ask(0));
        assert!(told.borrow().is_empty(), "the one the server named: nothing to tell");
        b.key(Key::ch('k'));
        keep_pick(&mut b, ask(0));
        keep_pick(&mut b, ask(0));
        assert_eq!(*told.borrow(), vec![owned(&["chat-pick", "0190a-11111111"])]);
        assert_eq!(b.note, None);
        b.key(Key::ch('j'));
        keep_pick(&mut b, ask(1));
        assert_eq!(b.note.as_deref(), Some("the channel picked is not kept for next time: chat-pick: no channel x"));
        assert_eq!(told.borrow().len(), 2);
        keep_pick(&mut b, ask(1));
        assert_eq!(told.borrow().len(), 2, "not tried again until another is picked");
    }

    /// s, n, t and # ask for text and run the chat command; o goes to a
    /// member's pane; `/` filters the channels; a click picks one.
    #[test]
    fn the_chat_pages_zero_is_its_group_files_shown_on_the_right() {
        let dir = std::env::temp_dir().join(format!("keepane-board-group-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.md"), "first line\nsecond line\n").unwrap();
        std::fs::write(dir.join("pic.png"), b"\x89PNG\r\n\x1a\n\0\0").unwrap();
        let mut b = board();
        b.resize(160, 30);
        b.files.ut = None;
        b.key(Key::ch('>'));
        b.chat.set_channels(
            r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0,"unread":0},
                {"id":"mac:7681/0190b-33333333","name":"far","machine":"mac","topic":"","tags":[],"members":1,"unread":0}]"#,
        );
        // Asked with the lines: the picked channel's group files (another
        // machine's, as last heard).
        assert_eq!(b.chat_queries()[3], owned(&["chat-group-files", "0190a-11111111", "-J"]));
        let p = |n: &str| serde_json::to_string(&dir.join(n).to_string_lossy()).unwrap();
        b.chat.set_group_files(&format!(
            r#"{{"channel":{{"id":"0190a-11111111","name":"general"}},"group_files":[
                {{"file":"2026-11-27/9/notes.md","name":"notes.md","size":23,"from":"lead","seq":9,"at":"2026-11-27T10:00:00+08:00","path":{}}},
                {{"file":"2026-11-27/8/pic.png","name":"pic.png","size":10,"from":"tester","seq":8,"at":"2026-11-27T09:00:00+08:00","path":{}}},
                {{"file":"2026-11-26/2/old.txt","name":"old.txt","size":3,"from":"","seq":2,"at":"2026-11-26","missing":"deleted"}}]}}"#,
            p("notes.md"),
            p("pic.png")
        ));
        // 0: the group files, a line each; the picked one in [4], from its top.
        b.key(Key::ch('0'));
        assert_eq!(b.focus, Panel::GroupFiles);
        let text = screen(&b).join("\n");
        assert!(text.contains("[0] Group files 3") && text.contains("notes.md  23B  lead"), "{text}");
        assert!(text.contains("[4] notes.md") && text.contains("1 first line"), "{text}");
        assert!(text.contains("#9 2026-11-27"), "the line it came with, on [4]'s title: {text}");
        assert!(strip(&b.foot()).contains("y copy path or link") && strip(&b.foot()).contains("d delete"));
        // A picture, with no `ut` here: said what would show it.
        b.key(Key::ch('j'));
        let text = screen(&b).join("\n");
        assert!(
            text.contains("[4] pic.png") && text.contains("with UnifyTerm (ut view) the picture shows here"),
            "{text}"
        );
        // One deleted since: said so.
        b.key(Key::ch('G'));
        assert!(screen(&b).join("\n").contains("[4] old.txt"));
        // Enter: into [4] to scroll it; Enter there: back to [0].
        b.key(Key::ch('g'));
        b.key(Key::plain(KeyCode::Enter));
        assert_eq!(b.focus, Panel::Main);
        assert!(screen(&b).join("\n").contains("[4] notes.md"), "[4] still shows it");
        // s there: the chat, to see the line typed; Esc: the file again.
        b.key(Key::ch('s'));
        for c in "about it".chars() {
            b.key(Key::ch(c));
        }
        let text = screen(&b).join("\n");
        assert!(text.contains("[4] #general") && text.contains("about it"), "{text}");
        b.key(Key::plain(KeyCode::Escape));
        assert!(screen(&b).join("\n").contains("[4] notes.md"));
        b.key(Key::plain(KeyCode::Enter));
        assert_eq!(b.focus, Panel::GroupFiles);
        // d: deleted, asked first.
        b.key(Key::ch('d'));
        assert!(matches!(&b.dialog, Some(Dialog::Confirm { argv, .. })
            if *argv == owned(&["chat-group-file-rm", "0190a-11111111", "2026-11-27/9/notes.md"])));
        b.dialog = None;
        // The channels again: [4] is the chat once more.
        b.key(Key::ch('1'));
        assert!(screen(&b).join("\n").contains("[4] #general"));
        // Another machine's channel: until its files are read, the last
        // channel's are neither listed nor deleted.
        b.key(Key::ch('j'));
        assert_eq!(b.chat_queries()[3], owned(&["chat-group-files", "mac:7681/0190b-33333333", "-J", "--cached"]));
        b.key(Key::ch('0'));
        let text = screen(&b).join("\n");
        assert!(text.contains("reading...") && !text.contains("notes.md"), "{text}");
        b.key(Key::ch('d'));
        assert!(b.dialog.is_none(), "nothing of #general deleted from #far");
        // Its files by their links, fetched first.
        let url = "http://192.0.2.1:7681/s/abc";
        let now = std::time::Duration::ZERO;
        b.group_fetches.put(url, None, now);
        b.chat.set_group_files(&format!(
            r#"{{"group_files":[{{"file":"2026-11-27/4/far.md","name":"far.md","size":5,"from":"blog","seq":4,"at":"","url":"{url}"}}]}}"#
        ));
        assert!(screen(&b).join("\n").contains("fetching it from its machine"));
        std::fs::write(dir.join("far.md"), "from afar\n").unwrap();
        b.group_fetches.put(url, Some(Ok(dir.join("far.md"))), now);
        let text = screen(&b).join("\n");
        assert!(text.contains(&format!("from {url}")) && text.contains("1 from afar"), "{text}");
        b.group_fetches.put(url, Some(Err("couldn't connect".into())), now);
        assert!(screen(&b).join("\n").contains("could not fetch it: couldn't connect"));
        let _ = std::fs::remove_dir_all(&dir);
        // A fetch that failed is tried again 10 seconds on, not before;
        // nothing listening: curl's reason.
        let fetches = group_files::Fetches::default();
        let refused = "http://127.0.0.1:1/x";
        let old = Some(Err("old".to_string()));
        fetches.put(refused, old.clone(), std::time::Duration::from_secs(9));
        assert_eq!(fetches.get_or_start(refused, "x"), old, "not yet");
        fetches.put(refused, old.clone(), std::time::Duration::from_secs(11));
        assert_eq!(fetches.get_or_start(refused, "x"), None, "again");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let why = loop {
            match fetches.get_or_start(refused, "x") {
                Some(Err(e)) if e != "old" => break e,
                got => assert!(std::time::Instant::now() < deadline, "{got:?}"),
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        assert!(!why.is_empty() && !why.contains("ended with"), "curl says why: {why}");
        // Narrower than the machine's column needs: 0 puts the group files
        // in place of the left column, as [0] Files.
        b.resize(120, 30);
        b.key(Key::ch('1'));
        assert!(!screen(&b).join("\n").contains("[0] Group files"));
        b.key(Key::ch('0'));
        let text = screen(&b).join("\n");
        assert!(text.contains("[0] Group files 1") && text.contains("far.md"), "{text}");
    }

    #[test]
    fn a_group_file_reads_from_its_top_and_another_starts_at_its_own() {
        let dir = std::env::temp_dir().join(format!("keepane-board-group-scroll-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let long = |tag: &str| (1..=80).map(|i| format!("{tag} {i}\n")).collect::<String>();
        std::fs::write(dir.join("a.txt"), long("alpha")).unwrap();
        std::fs::write(dir.join("b.txt"), long("beta")).unwrap();
        let p = |n: &str| serde_json::to_string(&dir.join(n).to_string_lossy()).unwrap();
        let listing = format!(
            r#"{{"group_files":[
                {{"file":"2026-11-27/2/a.txt","name":"a.txt","size":9,"from":"lead","seq":2,"at":"","path":{}}},
                {{"file":"2026-11-27/1/b.txt","name":"b.txt","size":9,"from":"lead","seq":1,"at":"","path":{}}}]}}"#,
            p("a.txt"),
            p("b.txt")
        );
        let mut b = board();
        b.resize(160, 30);
        b.files.ut = None;
        b.key(Key::ch('>'));
        b.chat.set_channels(
            r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0},
                {"id":"0190a-22222222","name":"review","topic":"","tags":[],"members":0}]"#,
        );
        b.chat.set_group_files(&listing);
        b.key(Key::ch('0'));
        let text = screen(&b).join("\n");
        assert!(text.contains("1 alpha 1") && !text.contains("alpha 80"), "from its top: {text}");
        // In [4], the cursor goes down the file (j), and the file with it at
        // its last row: G to its end.
        b.key(Key::plain(KeyCode::Enter));
        assert_eq!(b.focus, Panel::Main);
        b.key(Key::ch('j'));
        assert_eq!(b.reader.at.map(|a| a.0), Some(1), "the cursor a line down");
        b.key(Key::ch('G'));
        let text = screen(&b).join("\n");
        assert!(!text.contains("│ 1 alpha 1 ") && text.contains("80 alpha 80"), "at its end: {text}");
        // Another file: from its own top.
        b.key(Key::plain(KeyCode::Enter));
        b.key(Key::ch('j'));
        let text = screen(&b).join("\n");
        assert!(text.contains("[4] b.txt") && text.contains("│ 1 beta 1 "), "{text}");
        // y copies where it is opened: the path here, a link only without one.
        let mut row = b.chat.picked_file().unwrap().clone();
        assert_eq!(row.place(), Some(dir.join("b.txt").to_string_lossy().as_ref()));
        row.url = Some("http://192.0.2.1/s/x".into());
        assert_eq!(row.place(), Some(dir.join("b.txt").to_string_lossy().as_ref()), "the path first");
        row.path = None;
        assert_eq!(row.place(), Some("http://192.0.2.1/s/x"));
        // Another channel: its files from their newest, whatever was
        // picked in the last one's.
        b.key(Key::ch('1'));
        b.key(Key::ch('j'));
        b.chat.set_group_files(&listing.replace("a.txt", "c.txt").replace("b.txt", "d.txt"));
        b.key(Key::ch('0'));
        assert_eq!(b.chat.file_pick, 0);
        assert!(screen(&b).join("\n").contains("[4] c.txt"));
        // Two on their way: a third waits (not started) until one ends.
        let busy = group_files::Fetches::default();
        let now = std::time::Duration::ZERO;
        busy.put("http://192.0.2.1/s/one", None, now);
        busy.put("http://192.0.2.1/s/two", None, now);
        let third = "http://192.0.2.1/s/three";
        assert_eq!(busy.get_or_start(third, "c.txt"), None);
        assert!(!busy.knows(third), "not started while two are on their way");
        // A copy a board fetched before: taken as it is, nothing fetched.
        let kept = format!("http://192.0.2.1/s/kept-{}", std::process::id());
        let copy = group_files::cache_path(&kept, "kept.txt");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, "kept\n").unwrap();
        assert_eq!(busy.get_or_start(&kept, "kept.txt"), Some(Ok(copy.clone())), "even with two on their way");
        let _ = std::fs::remove_dir_all(copy.parent().unwrap());
        // Cut short (10 of 100 bytes, then gone): an error, and no half
        // copy where a whole one would be taken later.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let short = format!("http://{}/s/short-{}", listener.local_addr().unwrap(), std::process::id());
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            if let Ok((mut s, _)) = listener.accept() {
                let _ = s.read(&mut [0; 1024]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n0123456789");
            }
        });
        let fetches = group_files::Fetches::default();
        assert_eq!(fetches.get_or_start(&short, "short.txt"), None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            match fetches.get_or_start(&short, "short.txt") {
                Some(Err(_)) => break,
                Some(Ok(p)) => panic!("a cut copy taken: {}", p.display()),
                None => assert!(std::time::Instant::now() < deadline, "never ended"),
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let at = group_files::cache_path(&short, "short.txt");
        let left: Vec<_> = std::fs::read_dir(at.parent().unwrap()).into_iter().flatten().flatten().collect();
        assert!(!at.exists() && left.is_empty(), "nothing left: {left:?}");
        let _ = std::fs::remove_dir_all(at.parent().unwrap());
        // What a board closed mid-fetch left (its curl's .part-, two
        // minutes old): swept when a fetch starts; a fresh one is kept.
        let left = group_files::cache_path(&format!("http://192.0.2.1/s/left-{}", std::process::id()), "x");
        std::fs::create_dir_all(left.parent().unwrap()).unwrap();
        let (stale, fresh) = (left.with_file_name(".part-1"), left.with_file_name(".part-2"));
        std::fs::write(&stale, "half").unwrap();
        std::fs::write(&fresh, "half").unwrap();
        let ago = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        std::fs::File::options().write(true).open(&stale).unwrap().set_modified(ago).unwrap();
        let sweeper = group_files::Fetches::default();
        let refused = format!("http://127.0.0.1:1/s/sweep-{}", std::process::id());
        assert_eq!(sweeper.get_or_start(&refused, "y"), None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while sweeper.get_or_start(&refused, "y").is_none() {
            assert!(std::time::Instant::now() < deadline, "never ended");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!stale.exists() && fresh.exists(), "the stale one swept, the fresh one kept");
        let _ = std::fs::remove_dir_all(left.parent().unwrap());
        let _ = std::fs::remove_dir_all(group_files::cache_path(&refused, "y").parent().unwrap());
        // A link another machine gives that is no web address: not fetched.
        let fetches = group_files::Fetches::default();
        let local = format!("file:///{}", dir.join("a.txt").to_string_lossy().replace('\\', "/"));
        assert_eq!(fetches.get_or_start(&local, "a.txt"), None);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            match fetches.get_or_start(&local, "a.txt") {
                Some(Err(_)) => break,
                Some(Ok(p)) => panic!("a file: link fetched to {}", p.display()),
                None => assert!(std::time::Instant::now() < deadline, "never ended"),
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `[0]` is the chat page's group files and the other pages' Files,
    /// whatever way the focus gets there (keys, pages turned, a board
    /// opened on the chat page). (No `y`: it would write the clipboard.)
    #[test]
    fn each_page_focuses_its_own_zero() {
        let keys: Vec<Key> = "01234<>hljkgG/sdn"
            .chars()
            .map(Key::ch)
            .chain([KeyCode::Tab, KeyCode::Enter, KeyCode::Escape, KeyCode::Left, KeyCode::Right].map(Key::plain))
            .collect();
        let starts: [fn() -> Board; 4] = [
            || board(),
            || {
                let mut b = board();
                b.key(Key::ch('>'));
                b
            },
            || {
                let mut b = board();
                b.key(Key::ch('0'));
                b.key(Key::ch('>'));
                b
            },
            || {
                let mut b = board();
                b.open_at("2", None);
                b
            },
        ];
        for (s, start) in starts.iter().enumerate() {
            for k1 in &keys {
                for k2 in &keys {
                    let mut b = start();
                    b.chat
                        .set_channels(r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0}]"#);
                    b.key(*k1);
                    b.key(*k2);
                    let wrong = if b.page == CHAT_PAGE { Panel::Files } else { Panel::GroupFiles };
                    assert!(
                        b.focus != wrong && b.left != wrong,
                        "start {s}, {k1:?} {k2:?}: page {} focus {:?} left {:?}",
                        b.page,
                        b.focus,
                        b.left
                    );
                }
            }
        }
    }

    #[test]
    fn odd_group_files_stay_in_bounds_and_draw_nothing_of_their_own() {
        let row = |i: usize, name: &str, size: u64, place: &str| {
            format!(
                r#"{{"file":"2026-11-27/{i}/x","name":{},"size":{size},"from":"lead","seq":{i},"at":""{place}}}"#,
                serde_json::to_string(name).unwrap()
            )
        };
        let mut rows = vec![
            row(1, "\x1b[31mred\x1b[0m\u{200B}.txt", 0, r#","missing":"gone""#),
            row(2, "报告书很长的名字很长很长很长很长很长很长.png", u64::MAX, r#","missing":"gone""#),
            row(3, &"n".repeat(300), 5, r#","missing":"gone""#),
            row(4, "", 1, ""),
        ];
        rows.extend((5..205).map(|i| row(i, &format!("f{i}.md"), 9, r#","missing":"gone""#)));
        let listing = format!(r#"{{"group_files":[{}]}}"#, rows.join(","));
        for (cols, height) in [(160, 30), (120, 12), (60, 8), (40, 6)] {
            let mut b = board();
            b.resize(cols, height);
            b.key(Key::ch('>'));
            b.chat.set_channels(r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0}]"#);
            b.chat.set_group_files(&listing);
            b.key(Key::ch('0'));
            for k in [Key::ch('g'), Key::ch('j'), Key::ch('j'), Key::ch('j'), Key::ch('G')] {
                b.key(k);
                let frame = b.frame();
                assert!(!frame.contains("\x1b[31m"), "a name's own colour drawn at {cols}x{height}");
                for l in screen(&b) {
                    assert!(width_of(&l) <= usize::from(cols), "{cols}x{height}: {} wide: {l}", width_of(&l));
                }
            }
            assert_eq!(b.chat.file_pick, 203, "G: the last of 204");
            if height >= 12 {
                assert!(screen(&b).join("\n").contains("f204.md"), "{}", screen(&b).join("\n"));
            }
        }
        // The same listing and keys: the same frame, byte for byte.
        let frame = || {
            let mut b = board();
            b.resize(160, 30);
            b.key(Key::ch('>'));
            b.chat.set_channels(r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0}]"#);
            b.chat.set_group_files(&listing);
            for k in [Key::ch('0'), Key::ch('j'), Key::ch('j')] {
                b.key(k);
            }
            b.frame()
        };
        let first = frame();
        assert!((0..3).all(|_| frame() == first), "the same each time");
        // The fourth: no name, no path, no link: said, not drawn as a file.
        let mut b = board();
        b.resize(160, 30);
        b.key(Key::ch('>'));
        b.chat.set_channels(r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0}]"#);
        b.chat.set_group_files(&listing);
        b.key(Key::ch('0'));
        for _ in 0..3 {
            b.key(Key::ch('j'));
        }
        assert!(screen(&b).join("\n").contains("nowhere to open it"));
        // An answer that is no listing (an older server): none, said so.
        b.chat.set_group_files("chat-group-files: unknown command\n");
        let text = screen(&b).join("\n");
        assert!(text.contains("[0] Group files ") && text.contains("none yet"), "{text}");
        assert_eq!(b.key(Key::ch('d')), Action::Redraw);
        assert!(b.dialog.is_none(), "nothing to delete");
    }

    #[test]
    fn page_two_shows_the_group_chat_and_says_things_as_the_person() {
        let mut b = board();
        b.resize(160, 30);
        b.key(Key::ch('>'));
        assert_eq!((b.page, b.focus), (2, Panel::Channels), "> from page 1: the chat");
        b.key(Key::ch('>'));
        assert_eq!(b.page, 3);
        b.key(Key::ch('<'));
        assert_eq!((b.page, b.focus), (2, Panel::Channels));
        assert!(strip(&b.foot()).contains("</> page 2/3") && strip(&b.foot()).contains("s say"));
        assert!(screen(&b).join("\n").contains("no channel (n makes one)"));
        assert_eq!(b.chat_queries(), [owned(&["chat-list", "--machines", "-J"])], "nothing picked: the list only");
        b.chat.set_channels(
            r#"[{"id":"0190a-11111111","name":"general","topic":"","tags":[],"members":0,"unread":0},
                {"id":"0190a-22222222","name":"review","topic":"the release","tags":["ci"],"members":2,"unread":3}]"#,
        );
        b.key(Key::ch('j'));
        assert_eq!(b.chat_queries()[1], owned(&["chat-who", "0190a-22222222", "-J"]));
        assert_eq!(b.chat_seen(), Some(owned(&["chat-read", "0190a-22222222", "-n", "1000"])), "shown: read");
        b.chat.set_members(
            r#"[{"handle":"lead","role":"planner","ident":{"machine":"M","place":"s:0.0","pane":3,"agent":"claude"},"busy":true},
                {"handle":"tester","role":"","ident":{"machine":"M","place":"s:0.1","pane":4,"agent":"codex"},"busy":false}]"#,
        );
        let said: Vec<String> = (1..=40)
            .map(|i| {
                format!(
                    r#"{{"seq":{i},"at":"2026-11-17T14:{:02}:00.000+08:00","kind":"say","from":{{"handle":"lead","role":"planner",
                    "ident":{{"machine":"M","place":"s:0.0","pane":3,"agent":"claude","model":"opus"}}}},"text":"line {i}"}}"#,
                    i % 60
                )
            })
            .collect();
        let joined = r#"{"seq":41,"at":"2026-11-17T15:00:00.000+08:00","kind":"join","from":{"handle":"tester"},"text":"joined"}"#;
        b.chat.set_lines(&format!(r#"{{"lines":[{},{joined}]}}"#, said.join(",")));
        let text = screen(&b).join("\n");
        assert!(text.contains("[1] Channels") && text.contains("#review") && text.contains("●3"), "{text}");
        assert!(text.contains("[2] Members · 2") && text.contains("lead") && text.contains("planner"), "{text}");
        assert!(text.contains("[4] #review · the release"), "{text}");
        assert!(text.contains("line 40") && text.contains("tester joined"), "the latest at the bottom: {text}");
        assert!(text.contains("s:0.0 %3"), "who and where, in [2]: {text}");
        assert!(!text.contains("M s:0.0 %3 claude opus"), "not again on each line: {text}");
        assert!(!text.contains("line 1\n") && !text.contains("line 2 "), "the oldest off the top");
        // [4]: the cursor starts on the latest; k goes up (back in time), g
        // to the oldest, G down to the latest.
        b.key(Key::ch('4'));
        b.key(Key::ch('k'));
        let lines = b.seen.borrow().lines.len();
        assert_eq!(b.reader.at.map(|a| a.0), Some(lines - 2));
        b.key(Key::ch('g'));
        assert!(strip(&screen(&b).join("\n")).contains("line 1"), "at the top: the oldest");
        b.key(Key::ch('G'));
        assert_eq!(b.scroll, 0);
        // s: what the person says, sent as is (a leading dash too).
        b.key(Key::ch('1'));
        b.key(Key::ch('s'));
        assert!(strip(&b.foot()).contains("say in #review"), "{}", strip(&b.foot()));
        for c in "-hi all".chars() {
            b.key(Key::ch(c));
        }
        assert_eq!(
            b.key(Key::plain(KeyCode::Enter)),
            Action::Run(owned(&["chat-say", "0190a-22222222", "--", "-hi all"]))
        );
        // n: a name, then a topic; nothing typed: nothing run.
        b.key(Key::ch('n'));
        assert_eq!(b.key(Key::plain(KeyCode::Enter)), Action::Redraw);
        b.key(Key::ch('n'));
        for c in "ops night shift".chars() {
            b.key(Key::ch(c));
        }
        assert_eq!(
            b.key(Key::plain(KeyCode::Enter)),
            Action::Run(owned(&["chat-new", "ops", "--topic", "night shift"]))
        );
        // t: the topic as it is, to change; cleared, it is sent empty.
        b.key(Key::ch('t'));
        assert_eq!(b.input.as_ref().map(|(_, s)| s.as_str()), Some("the release"));
        for _ in 0.."the release".len() {
            b.key(Key::plain(KeyCode::BSpace));
        }
        assert_eq!(b.key(Key::plain(KeyCode::Enter)), Action::Run(owned(&["chat-topic", "0190a-22222222", "--", ""])));
        // #: tags, a bare word added.
        b.key(Key::ch('#'));
        for c in "ops -ci".chars() {
            b.key(Key::ch(c));
        }
        assert_eq!(
            b.key(Key::plain(KeyCode::Enter)),
            Action::Run(owned(&["chat-tag", "0190a-22222222", "+ops", "-ci"]))
        );
        // [2]: o goes to the member's pane; s starts with @ it.
        b.key(Key::ch('2'));
        assert_eq!(b.focus, Panel::Members);
        // [1] not focused: one `>` marks the picked channel, on its name,
        // not on the line under it.
        let text = strip(&screen(&b).join("\n"));
        assert!(text.contains(">#review") && !text.contains(">  "), "{text}");
        b.key(Key::ch('j'));
        assert_eq!(b.key(Key::ch('o')), Action::Go(owned(&["focus-pane", "%4"])));
        b.key(Key::ch('s'));
        assert_eq!(b.input.as_ref().map(|(_, s)| s.as_str()), Some("@tester "));
        b.key(Key::plain(KeyCode::Escape));
        // Tab goes round the chat page's panels.
        b.key(Key::plain(KeyCode::Tab));
        assert_eq!(b.focus, Panel::Main);
        b.key(Key::plain(KeyCode::Tab));
        assert_eq!(b.focus, Panel::GroupFiles, "the chat page's [0]: its group files");
        // /: the channels by a name or a tag; the panes' filter untouched.
        b.key(Key::ch('/'));
        for c in "gen".chars() {
            b.key(Key::ch(c));
        }
        b.key(Key::plain(KeyCode::Enter));
        assert_eq!(b.chat.shown().len(), 1);
        assert!(b.filter.is_empty(), "page 1's filter as it was");
        assert!(screen(&b).join("\n").contains("[1] Channels /gen"));
        b.key(Key::ch('/'));
        b.key(Key::plain(KeyCode::Escape));
        assert_eq!(b.chat.shown().len(), 2);
        // A click on a row picks it: two rows a channel, its name and under
        // it the last line said.
        let r = b.layout().channels.unwrap();
        assert_eq!(chat::channel_rows(r.inner_h()), 2);
        for (row, want) in [(3, "review"), (2, "review"), (1, "general"), (0, "general")] {
            b.mouse(&MouseRecord { x: (r.x + 3) as i16, y: (r.y + 1 + row) as i16, buttons: 1, ctrl: 0, flags: 0 });
            assert_eq!(b.chat.picked().map(|c| c.name.as_str()), Some(want), "row {row}");
        }
        assert_eq!((b.focus, b.chat.picked().map(|c| c.name.as_str())), (Panel::Channels, Some("general")));
        assert_eq!(b.chat_seen(), None, "nothing unread there");
        // Narrow, [4] not on the screen while [1] has the focus: nothing read.
        b.chat.channels[0].unread = 2;
        b.resize(60, 30);
        assert_eq!(b.chat_seen(), None, "[4] hidden: nothing read");
        b.key(Key::ch('4'));
        assert!(b.chat_seen().is_some(), "[4] shown: read");
        b.resize(160, 30);
        b.key(Key::ch('1'));
        // Every row of the chat page is exactly as wide as the board, at any size
        // and with any panel focused: no bubble or channel line breaks out.
        b.chat.set_lines(&format!(
            r#"{{"lines":[{},{{"seq":42,"at":"2026-11-18T09:00:00.000+08:00","kind":"say","from":{{"handle":"you@M"}},
                "text":"群聊里说的话一个字也不能丢 @lead\n- a list item that wraps on and on"}}]}}"#,
            said.join(",")
        ));
        for focus in ['1', '2', '4'] {
            b.key(Key::ch(focus));
            for (cols, rows) in [(12u16, 7u16), (20, 8), (40, 12), (69, 20), (70, 20), (100, 30), (151, 40), (260, 60)]
            {
                b.resize(cols, rows);
                let s = screen(&b);
                assert!(s.iter().all(|l| width_of(l) == usize::from(cols)), "{cols}x{rows} [{focus}]: {s:#?}");
            }
        }
        b.resize(160, 30);
        b.key(Key::ch('1'));
        // < from page 2: page 1, the panes.
        b.key(Key::ch('<'));
        assert_eq!((b.page, b.focus), (1, Panel::Panes));
        assert_eq!(b.chat_seen(), None, "the chat not shown: nothing read");
    }
    /// The chat's own line at the bottom of [4]: how to start, what is
    /// typed (not again in the bottom line), a `@` opens the members it may
    /// name (online first), ↑/↓ and Tab or Enter put one in, Enter sends
    /// once no list is open. An offline member is said so in [2] and the list.
    #[test]
    fn the_chat_has_a_line_to_type_in_and_names_with_a_list() {
        let mut b = board();
        b.resize(160, 30);
        b.key(Key::ch('>'));
        b.chat.set_channels(r#"[{"id":"0190a-22222222","name":"review","members":3,"unread":0}]"#);
        b.chat.set_members(
            r#"[{"handle":"tester","ident":{"place":"s:0.1","pane":4},"busy":false,"online":false},
                {"handle":"lead","role":"planner","ident":{"place":"s:0.0","pane":3},"busy":true,"online":true},
                {"handle":"lena","ident":{"place":"s:0.2","pane":5},"busy":false,"online":true},
                {"handle":"leo","ident":{"place":"s:0.3","pane":6},"busy":null,"online":false,"left":true}]"#,
        );
        let text = strip(&screen(&b).join("\n"));
        assert!(text.contains("› s says something · @ names a member"), "{text}");
        // [2]: o goes only to an online member's pane (an offline one's last
        // pane may be another's now).
        b.key(Key::ch('2'));
        assert_eq!(b.key(Key::ch('o')), Action::Redraw, "tester is offline");
        assert!(b.note.as_deref().unwrap_or_default().contains("not online"), "{:?}", b.note);
        b.key(Key::ch('j'));
        assert_eq!(b.key(Key::ch('o')), Action::Go(owned(&["focus-pane", "%3"])), "lead is online");
        assert!(text.contains("[2] Members · 2/3 online") && text.contains("offline · was s:0.1 %4"), "{text}");
        assert!(
            text.lines().any(|l| l.contains("× leo") && l.contains("left")),
            "one that left: kept, marked, not counted: {text}"
        );
        b.key(Key::ch('4'));
        b.key(Key::ch('s'));
        for c in "hi @le".chars() {
            b.key(Key::ch(c));
        }
        let text = strip(&screen(&b).join("\n"));
        assert!(text.contains("› hi @le"), "typed in the box: {text}");
        assert!(text.contains(" @lead planner") && text.contains(" @lena"), "the list: {text}");
        assert!(!text.contains(" @tester") && !text.contains(" @leo"), "not what was typed, nor one that left: {text}");
        assert!(strip(&b.foot()).contains("Enter sends · ↑/↓ Tab pick") && !strip(&b.foot()).contains("hi @le"));
        // Down then Enter: the second one put in, nothing sent yet.
        b.key(Key::plain(KeyCode::Down));
        assert_eq!(b.key(Key::plain(KeyCode::Enter)), Action::Redraw);
        assert_eq!(b.input.as_ref().map(|(_, t)| t.as_str()), Some("hi @lena "));
        for c in "and @t".chars() {
            b.key(Key::ch(c));
        }
        assert!(strip(&screen(&b).join("\n")).contains(" @tester offline"), "offline, still named");
        b.key(Key::plain(KeyCode::Tab));
        assert_eq!(
            b.key(Key::plain(KeyCode::Enter)),
            Action::Run(owned(&["chat-say", "0190a-22222222", "--", "hi @lena and @tester "]))
        );
        // Too short for the line: none, and the bottom line keeps the text.
        b.resize(160, 5);
        b.key(Key::ch('s'));
        b.key(Key::ch('x'));
        assert!(strip(&b.foot()).contains("say in #review: x"), "{}", strip(&b.foot()));
    }

    /// Page 3's [4]: Preview first, the share's file (a text's lines here)
    /// over how it stands and its link, kept at the bottom; `]` Details,
    /// everything of it; a folder its list; a file gone says so.
    #[test]
    fn a_share_is_previewed_then_told_in_full() {
        let dir = std::env::temp_dir().join(format!("kp-share-preview-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("shots")).unwrap();
        std::fs::write(dir.join("notes.md"), "first line of the notes\nsecond line\n").unwrap();
        std::fs::write(dir.join("shots").join("a.png"), b"x").unwrap();
        let share = |id: u32, kind: &str, path: &std::path::Path| {
            let path = serde_json::to_string(&path.to_string_lossy()).unwrap();
            format!(
                r#"{{"id":{id},"state":"active","kind":"{kind}","name":"n{id}","path":{path},"created":1000000,
                "until":null,"once":false,"sent":4,"seen":["phone"],"from":"%1","links":["http://10.0.0.5:7681/s/abc"],
                "port":7681,"port_moved":false,"ended":null,"events":[[1000000,"shared"]]}}"#
            )
        };
        let json = format!(
            r#"{{"shares":[{},{},{}]}}"#,
            share(3, "file", &dir.join("notes.md")),
            share(2, "folder", &dir.join("shots")),
            share(1, "file", &dir.join("gone.txt"))
        );
        let mut b = board();
        b.resize(160, 30);
        b.key(Key::ch('<'));
        b.set_shares(&json);
        let rows = |b: &Board| strip(&screen(b).join("\n"));
        let text = rows(&b);
        assert!(text.contains("Preview  Details") && text.contains("first line of the notes"), "{text}");
        assert!(text.contains("active · until stopped · sent 4× · opened by phone"), "{text}");
        // Kept at the bottom of [4]: the link on its last row inside.
        let link_row = screen(&b).iter().position(|l| strip(l).contains("http://10.0.0.5:7681/s/abc")).unwrap();
        assert_eq!(link_row, 30 - 3, "the last row inside [4] (the board's foot under it)");
        // Details: everything of it, and not the file.
        b.key(Key::ch(']'));
        let text = rows(&b);
        assert!(text.contains("what happened") && !text.contains("first line of the notes"), "{text}");
        b.key(Key::ch(']'));
        // The next: a folder's list; then a file gone.
        b.key(Key::ch('j'));
        assert!(rows(&b).contains("a.png"), "{}", rows(&b));
        b.key(Key::ch('j'));
        assert!(rows(&b).contains("cannot read"), "{}", rows(&b));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The picked line is drawn as `mode-style` says (as keepane's own lists
    /// draw it), so it follows the theme; reverse video when it names no
    /// colour.
    #[test]
    fn the_picked_line_follows_mode_style() {
        assert_eq!(pick_sgr("fg=#cecabe,bg=#3f2624,bold"), "\x1b[0;1;38;2;206;202;190;48;2;63;38;36m");
        assert_eq!(pick_sgr("fg=black,bg=green,bold"), "\x1b[0;1;30;42m");
        assert_eq!(pick_sgr("reverse"), "\x1b[0;7m");
        for none in ["", "default", "bold", "fg=nocolour"] {
            assert_eq!(pick_sgr(none), REVERSE, "{none:?}");
        }
        assert_eq!(row_line("\x1b[32ma\x1b[0m b", true, true, 6), "\x1b[7m a b  \x1b[0m", "reverse before it is read");
        set_pick(pick_sgr("fg=black,bg=green,bold"));
        assert_eq!(
            row_line("\x1b[32ma\x1b[0m b", true, true, 6),
            "\x1b[0;1;30;42m a b  \x1b[0m",
            "its own styles gone"
        );
        assert_eq!(row_line("a", true, false, 3), "\x1b[1m>a \x1b[0m", "another panel's pick: bold, marked");
        assert!(choices(1).contains("\x1b[0;1;30;42m 24 hours \x1b[0m"));
        set_pick(REVERSE.to_string());
    }

    /// Page 3 (`<` / `>`): [0] and the machine as on page 1, the shares and
    /// what happened to them in the middle, the one picked on the right;
    /// each change asks first but extending, and sharing from [0] turns to it.
    #[test]
    fn page_three_lists_the_shares_and_acts_on_them_with_a_yes() {
        let json = r#"{"served":true,"shares":[
            {"id":3,"state":"active","kind":"file","name":"report.pdf","path":"/r.pdf","created":1000000,"until":9000000,
             "once":false,"sent":2,"seen":["10.0.0.9"],"from":"%1","links":["http://10.0.0.5:7681/s/abc"],"port":7681,
             "port_moved":false,"ended":null,"events":[[1000000,"shared"],[1500000,"opened by 10.0.0.9"]]},
            {"id":1,"state":"expired","kind":"folder","name":"logs","path":"/logs","created":10,"until":20,"once":false,
             "sent":0,"seen":[],"from":null,"links":[],"port":0,"port_moved":false,"ended":20,"events":[[20,"its time was up"]]}]}"#;
        let mut b = board();
        b.resize(160, 30);
        // The page shown, of how many, by the key that turns it.
        assert!(strip(&b.foot()).contains("</> page 1/3"), "{}", strip(&b.foot()));
        b.key(Key::ch('<'));
        assert_eq!((b.page, b.focus), (3, Panel::Shares), "< from page 1: the last page");
        assert!(strip(&b.foot()).contains("</> page 3/3") && b.foot().contains("\x1b[1m3\x1b[0m/3"));
        b.set_shares(json);
        let text = screen(&b).join("\n");
        assert!(text.contains("[1] Shares  1 active · 1 ended") && text.contains("[2] Activity"), "{text}");
        assert!(
            text.contains("[4] share 3 · report.pdf ── active") && text.contains("http://10.0.0.5:7681/s/abc"),
            "{text}"
        );
        assert!(
            text.contains("opened by 10.0.0.9") && text.contains("[0] Files") && !text.contains("[1] Panes"),
            "{text}"
        );
        assert!(strip(&b.foot()).contains("x stop"));
        // Too narrow for every key: the page still shows, at the right end.
        b.resize(50, 30);
        let foot = strip(&b.foot());
        assert!(foot.ends_with("│  </> page 3/3") && width_of(&foot) == 50, "{foot:?}");
        b.resize(160, 30);
        // [4] reads from the top: j goes down it (Details, longer than the
        // file there is none of here).
        b.key(Key::ch('4'));
        b.key(Key::ch(']'));
        assert!(b.share_details);
        // Drawn (as after every key), so j knows how far it goes.
        screen(&b);
        b.key(Key::ch('j'));
        assert_eq!(b.reader.at.map(|a| a.0), Some(1), "the cursor a line down");
        b.key(Key::ch('['));
        assert!(!b.share_details && b.scroll == 0, "back on Preview, at its top");
        b.key(Key::ch('g'));
        // Numbers and Tab go round page 3's panels.
        b.key(Key::ch('2'));
        assert_eq!(b.focus, Panel::Activity);
        b.key(Key::plain(KeyCode::Tab));
        assert_eq!(b.focus, Panel::Main);
        b.key(Key::ch('1'));
        // Stop: asks, then runs.
        assert_eq!(b.key(Key::ch('x')), Action::Redraw);
        assert!(strip(&b.foot()).contains("stop share 3 (report.pdf)?"));
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["share", "stop", "3"])));
        // Extend: for how long, then runs (no yes: the link stays the same).
        b.key(Key::ch('e'));
        b.key(Key::ch('j'));
        assert_eq!(b.key(Key::plain(KeyCode::Enter)), Action::Run(owned(&["share", "extend", "3", "--for", "7d"])));
        // The expired one: extended on its link; again: a new one, asked.
        b.key(Key::ch('j'));
        assert_eq!(b.share_picked().map(|s| s.id), Some(1));
        b.key(Key::ch('r'));
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["share", "again", "1"])));
        b.key(Key::ch('x'));
        assert!(b.note.as_deref().unwrap_or_default().contains("ended already"));
        // The ended ones hidden, then shown.
        b.key(Key::ch('a'));
        assert_eq!(b.shares_shown().len(), 1);
        assert!(strip(&screen(&b).join("\n")).contains("ended hidden"));
        b.key(Key::ch('a'));
        // [2] scrolled to its last, then a shorter list: it still shows what
        // there is, not "nothing yet".
        b.key(Key::ch('2'));
        b.key(Key::ch('G'));
        assert_eq!(b.activity_top, 2);
        b.set_shares(
            &json
                .replace(r#",[1500000,"opened by 10.0.0.9"]"#, "")
                .replace(r#""events":[[20,"its time was up"]]"#, r#""events":[]"#),
        );
        assert_eq!(b.activity_top, 0);
        let text = strip(&screen(&b).join("\n"));
        assert!(text.contains("3 report.pdf  shared") && !text.contains("nothing yet"), "{text}");
        b.set_shares(json);
        b.key(Key::ch('1'));
        // A click on a row picks it.
        let r = b.layout().shares.unwrap();
        b.mouse(&MouseRecord { x: (r.x + 3) as i16, y: (r.y + 1) as i16, buttons: 1, ctrl: 0, flags: 0 });
        assert_eq!(b.share_pick, 0);
        // Back to page 1: the panes (round, past the last).
        b.key(Key::ch('>'));
        assert_eq!((b.page, b.focus), (1, Panel::Panes));
        // Shared from [0]: for how long, once or not, asked; then page 3.
        let dir = std::env::temp_dir().join(format!("keepane-board-share-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        b.rows[0].path = dir.to_string_lossy().into_owned();
        b.chosen = Some("%1".into());
        b.key(Key::ch('0'));
        b.refresh_files();
        b.key(Key::ch('S'));
        b.key(Key::ch('k'));
        b.key(Key::ch('o'));
        assert!(strip(&b.foot()).contains("share a.txt for:"), "{}", strip(&b.foot()));
        b.key(Key::plain(KeyCode::Enter));
        assert!(
            strip(&b.foot()).contains("share a.txt for 1 hour, once? Anyone with the link"),
            "{}",
            strip(&b.foot())
        );
        let path = dir.join("a.txt").to_string_lossy().into_owned();
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["share", &path, "--for", "1h", "--once"])));
        assert_eq!((b.page, b.focus), (3, Panel::Shares), "straight to the shares, past the chat");
        // What these send is what the dashboard may send, each asking but extend.
        for argv in [owned(&["share", "-l", "-J"]), owned(&["share", "stop", "3"])] {
            assert!(QUERIES.contains(&argv[0].as_str()) && ACTIONS.contains(&argv[0].as_str()));
        }
        assert!(needs_yes(&owned(&["share", "stop", "3"])) && needs_yes(&owned(&["share", "/x", "--for", "1h"])));
        assert!(!needs_yes(&owned(&["share", "extend", "3"])) && !needs_yes(&owned(&["share", "-l", "-J"])));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_mouse_picks_and_scrolls() {
        let mut b = board();
        inbox(&mut b);
        let layout = b.layout();
        let click = |x: usize, y: usize| MouseRecord { x: x as i16, y: y as i16, buttons: 1, ctrl: 0, flags: 0 };
        // The second message of the inbox: the row below its border, and one more.
        let r = layout.inbox.unwrap();
        b.mouse(&click(r.x + 3, r.y + 2));
        assert_eq!((b.focus, b.inbox_pick), (Panel::Inbox, 1));
        // A pane: its line in the table (the column heading and session
        // headings take lines too: heading, work, %1, %2, ops, %3).
        let p = layout.panes.unwrap();
        b.mouse(&click(p.x + 3, p.y + 1 + 5));
        assert_eq!((b.focus, b.chosen.as_deref()), (Panel::Panes, Some("%3")));
        // The column heading is no pane: the choice stays.
        b.mouse(&click(p.x + 3, p.y + 1));
        assert_eq!((b.focus, b.chosen.as_deref()), (Panel::Panes, Some("%3")));
        // The main panel takes focus; the wheel scrolls it.
        b.set_main((0..100).map(|i| format!("line {i}")).collect());
        // Drawn once, as the dashboard always is before a key: how far it
        // scrolls is known.
        let _ = b.frame();
        let m = layout.main.unwrap();
        b.mouse(&click(m.x + 5, m.y + 5));
        assert_eq!(b.focus, Panel::Main);
        b.mouse(&MouseRecord { x: (m.x + 5) as i16, y: 5, buttons: 120 << 16, ctrl: 0, flags: 4 });
        assert_eq!(b.scroll, 3);
        // C-b / C-f page it as PgUp / PgDn do, C-u / C-d half a page.
        let page = b.page() as usize;
        b.key(Key::ctrl('b'));
        assert_eq!(b.scroll, 3 + page);
        b.key(Key::ctrl('f'));
        assert_eq!(b.scroll, 3);
        b.key(Key::ctrl('u'));
        assert_eq!(b.scroll, 3 + (page / 2).max(1));
        b.key(Key::ctrl('d'));
        assert_eq!(b.scroll, 3);
        b.key(Key::plain(KeyCode::PPage));
        assert_eq!(b.scroll, 3 + page, "the same as PgUp");
        b.key(Key::plain(KeyCode::NPage));
        // A release or a move does nothing.
        b.mouse(&MouseRecord { x: (p.x + 3) as i16, y: 2, buttons: 0, ctrl: 0, flags: 0 });
        assert_eq!(b.focus, Panel::Main);
    }

    #[test]
    fn tasks_read_by_their_columns() {
        // As list-tasks prints them (the heading's AT is also inside STATUS).
        let lines: Vec<String> = [
            "TASK  STATUS   AT             TOOK  STEPS  TITLE",
            "#2    running  $1:@3.%4 (ai)  15ms  1      then report back",
            "#10   failed   $1:@3.%12 (shell)  3s  2      a  title  with gaps",
        ]
        .map(String::from)
        .to_vec();
        let t = TaskRow::parse_all(&lines);
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].id.as_str(), t[0].status.as_str(), t[0].at.as_str()), ("2", "running", "%4 (ai)"));
        assert_eq!((t[0].took.as_str(), t[0].steps.as_str(), t[0].title.as_str()), ("15ms", "1", "then report back"));
        // A wider address than the heading's column: still its own cells.
        assert_eq!(t[1].id, "10");
        // No heading: by words.
        let t = TaskRow::parse_all(&["#7 done the title".to_string()]);
        assert_eq!((t[0].id.as_str(), t[0].status.as_str(), t[0].title.as_str()), ("7", "done", "the title"));
        assert!(strip(&t[0].line()).starts_with("#7   done"), "{}", strip(&t[0].line()));
        assert_eq!(wrap("abcdefg", 3), ["abc", "def", "g"]);
        assert_eq!(wrap("中文字", 4), ["中文", "字"]);
        assert_eq!(wrap("", 5), [""]);
    }

    #[test]
    fn an_envelope_reads_as_its_fields() {
        let env =
            r#"{"keepane":1,"id":3,"task":3,"from":"$1:@3.%4","mode":"normal","to":"$1:@6.%5","via":"ai","hop":0}"#;
        let f: Vec<String> = envelope_fields(env).unwrap().iter().map(|l| strip(l)).collect();
        assert_eq!(
            f,
            ["id    3", "task  3", "from  $1:@3.%4", "mode  normal", "to    $1:@6.%5", "via   ai", "hop   0"]
        );
        // The fields form reads the same.
        let fields = "[keepane id=3 task=3 from=$1:@3.%4 mode=normal to=$1:@6.%5 via=ai hop=0]";
        assert_eq!(envelope_fields(fields).unwrap().iter().map(|l| strip(l)).collect::<Vec<_>>(), f);
        assert_eq!(envelope_fields("text: {not json"), None);
        assert_eq!(envelope_fields("[1,2]"), None);
        assert_eq!(envelope_fields("[keepane nonsense]"), None);
        // In Detail, the envelope comes as its fields and the rest as it is.
        let mut b = board();
        b.tab = Tab::Detail;
        b.detail = Some(Detail::Message("3".into()));
        b.set_main(vec!["#3 queued · task #3 · hop 0".into(), env.into(), "text:".into(), "hi".into()]);
        let text = screen(&b).join("\n");
        assert!(
            text.contains("from  $1:@3.%4") && text.contains("via   ai") && !text.contains("{\"keepane\""),
            "{text}"
        );
    }

    #[test]
    fn text_is_cut_to_width_with_its_styles() {
        assert_eq!(clip("abcdef", 3), ("abc".into(), 3));
        assert_eq!(clip("\x1b[31mred\x1b[0m", 2), ("\x1b[31mre\x1b[0m".into(), 2), "a cut string ends its styles");
        assert_eq!(clip("中文", 3).1, 2, "a wide character that does not fit is left out");
        assert_eq!(clip("\x1b]0;t\x07x", 5), ("x".into(), 1), "an OSC is dropped");
        assert_eq!(width_of("a\tb"), 3, "a control character is a space");
        assert_eq!(width_of(&fit("\x1b[1mab", 6)), 6);
        assert_eq!(window_start(9, 20, 5), 5);
        assert_eq!(window_start(0, 20, 5), 0);
        assert_eq!(window_start(19, 20, 5), 15);
    }

    #[test]
    fn events_read_short() {
        let sent = r#"{"at":"2026-09-26T14:28:02.000+08:00","ev":"sent","msg":{"keepane":1,"id":12,"task":12,"from":"$1:@1.%3","name":"lead","mode":"ai","to":"$1:@2.%7","via":"ai","hop":0},"text":"run the tests\nand report"}"#;
        let line = strip(&event_line(sent));
        assert!(line.ends_with("sent      #12 %lead → $1:@2.%7 (ai): run the tests"), "{line}");
        let status = r#"{"at":"2026-09-26T14:31:12.000+08:00","ev":"pane","pane":"$1:@2.%7","what":"status","name":"tester","mode":"ai","program":"claude","text":"tests 3/10"}"#;
        assert!(strip(&event_line(status)).ends_with("pane      status tests 3/10"), "{}", event_line(status));
        let done =
            r#"{"at":"2026-09-26T14:31:12.000+08:00","ev":"failed","id":14,"ok":false,"output":"x","cut":false}"#;
        assert!(strip(&event_line(done)).ends_with("failed    #14 failed"));
        assert!(event_line(done).contains("\x1b[31m"), "a failure in red");
        assert_eq!(event_line("not json"), "not json");
    }

    /// The Trace tells what holds an agent up and keeps long turns short:
    /// what it waits on you for, first; what still runs in the background;
    /// why a step failed (`denied`, a hook); a model switch; three or more
    /// steps of a kind in a row as one row (`+N` one after another, `×N`
    /// all at once); each turn's steps summed by kind; the key only the
    /// kinds there are; the failures of the latest turn only.
    #[test]
    fn the_trace_says_what_holds_the_agent_up_and_folds_the_rest() {
        let span = |id: &str, parent: Option<&str>, kind: &str, name: &str, detail: &str, s: i64, e: Option<i64>| {
            serde_json::json!({"id": id, "parent": parent, "kind": kind, "name": name, "detail": detail,
                "start": s, "end": e, "failed": false, "why": "", "background": false, "tokens": 0})
        };
        let mut spans = vec![
            span("t1", None, "turn", "older", "", 0, Some(5_000)),
            span("x0", Some("t1"), "run", "Bash", "make", 1_000, Some(2_000)),
            span("t2", None, "turn", "fix it", "", 10_000, None),
            span("m1", Some("t2"), "model", "claude-opus-5-5", "", 10_000, Some(11_000)),
            span("m2", Some("t2"), "model", "claude-fable-5-2", "from claude-opus-5-5", 11_000, Some(12_000)),
            // Four reads one after another, then three at once.
            span("r1", Some("t2"), "read", "Read", "a.rs", 12_000, Some(13_000)),
            span("r2", Some("t2"), "read", "Read", "b.rs", 13_000, Some(14_000)),
            span("r3", Some("t2"), "read", "Read", "c.rs", 14_000, Some(15_000)),
            span("r4", Some("t2"), "read", "Read", "d.rs", 15_000, Some(16_000)),
            span("e1", Some("t2"), "edit", "Edit", "x.rs", 16_000, Some(17_000)),
            span("g1", Some("t2"), "net", "WebFetch", "https://a", 17_000, Some(18_000)),
            span("g2", Some("t2"), "net", "WebFetch", "https://b", 17_000, Some(19_000)),
            span("g3", Some("t2"), "net", "WebFetch", "https://c", 17_000, Some(20_000)),
            span("d1", Some("t2"), "edit", "Edit", "CLAUDE.md", 20_000, Some(21_000)),
            span("d2", Some("t2"), "edit", "Edit", "y.rs", 21_000, Some(22_000)),
            span("bg", Some("t1"), "run", "Bash", "cargo test", 2_000, None),
            span("hk", Some("t2"), "hook", "PostToolUse:Write", "", 22_500, Some(22_500)),
        ];
        spans[16]["failed"] = serde_json::json!(true);
        spans[16]["why"] = serde_json::json!("Out-File: no path");
        spans[0]["end"] = serde_json::json!(5_000);
        spans[13]["failed"] = serde_json::json!(true);
        spans[13]["why"] = serde_json::json!("hook: CLAUDE.md is protected");
        spans[14]["failed"] = serde_json::json!(true);
        spans[14]["why"] = serde_json::json!("denied");
        spans[1]["failed"] = serde_json::json!(true); // the older turn's: not counted
        spans[15]["background"] = serde_json::json!(true);
        let doc = serde_json::json!({"agent": "claude", "model": "opus", "now": 30_000,
            "waiting": {"text": "waits for you: Claude needs your permission to use Bash", "at": 25_000},
            "spans": spans});
        let raw = trace_view(&doc.to_string(), 120, false);
        let text: Vec<String> = raw.iter().map(|l| strip(l)).collect();
        let row =
            |what: &str| text.iter().find(|l| l.contains(what)).unwrap_or_else(|| panic!("{what}: {text:#?}")).clone();
        assert!(text[0].contains("✗ 2 failed  hooks ✗ 1"), "the latest turn's, a hook's apart: {}", text[0]);
        assert!(text[1].contains("net") && text[1].contains("hook") && !text[1].contains("browser"), "{}", text[1]);
        assert!(row("PostToolUse:Write").contains("✗ Out-File: no path"), "{}", row("PostToolUse:Write"));
        assert!(text[2].starts_with("⏸ waits for you: Claude needs your permission to use Bash · 5.0s"), "{text:#?}");
        assert!(raw[2].contains("\x1b[1;33m"), "{:?}", raw[2]);
        assert!(
            text[3].starts_with("in the background ▶ cargo test") && text[3].trim_end().ends_with("28s"),
            "{text:#?}"
        );
        assert!(row("▾ fix it").contains("read 4 · edit 3 · net 3"), "{}", row("▾ fix it"));
        assert!(row("→").contains("◆ opus-5-5 → fable-5-2"), "{}", row("→"));
        // Four reads in a row: the last, `+3`, from the first's start.
        assert!(row("d.rs").contains("Read d.rs +3") && row("d.rs").contains(" 4.0s"), "{}", row("d.rs"));
        assert!(!text.iter().any(|l| l.contains("a.rs") || l.contains("c.rs")), "folded");
        // Three fetched at once: `×3`.
        assert!(row("https://c").contains("WebFetch https://c ×3"), "{}", row("https://c"));
        // Failed: never folded, each with why.
        assert!(row("CLAUDE.md").contains("✗ hook: CLAUDE.md is protected"), "{}", row("CLAUDE.md"));
        assert!(row("y.rs").contains("✗ denied"), "{}", row("y.rs"));
        assert!(row("x.rs").starts_with("  Edit x.rs"), "two edits apart: not folded: {}", row("x.rs"));
        // Nothing waited on, none in the background: neither line.
        let mut plain = doc.clone();
        plain["waiting"] = serde_json::Value::Null;
        plain["spans"][15]["end"] = serde_json::json!(29_000);
        let text: Vec<String> = trace_view(&plain.to_string(), 120, false).iter().map(|l| strip(l)).collect();
        assert!(!text.iter().any(|l| l.starts_with('⏸') || l.starts_with("in the background")), "{text:#?}");
    }

    /// The Trace tab: what it asks for; the figures and the colours' key;
    /// the latest turn open (an older one a line, `e` opens every one), its
    /// steps a row each in their kind's colour, each bar where the step ran
    /// in the turn's time; a subagent's steps under its call; a failed step
    /// red with `✗`; one running bold with `▶`; a file by its end; after a
    /// turn over, how long the agent has waited. No agent: said so.
    #[test]
    fn the_trace_is_a_waterfall_of_the_turns() {
        let mut b = board();
        b.tab = Tab::Trace;
        assert_eq!(b.main_query().unwrap(), owned(&["trace-pane", "-J", "-t", "%1"]));
        let span = |id: &str,
                    parent: Option<&str>,
                    kind: &str,
                    name: &str,
                    detail: &str,
                    s: i64,
                    e: Option<i64>,
                    failed: bool| {
            serde_json::json!({"id": id, "parent": parent, "kind": kind, "name": name, "detail": detail,
                "start": s, "end": e, "failed": failed, "tokens": if kind == "model" { 1200 } else { 0 }})
        };
        let doc = |spans: Vec<serde_json::Value>, now: i64| {
            serde_json::json!({"agent": "claude", "model": "opus", "cost": 2.5, "tokens": 41_000, "now": now, "spans": spans})
                .to_string()
        };
        let spans = vec![
            span("t1", None, "turn", "first", "", 0, Some(5_000), false),
            span("m0", Some("t1"), "model", "opus", "", 0, Some(5_000), false),
            span("t2", None, "turn", "fix the test", "", 10_000, None, false),
            span("m1", Some("t2"), "model", "opus", "", 10_000, Some(20_000), false),
            span(
                "r1",
                Some("t2"),
                "read",
                "Read",
                r"C:\Users\me\src\keepane\src\server\dashboard_parts\view.rs",
                20_000,
                Some(30_000),
                false,
            ),
            span("x1", Some("t2"), "run", "Bash", "cargo test", 30_000, Some(60_000), true),
            span("a1", Some("t2"), "agent", "Task", "find it", 60_000, Some(70_000), false),
            span("g1", Some("a1"), "read", "Glob", "**/*.rs", 62_000, Some(63_000), false),
            span("th", Some("t2"), "model", "", "", 70_000, None, false),
        ];
        let raw = trace_view(&doc(spans.clone(), 110_000), 100, false);
        let text: Vec<String> = raw.iter().map(|l| strip(l)).collect();
        assert!(
            text[0].starts_with("claude  opus  $2.50  41k tokens  model calls 3  tools 4  ✗ 1 failed"),
            "{text:#?}"
        );
        assert!(raw[1].contains("\x1b[35m█\x1b[0m model") && raw[1].contains("\x1b[36m▓\x1b[0m read"), "{:?}", raw[1]);
        assert!(text[2].starts_with("▸ first") && text[2].trim_end().ends_with("5.0s"), "{text:#?}");
        assert!(text[3].starts_with("▾ fix the test running") && text[3].trim_end().ends_with("1m40s"), "{text:#?}");
        assert!(!text.iter().any(|l| l.contains("opus 1.2k tokens") && l.contains("5.0s")), "the older turn closed");
        // Bars: 100 columns, a label of 55, 7 for the time, 35 for the bar
        // from column 65, over the turn's 100 s.
        let bar = |row: &str| {
            let s = &row[row.char_indices().nth(65).unwrap().0..];
            let from = s.chars().position(|c| c != ' ').unwrap();
            (from, s.chars().filter(|c| "█▓▒▶".contains(*c)).count())
        };
        let row =
            |what: &str| text.iter().find(|l| l.contains(what)).unwrap_or_else(|| panic!("{what}: {text:#?}")).clone();
        assert_eq!(bar(&row("opus 1.2k tokens")), (0, 3), "0-10 s of 100: 3 of 35 columns");
        assert_eq!(bar(&row("cargo test")), (7, 10), "20-50 s");
        assert!(
            row("Read").contains(r"Read …\") && row("Read").contains(r"\dashboard_parts\view.rs"),
            "{}",
            row("Read")
        );
        assert!(row("Glob").starts_with("    Glob **/*.rs"), "under its call, a pattern whole: {}", row("Glob"));
        let failed = raw.iter().find(|l| l.contains("cargo test")).unwrap();
        assert!(failed.contains("\x1b[31m$\x1b[0m") && failed.contains("\x1b[31m✗"), "{failed:?}");
        assert!(row("cargo test").starts_with("  $ ✗ cargo test"), "a command as typed: {}", row("cargo test"));
        // The call running names no model: the agent's.
        assert!(row("thinking").starts_with("  opus thinking"), "{}", row("thinking"));
        let unknown = serde_json::json!({"agent": "codex", "model": null, "now": 110_000, "spans": spans.clone()});
        let unknown: Vec<String> = trace_view(&unknown.to_string(), 100, false).iter().map(|l| strip(l)).collect();
        assert!(unknown.iter().any(|l| l.starts_with("  model thinking")), "no model known: the word: {unknown:#?}");
        assert_eq!(
            [model_short("claude-opus-5-5"), model_short("claude-haiku-4-5-20251001"), model_short("gpt-5.5")],
            ["opus-5-5", "haiku-4-5", "gpt-5.5"]
        );
        let thinking = raw.iter().find(|l| strip(l).contains("thinking")).unwrap();
        // Running: bold; it runs to now, the turn's end, so no room for its tip.
        assert!(thinking.contains("\x1b[1;35m") && !strip(thinking).contains('▶'), "{thinking:?}");
        assert!(!text.iter().any(|l| l.contains("waiting for you")), "a turn runs");
        // Every turn open.
        let all: Vec<String> = trace_view(&doc(spans.clone(), 110_000), 100, true).iter().map(|l| strip(l)).collect();
        assert!(all.iter().any(|l| l.starts_with("▾ first")) && all.len() > text.len() + 1, "{all:#?}");
        // The last turn over: how long it has waited.
        let mut over = spans.clone();
        over[2]["end"] = serde_json::json!(80_000);
        over.retain(|s| s["id"] != "th");
        let text: Vec<String> = trace_view(&doc(over, 200_000), 100, false).iter().map(|l| strip(l)).collect();
        assert_eq!(text.last().unwrap(), "░ waiting for you · 2m00s");
        // No agent; no answer yet.
        let none = serde_json::json!({"pane": "%1", "agent": null, "now": 0, "spans": []}).to_string();
        assert!(strip(&trace_view(&none, 80, false)[0]).starts_with("No agent in this pane"));
        assert!(strip(&trace_view("", 80, false)[0]).starts_with("reading the trace"));
        // A panel of 40 (the dashboard beside its lists): a label of 16, the
        // bars their 15 columns.
        let forty: Vec<String> = trace_view(&doc(spans.clone(), 110_000), 40, false).iter().map(|l| strip(l)).collect();
        let tests = forty.iter().find(|l| l.contains("cargo")).unwrap();
        assert!(tests.contains('▓') && tests.chars().count() <= 40, "{forty:#?}");
        // Every row, the ruler too, within the width: a bar to the end not cut.
        assert!(text.iter().chain(&forty).all(|l| l.chars().count() <= 100), "{text:#?}");
        let ruler = text.iter().find(|l| l.starts_with("    ") && l.trim_start().starts_with('0')).unwrap();
        assert_eq!(ruler.chars().count(), 100, "the ruler ends at the edge: {ruler:?}");
        // At any width from 40 on: every step row within it, its bar drawn.
        for w in 40..=220 {
            let at: Vec<String> = trace_view(&doc(spans.clone(), 110_000), w, false).iter().map(|l| strip(l)).collect();
            let rows: Vec<&String> = at.iter().filter(|l| l.contains("cargo") || l.contains("Glob")).collect();
            assert!(rows.iter().all(|l| l.chars().count() <= w && l.contains(['▓', '▒'])), "{w}: {at:#?}");
        }
        // Narrow: no bars, the rows still.
        let narrow: Vec<String> = trace_view(&doc(spans, 110_000), 30, false).iter().map(|l| strip(l)).collect();
        assert!(
            narrow[2..].iter().all(|l| !l.contains('█')) && narrow.iter().any(|l| l.contains("cargo")),
            "{narrow:#?}"
        );
        // `e` opens every turn, and closes them again.
        b.focus = Panel::Main;
        b.key(Key::plain(KeyCode::Char('e')));
        assert!(b.trace_all);
        b.key(Key::plain(KeyCode::Char('e')));
        assert!(!b.trace_all);
    }

    /// To the top (`g`, Home) and the bottom (`G`, End), in a screen and in
    /// the trace, both read from the bottom: a
    /// page of lines in sight each time, the first or the last, never an
    /// empty panel; `k` held past the top stays there.
    #[test]
    fn the_main_panel_scrolls_to_its_ends_and_no_further() {
        let mut b = board();
        b.focus = Panel::Main;
        let shown = |b: &Board| {
            let layout = b.layout();
            b.main_box(layout.main.unwrap())
                .iter()
                .map(|l| strip(l).trim_matches('│').trim().to_string())
                .collect::<Vec<_>>()
        };
        b.tab = Tab::Screen;
        b.set_main((0..100).map(|i| format!("line {i}")).collect());
        let _ = b.frame();
        b.key(Key::plain(KeyCode::Char('g')));
        let s = shown(&b);
        assert!(s.iter().any(|l| l == "line 0") && s.iter().filter(|l| l.starts_with("line ")).count() > 5, "{s:#?}");
        for _ in 0..50 {
            b.key(Key::plain(KeyCode::Char('k')));
        }
        assert!(shown(&b).iter().any(|l| l == "line 0"), "held past the top");
        b.key(Key::plain(KeyCode::Char('G')));
        assert!(shown(&b).iter().any(|l| l == "line 99"));
        // Shorter than the panel: nowhere to scroll, all of it in sight.
        b.set_main((0..3).map(|i| format!("line {i}")).collect());
        let _ = b.frame();
        b.key(Key::plain(KeyCode::Char('g')));
        assert_eq!((b.scroll, shown(&b).iter().filter(|l| l.starts_with("line ")).count()), (0, 3));
        // The trace, read from the bottom too: the latest step in sight at
        // once and as more come; g the top, G the bottom again.
        b.tab = Tab::Trace;
        let doc = |n: usize| {
            let spans: Vec<serde_json::Value> = (0..n)
                .map(|i| {
                    serde_json::json!({"id": format!("s{i}"), "parent": if i == 0 { None } else { Some("s0") },
                        "kind": if i == 0 { "turn" } else { "read" }, "name": format!("step{i}"), "detail": "",
                        "start": i * 1000, "end": i * 1000 + 500, "failed": false, "tokens": 0})
                })
                .collect();
            serde_json::json!({"agent": "claude", "model": "m", "now": 70_000, "spans": spans}).to_string()
        };
        b.set_main(vec![doc(60)]);
        let _ = b.frame();
        let s = shown(&b);
        assert!(s.iter().any(|l| l.starts_with("step59")), "the latest at once: {s:#?}");
        b.set_main(vec![doc(64)]);
        let _ = b.frame();
        assert!(shown(&b).iter().any(|l| l.starts_with("step63")), "and as more come");
        b.key(Key::plain(KeyCode::Char('g')));
        assert!(shown(&b).iter().any(|l| l.starts_with("claude")), "the top");
        b.key(Key::plain(KeyCode::Char('G')));
        assert!(shown(&b).iter().any(|l| l.starts_with("step63")), "the bottom again");
        // T: straight to the trace from any panel.
        b.tab = Tab::Screen;
        b.focus = Panel::Panes;
        b.key(Key::plain(KeyCode::Char('T')));
        assert_eq!(b.tab, Tab::Trace);
    }

    /// `L`: the paired machines on the bottom line, one picked, with what
    /// each has here; `x` and `c` (this machine's side only) at once, `R`
    /// and `D` (take back what it has here, forget) ask first.
    #[test]
    fn l_lists_the_paired_machines_to_connect_disconnect_or_forget() {
        let mut b = board();
        assert!(!b.wants_machines());
        assert_eq!(b.key(Key::ch('L')), Action::Redraw);
        assert!(b.wants_machines(), "read while they are listed");
        assert!(strip(&b.foot()).contains("none paired"), "{}", strip(&b.foot()));
        b.set_machines(
            r#"[{"addr":"10.0.0.2:7681","name":"mac","connected":true,"sessions":2,"full":true,"shared":0},
                {"addr":"10.0.0.3:7681","name":null,"connected":false,"sessions":0,"full":false,"shared":2},
                {"name":"no address"}]"#,
        );
        assert_eq!(b.machines.len(), 2, "one with no address is none");
        let foot = strip(&b.foot());
        assert!(
            foot.contains("mac · 2 sessions · has full")
                && foot.contains("10.0.0.3:7681 · disconnected · has 2 shared"),
            "{foot}"
        );
        // Revoked after a yes: `link-allow --none`, still paired.
        b.key(Key::ch('R'));
        assert!(strip(&b.foot()).contains("take back all mac (10.0.0.2:7681) has here?"), "{}", strip(&b.foot()));
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["link-allow", "10.0.0.2:7681", "--none"])));
        b.key(Key::ch('L'));
        // The first is picked: connected already; disconnected at once.
        assert_eq!(b.key(Key::ch('c')), Action::Redraw);
        assert_eq!(b.note.as_deref(), Some("mac (10.0.0.2:7681) is connected already"));
        b.key(Key::ch('L'));
        assert_eq!(b.key(Key::ch('x')), Action::Run(owned(&["link-disconnect", "10.0.0.2:7681"])));
        assert!(!b.wants_machines(), "done: the list closes");
        // The second, disconnected: asked again at once (it lets nothing
        // in: what it has here is the same either way).
        b.key(Key::ch('L'));
        b.key(Key::ch('j'));
        b.key(Key::ch('j'));
        assert_eq!(b.key(Key::ch('x')), Action::Redraw);
        assert_eq!(b.note.as_deref(), Some("10.0.0.3:7681 is disconnected already"));
        b.key(Key::ch('L'));
        b.key(Key::ch('j'));
        assert_eq!(b.key(Key::ch('c')), Action::Run(owned(&["link-connect", "10.0.0.3:7681"])));
        // Everything shared with it, to see only: said as the server says it,
        // and there is something to take back.
        b.set_machines(r#"[{"addr":"10.0.0.6:7681","connected":true,"sessions":0,"full":false,"shared":0,"all":true,"has":"all to see"}]"#);
        b.key(Key::ch('L'));
        assert!(strip(&b.foot()).contains("10.0.0.6:7681 · connected · has all to see"), "{}", strip(&b.foot()));
        assert_eq!(b.key(Key::ch('R')), Action::Redraw);
        assert!(strip(&b.foot()).contains("take back all 10.0.0.6:7681 has here?"), "{}", strip(&b.foot()));
        b.key(Key::ch('n'));
        // One that has nothing here: nothing to take back, said so.
        b.set_machines(
            r#"[{"addr":"10.0.0.4:7681","connected":true,"sessions":0,"full":false,"shared":0,"has":"nothing"}]"#,
        );
        b.key(Key::ch('L'));
        assert_eq!(b.key(Key::ch('R')), Action::Redraw);
        assert_eq!(b.note.as_deref(), Some("10.0.0.4:7681 has nothing here already"));
        b.set_machines(
            r#"[{"addr":"10.0.0.2:7681","name":"mac","connected":true,"sessions":2,"full":true,"shared":0}]"#,
        );
        // Forgotten only after a yes; any other key leaves it.
        b.key(Key::ch('L'));
        assert_eq!(b.key(Key::ch('D')), Action::Redraw);
        assert!(strip(&b.foot()).contains("forget mac (10.0.0.2:7681)?"), "{}", strip(&b.foot()));
        assert_eq!(b.key(Key::ch('n')), Action::Redraw);
        assert_eq!(b.note.as_deref(), Some("left as it was"));
        b.key(Key::ch('L'));
        b.key(Key::ch('D'));
        assert_eq!(b.key(Key::ch('y')), Action::Run(owned(&["link-remove", "10.0.0.2:7681"])));
        // What it asks and what it runs are in the lists the board keeps to.
        assert!(QUERIES.contains(&"link-list"));
        for a in ["link-connect", "link-disconnect", "link-allow", "link-remove"] {
            assert!(ACTIONS.contains(&a), "{a}");
        }
        assert!(needs_yes(&owned(&["link-allow", "a:1", "--none"])) && needs_yes(&owned(&["link-remove", "a:1"])));
        assert!(!needs_yes(&owned(&["link-disconnect", "a:1"])) && !needs_yes(&owned(&["link-connect", "a:1"])));
        // A machine's name is its own to say and can be long (a macOS
        // runner's is over 60 columns): cut to 24, so that the keys, the
        // question's end and a heading's address stay in sight.
        let long = "sat12-bq155-608590f5-b79a-4c93-a7e7-4b9a4862ec22-865F5B681961.local";
        assert_eq!(name_said(long), "sat12-bq155-608590f5-b7…");
        assert_eq!((width_of(&name_said(long)), name_said("mac")), (NAME_MOST, "mac".to_string()));
        // An older server's table says no `shared`: nothing claimed about
        // what it has, and `R` still asks rather than saying "nothing".
        b.set_machines(r#"[{"addr":"10.0.0.5:7681","connected":true,"sessions":0,"full":false}]"#);
        b.key(Key::ch('L'));
        assert!(!strip(&b.foot()).contains("has "), "{}", strip(&b.foot()));
        assert_eq!(b.key(Key::ch('R')), Action::Redraw);
        assert!(strip(&b.foot()).contains("take back all 10.0.0.5:7681 has here?"), "{}", strip(&b.foot()));
        b.key(Key::ch('n'));
        b.set_machines(&format!(r#"[{{"addr":"10.0.0.2:7681","name":"{long}","connected":true,"sessions":1}}]"#));
        b.key(Key::ch('L'));
        let foot = strip(&b.foot());
        let keys = foot.find("D forget").expect("the keys");
        assert!(keys < 60 && foot.find("sat12").is_some_and(|at| at > keys), "the keys before the machines: {foot}");
        assert!(!foot.contains(long) && foot.contains("sat12-bq155-608590f5-b7… · 1 sessions"), "{foot}");
        b.key(Key::ch('D'));
        let q = strip(&b.foot());
        assert!(q.contains("forget sat12-bq155-608590f5-b7… (10.0.0.2:7681)?") && q.contains("y yes"), "{q}");
        b.key(Key::ch('n'));
        // An older server's table, or none: no machines, and any key closes.
        b.set_machines("MACHINE  KEY\n");
        b.key(Key::ch('L'));
        assert!(strip(&b.foot()).contains("none paired"));
        assert_eq!(b.key(Key::ch('x')), Action::Redraw);
        assert!(!b.wants_machines());
    }
}
