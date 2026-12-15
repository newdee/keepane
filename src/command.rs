//! The keepane command language, shared by the `keepane` CLI, the `:` prompt,
//! key bindings and the config file.

use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Target {
    pub session: Option<String>,
    /// Window index or name.
    pub window: Option<String>,
    pub pane: Option<usize>,
    /// `%N`: a pane by its id (as `list-panes` shows it), wherever it is.
    /// It stays the same pane when others come and go, which an index does
    /// not.
    pub pane_id: Option<u32>,
    /// `%name`: a pane by the name `rename-pane` gave it, wherever it is.
    pub pane_name: Option<String>,
    /// `host:port/…`: the rest names a pane of the keepane server on that
    /// machine (docs/design/link.md). Only `send-message` goes there.
    pub remote: Option<String>,
}

impl Target {
    /// Parse `session`, `session:window`, `:window`, `session:window.pane`,
    /// `%N` for a pane by its id, `%name` for a pane by its name, or a
    /// pane's full address `$1:@3.%7`, where the session and window say
    /// where the pane is expected to be; `host:port/` in front of any of
    /// these names it on another machine.
    pub fn parse(s: &str) -> Target {
        if let Some((machine, rest)) = crate::link::split_remote(s) {
            return Target { remote: Some(machine.to_string()), ..Target::parse(rest) };
        }
        if let Some(p) = s.strip_prefix('%') {
            let (pane_id, pane_name) = pane_ref(p);
            return Target { pane_id, pane_name, ..Default::default() };
        }
        let (sess, rest) = match s.split_once(':') {
            Some((a, b)) => (if a.is_empty() { None } else { Some(a.to_string()) }, Some(b)),
            None => (if s.is_empty() { None } else { Some(s.to_string()) }, None),
        };
        let (mut pane_id, mut pane_name) = (None, None);
        let (win, pane) = match rest {
            Some(r) => match r.split_once('.') {
                Some((w, p)) => {
                    let w = if w.is_empty() { None } else { Some(w.to_string()) };
                    match p.strip_prefix('%') {
                        Some(p) => {
                            (pane_id, pane_name) = pane_ref(p);
                            (w, None)
                        }
                        None => (w, p.parse().ok()),
                    }
                }
                None => (if r.is_empty() { None } else { Some(r.to_string()) }, None),
            },
            None => (None, None),
        };
        Target { session: sess, window: win, pane, pane_id, pane_name, remote: None }
    }

    /// The pane is named by id or name, not by its place in a window.
    pub fn names_pane(&self) -> bool {
        self.pane_id.is_some() || self.pane_name.is_some()
    }
}

/// What follows `%`: a pane id when it is all digits, else a pane name.
fn pane_ref(p: &str) -> (Option<u32>, Option<String>) {
    match p.parse() {
        Ok(id) => (Some(id), None),
        Err(_) => (None, Some(p.to_string())),
    }
}

/// What `create-pane` makes (boxed in `Cmd`, which it would otherwise
/// double in size).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatePane {
    /// `session`, `window` or `split`.
    pub kind: String,
    pub target: Option<Target>,
    pub session_name: Option<String>,
    pub horizontal: bool,
    pub cwd: Option<String>,
    pub name: Option<String>,
    pub mode: Option<String>,
    pub message: Option<String>,
    /// `-e NAME=value`: the new pane's own environment.
    pub env: Vec<(String, String)>,
    pub argv: Vec<String>,
}

/// What `link-start` asks another machine for (boxed in `Cmd`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPane {
    /// `host:port` of the machine.
    pub addr: String,
    /// Its session to put the pane in; that machine picks one named after
    /// this one otherwise.
    pub session: Option<String>,
    pub name: Option<String>,
    pub mode: Option<String>,
    pub cwd: Option<String>,
    /// The program and its arguments; its default shell when empty.
    pub argv: Vec<String>,
}

/// Where `move-message` puts a queued message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveTo {
    Up,
    Down,
    Top,
}

impl MoveTo {
    fn as_str(self) -> &'static str {
        match self {
            MoveTo::Up => "up",
            MoveTo::Down => "down",
            MoveTo::Top => "top",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneSel {
    Dir(Dir),
    Next,
    Prev,
    Last,
    /// A pane named in full (`session:window.pane`), in whatever window.
    Target(Target),
    Index(usize),
}

/// One line of a `display-menu`: a label, the key that picks it, and what it
/// runs. A label with no command is a separator (tmux writes it as `""`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub name: String,
    pub key: Option<String>,
    pub cmd: Option<Box<Cmd>>,
}

/// What an agent's hook said of its session on standard input, as
/// `pane-ready` passes it on (docs/design/agent-accuracy.md): which session
/// it is, the file it writes, its model. Each as the hook gave it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HookSaid {
    pub session: Option<String>,
    pub transcript: Option<String>,
    pub model: Option<String>,
    /// How its turn ended, when its stop hook says (Cursor's `status`):
    /// `aborted` is the person breaking it off.
    pub status: Option<String>,
}

/// What a `chat-*` command is asked (docs/design/chat.md). A channel is
/// named by its name (`#` optional) or its id (whole, or 8 or more of its
/// last characters: its first are the time it was made).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChatCmd {
    /// `chat-new NAME [--topic TEXT] [--tag T]...`: a channel; its id back.
    New {
        name: String,
        topic: String,
        tags: Vec<String>,
    },
    /// `chat-list [MACHINE] [--tag T]... [-J] [--cached]`: the channels
    /// (those with every tag); of a paired machine, those this one may look
    /// at there. `--cached`: what was last heard from it, at once (the board).
    List {
        machine: Option<String>,
        tags: Vec<String>,
        json: bool,
        cached: bool,
        /// `--machines`: these channels, then those of every paired machine
        /// this one may look at there (`MACHINE/ID`, with its name), as last
        /// heard (the board).
        machines: bool,
    },
    /// `chat-join CHAN [--as HANDLE] [--role ROLE] [--hear all|mentions]`:
    /// the calling pane a member (again: its handle, role or what it hears
    /// changed; an offline member of that handle: this pane is it now).
    Join {
        channel: String,
        handle: Option<String>,
        role: Option<String>,
        hear: Option<String>,
    },
    /// `chat-leave CHAN [HANDLE]`: the calling pane leaves; outside every
    /// pane, the person takes the member of that handle out.
    Leave {
        channel: String,
        handle: Option<String>,
    },
    /// `chat-say CHAN [--file PATH]... [--re N] TEXT`: said in it;
    /// `@handle` tells that member; each file copied into the channel with
    /// the line (the text may then be empty); `--re` makes it a reply to
    /// line N's thread.
    Say {
        channel: String,
        text: String,
        files: Vec<String>,
        re: Option<u64>,
    },
    /// `chat-read CHAN [-n N] [--all] [--peek] [--wait SECS] [--thread N]
    /// [-J] [--cached]`: what came since the caller last read (`--all`: the
    /// last N of it); `--peek` moves no read position; `--thread`, line N's
    /// thread (its first line and every reply), moving none either.
    Read {
        channel: String,
        n: Option<usize>,
        all: bool,
        peek: bool,
        wait: Option<u64>,
        json: bool,
        cached: bool,
        thread: Option<u64>,
    },
    /// `chat-who CHAN [-J] [--cached]`: its members, each who and where.
    Who {
        channel: String,
        json: bool,
        cached: bool,
    },
    Topic {
        channel: String,
        topic: String,
    },
    /// `chat-tag CHAN [+T] [-T]...`: tags added (`+`) and taken off (`-`).
    Tag {
        channel: String,
        add: Vec<String>,
        remove: Vec<String>,
    },
    Rename {
        channel: String,
        name: String,
    },
    /// Its files moved to `deleted`; from outside every pane only.
    Delete {
        channel: String,
    },
    /// `chat-dir CHAN`: the folder the files sent in it are copied to.
    Dir {
        channel: String,
    },
    /// `chat-group-files CHAN [-J] [--cached]`: its group files, the newest
    /// first: each with its path, or (to another machine) its link
    /// (docs/design/chat.md §13).
    GroupFiles {
        channel: String,
        json: bool,
        cached: bool,
    },
    /// `chat-group-file-rm CHAN FILE`: a group file deleted, by the pane
    /// that sent it or the person.
    GroupFileRm {
        channel: String,
        file: String,
    },
    /// `chat-pick [CHAN]`: the channel the person picked last in the
    /// board or on the page (printed), or that one now (kept), so every
    /// board and page opens on it.
    Pick {
        channel: Option<String>,
    },
}

/// When a scheduled message goes (`send-message --in` / `--at`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Due {
    /// This many seconds from when it is sent.
    In(u64),
    /// This machine's local time: a time of day (`14:30`, the next one) or a
    /// day and a time (`2026-11-23 09:00`), as it was typed.
    At(String),
}

/// How far ahead a message may be scheduled.
pub const DUE_MOST_SECS: u64 = 30 * 86_400;

/// `--in`'s value: seconds, or a number with `s`, `m`, `h` or `d`.
fn due_in(v: &str) -> Option<u64> {
    let v = v.trim();
    let (num, unit) = match v.char_indices().last()? {
        (i, c) if c.is_ascii_alphabetic() => (&v[..i], c.to_ascii_lowercase()),
        _ => (v, 's'),
    };
    let mult = match unit {
        's' => 1,
        'm' => 60,
        'h' => 3600,
        'd' => 86_400,
        _ => return None,
    };
    num.parse::<u64>().ok()?.checked_mul(mult).filter(|s| (1..=DUE_MOST_SECS).contains(s))
}

/// `--at`'s value as a day and time, or a time of day.
fn due_at(v: &str) -> Option<Result<chrono::NaiveDateTime, chrono::NaiveTime>> {
    let v = v.trim();
    for f in ["%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(v, f) {
            return Some(Ok(t));
        }
    }
    for f in ["%H:%M", "%H:%M:%S"] {
        if let Ok(t) = chrono::NaiveTime::parse_from_str(v, f) {
            return Some(Err(t));
        }
    }
    None
}

/// When `due` is, said at `now`: a time of day already past today is
/// tomorrow's; a day and time past, or further than `DUE_MOST_SECS`, is no
/// time to schedule for.
pub fn due_time(due: &Due, now: chrono::DateTime<chrono::Local>) -> Result<chrono::DateTime<chrono::Local>, String> {
    use chrono::TimeZone;
    let at = match due {
        Due::In(secs) => now + chrono::Duration::seconds(*secs as i64),
        Due::At(v) => {
            let local = |t: chrono::NaiveDateTime| {
                chrono::Local
                    .from_local_datetime(&t)
                    .earliest()
                    .ok_or_else(|| format!("--at {v}: no such time here (a clock change?)"))
            };
            match due_at(v).ok_or_else(|| format!("--at {v}: a time (14:30) or a day and time (2026-11-23 09:00)"))? {
                Ok(t) => {
                    let at = local(t)?;
                    if at <= now {
                        return Err(format!("--at {v}: that time has passed"));
                    }
                    at
                }
                Err(t) => {
                    let today = local(now.date_naive().and_time(t))?;
                    if today > now { today } else { local((now.date_naive() + chrono::Days::new(1)).and_time(t))? }
                }
            }
        }
    };
    if (at - now).num_seconds() > DUE_MOST_SECS as i64 {
        return Err(format!("more than {} days ahead", DUE_MOST_SECS / 86_400));
    }
    Ok(at)
}

/// What `share` is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareWhat {
    /// `-J`: every share, ended ones too, as JSON (the dashboard's page 2).
    List { json: bool },
    /// `for_secs`: None is the default (24 hours), Some(0) no end.
    Add { path: String, for_secs: Option<u64>, once: bool },
    /// One by its number, or every one (None).
    Stop(Option<u32>),
    /// `share extend ID [--for TIME]`: a share's time set again from now
    /// (its link the same, even one whose time was up).
    Extend { id: u32, for_secs: Option<u64> },
    /// `share again ID`: the same file or folder shared on a new link (the
    /// old one ends).
    Again(u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    NewSession {
        name: Option<String>,
        window_name: Option<String>,
        cwd: Option<String>,
        detached: bool,
        argv: Vec<String>,
        /// `-A`: attach to the session instead if it already exists.
        attach_existing: bool,
        /// `-x cols -y rows`: the size of a session made with `-d` (or from
        /// a script), which has no terminal to take it from.
        size: (Option<u16>, Option<u16>),
        /// `-e NAME=value`: its first pane's own environment.
        env: Vec<(String, String)>,
    },
    AttachSession {
        target: Option<Target>,
        detach_others: bool,
    },
    DetachClient {
        /// `-a`: every client but this one; with a session, every client of it.
        all: bool,
        target: Option<Target>,
    },
    ListSessions,
    ListWindows {
        target: Option<Target>,
    },
    /// `list-marks [-J] [-t pane]`: the commands the pane's shell ran that
    /// are still on screen or in its scrollback.
    ListMarks {
        target: Option<Target>,
        /// `-J`: as JSON, with each command's lines: where what was typed
        /// ends, where what it printed stops, and the command itself.
        json: bool,
    },
    /// `link-mirror <machine> [--stop]`: copy that machine's sessions again now
    /// (every paired machine is copied by itself), or stop copying them; its
    /// sessions are sessions here (docs/design/link.md, decision 17).
    LinkMirror {
        addr: String,
        stop: bool,
    },
    /// `show-mirror [machine] [-t pane] [-J]`: the copies kept, one's sessions,
    /// or one pane's screen in it.
    ShowMirror {
        addr: Option<String>,
        pane: Option<u32>,
        json: bool,
    },
    /// `show-changes [-J] [-S] [-s seq] [-t pane]`: the server's changes after
    /// number `seq` (docs/design/link.md, decision 17), one pane's with `-t`;
    /// `-S`: every pane's screen now instead, where a copy starts.
    ShowChanges {
        since: Option<u64>,
        target: Option<Target>,
        json: bool,
        snapshot: bool,
    },
    /// `status-line [-J] [-t session|pane]`: the session's status line as
    /// drawn, for a script or the phone page; `-J`: its parts and their
    /// colours. A pane: drawn where it is shown, its window the current one.
    StatusLine {
        target: Option<Target>,
        json: bool,
    },
    /// `list-agents [-J]`: the agents the panes run (Claude Code, Codex,
    /// pi), each with its model, cost, tokens, context, CPU and memory.
    ListAgents {
        /// `-J`: as JSON, every figure as a number.
        json: bool,
    },
    /// `ssh-hosts [-J]`: the machines reached with `ssh` (the panes'
    /// connections, `~/.ssh/config`, `known_hosts`), last used first.
    SshHosts {
        json: bool,
    },
    /// `trace-pane [-J] [-t pane]`: what the pane's agent did, step by step:
    /// its latest turns, each model call and tool in them, from when to when.
    TracePane {
        target: Option<Target>,
        json: bool,
    },
    /// `list-dir [-a] [-t pane] DIR`: DIR's entries as JSON
    /// (`{"entries":[{"name","dir","size"}],"more":N}`), directories first,
    /// hidden ones with `-a`, as the board's `[0]` lists them. With `-t` a
    /// pane of another machine, run on that machine (its directories).
    ListDir {
        target: Option<Target>,
        hidden: bool,
        dir: String,
    },
    /// `preview-file [-a] [-w width] [-i emoji|nerd] [-t pane] PATH`: what
    /// PATH holds, as the board's `[4]` shows a file or a directory picked in
    /// `[0]`, in `width` columns. With `-t` a pane of another machine, read
    /// on that machine.
    PreviewFile {
        target: Option<Target>,
        hidden: bool,
        width: u16,
        icons: String,
        path: String,
    },
    /// `git-view [-w width] [-i emoji|nerd] [-t pane] DIR [COMMAND]`: the
    /// board's Git tab for a pane in DIR running COMMAND. With `-t` a pane of
    /// another machine, looked at on that machine.
    GitView {
        target: Option<Target>,
        width: u16,
        icons: String,
        dir: String,
        command: String,
    },
    /// `copy-output [-p] [-t pane]`: what the pane's last command printed,
    /// to a paste buffer and the clipboard; `-p` prints it instead.
    CopyOutput {
        target: Option<Target>,
        print: bool,
    },
    /// `hints`: label the paths, addresses and hashes on screen; typing a
    /// label copies that one, typing it in capitals opens it.
    Hints,
    /// `shell-history [-t pane] [-c | -m] [-n count]`: the pane's own
    /// shell history, the messages delivered to it as commands marked;
    /// `-c` only the commands, `-m` only the messages sent to the pane (from
    /// the event log); `-n` the last so many.
    ShellHistory {
        target: Option<Target>,
        commands: bool,
        messages: bool,
        last: Option<usize>,
    },
    /// `list-done [-a after] [-J]`: when panes were done (`done-events`),
    /// those after number `after`; `-J` as JSON, for the phone's page.
    ListDone {
        after: u64,
        json: bool,
    },
    /// `send-message [-t|--to pane] [-r | --re id] [--task id] [-w seconds]
    /// text`: into a pane's inbox (docs/design/mailbox.md). `-r` answers the
    /// sender of the message the calling pane is working on; `--re` answers
    /// message `id` (its sender, unless `--to` says otherwise); `--task`
    /// carries task `id` on. `-w` waits until it is delivered. Who sends it,
    /// its number and its hop are keepane's to fill in, never the sender's.
    SendMessage {
        target: Option<Target>,
        reply: bool,
        re: Option<u64>,
        task: Option<u64>,
        wait: Option<u64>,
        text: String,
        /// `--in` / `--at`: sent then, not now.
        due: Option<Due>,
    },
    /// `read-message [-t pane] [-w seconds]`: take the oldest message.
    ReadMessage {
        target: Option<Target>,
        wait: Option<u64>,
    },
    /// `list-messages [-t pane] [-a]`: what waits in an inbox (all with -a).
    ListMessages {
        target: Option<Target>,
        all: bool,
        /// `-J`: as JSON, each message whole (the phone's page).
        json: bool,
    },
    /// `trace-message id [-w seconds] [-t pane]`: where a message is; -w
    /// waits until it is done with. `-t`: the pane it went to, which says
    /// the machine whose number `id` is (another machine's pane: asked there).
    TraceMessage {
        id: u64,
        target: Option<Target>,
        wait: Option<u64>,
        /// `-J`: as JSON, the record here (the dashboard's form).
        json: bool,
    },
    /// `drop-message [-t pane] id` / `drop-message [-t pane] -u`: delete a
    /// queued message, or bring back the one deleted last. `-t`: the pane
    /// whose inbox it is in (another machine's pane: done there).
    DropMessage {
        id: Option<u64>,
        undo: bool,
        target: Option<Target>,
    },
    /// `move-message [-t pane] id up|down|top`: its place in the queue;
    /// `-t` as for `drop-message`.
    MoveMessage {
        id: u64,
        to: MoveTo,
        target: Option<Target>,
    },
    /// `pane-ready [-q] [-t pane] [--session ID] [--transcript PATH]
    /// [--model NAME]`: an agent is free for its next message. Run by its
    /// hook, it passes on what the hook said of the agent's session.
    PaneReady {
        quiet: bool,
        target: Option<Target>,
        said: HookSaid,
    },
    /// `pane-busy [-q]`: the agent in the calling pane began a turn of its
    /// own (its hook, docs/design/agent-defs.md): no message goes in now.
    PaneBusy {
        quiet: bool,
    },
    /// `agent-defs [-r]`: the agent definitions the server has, and the
    /// files it skipped; `-r` reads them again first.
    AgentDefs {
        reload: bool,
    },
    /// `pane-wait [-q] [-t pane] [text]`: the program in the pane (an
    /// agent, through its hook) waits for the person: a permission, a
    /// question. Told as `done-events` `wait`.
    PaneWait {
        quiet: bool,
        target: Option<Target>,
        text: String,
    },
    /// `pane-status [text]`: what the calling pane says it is doing.
    PaneStatus {
        text: String,
    },
    /// `set-work-mode [-t pane] normal|shell|ai`.
    SetWorkMode {
        target: Option<Target>,
        mode: String,
    },
    /// `rename-pane [-t pane] name`: the name `%name` finds; "" clears it.
    RenamePane {
        target: Option<Target>,
        name: String,
    },
    /// `whoami`: the calling pane's address, place, name and mode.
    Whoami,
    /// `create-pane [-k session|window|split] [-t target] [-s session-name]
    /// [-h] [-c dir] [-n pane-name] [-m mode] [-M message] [-- command]`: a
    /// pane made by an agent (what MCP's create tools run). From inside a
    /// pane it is recorded as that pane's, counts against
    /// `agent-pane-limit`, and may run only an `agent-commands` program.
    CreatePane(Box<CreatePane>),

    /// `dashboard`: every pane at a glance, in a popup (prefix v).
    Dashboard,
    /// `list-tasks [-t session]`: every chain of messages, newest first.
    ListTasks {
        target: Option<Target>,
    },
    /// `show-task id [-J] [-t pane]`: a task's messages, step by step (-J:
    /// as JSON, each whole); `-t` as for `trace-message`.
    ShowTask {
        id: u64,
        json: bool,
        target: Option<Target>,
    },
    /// `list-events [-t target] [-S duration] [-n lines]`: the event log's
    /// lines; -n takes the last ones from memory, without reading the files.
    ListEvents {
        target: Option<Target>,
        since: Option<u64>,
        last: Option<usize>,
    },
    ListPanes {
        target: Option<Target>,
        /// `-a`: every pane on the server; `-s`: every pane in the session.
        all: bool,
        session: bool,
        /// `-F`: each pane as this format instead of the usual line.
        format: Option<String>,
    },
    KillSession {
        target: Option<Target>,
        /// `-a`: kill every session except the target.
        all_but: bool,
    },
    KillServer {
        restarting: bool,
    },
    HasSession {
        target: Target,
    },
    RenameSession {
        target: Option<Target>,
        name: String,
    },
    NewWindow {
        name: Option<String>,
        cwd: Option<String>,
        target: Option<Target>,
        argv: Vec<String>,
        /// `-d`: do not make the new window current.
        detached: bool,
        /// `-e NAME=value`: its pane's own environment.
        env: Vec<(String, String)>,
    },
    KillWindow {
        target: Option<Target>,
        all_but: bool,
    },
    RenameWindow {
        target: Option<Target>,
        name: String,
    },
    SelectWindow {
        target: Target,
    },
    /// `swap-window [-s src] [-t dst]` / `move-window [-s src] [-t dst]`:
    /// reorder the windows of a session.
    SwapWindow {
        src: Option<Target>,
        dst: Option<Target>,
        /// `move-window`: take the source out and put it at the destination,
        /// shifting the rest, instead of exchanging the two.
        move_it: bool,
    },
    NextWindow {
        target: Option<Target>,
        /// `-a`: the next window with an alert (activity, bell or silence).
        alert: bool,
    },
    PreviousWindow {
        target: Option<Target>,
        alert: bool,
    },
    LastWindow {
        target: Option<Target>,
    },
    SplitWindow {
        horizontal: bool,
        cwd: Option<String>,
        target: Option<Target>,
        argv: Vec<String>,
        /// `-d`: keep the current pane active.
        detached: bool,
        /// `-b`: put the new pane before (left of / above) the target.
        before: bool,
        /// `-f`: span the full window width/height instead of the target pane.
        full: bool,
        /// `-N count` (keepane's own): make that many new panes and tile the
        /// window. 1 is an ordinary split.
        count: u16,
        /// `-e NAME=value`: each new pane's own environment.
        env: Vec<(String, String)>,
    },
    KillPane {
        target: Option<Target>,
        all_but: bool,
    },
    SelectPane {
        sel: PaneSel,
    },
    /// `select-pane -T title` / `-m` / `-M`: name a pane, or mark it so
    /// `join-pane` and `swap-pane` know where to take a pane from.
    PaneTitle {
        target: Option<Target>,
        title: Option<String>,
        mark: bool,
        unmark: bool,
    },
    /// `resize-window [-t target] [-x width] [-y height] [-U|-D|-L|-R n]
    /// [-A|-a]`: the session's window size (every window of a session is
    /// one size here), which `window-size manual` then keeps; `-A` takes
    /// the largest attached client's size, `-a` the smallest.
    ResizeWindow {
        target: Option<Target>,
        width: Option<u16>,
        height: Option<u16>,
        /// `-U/-D/-L/-R n`: fewer or more rows / columns.
        adjust: Option<(Dir, u16)>,
        largest: bool,
        smallest: bool,
    },
    ResizePane {
        dir: Option<Dir>,
        amount: u16,
        zoom: bool,
        target: Option<Target>,
        /// `-x`/`-y`: an exact width/height in cells, or a percentage of the
        /// window ("50%").
        width: Option<String>,
        height: Option<String>,
    },
    SwapPane {
        up: bool,
        target: Option<Target>,
        /// `-s`: the pair form, tmux style: this pane and `target` change
        /// places (any two panes, even in different windows); `-U`/`-D`
        /// are then not looked at.
        source: Option<Target>,
    },
    /// `select-layout [-n|-p] [-t target] [name]`: rearrange a window's panes
    /// into one of the named layouts (tmux `select-layout`).
    SelectLayout {
        /// A layout name, or None with `next`/`prev` to cycle.
        name: Option<String>,
        next: bool,
        prev: bool,
        /// `-E`: even out the panes beside the target, keeping the layout.
        spread: bool,
        target: Option<Target>,
    },
    BreakPane {
        target: Option<Target>,
    },
    /// `join-pane [-h|-v] [-b] [-s src] [-t dst]` (and `move-pane`, the same
    /// command): take a pane out of its window and split another with it.
    JoinPane {
        src: Option<Target>,
        dst: Option<Target>,
        horizontal: bool,
        before: bool,
    },
    /// `find-window [-t target] pattern`: pick from the windows whose name,
    /// title or visible text matches.
    FindWindow {
        pattern: String,
    },
    SendKeys {
        target: Option<Target>,
        keys: Vec<String>,
        /// `-l`: every argument is literal text, never a key name.
        literal: bool,
    },
    /// `send-keys -X <name> [arg]`: run a copy-mode command by name, so a
    /// binding can drive copy mode (tmux's `-X`).
    CopyCommand {
        target: Option<Target>,
        name: String,
        arg: Option<String>,
    },
    CopyMode {
        page_up: bool,
        /// `-t`: the pane, else the client's current one.
        target: Option<Target>,
    },
    /// `display-panes`: show each pane's number for `display-time`; a digit
    /// pressed while they are up selects that pane.
    DisplayPanes,
    /// `clock-mode [-t]`: a big clock in the pane until a key is pressed.
    ClockMode {
        target: Option<Target>,
    },
    /// `voice`: record from this machine's microphone into the current
    /// pane, or end the recording under way and turn it into text (what
    /// Right Ctrl does on Windows; a key of one's own elsewhere).
    Voice,
    /// `if-shell [-b] [-F] condition command [command]`
    IfShell {
        /// `-F`: the condition is a format string, not a shell command.
        format: bool,
        condition: String,
        then_cmd: Box<Cmd>,
        else_cmd: Option<Box<Cmd>>,
    },
    /// `rotate-window [-D|-U] [-t]`: move every pane one place around the
    /// layout, keeping the layout itself.
    RotateWindow {
        down: bool,
        target: Option<Target>,
    },
    /// `refresh-client`: redraw everything this client shows.
    /// `refresh-client [-U|-D|-L|-R [n]]`: redraw; with a direction, pan
    /// this client's view of a window bigger than the client by `n` cells.
    RefreshClient {
        pan: Option<(Dir, u16)>,
    },
    /// `send-prefix [-t]`: send the prefix key itself to the pane.
    SendPrefix {
        target: Option<Target>,
    },
    /// `passthrough [-t] [on|off]`: every key typed in the pane goes to its
    /// program, the prefix too (a keepane inside it, over ssh, gets them),
    /// until a key bound in the root table to `passthrough` turns it off.
    /// No `on`/`off` flips it.
    Passthrough {
        target: Option<Target>,
        on: Option<bool>,
    },
    /// `list-commands`: the command names this keepane knows.
    ListCommands,
    /// `list-clients`: who is attached, to what, at what size.
    ListClients,
    /// `paste-buffer [-b name] [-t target] [-p]`: send a buffer (or, with no
    /// buffer named, the Windows clipboard) to a pane.
    PasteBuffer {
        name: Option<String>,
        target: Option<Target>,
        /// `-p`: bracketed paste, if the program asked for it.
        bracketed: bool,
    },
    /// `set-buffer [-b name] [-a] data`
    SetBuffer {
        name: Option<String>,
        data: String,
        append: bool,
    },
    /// `load-buffer [-b name] path` / `save-buffer [-b name] path`
    LoadBuffer {
        name: Option<String>,
        path: String,
    },
    SaveBuffer {
        name: Option<String>,
        path: String,
        append: bool,
    },
    ShowBuffer {
        name: Option<String>,
    },
    DeleteBuffer {
        name: Option<String>,
    },
    ListBuffers,
    /// `choose-buffer`: pick a buffer from a list and paste it.
    ChooseBuffer,
    /// `choose-client`: pick an attached client from a list and detach it
    /// (tmux binds this to prefix `D`).
    ChooseClient,
    /// `choose-jobs`: the task board as a picker (prefix `B`): Enter goes
    /// to the pane, `x` kills it, `r` restarts it.
    ChooseJobs,
    /// `choose-history`: what panes printed, kept a file a day (prefix `/`):
    /// a pane position, then a day, opened in `keepane view` in a popup.
    /// `-s text`: the lines of every day that hold it instead (`/` there),
    /// each opened at its line.
    ChooseHistory {
        search: Option<String>,
    },
    /// `choose-marks`: the commands every pane's shell ran that its
    /// screen still holds, newest first (prefix `Y`): Enter goes to one in
    /// copy mode, `y` copies what it printed, `r` runs it again.
    ChooseMarks,
    /// `choose-ssh`: the machines reached with `ssh` (prefix `@`): Enter
    /// goes to the pane connected to one, else connects in a new window;
    /// `s` connects in a split, `y` copies the command.
    ChooseSsh,
    /// `undo-kill`: the pane or window killed last comes back where it
    /// was, programs still running, within `undo-kill-time` seconds.
    UndoKill,
    /// `focus-pane %N`: every attached client switches to that pane and
    /// its terminal window is brought forward (a notification's button).
    FocusPane {
        pane: u32,
    },
    /// `display-menu [-T title] name key command ...`: a menu over the window;
    /// an empty name is a separator, `key` selects the entry directly.
    DisplayMenu {
        title: Option<String>,
        items: Vec<MenuItem>,
    },
    /// `display-popup [-C] [-E] [-d dir] [-x pos] [-y pos] [-w width]
    /// [-h height] [command]`: a program in a box over the window, with its
    /// own terminal.
    DisplayPopup {
        /// `-C`: close the popup this client has open.
        close: bool,
        /// `-E`: close the popup as soon as the command finishes.
        close_on_exit: bool,
        width: Option<String>,
        height: Option<String>,
        /// `-x` / `-y`: where the box goes (a column or row, a percentage,
        /// `C` for centred, `R`/`B` for the right or bottom edge); centred
        /// when not given.
        x: Option<String>,
        y: Option<String>,
        cwd: Option<String>,
        argv: Vec<String>,
    },
    /// `pipe-pane [-o] [-t target] [command]`: copy everything a pane writes
    /// into the standard input of a shell command. No command stops the pipe.
    PipePane {
        target: Option<Target>,
        command: Option<String>,
        /// `-o`: stop instead of starting if this pane is already piped.
        toggle: bool,
        /// `-I`: what the command prints goes to the pane as input;
        /// `-O`: what the pane prints goes to the command (the default
        /// when neither is given, as in tmux). Both may be set.
        input: bool,
        output: bool,
    },
    /// `web-start [-p port] [-b address] [-r] [-k]`: serve the panes to a
    /// phone from the server, in the background (`keepane web`); when it
    /// already serves and no flag is given, say how it serves.
    WebStart(crate::web::Options),
    /// `web-status`: how the phones' page is served, and who is connected.
    WebStatus,
    /// `web-stop`: stop serving it, the connected phones cut off; not
    /// served again on restore.
    WebStop,
    /// `web-resume`: serve it as it was served when the server ended, when
    /// it was not stopped (the sessions restored: `restart-server`, the
    /// logon entry); what cannot be served yet is tried again.
    WebResume,
    /// `share PATH [--for TIME] [--once]`: give out a file or a folder by a
    /// link (docs/design/share.md); `share [-l]` lists what is shared,
    /// `share stop ID|--all` ends it.
    Share(ShareWhat),
    /// `chat-*`: the group chat (docs/design/chat.md).
    Chat(ChatCmd),
    /// `board-pick [PAGE [ROW]]`: the dashboard's page and the row picked
    /// on it when it was last left, printed (`PAGE ROW`, nothing when none),
    /// or kept, for the next dashboard to open on (the server's memory only).
    BoardPick {
        place: Option<(u8, String)>,
    },
    /// `web-share-open token peer [download|view|quiet]`: what a link shares,
    /// asked by the phones' page when the link is opened; how to note it.
    ShareOpen {
        token: String,
        peer: String,
        mode: String,
    },
    /// `web-share-sent token peer [note]`: all of it went to `peer`.
    ShareSent {
        token: String,
        peer: String,
        note: String,
    },
    /// `web-uploaded pane path bytes peer`: the phone page wrote a file
    /// `peer` sent for `pane` (said on the status line).
    WebUploaded {
        pane: String,
        path: String,
        bytes: u64,
        peer: String,
    },
    /// `web-fit -t pane -x cols -y rows | -u`: size the pane's session to a
    /// phone, the pane zoomed, until undone or no phone shows the pane
    /// (the phone page's fit button).
    WebFit {
        target: Option<Target>,
        size: Option<(u16, u16)>,
    },
    /// `web-tails N`: the last `N` lines each pane printed (as
    /// `#{pane_last_line}` reads one), as JSON by pane: the phone page's
    /// grid of panes.
    WebTails {
        lines: usize,
    },
    /// `link-id`: this server's public key, for another machine to trust
    /// (docs/design/link.md).
    LinkId,
    /// `link-add url`: pair with the machine whose `keepane web` address
    /// (with its key) `url` is, so panes on both can message each other.
    LinkAdd {
        url: String,
    },
    /// `link-trust host:port key [--full [--lan]]`: pair with the machine
    /// with that public key by hand (no web key needed); `--full` gives it
    /// all of this machine, as `link-allow --full` does.
    LinkTrust {
        addr: String,
        key: String,
        full: bool,
        lan: bool,
    },
    /// `link-list`: the machines paired with this server.
    LinkList,
    /// `link-list -J`: the paired machines as JSON, from what this machine
    /// knows of them now (none is asked): address, name, whether it is
    /// connected here, what it has here, how many of its sessions are here.
    LinkMachines,
    /// `link-panes host:port`: the panes of that machine.
    LinkPanes {
        addr: String,
    },
    /// `link-info host:port`: that machine: its name, system, keepane,
    /// uptime, CPU, memory, sessions and panes.
    LinkInfo {
        addr: String,
    },
    /// `link-capture host:port/pane [-S lines]`: what that pane shows (and
    /// the last `lines` of its scrollback), as text; the machine must have
    /// shared it with this one (`link-share` there) or given it all of
    /// itself (`link-allow --full`).
    LinkCapture {
        target: String,
        history: Option<u32>,
    },
    /// `link-start host:port [-s session] [-n name] [-m mode] [-c dir] [--
    /// program args]`: a pane on that machine, running one of its
    /// `agent-commands`; the machine must have allowed this one to
    /// (`link-allow --full` there). Its address comes back.
    LinkPane(Box<LinkPane>),
    /// `link-kill host:port/pane`: close a pane this machine started there.
    LinkKill {
        target: String,
    },
    /// `link-view host:port/pane [-s stamp]`: that pane's screen as `keepane
    /// link watch` draws it (JSON: its size, cursor and cells as VT), or only
    /// that nothing changed since `stamp`; what `link-capture` may see.
    /// `link-view host:port -c client -x cols -y rows [-s stamp]`: what a
    /// client `link-attach` made there is drawn, at that size.
    LinkView {
        target: String,
        since: Option<String>,
        client: Option<u32>,
        size: Option<(u16, u16)>,
    },
    /// `link-keys host:port/pane keys`: keys typed into that pane (`keys`:
    /// the JSON key records `keepane link watch` reads); the machine must
    /// have given this one all of itself (`link-allow --full` there).
    /// `link-keys host:port -c client keys`: into that client instead.
    LinkKeys {
        target: String,
        keys: String,
        client: Option<u32>,
    },
    /// `link-attach host:port [-t session] -x cols -y rows`: a client made on
    /// that machine, attached to that session (else the one used last),
    /// for `keepane link attach`; its id comes back. The machine must have
    /// given this one all of itself.
    LinkAttach {
        addr: String,
        session: Option<String>,
        size: (u16, u16),
    },
    /// `link-clone host:port [path] [--tell pane]` (`clone`): the repository
    /// the client is in, as a new one at `path` on that machine (its
    /// `link-clone-dir` and this one's name when none); where it went is kept
    /// for `link-push` (docs/design/link-push.md).
    LinkClone {
        addr: String,
        path: Option<String>,
        tell: Option<String>,
    },
    /// `link-push [host:port [path]] [--tell pane]` (`push`): the commits of
    /// the current branch the other machine lacks, to where this repository
    /// was cloned or pushed (or `path` there, kept from now); `-l`: where
    /// this machine's repositories go.
    LinkPush {
        addr: Option<String>,
        path: Option<String>,
        tell: Option<String>,
        list: bool,
    },
    /// `link-allow host:port --full [--lan]`: that machine has all of this
    /// one, as if it sat here (from a Tailscale address only, unless
    /// `--lan`); `link-allow host:port --none`: it has nothing, what was
    /// shared with it taken back too.
    LinkAllow {
        addr: String,
        full: bool,
        lan: bool,
    },
    /// `link-share host:port target...`: those sessions, windows or panes
    /// here are seen by that machine and take its messages, and nothing
    /// else is (a session or a window: what comes to be in it too);
    /// `link-unshare host:port target...|--all`: no longer.
    LinkShare {
        addr: String,
        targets: Vec<String>,
        share: bool,
    },
    /// `link-send-agents [host:port] [dir] [-s id]... [-n]` (`send-agents`): the
    /// project the client is in (its repository, or `dir`) and its agents'
    /// chats, to a paired machine (docs/design/agent-sync.md); `-s` only the
    /// chats named, `-n` only says what would go; `-l` what went where.
    LinkSendAgents {
        addr: Option<String>,
        dir: Option<String>,
        sessions: Vec<String>,
        dry: bool,
        list: bool,
    },
    /// `link-disconnect host:port` (`off`), `link-connect host:port`: stop
    /// talking with a paired machine, both ways, still paired; and start
    /// again (docs/design/link.md, decision 20).
    LinkConnect {
        addr: String,
        off: bool,
    },
    /// `link-remove host:port`: unpair (both sides, when it can be reached).
    LinkRemove {
        addr: String,
    },
    /// `link-rekey`: a new key pair; every pairing has to be made again.
    LinkRekey,
    /// `feishu-status` (`keepane feishu`): the Feishu app's connection and
    /// the people let in (docs/design/feishu.md).
    FeishuStatus,
    /// `feishu-allow ou_… [--shell|--no-shell] [--screen|--no-screen]`
    /// (`keepane feishu allow`): a Feishu account let in; whether its keys
    /// and messages may go to panes with no agent (commands run there), and
    /// whether it may read what the panes show.
    FeishuAllow {
        user: String,
        shell: Option<bool>,
        screen: Option<bool>,
        /// Other machines' panes (those that gave this one `--full`).
        remote: Option<bool>,
    },
    /// `feishu-remove ou_…` (`keepane feishu remove`): no longer let in.
    FeishuRemove {
        user: String,
    },
    /// `link-inbound peer-ip request`: a request another machine made to
    /// the `/link/` paths of `keepane web`, which forwards it whole (as
    /// JSON) since the keys are the server's. The answer is JSON too:
    /// its status, signature and body.
    LinkInbound {
        peer: String,
        request: String,
    },
    /// `wait-for [-L|-S|-U] channel`: block a client until another one signals
    /// (or unlocks) the channel, so scripts can wait for each other.
    WaitFor {
        channel: String,
        lock: bool,
        unlock: bool,
        signal: bool,
    },
    /// `wait-output [-t pane] [-a] [-i] [-w time] text...`: block a client
    /// until the pane prints a line holding one of the texts (in any case
    /// with -i), and answer with that line. Only what comes after the
    /// cursor counts, unless -a (what the pane already holds too); -w gives
    /// up after that long, and the pane ending ends the wait.
    WaitOutput {
        target: Option<Target>,
        all: bool,
        ignore_case: bool,
        wait: Option<u64>,
        texts: Vec<String>,
    },
    /// `%%` in `template` is replaced by the prompt input; `#S`/`#W` in
    /// `initial` expand to the session/window name.
    CommandPrompt {
        prompt: Option<String>,
        initial: Option<String>,
        template: Option<String>,
    },
    DisplayMessage {
        msg: String,
        /// `-t`: the pane the format is expanded for (default: the client's).
        target: Option<Target>,
    },
    ConfirmBefore {
        prompt: Option<String>,
        cmd: Box<Cmd>,
    },
    BindKey {
        table: KeyTable,
        key: String,
        /// `-r`: the key repeats without the prefix for `repeat-time`.
        repeat: bool,
        cmd: Box<Cmd>,
    },
    UnbindKey {
        table: KeyTable,
        key: String,
    },
    SetOption {
        name: String,
        value: String,
        /// `-a`: add to the option's current value instead of replacing it.
        append: bool,
        /// `-t`: the window a window option (`synchronize-panes`) applies
        /// to; the current one without it.
        target: Option<Target>,
    },
    /// `set-option -u NAME`: the option back to its default (a user option,
    /// `@name`, gone).
    UnsetOption {
        name: String,
    },
    /// `show-settings [-J]`: every option's value, default and who set it
    /// last (a config file's line, a theme, `set`), with where the settings
    /// file is (docs/design/settings.md).
    ShowSettings {
        json: bool,
    },
    /// `save-settings [-k] NAME...`: these options' values written to the
    /// settings file, each on its own `set -g` line; with `-k` the prefix
    /// table's keys too, as they differ from where the config left them.
    SettingsSave {
        names: Vec<String>,
        keys: bool,
    },
    /// `rebind-key [-s] FROM TO`: the prefix table's binding of FROM moved
    /// to TO; TO bound already: refused, or with `-s` the two swapped.
    RebindKey {
        from: String,
        to: String,
        swap: bool,
    },
    /// `show-format [-J] [-t target] FORMAT`: FORMAT expanded for the pane,
    /// as the status line draws it (`-J`: its runs, with their styles), for
    /// the settings board's preview; `#(command)` pieces are not run.
    ShowFormat {
        target: Option<Target>,
        json: bool,
        format: String,
    },
    /// `list-themes [-J]`: the themes `theme` takes, the built-in ones
    /// first, then the `NAME.conf` files of `theme-path`, one a line; `-J`:
    /// as JSON, each with its group and its colours at a glance.
    ListThemes {
        json: bool,
    },
    /// `pick-theme`: the themes as a picker; the one under the cursor is
    /// the look at once, Enter keeps it, Esc puts back the one before.
    PickTheme,
    /// `show-bindings [-J]`: the prefix table's keys, each with the key its
    /// command had when the config file had run (where `r` on the settings
    /// board puts it back).
    ShowBindings {
        json: bool,
    },
    /// `reload-settings`: every option back to its default, then the config
    /// file and the settings file run again.
    SettingsReload,
    /// `settings`: the settings board in a popup (prefix g).
    Settings,
    /// `show-options [-g] [-v] [-q] [name]`: one option, or all of them.
    ShowOptions {
        name: Option<String>,
        value_only: bool,
        quiet: bool,
    },
    SwitchClient {
        next: bool,
        prev: bool,
        /// `-l`: back to the session this client came from.
        last: bool,
        target: Option<Target>,
    },
    /// `show-messages`: the recent status-line messages, newest last.
    ShowMessages,
    /// `show-prompt-history [-T type]` / `clear-prompt-history [-T type]`:
    /// what was typed at the prompts, of one type or of both: `command`
    /// (the `:` prompt) and `search` (`/` and `?`).
    PromptHistory {
        clear: bool,
        kind: Option<&'static str>,
    },
    /// `set-environment [-u] [-t pane] name [value]`: the environment new
    /// panes get, or (`-t`) one pane's own.
    SetEnvironment {
        name: String,
        value: Option<String>,
        remove: bool,
        target: Option<Target>,
    },
    /// `show-environment [-t pane] [name]`: the table, or one pane's own.
    ShowEnvironment {
        name: Option<String>,
        target: Option<Target>,
    },
    /// `respawn-pane [-k] [-t] [command]` / `respawn-window`: start the
    /// command again in a pane that has exited (or, with `-k`, in a live one).
    RespawnPane {
        target: Option<Target>,
        kill: bool,
        argv: Vec<String>,
        /// Every pane of the window instead of one.
        window: bool,
        /// `-e NAME=value`: added to each pane's own environment first.
        env: Vec<(String, String)>,
    },
    ListKeys,
    /// `choose-tree [-s|-w]`: interactive session/window picker (tmux
    /// `choose-tree`); `choose-session` = `-s`, `choose-window` = `-w`.
    ChooseTree {
        /// `-s`: sessions only (collapsed).
        sessions: bool,
        /// `-w`: every session expanded to its windows.
        windows: bool,
    },
    /// `run-shell [-b] [-t target] command`: run a shell command with
    /// `KEEPANE`/`KEEPANE_PANE` set; output is shown (or printed) when it finishes.
    RunShell {
        command: String,
        background: bool,
        target: Option<Target>,
    },
    /// `set-hook [-g] hook command` / `set-hook -u hook`.
    SetHook {
        hook: String,
        cmd: Option<Box<Cmd>>,
    },
    ShowHooks,
    /// `load-plugin name-or-path`: source `<dir>/<name>.keepane` (or `plugin.keepane`).
    LoadPlugin {
        path: String,
    },
    ListPlugins,
    /// `save-session [-t target]`: write one session (or, with `-a`, all).
    SaveSession {
        target: Option<Target>,
        all: bool,
    },
    /// `restore-session [-a] [--prev] [name]` / `resume [name]`: recreate a
    /// saved session (or every saved one); `-a` attaches to it afterwards;
    /// `--prev`, from the save before its windows or panes last changed.
    RestoreSession {
        name: Option<String>,
        attach: bool,
        prev: bool,
    },
    /// `list-saved`: saved sessions, newest first.
    ListSaved,
    /// `start-server`: the server is already running by the time anything
    /// reads this, so it only has to be accepted.
    StartServer,
    /// `notify [-T title] message`: a desktop notification, so a script can
    /// reach you when the terminal is not on screen.
    Notify {
        title: Option<String>,
        message: String,
    },
    /// `record [-t target] [path]`: write a pane's output to an asciinema
    /// file from now on; no path stops the recording.
    Record {
        target: Option<Target>,
        path: Option<String>,
    },
    /// `find-text [-C] [-n hits] [-t target] pattern`: look through what
    /// every pane has printed, not just the window names, and say where the
    /// matches are.
    FindText {
        pattern: String,
        /// Limit to a session, or to one window of it.
        target: Option<Target>,
        /// `-C`: match case, which is otherwise ignored.
        case_sensitive: bool,
        /// `-n`: how many hits to report per pane (and per day of the log).
        per_pane: usize,
        /// `-H`: the history log too (`log-history`), every day of it.
        history: bool,
    },
    /// `jobs`: every pane on the server as one line: where it is, whether
    /// its program is still running, for how long, when it last printed.
    Jobs {
        /// Limit to a session (or a window of it).
        target: Option<Target>,
        /// `-F`: a format instead of the standard columns.
        format: Option<String>,
    },
    /// `delete-saved name`: forget a saved session.
    DeleteSaved {
        name: String,
    },
    ClearHistory,
    /// `capture-pane -p`: print the visible text of a pane (`-S -N` adds N
    /// lines of scrollback above it).
    CapturePane {
        target: Option<Target>,
        history: usize,
        /// `-e`: keep the colours and attributes as escape sequences.
        escapes: bool,
        /// `-J`: join the rows of a wrapped line back into one line.
        join: bool,
    },
    /// `set-cwd [-t target] [dir]`: record a pane's working directory (used
    /// by save/resume and `#{pane_current_path}`); no `dir` means the
    /// calling client's current directory.
    SetCwd {
        target: Option<Target>,
        dir: Option<String>,
    },
    SourceFile {
        path: String,
    },
    Version,
}

impl fmt::Display for Cmd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cmd::NewSession { name, window_name, cwd, detached, argv, attach_existing, size, env } => {
                f.write_str("new-session")?;
                if let Some(n) = name {
                    write!(f, " -s {}", quote(n))?;
                }
                if let Some(n) = window_name {
                    write!(f, " -n {}", quote(n))?;
                }
                if let Some(c) = cwd {
                    write!(f, " -c {}", quote(c))?;
                }
                if *detached {
                    f.write_str(" -d")?;
                }
                if *attach_existing {
                    f.write_str(" -A")?;
                }
                if let Some(x) = size.0 {
                    write!(f, " -x {x}")?;
                }
                if let Some(y) = size.1 {
                    write!(f, " -y {y}")?;
                }
                fmt_env(f, env)?;
                for a in argv {
                    write!(f, " {}", quote(a))?;
                }
                Ok(())
            }
            Cmd::AttachSession { target, detach_others } => {
                f.write_str("attach-session")?;
                if *detach_others {
                    f.write_str(" -d")?;
                }
                fmt_target(f, target)
            }
            Cmd::DetachClient { all, target } => {
                f.write_str("detach-client")?;
                if *all {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)
            }
            Cmd::ShowMessages => f.write_str("show-messages"),
            Cmd::PromptHistory { clear, kind } => {
                f.write_str(if *clear { "clear-prompt-history" } else { "show-prompt-history" })?;
                if let Some(k) = kind {
                    write!(f, " -T {k}")?;
                }
                Ok(())
            }
            Cmd::SetEnvironment { name, value, remove, target } => {
                f.write_str("set-environment")?;
                match target {
                    Some(_) => fmt_target(f, target)?,
                    None => f.write_str(" -g")?,
                }
                if *remove {
                    f.write_str(" -u")?;
                }
                write!(f, " {}", quote(name))?;
                if let Some(v) = value {
                    write!(f, " {}", quote(v))?;
                }
                Ok(())
            }
            Cmd::ShowEnvironment { name, target } => {
                f.write_str("show-environment")?;
                match target {
                    Some(_) => fmt_target(f, target)?,
                    None => f.write_str(" -g")?,
                }
                if let Some(n) = name {
                    write!(f, " {}", quote(n))?;
                }
                Ok(())
            }
            Cmd::RespawnPane { target, kill, argv, window, env } => {
                f.write_str(if *window { "respawn-window" } else { "respawn-pane" })?;
                if *kill {
                    f.write_str(" -k")?;
                }
                fmt_target(f, target)?;
                fmt_env(f, env)?;
                for a in argv {
                    write!(f, " {}", quote(a))?;
                }
                Ok(())
            }
            Cmd::ListSessions => f.write_str("list-sessions"),
            Cmd::ListMarks { target, json } => {
                f.write_str("list-marks")?;
                if *json {
                    f.write_str(" -J")?;
                }
                fmt_target(f, target)
            }
            Cmd::LinkMirror { addr, stop } => {
                write!(f, "link-mirror {}", quote(addr))?;
                if *stop {
                    f.write_str(" --stop")?;
                }
                Ok(())
            }
            Cmd::ShowMirror { addr, pane, json } => {
                f.write_str("show-mirror")?;
                if *json {
                    f.write_str(" -J")?;
                }
                if let Some(p) = pane {
                    write!(f, " -t %{p}")?;
                }
                if let Some(a) = addr {
                    write!(f, " {}", quote(a))?;
                }
                Ok(())
            }
            Cmd::ShowChanges { since, target, json, snapshot } => {
                f.write_str("show-changes")?;
                if *json {
                    f.write_str(" -J")?;
                }
                if *snapshot {
                    f.write_str(" -S")?;
                }
                if let Some(s) = since {
                    write!(f, " -s {s}")?;
                }
                fmt_target(f, target)
            }
            Cmd::ListAgents { json } => f.write_str(if *json { "list-agents -J" } else { "list-agents" }),
            Cmd::SshHosts { json } => f.write_str(if *json { "ssh-hosts -J" } else { "ssh-hosts" }),
            Cmd::TracePane { target, json } => {
                f.write_str("trace-pane")?;
                if *json {
                    f.write_str(" -J")?;
                }
                fmt_target(f, target)
            }
            Cmd::ListDir { target, hidden, dir } => {
                f.write_str("list-dir")?;
                if *hidden {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)?;
                write!(f, " {}", quote(dir))
            }
            Cmd::PreviewFile { target, hidden, width, icons, path } => {
                f.write_str("preview-file")?;
                if *hidden {
                    f.write_str(" -a")?;
                }
                write!(f, " -w {width} -i {}", quote(icons))?;
                fmt_target(f, target)?;
                write!(f, " {}", quote(path))
            }
            Cmd::GitView { target, width, icons, dir, command } => {
                write!(f, "git-view -w {width} -i {}", quote(icons))?;
                fmt_target(f, target)?;
                write!(f, " {}", quote(dir))?;
                if !command.is_empty() {
                    write!(f, " {}", quote(command))?;
                }
                Ok(())
            }
            Cmd::StatusLine { target, json } => {
                f.write_str("status-line")?;
                if *json {
                    f.write_str(" -J")?;
                }
                fmt_target(f, target)
            }
            Cmd::CopyOutput { target, print } => {
                f.write_str("copy-output")?;
                if *print {
                    f.write_str(" -p")?;
                }
                fmt_target(f, target)
            }
            Cmd::Hints => f.write_str("hints"),
            Cmd::ShellHistory { target, commands, messages, last } => {
                f.write_str("shell-history")?;
                if *commands {
                    f.write_str(" -c")?;
                }
                if *messages {
                    f.write_str(" -m")?;
                }
                if let Some(n) = last {
                    write!(f, " -n {n}")?;
                }
                fmt_target(f, target)
            }
            Cmd::ListDone { after, json } => {
                f.write_str("list-done")?;
                if *after > 0 {
                    write!(f, " -a {after}")?;
                }
                if *json {
                    f.write_str(" -J")?;
                }
                Ok(())
            }
            Cmd::SendMessage { target, reply, re, task, wait, text, due } => {
                f.write_str("send-message")?;
                fmt_target(f, target)?;
                match due {
                    Some(Due::In(s)) => write!(f, " --in {s}s")?,
                    Some(Due::At(v)) => write!(f, " --at {}", quote(v))?,
                    None => {}
                }
                if *reply {
                    f.write_str(" -r")?;
                }
                if let Some(r) = re {
                    write!(f, " --re {r}")?;
                }
                if let Some(t) = task {
                    write!(f, " --task {t}")?;
                }
                if let Some(w) = wait {
                    write!(f, " -w {w}")?;
                }
                write!(f, " -- {}", quote(text))
            }
            Cmd::ReadMessage { target, wait } => {
                f.write_str("read-message")?;
                fmt_target(f, target)?;
                if let Some(w) = wait {
                    write!(f, " -w {w}")?;
                }
                Ok(())
            }
            Cmd::ListMessages { target, all, json } => {
                f.write_str("list-messages")?;
                fmt_target(f, target)?;
                if *all {
                    f.write_str(" -a")?;
                }
                if *json {
                    f.write_str(" -J")?;
                }
                Ok(())
            }
            Cmd::TraceMessage { id, wait, json, target } => {
                write!(f, "trace-message {id}")?;
                fmt_target(f, target)?;
                if let Some(w) = wait {
                    write!(f, " -w {w}")?;
                }
                if *json {
                    f.write_str(" -J")?;
                }
                Ok(())
            }
            Cmd::DropMessage { id, undo, target } => {
                f.write_str("drop-message")?;
                fmt_target(f, target)?;
                if *undo {
                    f.write_str(" -u")?;
                }
                if let Some(id) = id {
                    write!(f, " {id}")?;
                }
                Ok(())
            }
            Cmd::MoveMessage { id, to, target } => {
                f.write_str("move-message")?;
                fmt_target(f, target)?;
                write!(f, " {id} {}", to.as_str())
            }
            Cmd::PaneReady { quiet, target, said } => {
                f.write_str("pane-ready")?;
                if *quiet {
                    f.write_str(" -q")?;
                }
                fmt_target(f, target)?;
                for (flag, v) in [
                    ("--session", &said.session),
                    ("--transcript", &said.transcript),
                    ("--model", &said.model),
                    ("--status", &said.status),
                ] {
                    if let Some(v) = v {
                        write!(f, " {flag} {}", quote(v))?;
                    }
                }
                Ok(())
            }
            Cmd::PaneBusy { quiet } => f.write_str(if *quiet { "pane-busy -q" } else { "pane-busy" }),
            Cmd::AgentDefs { reload } => f.write_str(if *reload { "agent-defs -r" } else { "agent-defs" }),
            Cmd::PaneWait { quiet, target, text } => {
                f.write_str("pane-wait")?;
                if *quiet {
                    f.write_str(" -q")?;
                }
                fmt_target(f, target)?;
                if !text.is_empty() {
                    write!(f, " -- {}", quote(text))?;
                }
                Ok(())
            }
            Cmd::PaneStatus { text } => write!(f, "pane-status -- {}", quote(text)),
            Cmd::SetWorkMode { target, mode } => {
                f.write_str("set-work-mode")?;
                fmt_target(f, target)?;
                write!(f, " {mode}")
            }
            Cmd::RenamePane { target, name } => {
                f.write_str("rename-pane")?;
                fmt_target(f, target)?;
                write!(f, " -- {}", quote(name))
            }
            Cmd::Whoami => f.write_str("whoami"),
            Cmd::CreatePane(c) => {
                let CreatePane { kind, target, session_name, horizontal, cwd, name, mode, message, env, argv } = &**c;
                write!(f, "create-pane -k {kind}")?;
                fmt_target(f, target)?;
                if let Some(s) = session_name {
                    write!(f, " -s {}", quote(s))?;
                }
                if *horizontal {
                    f.write_str(" -h")?;
                }
                if let Some(c) = cwd {
                    write!(f, " -c {}", quote(c))?;
                }
                if let Some(n) = name {
                    write!(f, " -n {}", quote(n))?;
                }
                if let Some(m) = mode {
                    write!(f, " -m {m}")?;
                }
                if let Some(m) = message {
                    write!(f, " -M {}", quote(m))?;
                }
                fmt_env(f, env)?;
                if !argv.is_empty() {
                    f.write_str(" --")?;
                    for a in argv {
                        write!(f, " {}", quote(a))?;
                    }
                }
                Ok(())
            }
            Cmd::Dashboard => f.write_str("dashboard"),
            Cmd::ListTasks { target } => {
                f.write_str("list-tasks")?;
                fmt_target(f, target)
            }
            Cmd::ShowTask { id, json, target } => {
                write!(f, "show-task {id}")?;
                fmt_target(f, target)?;
                f.write_str(if *json { " -J" } else { "" })
            }
            Cmd::ListEvents { target, since, last } => {
                f.write_str("list-events")?;
                fmt_target(f, target)?;
                if let Some(s) = since {
                    write!(f, " -S {s}s")?;
                }
                if let Some(n) = last {
                    write!(f, " -n {n}")?;
                }
                Ok(())
            }
            Cmd::ListWindows { target } => {
                f.write_str("list-windows")?;
                fmt_target(f, target)
            }
            Cmd::ListPanes { target, all, session, format } => {
                f.write_str("list-panes")?;
                if *all {
                    f.write_str(" -a")?;
                } else if *session {
                    f.write_str(" -s")?;
                }
                if let Some(fmt) = format {
                    write!(f, " -F {}", quote(fmt))?;
                }
                fmt_target(f, target)
            }
            Cmd::KillSession { target, all_but } => {
                f.write_str("kill-session")?;
                if *all_but {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)
            }
            Cmd::KillServer { restarting } => f.write_str(if *restarting { "kill-server -r" } else { "kill-server" }),
            Cmd::HasSession { target } => {
                f.write_str("has-session")?;
                fmt_target(f, &Some(target.clone()))
            }
            Cmd::RenameSession { target, name } => {
                f.write_str("rename-session")?;
                fmt_target(f, target)?;
                write!(f, " {}", quote(name))
            }
            Cmd::NewWindow { name, cwd, target, argv, detached, env } => {
                f.write_str("new-window")?;
                if *detached {
                    f.write_str(" -d")?;
                }
                if let Some(n) = name {
                    write!(f, " -n {}", quote(n))?;
                }
                if let Some(c) = cwd {
                    write!(f, " -c {}", quote(c))?;
                }
                fmt_target(f, target)?;
                fmt_env(f, env)?;
                for a in argv {
                    write!(f, " {}", quote(a))?;
                }
                Ok(())
            }
            Cmd::KillWindow { target, all_but } => {
                f.write_str("kill-window")?;
                if *all_but {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)
            }
            Cmd::RenameWindow { target, name } => {
                f.write_str("rename-window")?;
                fmt_target(f, target)?;
                write!(f, " {}", quote(name))
            }
            Cmd::SelectWindow { target } => {
                f.write_str("select-window")?;
                fmt_target(f, &Some(target.clone()))
            }
            Cmd::SwapWindow { src, dst, move_it } => {
                f.write_str(if *move_it { "move-window" } else { "swap-window" })?;
                if let Some(s) = src {
                    f.write_str(" -s")?;
                    fmt_target(f, &Some(s.clone()))?;
                }
                if let Some(d) = dst {
                    f.write_str(" -t")?;
                    fmt_target(f, &Some(d.clone()))?;
                }
                Ok(())
            }
            Cmd::NextWindow { target, alert } => {
                f.write_str("next-window")?;
                if *alert {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)
            }
            Cmd::PreviousWindow { target, alert } => {
                f.write_str("previous-window")?;
                if *alert {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)
            }
            Cmd::LastWindow { target } => {
                f.write_str("last-window")?;
                fmt_target(f, target)
            }
            Cmd::SplitWindow { horizontal, cwd, target, argv, detached, before, full, count, env } => {
                f.write_str("split-window")?;
                f.write_str(if *horizontal { " -h" } else { " -v" })?;
                if *count > 1 {
                    write!(f, " -N {count}")?;
                }
                if *detached {
                    f.write_str(" -d")?;
                }
                if *before {
                    f.write_str(" -b")?;
                }
                if *full {
                    f.write_str(" -f")?;
                }
                if let Some(c) = cwd {
                    write!(f, " -c {}", quote(c))?;
                }
                fmt_target(f, target)?;
                fmt_env(f, env)?;
                for a in argv {
                    write!(f, " {}", quote(a))?;
                }
                Ok(())
            }
            Cmd::KillPane { target, all_but } => {
                f.write_str("kill-pane")?;
                if *all_but {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)
            }
            Cmd::SelectPane { sel } => {
                f.write_str("select-pane")?;
                match sel {
                    PaneSel::Dir(Dir::Left) => f.write_str(" -L"),
                    PaneSel::Dir(Dir::Right) => f.write_str(" -R"),
                    PaneSel::Dir(Dir::Up) => f.write_str(" -U"),
                    PaneSel::Dir(Dir::Down) => f.write_str(" -D"),
                    PaneSel::Next => f.write_str(" -t next"),
                    PaneSel::Prev => f.write_str(" -t prev"),
                    PaneSel::Last => f.write_str(" -l"),
                    PaneSel::Index(i) => write!(f, " -t {i}"),
                    PaneSel::Target(t) => fmt_target(f, &Some(t.clone())),
                }
            }
            Cmd::PaneTitle { target, title, mark, unmark } => {
                f.write_str("select-pane")?;
                if *mark {
                    f.write_str(" -m")?;
                }
                if *unmark {
                    f.write_str(" -M")?;
                }
                fmt_target(f, target)?;
                if let Some(t) = title {
                    write!(f, " -T {}", quote(t))?;
                }
                Ok(())
            }
            Cmd::ResizeWindow { target, width, height, adjust, largest, smallest } => {
                f.write_str("resize-window")?;
                if *largest {
                    f.write_str(" -A")?;
                }
                if *smallest {
                    f.write_str(" -a")?;
                }
                if let Some((dir, n)) = adjust {
                    let flag = match dir {
                        Dir::Up => "-U",
                        Dir::Down => "-D",
                        Dir::Left => "-L",
                        Dir::Right => "-R",
                    };
                    write!(f, " {flag} {n}")?;
                }
                if let Some(w) = width {
                    write!(f, " -x {w}")?;
                }
                if let Some(h) = height {
                    write!(f, " -y {h}")?;
                }
                fmt_target(f, target)
            }
            Cmd::ResizePane { dir, amount, zoom, target, width, height } => {
                f.write_str("resize-pane")?;
                if *zoom {
                    f.write_str(" -Z")?;
                }
                if let Some(x) = width {
                    write!(f, " -x {x}")?;
                }
                if let Some(y) = height {
                    write!(f, " -y {y}")?;
                }
                match dir {
                    Some(Dir::Left) => write!(f, " -L {amount}")?,
                    Some(Dir::Right) => write!(f, " -R {amount}")?,
                    Some(Dir::Up) => write!(f, " -U {amount}")?,
                    Some(Dir::Down) => write!(f, " -D {amount}")?,
                    None => {}
                }
                fmt_target(f, target)
            }
            Cmd::SwapPane { up, target, source } => {
                f.write_str("swap-pane")?;
                match source {
                    Some(s) => write!(f, " -s {}", quote(&target_string(s)))?,
                    None => write!(f, " {}", if *up { "-U" } else { "-D" })?,
                }
                fmt_target(f, target)
            }
            Cmd::SelectLayout { name, next, prev, spread, target } => {
                f.write_str("select-layout")?;
                if *next {
                    f.write_str(" -n")?;
                }
                if *prev {
                    f.write_str(" -p")?;
                }
                if *spread {
                    f.write_str(" -E")?;
                }
                fmt_target(f, target)?;
                if let Some(n) = name {
                    write!(f, " {}", quote(n))?;
                }
                Ok(())
            }
            Cmd::BreakPane { target } => {
                f.write_str("break-pane")?;
                fmt_target(f, target)
            }
            Cmd::JoinPane { src, dst, horizontal, before } => {
                f.write_str("join-pane")?;
                f.write_str(if *horizontal { " -h" } else { " -v" })?;
                if *before {
                    f.write_str(" -b")?;
                }
                if let Some(s) = src {
                    f.write_str(" -s")?;
                    fmt_target(f, &Some(s.clone()))?;
                }
                if let Some(d) = dst {
                    f.write_str(" -t")?;
                    fmt_target(f, &Some(d.clone()))?;
                }
                Ok(())
            }
            Cmd::FindWindow { pattern } => write!(f, "find-window {}", quote(pattern)),
            Cmd::SendKeys { target, keys, literal } => {
                f.write_str("send-keys")?;
                if *literal {
                    f.write_str(" -l")?;
                }
                fmt_target(f, target)?;
                for k in keys {
                    write!(f, " {}", quote(k))?;
                }
                Ok(())
            }
            Cmd::CopyCommand { target, name, arg } => {
                f.write_str("send-keys -X")?;
                fmt_target(f, target)?;
                write!(f, " {}", quote(name))?;
                if let Some(a) = arg {
                    write!(f, " {}", quote(a))?;
                }
                Ok(())
            }
            Cmd::CopyMode { page_up, target } => {
                f.write_str(if *page_up { "copy-mode -u" } else { "copy-mode" })?;
                fmt_target(f, target)
            }
            Cmd::DisplayPanes => f.write_str("display-panes"),
            Cmd::Voice => f.write_str("voice"),
            Cmd::ClockMode { target } => {
                f.write_str("clock-mode")?;
                fmt_target(f, target)
            }
            Cmd::IfShell { format, condition, then_cmd, else_cmd } => {
                f.write_str("if-shell")?;
                if *format {
                    f.write_str(" -F")?;
                }
                write!(f, " {} {}", quote(condition), quote(&then_cmd.to_string()))?;
                if let Some(e) = else_cmd {
                    write!(f, " {}", quote(&e.to_string()))?;
                }
                Ok(())
            }
            Cmd::RotateWindow { down, target } => {
                write!(f, "rotate-window {}", if *down { "-D" } else { "-U" })?;
                fmt_target(f, target)
            }
            Cmd::RefreshClient { pan } => {
                f.write_str("refresh-client")?;
                if let Some((dir, n)) = pan {
                    let flag = match dir {
                        Dir::Up => "-U",
                        Dir::Down => "-D",
                        Dir::Left => "-L",
                        Dir::Right => "-R",
                    };
                    write!(f, " {flag} {n}")?;
                }
                Ok(())
            }
            Cmd::SendPrefix { target } => {
                f.write_str("send-prefix")?;
                fmt_target(f, target)
            }
            Cmd::Passthrough { target, on } => {
                f.write_str("passthrough")?;
                fmt_target(f, target)?;
                match on {
                    Some(true) => f.write_str(" on"),
                    Some(false) => f.write_str(" off"),
                    None => Ok(()),
                }
            }
            Cmd::ListCommands => f.write_str("list-commands"),
            Cmd::ListClients => f.write_str("list-clients"),
            Cmd::PasteBuffer { name, target, bracketed } => {
                f.write_str("paste-buffer")?;
                if *bracketed {
                    f.write_str(" -p")?;
                }
                if let Some(b) = name {
                    write!(f, " -b {}", quote(b))?;
                }
                fmt_target(f, target)
            }
            Cmd::SetBuffer { name, data, append } => {
                f.write_str("set-buffer")?;
                if *append {
                    f.write_str(" -a")?;
                }
                if let Some(b) = name {
                    write!(f, " -b {}", quote(b))?;
                }
                write!(f, " {}", quote(data))
            }
            Cmd::LoadBuffer { name, path } => {
                f.write_str("load-buffer")?;
                if let Some(b) = name {
                    write!(f, " -b {}", quote(b))?;
                }
                write!(f, " {}", quote(path))
            }
            Cmd::SaveBuffer { name, path, append } => {
                f.write_str("save-buffer")?;
                if *append {
                    f.write_str(" -a")?;
                }
                if let Some(b) = name {
                    write!(f, " -b {}", quote(b))?;
                }
                write!(f, " {}", quote(path))
            }
            Cmd::ShowBuffer { name } => {
                f.write_str("show-buffer")?;
                if let Some(b) = name {
                    write!(f, " -b {}", quote(b))?;
                }
                Ok(())
            }
            Cmd::DeleteBuffer { name } => {
                f.write_str("delete-buffer")?;
                if let Some(b) = name {
                    write!(f, " -b {}", quote(b))?;
                }
                Ok(())
            }
            Cmd::ListBuffers => f.write_str("list-buffers"),
            Cmd::ChooseBuffer => f.write_str("choose-buffer"),
            Cmd::ChooseClient => f.write_str("choose-client"),
            Cmd::ChooseJobs => f.write_str("choose-jobs"),
            Cmd::ChooseMarks => f.write_str("choose-marks"),
            Cmd::ChooseSsh => f.write_str("choose-ssh"),
            Cmd::ChooseHistory { search } => {
                f.write_str("choose-history")?;
                if let Some(s) = search {
                    write!(f, " -s {}", quote(s))?;
                }
                Ok(())
            }
            Cmd::UndoKill => f.write_str("undo-kill"),
            Cmd::FocusPane { pane } => write!(f, "focus-pane %{pane}"),
            Cmd::DisplayMenu { title, items } => {
                f.write_str("display-menu")?;
                if let Some(t) = title {
                    write!(f, " -T {}", quote(t))?;
                }
                for it in items {
                    write!(f, " {}", quote(&it.name))?;
                    match (&it.key, &it.cmd) {
                        (Some(k), Some(c)) => write!(f, " {} {}", quote(k), quote(&c.to_string()))?,
                        (Some(k), None) => write!(f, " {} {}", quote(k), quote(""))?,
                        _ => {}
                    }
                }
                Ok(())
            }
            Cmd::DisplayPopup { close, close_on_exit, width, height, x, y, cwd, argv } => {
                f.write_str("display-popup")?;
                if *close {
                    f.write_str(" -C")?;
                }
                if *close_on_exit {
                    f.write_str(" -E")?;
                }
                if let Some(w) = width {
                    write!(f, " -w {}", quote(w))?;
                }
                if let Some(h) = height {
                    write!(f, " -h {}", quote(h))?;
                }
                if let Some(x) = x {
                    write!(f, " -x {}", quote(x))?;
                }
                if let Some(y) = y {
                    write!(f, " -y {}", quote(y))?;
                }
                if let Some(d) = cwd {
                    write!(f, " -d {}", quote(d))?;
                }
                for a in argv {
                    write!(f, " {}", quote(a))?;
                }
                Ok(())
            }
            Cmd::PipePane { target, command, toggle, input, output } => {
                f.write_str("pipe-pane")?;
                if *toggle {
                    f.write_str(" -o")?;
                }
                if *input {
                    f.write_str(" -I")?;
                }
                if *output && *input {
                    f.write_str(" -O")?; // -O alone is the default and is left out
                }
                fmt_target(f, target)?;
                if let Some(c) = command {
                    write!(f, " {}", quote(c))?;
                }
                Ok(())
            }
            Cmd::WebStart(o) => {
                f.write_str("web-start")?;
                for w in o.flags() {
                    write!(f, " {w}")?;
                }
                Ok(())
            }
            Cmd::WebStatus => f.write_str("web-status"),
            Cmd::BoardPick { place: None } => f.write_str("board-pick"),
            Cmd::BoardPick { place: Some((page, row)) } if row.is_empty() => write!(f, "board-pick {page}"),
            Cmd::BoardPick { place: Some((page, row)) } => write!(f, "board-pick {page} {}", quote(row)),
            Cmd::WebStop => f.write_str("web-stop"),
            Cmd::WebResume => f.write_str("web-resume"),
            Cmd::Share(ShareWhat::List { json }) => f.write_str(if *json { "share -l -J" } else { "share -l" }),
            Cmd::Share(ShareWhat::Extend { id, for_secs }) => {
                write!(f, "share extend {id}")?;
                match for_secs {
                    Some(0) => f.write_str(" --for 0"),
                    Some(s) => write!(f, " --for {s}s"),
                    None => Ok(()),
                }
            }
            Cmd::Share(ShareWhat::Again(id)) => write!(f, "share again {id}"),
            Cmd::Chat(c) => {
                let q = |s: &str| quote(s);
                match c {
                    ChatCmd::New { name, topic, tags } => {
                        write!(f, "chat-new {}", q(name))?;
                        if !topic.is_empty() {
                            write!(f, " --topic {}", q(topic))?;
                        }
                        for t in tags {
                            write!(f, " --tag {}", q(t))?;
                        }
                        Ok(())
                    }
                    ChatCmd::List { machine, tags, json, cached, machines } => {
                        f.write_str("chat-list")?;
                        if *machines {
                            f.write_str(" --machines")?;
                        }
                        if let Some(m) = machine {
                            write!(f, " {}", q(m))?;
                        }
                        for t in tags {
                            write!(f, " --tag {}", q(t))?;
                        }
                        if *json {
                            f.write_str(" -J")?;
                        }
                        if *cached {
                            f.write_str(" --cached")?;
                        }
                        Ok(())
                    }
                    ChatCmd::Join { channel, handle, role, hear } => {
                        write!(f, "chat-join {}", q(channel))?;
                        if let Some(h) = handle {
                            write!(f, " --as {}", q(h))?;
                        }
                        if let Some(r) = role {
                            write!(f, " --role {}", q(r))?;
                        }
                        if let Some(h) = hear {
                            write!(f, " --hear {}", q(h))?;
                        }
                        Ok(())
                    }
                    ChatCmd::Leave { channel, handle } => {
                        write!(f, "chat-leave {}", q(channel))?;
                        if let Some(h) = handle {
                            write!(f, " {}", q(h))?;
                        }
                        Ok(())
                    }
                    ChatCmd::Say { channel, text, files, re } => {
                        write!(f, "chat-say {}", q(channel))?;
                        for p in files {
                            write!(f, " --file {}", q(p))?;
                        }
                        if let Some(r) = re {
                            write!(f, " --re {r}")?;
                        }
                        if !text.is_empty() {
                            let dash = if text.starts_with('-') { "-- " } else { "" };
                            write!(f, " {dash}{}", q(text))?;
                        }
                        Ok(())
                    }
                    ChatCmd::Read { channel, n, all, peek, wait, json, cached, thread } => {
                        write!(f, "chat-read {}", q(channel))?;
                        if let Some(t) = thread {
                            write!(f, " --thread {t}")?;
                        }
                        if let Some(n) = n {
                            write!(f, " -n {n}")?;
                        }
                        if *all {
                            f.write_str(" --all")?;
                        }
                        if *peek {
                            f.write_str(" --peek")?;
                        }
                        if let Some(w) = wait {
                            write!(f, " --wait {w}")?;
                        }
                        if *json {
                            f.write_str(" -J")?;
                        }
                        if *cached {
                            f.write_str(" --cached")?;
                        }
                        Ok(())
                    }
                    ChatCmd::Who { channel, json, cached } => {
                        write!(
                            f,
                            "chat-who {}{}{}",
                            q(channel),
                            if *json { " -J" } else { "" },
                            if *cached { " --cached" } else { "" }
                        )
                    }
                    ChatCmd::Topic { channel, topic } => {
                        let dash = if topic.starts_with('-') { "-- " } else { "" };
                        write!(f, "chat-topic {} {dash}{}", q(channel), q(topic))
                    }
                    ChatCmd::Tag { channel, add, remove } => {
                        write!(f, "chat-tag {}", q(channel))?;
                        for t in add {
                            write!(f, " +{t}")?;
                        }
                        for t in remove {
                            write!(f, " -{t}")?;
                        }
                        Ok(())
                    }
                    ChatCmd::Rename { channel, name } => write!(f, "chat-rename {} {}", q(channel), q(name)),
                    ChatCmd::Delete { channel } => write!(f, "chat-delete {}", q(channel)),
                    ChatCmd::Dir { channel } => write!(f, "chat-dir {}", q(channel)),
                    ChatCmd::GroupFiles { channel, json, cached } => {
                        write!(f, "chat-group-files {}", q(channel))?;
                        if *json {
                            f.write_str(" -J")?;
                        }
                        if *cached {
                            f.write_str(" --cached")?;
                        }
                        Ok(())
                    }
                    ChatCmd::GroupFileRm { channel, file } => {
                        write!(f, "chat-group-file-rm {} {}", q(channel), q(file))
                    }
                    ChatCmd::Pick { channel: None } => write!(f, "chat-pick"),
                    ChatCmd::Pick { channel: Some(c) } => write!(f, "chat-pick {}", q(c)),
                }
            }
            Cmd::Share(ShareWhat::Add { path, for_secs, once }) => {
                write!(f, "share {}", quote(path))?;
                if let Some(s) = for_secs {
                    let t = if *s == 0 {
                        "0".to_string()
                    } else {
                        crate::share::for_text(std::time::Duration::from_secs(*s))
                    };
                    write!(f, " --for {t}")?;
                }
                if *once {
                    f.write_str(" --once")?;
                }
                Ok(())
            }
            Cmd::Share(ShareWhat::Stop(Some(id))) => write!(f, "share stop {id}"),
            Cmd::Share(ShareWhat::Stop(None)) => f.write_str("share stop --all"),
            Cmd::ShareOpen { token, peer, mode } => write!(f, "web-share-open {token} {} {}", quote(peer), quote(mode)),
            Cmd::ShareSent { token, peer, note } => write!(f, "web-share-sent {token} {} {}", quote(peer), quote(note)),
            Cmd::WebUploaded { pane, path, bytes, peer } => {
                write!(f, "web-uploaded {pane} {} {bytes} {}", quote(path), quote(peer))
            }
            Cmd::WebFit { target, size } => {
                f.write_str("web-fit")?;
                fmt_target(f, target)?;
                match size {
                    Some((c, r)) => write!(f, " -x {c} -y {r}"),
                    None => f.write_str(" -u"),
                }
            }
            Cmd::WebTails { lines } => write!(f, "web-tails {lines}"),
            Cmd::LinkId => f.write_str("link-id"),
            Cmd::LinkAdd { url } => write!(f, "link-add {}", quote(url)),
            Cmd::LinkTrust { addr, key, full, lan } => {
                write!(f, "link-trust {} {}", quote(addr), quote(key))?;
                if *full {
                    f.write_str(" --full")?;
                }
                if *lan {
                    f.write_str(" --lan")?;
                }
                Ok(())
            }
            Cmd::LinkList => f.write_str("link-list"),
            Cmd::LinkMachines => f.write_str("link-list -J"),
            Cmd::LinkPanes { addr } => write!(f, "link-panes {}", quote(addr)),
            Cmd::LinkInfo { addr } => write!(f, "link-info {}", quote(addr)),
            Cmd::LinkCapture { target, history } => {
                write!(f, "link-capture {}", quote(target))?;
                if let Some(h) = history {
                    write!(f, " -S {h}")?;
                }
                Ok(())
            }
            Cmd::LinkPane(p) => {
                write!(f, "link-start {}", quote(&p.addr))?;
                for (flag, v) in [("-s", &p.session), ("-n", &p.name), ("-m", &p.mode), ("-c", &p.cwd)] {
                    if let Some(v) = v {
                        write!(f, " {flag} {}", quote(v))?;
                    }
                }
                if !p.argv.is_empty() {
                    f.write_str(" --")?;
                    for w in &p.argv {
                        write!(f, " {}", quote(w))?;
                    }
                }
                Ok(())
            }
            Cmd::LinkKill { target } => write!(f, "link-kill {}", quote(target)),
            Cmd::LinkView { target, since, client, size } => {
                write!(f, "link-view {}", quote(target))?;
                if let Some(c) = client {
                    write!(f, " -c {c}")?;
                }
                if let Some((x, y)) = size {
                    write!(f, " -x {x} -y {y}")?;
                }
                if let Some(s) = since {
                    write!(f, " -s {}", quote(s))?;
                }
                Ok(())
            }
            Cmd::LinkKeys { target, keys, client } => {
                write!(f, "link-keys {}", quote(target))?;
                if let Some(c) = client {
                    write!(f, " -c {c}")?;
                }
                write!(f, " {}", quote(keys))
            }
            Cmd::LinkAttach { addr, session, size: (x, y) } => {
                write!(f, "link-attach {}", quote(addr))?;
                if let Some(s) = session {
                    write!(f, " -t {}", quote(s))?;
                }
                write!(f, " -x {x} -y {y}")
            }
            Cmd::LinkClone { addr, path, tell } => {
                write!(f, "link-clone {}", quote(addr))?;
                if let Some(p) = path {
                    write!(f, " {}", quote(p))?;
                }
                if let Some(t) = tell {
                    write!(f, " --tell {}", quote(t))?;
                }
                Ok(())
            }
            Cmd::LinkPush { addr, path, tell, list } => {
                f.write_str("link-push")?;
                if *list {
                    f.write_str(" -l")?;
                }
                for w in [addr, path].into_iter().flatten() {
                    write!(f, " {}", quote(w))?;
                }
                if let Some(t) = tell {
                    write!(f, " --tell {}", quote(t))?;
                }
                Ok(())
            }
            Cmd::LinkSendAgents { addr, dir, sessions, dry, list } => {
                f.write_str("link-send-agents")?;
                if *list {
                    f.write_str(" -l")?;
                }
                if *dry {
                    f.write_str(" -n")?;
                }
                for s in sessions {
                    write!(f, " -s {}", quote(s))?;
                }
                for w in [addr, dir].into_iter().flatten() {
                    write!(f, " {}", quote(w))?;
                }
                Ok(())
            }
            Cmd::LinkAllow { addr, full, lan } => {
                write!(f, "link-allow {}", quote(addr))?;
                f.write_str(match (full, lan) {
                    (true, true) => " --full --lan",
                    (true, false) => " --full",
                    _ => " --none",
                })
            }
            Cmd::LinkShare { addr, targets, share } => {
                write!(f, "{} {}", if *share { "link-share" } else { "link-unshare" }, quote(addr))?;
                if targets.is_empty() {
                    f.write_str(" --all")?;
                }
                for t in targets {
                    write!(f, " {}", quote(t))?;
                }
                Ok(())
            }
            Cmd::LinkConnect { addr, off } => {
                write!(f, "{} {}", if *off { "link-disconnect" } else { "link-connect" }, quote(addr))
            }
            Cmd::LinkRemove { addr } => write!(f, "link-remove {}", quote(addr)),
            Cmd::LinkRekey => f.write_str("link-rekey"),
            Cmd::FeishuStatus => f.write_str("feishu-status"),
            Cmd::FeishuAllow { user, shell, screen, remote } => {
                write!(f, "feishu-allow {}", quote(user))?;
                if let Some(s) = shell {
                    f.write_str(if *s { " --shell" } else { " --no-shell" })?;
                }
                if let Some(s) = remote {
                    f.write_str(if *s { " --remote" } else { " --no-remote" })?;
                }
                if let Some(s) = screen {
                    f.write_str(if *s { " --screen" } else { " --no-screen" })?;
                }
                Ok(())
            }
            Cmd::FeishuRemove { user } => write!(f, "feishu-remove {}", quote(user)),
            Cmd::LinkInbound { peer, request } => write!(f, "link-inbound {} {}", quote(peer), quote(request)),
            Cmd::WaitFor { channel, lock, unlock, signal } => {
                f.write_str("wait-for")?;
                if *lock {
                    f.write_str(" -L")?;
                }
                if *unlock {
                    f.write_str(" -U")?;
                }
                if *signal {
                    f.write_str(" -S")?;
                }
                write!(f, " {}", quote(channel))
            }
            Cmd::WaitOutput { target, all, ignore_case, wait, texts } => {
                f.write_str("wait-output")?;
                fmt_target(f, target)?;
                if *all {
                    f.write_str(" -a")?;
                }
                if *ignore_case {
                    f.write_str(" -i")?;
                }
                if let Some(w) = wait {
                    write!(f, " -w {w}")?;
                }
                f.write_str(" --")?;
                for t in texts {
                    write!(f, " {}", quote(t))?;
                }
                Ok(())
            }
            Cmd::CommandPrompt { prompt, initial, template } => {
                f.write_str("command-prompt")?;
                if let Some(p) = prompt {
                    write!(f, " -p {}", quote(p))?;
                }
                if let Some(i) = initial {
                    write!(f, " -I {}", quote(i))?;
                }
                if let Some(t) = template {
                    write!(f, " {}", quote(t))?;
                }
                Ok(())
            }
            Cmd::DisplayMessage { msg, target } => {
                f.write_str("display-message")?;
                fmt_target(f, target)?;
                write!(f, " {}", quote(msg))
            }
            Cmd::ConfirmBefore { prompt, cmd } => {
                f.write_str("confirm-before")?;
                if let Some(p) = prompt {
                    write!(f, " -p {}", quote(p))?;
                }
                write!(f, " {}", quote(&cmd.to_string()))
            }
            Cmd::BindKey { table, key, repeat, cmd } => {
                f.write_str("bind-key")?;
                f.write_str(table.flag())?;
                if *repeat {
                    f.write_str(" -r")?;
                }
                write!(f, " {} {}", quote(key), cmd)
            }
            Cmd::UnbindKey { table, key } => {
                f.write_str("unbind-key")?;
                f.write_str(table.flag())?;
                write!(f, " {}", quote(key))
            }
            Cmd::SetOption { name, value, append, target } => {
                write!(f, "set-option{}", if *append { " -a" } else { "" })?;
                fmt_target(f, target)?;
                write!(f, " {} {}", quote(name), quote(value))
            }
            Cmd::UnsetOption { name } => write!(f, "set-option -gu {}", quote(name)),
            Cmd::ShowSettings { json } => f.write_str(if *json { "show-settings -J" } else { "show-settings" }),
            Cmd::SettingsSave { names, keys } => {
                f.write_str(if *keys { "save-settings -k" } else { "save-settings" })?;
                for n in names {
                    write!(f, " {}", quote(n))?;
                }
                Ok(())
            }
            Cmd::RebindKey { from, to, swap } => {
                write!(f, "rebind-key{} {} {}", if *swap { " -s" } else { "" }, quote(from), quote(to))
            }
            Cmd::ShowBindings { json } => f.write_str(if *json { "show-bindings -J" } else { "show-bindings" }),
            Cmd::ListThemes { json } => f.write_str(if *json { "list-themes -J" } else { "list-themes" }),
            Cmd::ShowFormat { target, json, format } => {
                f.write_str("show-format")?;
                if *json {
                    f.write_str(" -J")?;
                }
                fmt_target(f, target)?;
                write!(f, " {}", quote(format))
            }
            Cmd::PickTheme => f.write_str("pick-theme"),
            Cmd::SettingsReload => f.write_str("reload-settings"),
            Cmd::Settings => f.write_str("settings"),
            Cmd::SwitchClient { next, prev, last, target } => {
                f.write_str("switch-client")?;
                if *next {
                    f.write_str(" -n")?;
                }
                if *prev {
                    f.write_str(" -p")?;
                }
                if *last {
                    f.write_str(" -l")?;
                }
                fmt_target(f, target)
            }
            Cmd::ListKeys => f.write_str("list-keys"),
            Cmd::ChooseTree { sessions, windows } => {
                f.write_str("choose-tree")?;
                if *sessions {
                    f.write_str(" -s")?;
                }
                if *windows {
                    f.write_str(" -w")?;
                }
                Ok(())
            }
            Cmd::ShowOptions { name, value_only, quiet } => {
                f.write_str("show-options -g")?;
                if *value_only {
                    f.write_str(" -v")?;
                }
                if *quiet {
                    f.write_str(" -q")?;
                }
                if let Some(n) = name {
                    write!(f, " {}", quote(n))?;
                }
                Ok(())
            }
            Cmd::RunShell { command, background, target } => {
                f.write_str("run-shell")?;
                if *background {
                    f.write_str(" -b")?;
                }
                fmt_target(f, target)?;
                write!(f, " {}", quote(command))
            }
            Cmd::SetHook { hook, cmd } => match cmd {
                Some(c) => write!(f, "set-hook -g {} {}", quote(hook), quote(&c.to_string())),
                None => write!(f, "set-hook -gu {}", quote(hook)),
            },
            Cmd::ShowHooks => f.write_str("show-hooks -g"),
            Cmd::LoadPlugin { path } => write!(f, "load-plugin {}", quote(path)),
            Cmd::ListPlugins => f.write_str("list-plugins"),
            Cmd::SaveSession { target, all } => {
                f.write_str("save-session")?;
                if *all {
                    f.write_str(" -a")?;
                }
                fmt_target(f, target)
            }
            Cmd::RestoreSession { name, attach, prev } => {
                f.write_str("restore-session")?;
                if *attach {
                    f.write_str(" -a")?;
                }
                if *prev {
                    f.write_str(" --prev")?;
                }
                if let Some(n) = name {
                    write!(f, " {}", quote(n))?;
                }
                Ok(())
            }
            Cmd::ListSaved => f.write_str("list-saved"),
            Cmd::DeleteSaved { name } => write!(f, "delete-saved {}", quote(name)),
            Cmd::StartServer => f.write_str("start-server"),
            Cmd::Notify { title, message } => {
                f.write_str("notify")?;
                if let Some(t) = title {
                    write!(f, " -T {}", quote(t))?;
                }
                write!(f, " {}", quote(message))
            }
            Cmd::Record { target, path } => {
                f.write_str("record")?;
                fmt_target(f, target)?;
                if let Some(p) = path {
                    write!(f, " {}", quote(p))?;
                }
                Ok(())
            }
            Cmd::FindText { pattern, target, case_sensitive, per_pane, history } => {
                f.write_str("find-text")?;
                if *case_sensitive {
                    f.write_str(" -C")?;
                }
                if *history {
                    f.write_str(" -H")?;
                }
                if *per_pane != 3 {
                    write!(f, " -n {per_pane}")?;
                }
                fmt_target(f, target)?;
                write!(f, " {}", quote(pattern))
            }
            Cmd::Jobs { target, format } => {
                f.write_str("jobs")?;
                if let Some(fm) = format {
                    write!(f, " -F {}", quote(fm))?;
                }
                fmt_target(f, target)
            }
            Cmd::ClearHistory => f.write_str("clear-history"),
            Cmd::SetCwd { target, dir } => {
                f.write_str("set-cwd")?;
                fmt_target(f, target)?;
                if let Some(d) = dir {
                    write!(f, " {}", quote(d))?;
                }
                Ok(())
            }
            Cmd::CapturePane { target, history, escapes, join } => {
                f.write_str("capture-pane -p")?;
                if *escapes {
                    f.write_str(" -e")?;
                }
                if *join {
                    f.write_str(" -J")?;
                }
                if *history > 0 {
                    write!(f, " -S -{history}")?;
                }
                fmt_target(f, target)
            }
            Cmd::SourceFile { path } => write!(f, "source-file {}", quote(path)),
            Cmd::Version => f.write_str("version"),
        }
    }
}

/// A target as `session:window.pane`, the way `-t` takes it back.
/// A target written back the way `Target::parse` reads it.
pub fn target_string(t: &Target) -> String {
    let pane = t.pane_id.map(|id| format!("%{id}")).or_else(|| t.pane_name.as_ref().map(|n| format!("%{n}")));
    let mut s = t.remote.as_ref().map(|r| format!("{r}/")).unwrap_or_default();
    if let Some(p) = &pane
        && t.session.is_none()
        && t.window.is_none()
    {
        s.push_str(p);
        return s;
    }
    s.push_str(t.session.as_deref().unwrap_or_default());
    if let Some(w) = &t.window {
        s.push(':');
        s.push_str(w);
    } else if t.pane.is_some() || pane.is_some() {
        s.push(':');
    }
    if let Some(p) = pane {
        s.push('.');
        s.push_str(&p);
    } else if let Some(p) = t.pane {
        s.push('.');
        s.push_str(&p.to_string());
    }
    s
}

fn fmt_target(f: &mut fmt::Formatter<'_>, t: &Option<Target>) -> fmt::Result {
    if let Some(t) = t {
        write!(f, " -t {}", quote(&target_string(t)))?;
    }
    Ok(())
}

/// `-e NAME=value` for each.
fn fmt_env(f: &mut fmt::Formatter<'_>, env: &[(String, String)]) -> fmt::Result {
    for (k, v) in env {
        write!(f, " -e {}", quote(&format!("{k}={v}")))?;
    }
    Ok(())
}

/// `-e`'s `NAME=value`: a name no environment can refuse, and a value.
fn env_arg(cmd: &str, word: &str) -> Result<(String, String), String> {
    match word.split_once('=') {
        Some((k, v)) if !k.is_empty() && !k.contains('\0') && !v.contains('\0') => Ok((k.into(), v.into())),
        _ => Err(format!("{cmd}: -e wants NAME=value, not '{word}'")),
    }
}

/// Quote a word for the command language if it needs it.
/// `line` as it may be kept (a log, the event log, prompt history): a
/// secret option's value (`config::SECRETS`) shown as `(set)`, an address
/// (`config::ADDRESSES`) as its host, the rest as it was. A line that does not read is cut after the secret's name. Each
/// `;`-separated part is looked at; a line with no secret comes back whole.
pub fn redact_secrets(line: &str) -> String {
    use crate::config::{ADDRESSES, SECRET_SHOWN, SECRETS};
    // A word that names a secret, or could (`feishu-app` is ambiguous, and
    // the value after it may be the secret all the same).
    let hidden = |n: &str| SECRETS.contains(&n) || ADDRESSES.contains(&n);
    let secret = |n: &str| {
        crate::config::resolve_name(n).is_ok_and(|n| hidden(&n))
            || crate::config::option_candidates(n).iter().any(|c| hidden(c))
    };
    // An environment variable that looks like a secret (`looks_secret`).
    let hide = |env: &mut Vec<(String, String)>| {
        let mut hid = false;
        for (k, v) in env.iter_mut() {
            if crate::server::looks_secret(k, v) {
                *v = SECRET_SHOWN.into();
                hid = true;
            }
        }
        hid
    };
    let one = |part: &str| -> Option<String> {
        match parse_line(part.trim()) {
            Ok(Some(Cmd::SetOption { name, append, target, .. })) if SECRETS.contains(&name.as_str()) => {
                Some(Cmd::SetOption { name, value: SECRET_SHOWN.into(), append, target }.to_string())
            }
            Ok(Some(Cmd::SetOption { name, value, append, target }))
                if ADDRESSES.contains(&name.as_str()) && crate::config::address_shown(&value) != value =>
            {
                let value = crate::config::address_shown(&value);
                Some(Cmd::SetOption { name, value, append, target }.to_string())
            }
            Ok(Some(Cmd::SetEnvironment { name, value: Some(v), remove: false, target }))
                if crate::server::looks_secret(&name, &v) =>
            {
                Some(Cmd::SetEnvironment { name, value: Some(SECRET_SHOWN.into()), remove: false, target }.to_string())
            }
            Ok(Some(mut cmd)) => {
                let hid = match &mut cmd {
                    Cmd::NewSession { env, .. }
                    | Cmd::NewWindow { env, .. }
                    | Cmd::SplitWindow { env, .. }
                    | Cmd::RespawnPane { env, .. } => hide(env),
                    Cmd::CreatePane(c) => hide(&mut c.env),
                    _ => false,
                };
                hid.then(|| cmd.to_string())
            }
            Ok(_) => None,
            // Not a command as written (an open quote...): everything after
            // a word naming a secret goes.
            Err(_) => {
                let words: Vec<&str> = part.split_whitespace().collect();
                let at = words.iter().position(|w| secret(w))?;
                Some(format!("{} {SECRET_SHOWN}", words[..=at].join(" ")))
            }
        }
    };
    let parts: Vec<&str> = line.split(';').collect();
    let shown: Vec<Option<String>> = parts.iter().map(|p| one(p)).collect();
    if shown.iter().all(Option::is_none) {
        return line.to_string();
    }
    parts.iter().zip(shown).map(|(p, s)| s.unwrap_or_else(|| p.trim().to_string())).collect::<Vec<_>>().join(" ; ")
}

pub fn quote(s: &str) -> String {
    if !s.is_empty()
        && !s.starts_with('#')
        && s.chars().all(|c| !c.is_whitespace() && c != '"' && c != '\'' && c != '\\' && c != ';')
    {
        return s.to_string();
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

pub use crate::words::tokenize;

struct Args<'a> {
    words: &'a [String],
    pos: usize,
}

impl<'a> Args<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.words.get(self.pos).map(String::as_str)
    }
    fn next(&mut self) -> Option<&'a str> {
        let w = self.peek();
        if w.is_some() {
            self.pos += 1;
        }
        w
    }
    fn rest(&mut self) -> Vec<String> {
        let r = self.words[self.pos..].to_vec();
        self.pos = self.words.len();
        r
    }
    /// True if the next word is a flag. A bare `--` ends flag parsing and is
    /// consumed, so `rename-window -- -x` names the window `-x`.
    fn is_flag(&mut self) -> bool {
        match self.peek() {
            Some("--") => {
                self.pos += 1;
                false
            }
            Some(w) => w.len() > 1 && w.starts_with('-'),
            None => false,
        }
    }
    fn value(&mut self, flag: &str) -> Result<&'a str, String> {
        self.next().ok_or_else(|| format!("{flag}: missing value"))
    }
    fn none_flags(&mut self, name: &str) -> Result<(), String> {
        if self.is_flag() { Err(format!("{name}: unknown flag '{}'", self.words[self.pos])) } else { Ok(()) }
    }
    fn none_left(&self, name: &str) -> Result<(), String> {
        if self.pos < self.words.len() {
            Err(format!("{name}: unexpected argument '{}'", self.words[self.pos]))
        } else {
            Ok(())
        }
    }
}

/// A `chat-*` command's words (docs/design/chat.md): the channel first,
/// then what each takes; the text of `chat-say` and `chat-topic` is every
/// word left, joined by spaces.
fn parse_chat(n: &str, a: &mut Args) -> Result<ChatCmd, String> {
    let channel = |a: &mut Args| -> Result<String, String> {
        match a.next() {
            Some(c) if !c.starts_with('-') || c.len() == 1 => Ok(c.to_string()),
            _ => Err(format!("{n}: which channel (its name, or its id)")),
        }
    };
    let rest = |a: &mut Args| a.rest().join(" ");
    Ok(match n {
        "chat-new" => {
            let name = channel(a)?;
            let (mut topic, mut tags) = (String::new(), Vec::new());
            while let Some(w) = a.next() {
                match w {
                    "--topic" => topic = a.value("--topic")?.to_string(),
                    "--tag" => tags.push(a.value("--tag")?.to_string()),
                    f => return Err(not_taken(n, f)),
                }
            }
            ChatCmd::New { name, topic, tags }
        }
        "chat-list" => {
            let (mut machine, mut tags, mut json, mut cached, mut machines) = (None, Vec::new(), false, false, false);
            while let Some(w) = a.next() {
                match w {
                    "--tag" => tags.push(a.value("--tag")?.to_string()),
                    "-J" => json = true,
                    "--cached" => cached = true,
                    "--machines" => machines = true,
                    m if machine.is_none() && !m.starts_with('-') => machine = Some(m.to_string()),
                    f => return Err(not_taken(n, f)),
                }
            }
            ChatCmd::List { machine, tags, json, cached, machines }
        }
        "chat-join" => {
            let channel = channel(a)?;
            let (mut handle, mut role, mut hear) = (None, None, None);
            while let Some(w) = a.next() {
                match w {
                    "--as" => handle = Some(a.value("--as")?.to_string()),
                    "--role" => role = Some(a.value("--role")?.to_string()),
                    "--hear" => hear = Some(a.value("--hear")?.to_string()),
                    f => return Err(not_taken(n, f)),
                }
            }
            ChatCmd::Join { channel, handle, role, hear }
        }
        "chat-leave" => {
            let channel = channel(a)?;
            let handle = a.next().map(str::to_string);
            a.none_left(n)?;
            ChatCmd::Leave { channel, handle }
        }
        "chat-delete" => {
            let channel = channel(a)?;
            a.none_left(n)?;
            ChatCmd::Delete { channel }
        }
        "chat-dir" => {
            let channel = channel(a)?;
            a.none_left(n)?;
            ChatCmd::Dir { channel }
        }
        "chat-group-files" => {
            let channel = channel(a)?;
            let (mut json, mut cached) = (false, false);
            while let Some(w) = a.next() {
                match w {
                    "-J" => json = true,
                    "--cached" => cached = true,
                    f => return Err(not_taken(n, f)),
                }
            }
            ChatCmd::GroupFiles { channel, json, cached }
        }
        "chat-group-file-rm" => {
            let channel = channel(a)?;
            let file = a.next().ok_or("chat-group-file-rm: which file (day/line/name, or its name)")?.to_string();
            a.none_left(n)?;
            ChatCmd::GroupFileRm { channel, file }
        }
        "chat-pick" => {
            let channel = if a.peek().is_some() { Some(channel(a)?) } else { None };
            a.none_left(n)?;
            ChatCmd::Pick { channel }
        }
        "chat-say" | "chat-topic" => {
            let channel = channel(a)?;
            // `--file PATH`, as many as sent, and `--re N`, before the text.
            let mut files = Vec::new();
            let mut re = None;
            while n == "chat-say" && matches!(a.peek(), Some("--file" | "--re")) {
                match a.next() {
                    Some("--file") => match a.next() {
                        Some(p) if !p.is_empty() => files.push(p.to_string()),
                        _ => return Err(format!("{n}: --file takes a path")),
                    },
                    _ => {
                        let v = a.next().unwrap_or_default();
                        re = Some(
                            v.parse::<u64>()
                                .ok()
                                .filter(|r| *r > 0)
                                .ok_or_else(|| format!("{n}: --re takes a line's number, not '{v}'"))?,
                        );
                    }
                }
            }
            // `--` lets a text start with a dash.
            if a.peek() == Some("--") {
                a.next();
            }
            let text = rest(a);
            if n == "chat-say" {
                if text.trim().is_empty() && files.is_empty() {
                    return Err(format!("{n}: what to say (or --file PATH)"));
                }
                ChatCmd::Say { channel, text, files, re }
            } else {
                ChatCmd::Topic { channel, topic: text }
            }
        }
        "chat-read" => {
            let channel = channel(a)?;
            let (mut count, mut all, mut peek, mut wait, mut json, mut cached, mut thread) =
                (None, false, false, None, false, false, None);
            while let Some(w) = a.next() {
                match w {
                    "-n" => {
                        let v = a.value("-n")?;
                        count = Some(
                            v.parse::<usize>()
                                .ok()
                                .filter(|n| *n > 0)
                                .ok_or_else(|| format!("{n}: -n takes a number of messages, 1 or more, not '{v}'"))?,
                        );
                    }
                    "--all" => all = true,
                    "--peek" => peek = true,
                    "--wait" => {
                        let v = a.value("--wait")?;
                        wait = Some(v.parse::<u64>().map_err(|_| format!("{n}: --wait takes seconds, not '{v}'"))?);
                    }
                    "--thread" => {
                        let v = a.value("--thread")?;
                        thread = Some(
                            v.parse::<u64>()
                                .ok()
                                .filter(|t| *t > 0)
                                .ok_or_else(|| format!("{n}: --thread takes a line's number, not '{v}'"))?,
                        );
                    }
                    "-J" => json = true,
                    "--cached" => cached = true,
                    f => return Err(not_taken(n, f)),
                }
            }
            ChatCmd::Read { channel, n: count, all, peek, wait, json, cached, thread }
        }
        "chat-who" => {
            let channel = channel(a)?;
            let (mut json, mut cached) = (false, false);
            while let Some(w) = a.next() {
                match w {
                    "-J" => json = true,
                    "--cached" => cached = true,
                    f => return Err(not_taken(n, f)),
                }
            }
            ChatCmd::Who { channel, json, cached }
        }
        "chat-tag" => {
            let channel = channel(a)?;
            let (mut add, mut remove) = (Vec::new(), Vec::new());
            for w in a.rest() {
                match (w.strip_prefix('+'), w.strip_prefix('-')) {
                    (Some(t), _) if !t.is_empty() => add.push(t.to_string()),
                    (_, Some(t)) if !t.is_empty() => remove.push(t.to_string()),
                    _ => return Err(format!("{n}: +TAG adds a tag, -TAG takes one off; not '{w}'")),
                }
            }
            if add.is_empty() && remove.is_empty() {
                return Err(format!("{n}: +TAG to add a tag, -TAG to take one off"));
            }
            ChatCmd::Tag { channel, add, remove }
        }
        "chat-rename" => {
            let channel = channel(a)?;
            let name = a.next().ok_or_else(|| format!("{n}: the new name"))?.to_string();
            a.none_left(n)?;
            ChatCmd::Rename { channel, name }
        }
        _ => return Err(format!("unknown command: {n}")),
    })
}

/// A word a chat command does not take: an unknown flag, or one word too many.
fn not_taken(n: &str, w: &str) -> String {
    if w.starts_with('-') { bad_flag(n, w) } else { format!("{n}: unexpected argument '{w}'") }
}

fn bad_flag(name: &str, flag: &str) -> String {
    format!("{name}: unknown flag '{flag}'")
}

/// A permission of `link-allow` and `link-trust` up to keepane 0.55, each
/// on its own; two levels took their place.
fn link_old_flag(flag: &str) -> bool {
    let bare = flag.strip_prefix("--no-").or_else(|| flag.strip_prefix("--")).unwrap_or_default();
    matches!(bare, "shell" | "screen" | "panes" | "push" | "agents") || flag == "--all"
}

fn link_old_said(name: &str) -> String {
    format!(
        "{name}: the five permissions (--shell, --screen, --panes, --push, --agents, --all) gave way to two levels \
         in keepane 0.56: --full gives all of this machine, `keepane link share <host:port> <session|window|pane>` \
         parts of it, and --none takes everything back"
    )
}

fn seconds(name: &str, v: &str) -> Result<u64, String> {
    v.parse().map_err(|_| format!("{name}: bad number of seconds '{v}'"))
}

/// A span of time: `90`, `90s`, `15m`, `2h`, `3d`, in seconds.
fn duration(name: &str, v: &str) -> Result<u64, String> {
    let (digits, mult) = match v.chars().last() {
        Some('s') => (&v[..v.len() - 1], 1),
        Some('m') => (&v[..v.len() - 1], 60),
        Some('h') => (&v[..v.len() - 1], 3600),
        Some('d') => (&v[..v.len() - 1], 86_400),
        _ => (v, 1),
    };
    digits
        .parse::<u64>()
        .ok()
        .and_then(|n| n.checked_mul(mult))
        .ok_or_else(|| format!("{name}: bad time span '{v}' (like 90s, 15m, 2h, 3d)"))
}

/// A message id as `send-message` printed it: `12` or `#12`.
fn message_id(name: &str, v: &str) -> Result<u64, String> {
    v.trim_start_matches('#').parse().map_err(|_| format!("{name}: bad message id '{v}'"))
}

/// The key tables: the keys after the prefix, keys without it, and the
/// keys of copy mode (tmux's `copy-mode-vi`; `copy-mode`, its emacs table,
/// is taken as the same one, keepane's copy mode being vi-style).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyTable {
    Prefix,
    Root,
    Copy,
}

impl KeyTable {
    /// How `list-keys` and a printed command spell the table.
    pub fn flag(self) -> &'static str {
        match self {
            KeyTable::Prefix => "",
            KeyTable::Root => " -n",
            KeyTable::Copy => " -T copy-mode-vi",
        }
    }
}

/// `-T table` for bind-key / unbind-key. An unknown table is refused, not
/// quietly bound under the prefix.
fn key_table(name: &str, table: &str) -> Result<KeyTable, String> {
    match table {
        "root" => Ok(KeyTable::Root),
        "prefix" => Ok(KeyTable::Prefix),
        "copy-mode-vi" | "copy-mode" => Ok(KeyTable::Copy),
        other => {
            Err(format!("{name}: key table '{other}' is not supported (keepane has root, prefix and copy-mode-vi)"))
        }
    }
}

/// The most lines `web-tails` gives of each pane.
pub const MAX_TAILS: usize = 8;

/// The highest page `board-pick` keeps: room for pages the dashboard may
/// add; one it does not have opens its first.
pub const BOARD_PAGES_MOST: u8 = 9;
/// The longest row `board-pick` keeps: a pane of another machine
/// (`host:port/%N`) or a share's number fits.
pub const BOARD_ROW_MOST: usize = 300;

/// Why `new` is refused inside a pane, as tmux words it. `KEEPANE_PANE`
/// alone makes a client nested (by the client for another server's pane,
/// by the server for its own); unsetting `KEEPANE` instead only changes
/// the server it talks to.
pub const NESTED: &str = "sessions should be nested with care, unset KEEPANE_PANE to force";

/// tmux's prompt types, the `-T` of `show-prompt-history` and
/// `clear-prompt-history`, in tmux's order (3.8 dropped `target` and
/// `window-target`).
pub const PROMPT_TYPES: &[&str] = &["command", "search"];

/// Every command name, for the unambiguous-prefix lookup below.
pub const COMMANDS: &[&str] = &[
    "attach-session",
    "break-pane",
    "bind-key",
    "capture-pane",
    "choose-buffer",
    "choose-client",
    "choose-history",
    "choose-marks",
    "choose-ssh",
    "choose-jobs",
    "choose-session",
    "clock-mode",
    "choose-tree",
    "choose-window",
    "clear-history",
    "clear-prompt-history",
    "command-prompt",
    "copy-mode",
    "confirm-before",
    "delete-buffer",
    "delete-saved",
    "detach-client",
    "display-menu",
    "display-message",
    "display-popup",
    "display-panes",
    "find-text",
    "find-window",
    "focus-pane",
    "has-session",
    "if-shell",
    "jobs",
    "join-pane",
    "kill-pane",
    "kill-server",
    "kill-session",
    "kill-window",
    "last-pane",
    "last-window",
    "link-add",
    "link-allow",
    "link-attach",
    "link-capture",
    "link-clone",
    "link-kill",
    "link-push",
    "link-send-agents",
    "link-start",
    "link-id",
    "link-inbound",
    "link-info",
    "link-keys",
    "link-list",
    "link-panes",
    "link-rekey",
    "link-share",
    "link-unshare",
    "link-view",
    "feishu-status",
    "feishu-allow",
    "feishu-remove",
    "link-remove",
    "link-connect",
    "link-disconnect",
    "link-trust",
    "list-buffers",
    "list-clients",
    "list-commands",
    "list-keys",
    "list-marks",
    "show-changes",
    "show-mirror",
    "link-mirror",
    "list-agents",
    "ssh-hosts",
    "trace-pane",
    "list-dir",
    "preview-file",
    "git-view",
    "status-line",
    "copy-output",
    "hints",
    "shell-history",
    "list-done",
    "send-message",
    "read-message",
    "list-messages",
    "trace-message",
    "drop-message",
    "move-message",
    "pane-ready",
    "pane-busy",
    "agent-defs",
    "pane-wait",
    "pane-status",
    "set-work-mode",
    "rename-pane",
    "whoami",
    "list-tasks",
    "dashboard",
    "create-pane",
    "show-task",
    "list-events",
    "list-panes",
    "list-plugins",
    "list-saved",
    "list-sessions",
    "list-windows",
    "load-buffer",
    "load-plugin",
    "move-pane",
    "move-window",
    "new-session",
    "new-window",
    "next-layout",
    "next-window",
    "notify",
    "passthrough",
    "paste-buffer",
    "pipe-pane",
    "previous-layout",
    "previous-window",
    "record",
    "refresh-client",
    "respawn-pane",
    "respawn-window",
    "rotate-window",
    "rename-session",
    "rename-window",
    "resize-pane",
    "resize-window",
    "restore-session",
    "resume",
    "run-shell",
    "save-buffer",
    "save-session",
    "select-layout",
    "select-pane",
    "select-window",
    "send-keys",
    "send-prefix",
    "set-buffer",
    "set-cwd",
    "set-environment",
    "set-hook",
    "set-option",
    "set-window-option",
    "show-buffer",
    "show-environment",
    "show-hooks",
    "show-messages",
    "show-options",
    "show-prompt-history",
    "show-window-options",
    "source-file",
    "split-window",
    "start-server",
    "swap-pane",
    "swap-window",
    "switch-client",
    "unbind-key",
    "undo-kill",
    "version",
    "voice",
    "wait-for",
    "wait-output",
    "web-fit",
    "web-resume",
    "web-start",
    "web-status",
    "web-stop",
    "web-tails",
    "share",
    "chat-new",
    "chat-list",
    "chat-join",
    "chat-leave",
    "chat-say",
    "chat-read",
    "chat-who",
    "chat-topic",
    "chat-tag",
    "chat-rename",
    "chat-delete",
    "chat-dir",
    "chat-group-files",
    "chat-group-file-rm",
    "chat-pick",
    "board-pick",
    "show-settings",
    "save-settings",
    "reload-settings",
    "rebind-key",
    "show-bindings",
    "settings",
    "list-themes",
    "pick-theme",
    "show-format",
    "web-share-open",
    "web-share-sent",
    "web-uploaded",
];

/// The flags each command takes, for completion (the shell's and the `:`
/// prompt's). A test checks every entry against the parser, so a flag
/// added there without being listed here, or listed here without being
/// taken there, fails the build's tests rather than misleading a Tab.
pub const FLAGS: &[(&str, &[&str])] = &[
    ("attach-session", &["-d", "-t"]),
    ("break-pane", &["-t"]),
    ("bind-key", &["-n", "-r", "-T"]),
    ("capture-pane", &["-p", "-e", "-J", "-S", "-t"]),
    ("choose-buffer", &[]),
    ("choose-client", &[]),
    ("choose-history", &["-s"]),
    ("choose-marks", &[]),
    ("choose-ssh", &[]),
    ("choose-jobs", &[]),
    ("choose-session", &["-s", "-w", "-Z"]),
    ("clock-mode", &["-t"]),
    ("choose-tree", &["-s", "-w", "-Z"]),
    ("choose-window", &["-s", "-w", "-Z"]),
    ("clear-history", &[]),
    ("clear-prompt-history", &["-T"]),
    ("command-prompt", &["-p", "-I"]),
    ("copy-mode", &["-u", "-t"]),
    ("confirm-before", &["-p"]),
    ("delete-buffer", &["-b"]),
    ("delete-saved", &[]),
    ("detach-client", &["-a", "-t"]),
    ("display-menu", &["-T"]),
    ("display-message", &["-p", "-t"]),
    ("display-popup", &["-C", "-E", "-w", "-h", "-x", "-y", "-d"]),
    ("display-panes", &["-d"]),
    ("find-text", &["-C", "-H", "-n", "-t"]),
    ("find-window", &["-t"]),
    ("focus-pane", &[]),
    ("has-session", &["-t"]),
    ("if-shell", &["-b", "-F", "-t"]),
    ("jobs", &["-t", "-F"]),
    ("join-pane", &["-h", "-v", "-b", "-d", "-s", "-t"]),
    ("kill-pane", &["-a", "-t"]),
    ("kill-server", &["-r"]),
    ("kill-session", &["-a", "-t"]),
    ("kill-window", &["-a", "-t"]),
    ("last-pane", &["-t"]),
    ("last-window", &["-t"]),
    ("list-buffers", &[]),
    ("list-clients", &[]),
    ("list-commands", &[]),
    ("list-keys", &[]),
    ("list-marks", &["-J", "-t"]),
    ("show-changes", &["-J", "-S", "-s", "-t"]),
    ("show-mirror", &["-J", "-t"]),
    ("link-mirror", &["--stop", "-k"]),
    ("list-agents", &["-J"]),
    ("ssh-hosts", &["-J"]),
    ("trace-pane", &["-J", "-t"]),
    ("list-dir", &["-a", "-t"]),
    ("preview-file", &["-a", "-i", "-t", "-w"]),
    ("git-view", &["-i", "-t", "-w"]),
    ("status-line", &["-J", "-t"]),
    ("copy-output", &["-p", "-t"]),
    ("hints", &[]),
    ("shell-history", &["-c", "-m", "-n", "-t"]),
    ("list-done", &["-a", "-J"]),
    ("send-message", &["-t", "-r", "-w", "--to", "--re", "--task", "--in", "--at"]),
    ("read-message", &["-t", "-w"]),
    ("list-messages", &["-t", "-a", "-J"]),
    ("trace-message", &["-w", "-J", "-t"]),
    ("drop-message", &["-u", "-t"]),
    ("move-message", &["-t"]),
    ("pane-ready", &["-q", "-t", "--session", "--transcript", "--model", "--status", "--agent"]),
    ("pane-busy", &["-q", "--agent"]),
    ("agent-defs", &["-r"]),
    ("pane-wait", &["-q", "-t", "--agent"]),
    ("pane-status", &[]),
    ("set-work-mode", &["-t"]),
    ("rename-pane", &["-t"]),
    ("whoami", &[]),
    ("list-tasks", &["-t"]),
    ("dashboard", &[]),
    ("create-pane", &["-k", "-t", "-s", "-h", "-c", "-n", "-m", "-M", "-e"]),
    ("show-task", &["-J", "-t"]),
    ("list-events", &["-t", "-S", "-n"]),
    ("list-panes", &["-a", "-s", "-t", "-F"]),
    ("list-plugins", &[]),
    ("list-saved", &[]),
    ("list-sessions", &[]),
    ("list-windows", &["-a", "-t"]),
    ("load-buffer", &["-b"]),
    ("load-plugin", &[]),
    ("move-pane", &["-h", "-v", "-b", "-d", "-s", "-t"]),
    ("move-window", &["-s", "-t"]),
    ("new-session", &["-d", "-s", "-n", "-c", "-A", "-x", "-y", "-e"]),
    ("new-window", &["-d", "-n", "-c", "-t", "-a", "-e"]),
    ("next-layout", &["-t"]),
    ("next-window", &["-a", "-t"]),
    ("notify", &["-T"]),
    ("passthrough", &["-t"]),
    ("paste-buffer", &["-b", "-p", "-t"]),
    ("pipe-pane", &["-o", "-I", "-O", "-t"]),
    ("previous-layout", &["-t"]),
    ("previous-window", &["-a", "-t"]),
    ("record", &["-t"]),
    ("refresh-client", &["-U", "-D", "-L", "-R", "-S", "-C", "-t"]),
    ("respawn-pane", &["-k", "-t", "-c", "-e"]),
    ("respawn-window", &["-k", "-t", "-c", "-e"]),
    ("rotate-window", &["-D", "-U", "-t"]),
    ("rename-session", &["-t"]),
    ("rename-window", &["-t"]),
    ("resize-pane", &["-D", "-U", "-L", "-R", "-Z", "-x", "-y", "-t"]),
    ("resize-window", &["-x", "-y", "-U", "-D", "-L", "-R", "-A", "-a", "-t"]),
    ("restore-session", &["-a", "--prev"]),
    ("resume", &["-a", "-t", "--prev"]),
    ("run-shell", &["-b", "-t"]),
    ("save-buffer", &["-a", "-b"]),
    ("save-session", &["-a", "-t"]),
    ("select-layout", &["-n", "-p", "-E", "-t"]),
    ("select-pane", &["-U", "-D", "-L", "-R", "-l", "-m", "-M", "-T", "-t"]),
    ("select-window", &["-t"]),
    ("send-keys", &["-l", "-R", "-t"]),
    ("send-prefix", &["-t"]),
    ("set-buffer", &["-b", "-a"]),
    ("set-cwd", &["-t"]),
    ("set-environment", &["-g", "-u", "-t"]),
    ("set-hook", &["-g", "-u"]),
    ("set-option", &["-g", "-a", "-u", "-w", "-s", "-t"]),
    ("set-window-option", &["-g", "-a", "-u", "-t"]),
    ("show-buffer", &["-b"]),
    ("show-environment", &["-g", "-t"]),
    ("show-hooks", &["-g"]),
    ("show-messages", &[]),
    ("show-options", &["-g", "-v", "-q", "-w", "-s"]),
    ("show-prompt-history", &["-T"]),
    ("show-window-options", &["-g", "-v"]),
    ("source-file", &["-q"]),
    ("split-window", &["-h", "-v", "-b", "-d", "-f", "-c", "-t", "-N", "-e"]),
    ("start-server", &[]),
    ("swap-pane", &["-U", "-D", "-d", "-s", "-t"]),
    ("swap-window", &["-d", "-s", "-t"]),
    ("switch-client", &["-n", "-p", "-l", "-t"]),
    ("unbind-key", &["-n", "-T"]),
    ("undo-kill", &[]),
    ("version", &[]),
    ("voice", &[]),
    ("wait-for", &["-L", "-U", "-S"]),
    ("wait-output", &["-a", "-i", "-t", "-w"]),
    ("web-fit", &["-t", "-x", "-y", "-u"]),
    ("web-resume", &[]),
    ("web-start", &["-p", "-b", "-r", "-k"]),
    ("web-status", &[]),
    ("web-stop", &[]),
    ("web-tails", &[]),
    ("share", &["-l", "--for", "--once", "--all"]),
    ("chat-new", &["--topic", "--tag"]),
    ("chat-list", &["--tag", "-J", "--cached", "--machines"]),
    ("chat-join", &["--as", "--role", "--hear"]),
    ("chat-leave", &[]),
    ("chat-say", &["--file", "--re"]),
    ("chat-read", &["-n", "--all", "--peek", "--wait", "--thread", "-J", "--cached"]),
    ("chat-who", &["-J", "--cached"]),
    ("chat-topic", &[]),
    ("chat-tag", &[]),
    ("chat-rename", &[]),
    ("chat-delete", &[]),
    ("chat-dir", &[]),
    ("chat-group-files", &["-J", "--cached"]),
    ("chat-group-file-rm", &[]),
    ("chat-pick", &[]),
    ("board-pick", &[]),
    ("show-settings", &["-J"]),
    ("save-settings", &["-k"]),
    ("rebind-key", &["-s"]),
    ("show-bindings", &["-J"]),
    ("reload-settings", &[]),
    ("settings", &[]),
    ("list-themes", &["-J"]),
    ("pick-theme", &[]),
    ("show-format", &["-J", "-t"]),
    ("web-share-open", &[]),
    ("web-share-sent", &[]),
    ("web-uploaded", &[]),
    ("link-add", &[]),
    ("link-allow", &["--full", "--lan", "--none"]),
    ("link-share", &[]),
    ("link-unshare", &["--all"]),
    ("link-capture", &["-S"]),
    ("link-id", &[]),
    ("link-inbound", &[]),
    ("link-info", &[]),
    ("link-list", &["-J"]),
    ("link-panes", &[]),
    ("link-rekey", &[]),
    ("feishu-status", &[]),
    ("feishu-allow", &["--shell", "--no-shell", "--screen", "--no-screen", "--remote", "--no-remote"]),
    ("feishu-remove", &[]),
    ("link-remove", &[]),
    ("link-connect", &[]),
    ("link-disconnect", &[]),
    ("link-trust", &["--full", "--lan"]),
    ("link-start", &["-s", "-n", "-m", "-c"]),
    ("link-kill", &[]),
    ("link-view", &["-s", "-c", "-x", "-y"]),
    ("link-keys", &["-c"]),
    ("link-attach", &["-t", "-x", "-y"]),
    ("link-clone", &["--tell"]),
    ("link-push", &["-l", "--tell"]),
    ("link-send-agents", &["-l", "-n", "-s"]),
];

/// The flags of a command, for completion.
pub fn flags_of(command: &str) -> &'static [&'static str] {
    FLAGS.iter().find(|(c, _)| *c == command).map(|(_, f)| *f).unwrap_or(&[])
}

/// Every command name starting with `prefix`, sorted: what a Tab offers.
pub fn complete_command(prefix: &str) -> Vec<&'static str> {
    let mut hits: Vec<&'static str> = COMMANDS.iter().copied().filter(|c| c.starts_with(prefix)).collect();
    hits.sort_unstable();
    hits
}

/// Whether `name`, as typed (a full name, a short alias or a prefix), is a
/// command whose first argument is an option name: `set-option`,
/// `show-options` and their window-option spellings.
pub fn takes_option_name(name: &str) -> bool {
    const ALIASES: &[&str] = &["set", "setw", "show", "showw", "show-option", "show-window-option"];
    ALIASES.contains(&name)
        || matches!(
            resolve_prefix(name),
            Ok("set-option" | "set-window-option" | "show-options" | "show-window-options")
        )
}

/// The positional arguments among `args` (the words after a command's
/// name): flags are left out, and so is the word after `-t`, its value.
pub fn positional_args<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "-t" => i += 2,
            a if a.starts_with('-') => i += 1,
            a => {
                out.push(a);
                i += 1;
            }
        }
    }
    out
}

/// The longest prefix every candidate shares: what a Tab can type when
/// there are several.
pub fn common_prefix<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let mut it = items.into_iter();
    let Some(first) = it.next() else { return String::new() };
    let mut end = first.len();
    for s in it {
        end = first
            .char_indices()
            .zip(s.chars())
            .take_while(|((_, a), b)| a == b)
            .map(|((i, a), _)| i + a.len_utf8())
            .last()
            .unwrap_or(0)
            .min(end);
    }
    first[..end].to_string()
}

/// Short names and other spellings of commands, each with the command it
/// stands for. Window- and pane-scoped option commands are the server's
/// here, so tmux's window forms are the same command under another name.
pub const ALIASES: &[(&str, &str)] = &[
    ("new", "new-session"),
    ("attach", "attach-session"),
    ("a", "attach-session"),
    ("at", "attach-session"),
    ("detach", "detach-client"),
    ("showmsgs", "show-messages"),
    ("setenv", "set-environment"),
    ("showenv", "show-environment"),
    ("respawnp", "respawn-pane"),
    ("respawnw", "respawn-window"),
    ("ls", "list-sessions"),
    ("lsw", "list-windows"),
    ("lsp", "list-panes"),
    ("has", "has-session"),
    ("rename", "rename-session"),
    ("clone", "link-clone"),
    ("push", "link-push"),
    ("send-agents", "link-send-agents"),
    ("neww", "new-window"),
    ("killw", "kill-window"),
    ("renamew", "rename-window"),
    ("selectw", "select-window"),
    ("swapw", "swap-window"),
    ("movew", "move-window"),
    ("next", "next-window"),
    ("prev", "previous-window"),
    ("last", "last-window"),
    ("splitw", "split-window"),
    ("killp", "kill-pane"),
    ("selectp", "select-pane"),
    ("resizep", "resize-pane"),
    ("resizew", "resize-window"),
    ("swapp", "swap-pane"),
    ("breakp", "break-pane"),
    ("joinp", "join-pane"),
    ("move-pane", "join-pane"),
    ("movep", "join-pane"),
    ("findw", "find-window"),
    ("findt", "find-text"),
    ("selectl", "select-layout"),
    ("nextl", "next-layout"),
    ("prevl", "previous-layout"),
    ("rotatew", "rotate-window"),
    ("refresh", "refresh-client"),
    ("lscm", "list-commands"),
    ("lsc", "list-clients"),
    ("lastp", "last-pane"),
    ("send", "send-keys"),
    ("pasteb", "paste-buffer"),
    ("setb", "set-buffer"),
    ("loadb", "load-buffer"),
    ("saveb", "save-buffer"),
    ("showb", "show-buffer"),
    ("deleteb", "delete-buffer"),
    ("lsb", "list-buffers"),
    ("focusp", "focus-pane"),
    ("pipep", "pipe-pane"),
    ("wait", "wait-for"),
    ("menu", "display-menu"),
    ("popup", "display-popup"),
    ("display", "display-message"),
    ("displayp", "display-panes"),
    ("if", "if-shell"),
    ("confirm", "confirm-before"),
    ("bind", "bind-key"),
    ("unbind", "unbind-key"),
    ("set", "set-option"),
    ("set-window-option", "set-option"),
    ("setw", "set-option"),
    // tmux's prefix for set-window-option, which set-work-mode would
    // otherwise make ambiguous.
    ("set-w", "set-option"),
    ("dash", "dashboard"),
    ("show-option", "show-options"),
    ("show", "show-options"),
    ("show-window-options", "show-options"),
    ("show-window-option", "show-options"),
    ("showw", "show-options"),
    ("switchc", "switch-client"),
    ("lsk", "list-keys"),
    ("run", "run-shell"),
    ("save", "save-session"),
    ("restore", "restore-session"),
    ("saved", "list-saved"),
    ("forget", "delete-saved"),
    ("clearhist", "clear-history"),
    ("clearphist", "clear-prompt-history"),
    ("showphist", "show-prompt-history"),
    ("capturep", "capture-pane"),
    ("cwd", "set-cwd"),
    ("source", "source-file"),
    ("-V", "version"),
    ("--version", "version"),
];

/// The command a typed name stands for: an alias, a full name, or an
/// unambiguous prefix of one (which may itself be an alias's spelling, as
/// `set-w` is of `set-window-option`).
pub fn canonical_name(name: &str) -> Result<&'static str, String> {
    let alias = |n: &str| ALIASES.iter().find(|(a, _)| *a == n).map(|(_, c)| *c);
    if let Some(c) = alias(name) {
        return Ok(c);
    }
    if let Some(c) = COMMANDS.iter().find(|c| **c == name) {
        return Ok(alias(c).unwrap_or(c));
    }
    let c = resolve_prefix(name)?;
    Ok(alias(c).unwrap_or(c))
}

/// tmux lets any unambiguous prefix stand for a command name, so `att` is
/// `attach-session` and `splitw` is `split-window`. Several matches is an
/// error rather than a guess.
fn resolve_prefix(name: &str) -> Result<&'static str, String> {
    let hits: Vec<&&str> = COMMANDS.iter().filter(|c| c.starts_with(name)).collect();
    match hits.len() {
        1 => Ok(hits[0]),
        0 => Err(format!("unknown command: {name}")),
        _ => {
            let mut names: Vec<&str> = hits.into_iter().copied().collect();
            names.sort_unstable();
            Err(format!("ambiguous command: {name} (could be {})", names.join(", ")))
        }
    }
}

/// Parse an argv (first word is the command name) into a `Cmd`.
pub fn parse(words: &[String]) -> Result<Cmd, String> {
    let name = words.first().ok_or_else(|| "empty command".to_string())?.as_str();
    let mut a = Args { words, pos: 1 };
    let canonical = canonical_name(name)?;
    let n = canonical;
    let cmd = match n {
        "new-session" => {
            let (mut name, mut window_name, mut cwd, mut detached, mut attach_existing) =
                (None, None, None, false, false);
            let mut size = (None, None);
            let mut env = Vec::new();
            // Small enough to be a mistake rather than a wish.
            let dim = |flag: &str, v: &str, min: u16| -> Result<u16, String> {
                match v.parse::<u16>() {
                    Ok(n) if n >= min => Ok(n),
                    _ => Err(format!("new-session: {flag} wants a number of at least {min}, not '{v}'")),
                }
            };
            while a.is_flag() {
                match a.next().unwrap() {
                    "-s" => name = Some(a.value("-s")?.to_string()),
                    "-n" => window_name = Some(a.value("-n")?.to_string()),
                    "-c" => cwd = Some(a.value("-c")?.to_string()),
                    "-d" => detached = true,
                    "-A" => attach_existing = true,
                    "-Ad" | "-dA" => {
                        attach_existing = true;
                        detached = true;
                    }
                    "-x" => size.0 = Some(dim("-x", a.value("-x")?, 10)?),
                    "-y" => size.1 = Some(dim("-y", a.value("-y")?, 3)?),
                    "-e" => env.push(env_arg(n, a.value("-e")?)?),
                    f => return Err(bad_flag(n, f)),
                }
            }
            Cmd::NewSession { name, window_name, cwd, detached, argv: a.rest(), attach_existing, size, env }
        }
        "attach-session" => {
            let (mut target, mut detach_others) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-d" => detach_others = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::AttachSession { target, detach_others }
        }
        "detach-client" => {
            let (mut all, mut target) = (false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-a" => all = true,
                    "-s" => {
                        all = true;
                        target = Some(Target::parse(a.value("-s")?));
                    }
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-P" | "-E" => {} // tmux: what to do with the pane afterwards
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::DetachClient { all, target }
        }
        "show-messages" | "showmsgs" => {
            while a.is_flag() {
                a.next();
            }
            a.none_left(n)?;
            Cmd::ShowMessages
        }
        "show-prompt-history" | "clear-prompt-history" => {
            let mut kind = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-T" => {
                        let t = a.value("-T")?;
                        let k = PROMPT_TYPES.iter().find(|k| **k == t).ok_or_else(|| format!("invalid type: {t}"))?;
                        kind = Some(*k);
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::PromptHistory { clear: n == "clear-prompt-history", kind }
        }
        "set-environment" => {
            let (mut remove, mut global, mut target) = (false, false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-r" | "-u" => remove = true,
                    "-g" => global = true,
                    "-h" => {}
                    // A pane: keepane has no session environment.
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            if global && target.is_some() {
                return Err("set-environment: -g (every pane) or -t (one pane), not both".into());
            }
            let name = a.next().ok_or("set-environment: name required")?.to_string();
            // What no environment can hold as a name.
            if name.is_empty() || name.contains(['=', '\0']) {
                return Err(format!("set-environment: bad name: {name:?}"));
            }
            let rest = a.rest();
            let value = if rest.is_empty() { None } else { Some(rest.join(" ")) };
            Cmd::SetEnvironment { name, value, remove, target }
        }
        "show-environment" => {
            let mut target = None;
            while a.is_flag() {
                if a.next() == Some("-t") {
                    target = Some(Target::parse(a.value("-t")?));
                }
            }
            let name = a.next().map(str::to_string);
            a.none_left(n)?;
            Cmd::ShowEnvironment { name, target }
        }
        "respawn-pane" | "respawn-window" => {
            let (mut kill, mut target, mut env) = (false, None, Vec::new());
            while a.is_flag() {
                match a.next().unwrap() {
                    "-k" => kill = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-e" => env.push(env_arg(n, a.value("-e")?)?),
                    "-c" => {
                        a.value("-c")?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            Cmd::RespawnPane { target, kill, argv: a.rest(), window: n == "respawn-window", env }
        }
        "list-sessions" => {
            a.none_left(n)?;
            Cmd::ListSessions
        }
        "list-marks" => {
            let (mut target, mut json) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ListMarks { target, json }
        }
        "link-mirror" => {
            let (mut addr, mut stop) = (None, false);
            while let Some(w) = a.next() {
                match w {
                    "--stop" | "-k" => stop = true,
                    f if f.starts_with('-') => return Err(bad_flag(n, f)),
                    w if addr.is_none() => addr = Some(w.to_string()),
                    w => return Err(format!("{n}: unexpected argument '{w}'")),
                }
            }
            let Some(addr) = addr else { return Err(format!("usage: {n} <host:port> [--stop]")) };
            Cmd::LinkMirror { addr, stop }
        }
        "show-mirror" => {
            let (mut addr, mut pane, mut json) = (None, None, false);
            while let Some(w) = a.next() {
                match w {
                    "-J" => json = true,
                    "-t" => {
                        let v = a.value("-t")?;
                        pane = Some(
                            v.trim_start_matches('%')
                                .parse()
                                .map_err(|_| format!("{n}: -t takes a pane of the copy: %N"))?,
                        );
                    }
                    f if f.starts_with('-') => return Err(bad_flag(n, f)),
                    w if addr.is_none() => addr = Some(w.to_string()),
                    w => return Err(format!("{n}: unexpected argument '{w}'")),
                }
            }
            if pane.is_some() && addr.is_none() {
                return Err(format!("{n}: -t needs the machine"));
            }
            Cmd::ShowMirror { addr, pane, json }
        }
        "show-changes" => {
            let (mut since, mut target, mut json, mut snapshot) = (None, None, false, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    "-S" => snapshot = true,
                    "-s" => {
                        let v = a.value("-s")?;
                        since = Some(v.parse().map_err(|_| format!("show-changes: bad number '{v}'"))?);
                    }
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            if snapshot && (since.is_some() || target.is_some()) {
                return Err("show-changes: -S is every pane's screen now: no -s or -t with it".into());
            }
            Cmd::ShowChanges { since, target, json, snapshot }
        }
        "status-line" => {
            let (mut target, mut json) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::StatusLine { target, json }
        }
        "trace-pane" => {
            let (mut target, mut json) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::TracePane { target, json }
        }
        "list-dir" | "preview-file" | "git-view" => {
            let (mut target, mut hidden, mut width, mut icons) = (None, false, 80u16, "emoji".to_string());
            while a.is_flag() {
                match a.next().unwrap() {
                    "-a" if n != "git-view" => hidden = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-w" if n != "list-dir" => {
                        let v = a.value("-w")?;
                        width = v
                            .parse()
                            .ok()
                            .filter(|w| *w > 0)
                            .ok_or_else(|| format!("{n}: -w takes columns, not '{v}'"))?;
                    }
                    "-i" if n != "list-dir" => icons = a.value("-i")?.to_string(),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let place = a.next().ok_or_else(|| format!("{n}: a path is required"))?.to_string();
            match n {
                "list-dir" => {
                    a.none_left(n)?;
                    Cmd::ListDir { target, hidden, dir: place }
                }
                "preview-file" => {
                    a.none_left(n)?;
                    Cmd::PreviewFile { target, hidden, width, icons, path: place }
                }
                _ => {
                    let command = a.next().unwrap_or_default().to_string();
                    a.none_left(n)?;
                    Cmd::GitView { target, width, icons, dir: place, command }
                }
            }
        }
        "list-agents" => {
            let mut json = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ListAgents { json }
        }
        "ssh-hosts" => {
            let mut json = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::SshHosts { json }
        }
        "copy-output" => {
            let (mut target, mut print) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-p" => print = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::CopyOutput { target, print }
        }
        "hints" => {
            a.none_left(n)?;
            Cmd::Hints
        }
        "shell-history" => {
            let (mut target, mut commands, mut messages, mut last) = (None, false, false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-c" => commands = true,
                    "-m" => messages = true,
                    "-n" => {
                        let v = a.value("-n")?;
                        last = Some(v.parse().map_err(|_| format!("{n}: -n takes a count, not '{v}'"))?);
                    }
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            if commands && messages {
                return Err(format!("{n}: -c (only the commands) or -m (only the messages), not both"));
            }
            Cmd::ShellHistory { target, commands, messages, last }
        }
        "list-done" => {
            let (mut after, mut json) = (0, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-a" => {
                        let v = a.value("-a")?;
                        after = v.parse().map_err(|_| format!("list-done: -a takes a number, not '{v}'"))?;
                    }
                    "-J" => json = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ListDone { after, json }
        }
        "send-message" => {
            let (mut target, mut reply, mut wait, mut re, mut task, mut due) = (None, false, None, None, None, None);
            let id = |flag: &str, v: &str| -> Result<u64, String> {
                v.trim_start_matches('#')
                    .parse::<u64>()
                    .ok()
                    .filter(|i| *i > 0)
                    .ok_or_else(|| format!("{n}: {flag} takes a message number, not '{v}'"))
            };
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" | "--to" => target = Some(Target::parse(a.value("--to")?)),
                    "-r" => reply = true,
                    "--re" => re = Some(id("--re", a.value("--re")?)?),
                    "--task" => task = Some(id("--task", a.value("--task")?)?),
                    "-w" => wait = Some(seconds(n, a.value("-w")?)?),
                    f @ ("--in" | "--at") => {
                        if due.is_some() {
                            return Err(format!("{n}: --in or --at, once"));
                        }
                        let v = a.value(f)?;
                        due = Some(if f == "--in" {
                            Due::In(due_in(v).ok_or_else(|| {
                                format!("{n}: --in takes how long (90s, 30m, 2h, 1d; 30 days at most), not '{v}'")
                            })?)
                        } else {
                            if due_at(v).is_none() {
                                return Err(format!(
                                    "{n}: --at takes a time (14:30) or a day and time (2026-11-23 09:00), not '{v}'"
                                ));
                            }
                            Due::At(v.to_string())
                        });
                    }
                    f @ ("--from" | "--name" | "--mode" | "--id" | "--hop" | "--via") => {
                        return Err(format!(
                            "{n}: {f} is keepane's to fill in (who sends, its number, its hop and how it goes are never the sender's word)"
                        ));
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            if reply && (target.is_some() || re.is_some()) {
                return Err(format!("{n}: -r answers the message being worked on; it takes no --to or --re"));
            }
            if due.is_some() && wait.is_some() {
                return Err(format!("{n}: a scheduled message is not waited for (trace-message -w, once it is sent)"));
            }
            let text = a.rest().join(" ");
            if text.is_empty() {
                return Err(format!("{n}: text required"));
            }
            Cmd::SendMessage { target, reply, re, task, wait, text, due }
        }
        "read-message" => {
            let (mut target, mut wait) = (None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-w" => wait = Some(seconds(n, a.value("-w")?)?),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ReadMessage { target, wait }
        }
        "list-messages" => {
            let (mut target, mut all, mut json) = (None, false, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-a" => all = true,
                    "-J" => json = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ListMessages { target, all, json }
        }
        "trace-message" => {
            let (mut id, mut wait, mut json, mut target) = (None, None, false, None);
            while a.peek().is_some() {
                if a.is_flag() {
                    match a.next().unwrap() {
                        "-w" => wait = Some(seconds(n, a.value("-w")?)?),
                        "-t" => target = Some(Target::parse(a.value("-t")?)),
                        "-J" => json = true,
                        f => return Err(bad_flag(n, f)),
                    }
                } else if id.is_none() {
                    id = Some(message_id(n, a.next().unwrap())?);
                } else {
                    a.none_left(n)?;
                }
            }
            Cmd::TraceMessage { id: id.ok_or_else(|| format!("{n}: message id required"))?, wait, json, target }
        }
        "drop-message" => {
            let (mut undo, mut target) = (false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-u" => undo = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let id = a.next().map(|w| message_id(n, w)).transpose()?;
            a.none_left(n)?;
            if undo == id.is_some() {
                return Err(format!("{n}: a message id, or -u to bring back the one deleted last"));
            }
            Cmd::DropMessage { id, undo, target }
        }
        "move-message" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let id = message_id(n, a.next().ok_or_else(|| format!("{n}: message id required"))?)?;
            let to = match a.next() {
                Some("up") => MoveTo::Up,
                Some("down") => MoveTo::Down,
                Some("top") => MoveTo::Top,
                other => return Err(format!("{n}: where to: up, down or top (not {})", other.unwrap_or("nothing"))),
            };
            a.none_left(n)?;
            Cmd::MoveMessage { id, to, target }
        }
        "pane-ready" => {
            let (mut quiet, mut target, mut said) = (false, None, HookSaid::default());
            while a.is_flag() {
                match a.next().unwrap() {
                    "-q" => quiet = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "--session" => said.session = Some(a.value("--session")?.to_string()),
                    "--transcript" => said.transcript = Some(a.value("--transcript")?.to_string()),
                    "--model" => said.model = Some(a.value("--model")?.to_string()),
                    "--status" => said.status = Some(a.value("--status")?.to_string()),
                    // Which definition reads the hook's input: the client's
                    // business (setup::pane_ready_args), nothing for here.
                    "--agent" => drop(a.value("--agent")?),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            if target.is_some() && said != HookSaid::default() {
                return Err(format!(
                    "{n}: --session, --transcript, --model and --status are the pane's own agent's (no -t)"
                ));
            }
            Cmd::PaneReady { quiet, target, said }
        }
        "pane-busy" => {
            let mut quiet = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-q" => quiet = true,
                    "--agent" => drop(a.value("--agent")?),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::PaneBusy { quiet }
        }
        "agent-defs" => {
            let mut reload = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-r" => reload = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::AgentDefs { reload }
        }
        "pane-wait" => {
            let (mut quiet, mut target) = (false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-q" => quiet = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "--agent" => drop(a.value("--agent")?),
                    f => return Err(bad_flag(n, f)),
                }
            }
            Cmd::PaneWait { quiet, target, text: a.rest().join(" ") }
        }
        "pane-status" => {
            a.none_flags(n)?;
            Cmd::PaneStatus { text: a.rest().join(" ") }
        }
        "set-work-mode" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let mode = a.next().ok_or_else(|| format!("{n}: normal, shell or ai"))?.to_string();
            if !matches!(mode.as_str(), "normal" | "shell" | "ai") {
                return Err(format!("{n}: bad mode '{mode}' (normal, shell or ai)"));
            }
            a.none_left(n)?;
            Cmd::SetWorkMode { target, mode }
        }
        "rename-pane" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let name = a.next().ok_or_else(|| format!("{n}: name required (\"\" clears it)"))?.to_string();
            a.none_left(n)?;
            Cmd::RenamePane { target, name }
        }
        "whoami" => {
            a.none_left(n)?;
            Cmd::Whoami
        }
        "create-pane" => {
            let (mut kind, mut target, mut session_name, mut horizontal) = ("split".to_string(), None, None, false);
            let (mut cwd, mut name, mut mode, mut message) = (None, None, None, None);
            let mut env = Vec::new();
            while a.is_flag() {
                match a.next().unwrap() {
                    "-e" => env.push(env_arg(n, a.value("-e")?)?),
                    "-k" => kind = a.value("-k")?.to_string(),
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-s" => session_name = Some(a.value("-s")?.to_string()),
                    "-h" => horizontal = true,
                    "-c" => cwd = Some(a.value("-c")?.to_string()),
                    "-n" => name = Some(a.value("-n")?.to_string()),
                    "-m" => mode = Some(a.value("-m")?.to_string()),
                    "-M" => message = Some(a.value("-M")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            if !matches!(kind.as_str(), "session" | "window" | "split") {
                return Err(format!("{n}: bad kind '{kind}' (session, window or split)"));
            }
            if let Some(m) = &mode
                && !matches!(m.as_str(), "normal" | "shell" | "ai")
            {
                return Err(format!("{n}: bad mode '{m}' (normal, shell or ai)"));
            }
            let argv = a.rest();
            Cmd::CreatePane(Box::new(CreatePane {
                kind,
                target,
                session_name,
                horizontal,
                cwd,
                name,
                mode,
                message,
                env,
                argv,
            }))
        }
        "dashboard" => {
            a.none_left(n)?;
            Cmd::Dashboard
        }
        "list-tasks" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ListTasks { target }
        }
        "show-task" => {
            let (mut id, mut json, mut target) = (None, false, None);
            while a.peek().is_some() {
                if a.is_flag() {
                    match a.next().unwrap() {
                        "-J" => json = true,
                        "-t" => target = Some(Target::parse(a.value("-t")?)),
                        f => return Err(bad_flag(n, f)),
                    }
                } else if id.is_none() {
                    id = Some(message_id(n, a.next().unwrap())?);
                } else {
                    a.none_left(n)?;
                }
            }
            Cmd::ShowTask { id: id.ok_or_else(|| format!("{n}: task id required"))?, json, target }
        }
        "list-events" => {
            let (mut target, mut since, mut last) = (None, None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-S" => since = Some(duration(n, a.value("-S")?)?),
                    "-n" => {
                        let v = a.value("-n")?;
                        last = Some(v.parse().map_err(|_| format!("{n}: bad number of lines '{v}'"))?);
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ListEvents { target, since, last }
        }
        "list-windows" | "list-panes" | "kill-session" | "kill-window" | "kill-pane" => {
            let (mut target, mut all_but) = (None, false);
            let (mut all, mut session, mut format) = (false, false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-a" if n.starts_with("kill-") => all_but = true,
                    "-a" => all = true,     // list-panes: every pane on the server
                    "-s" => session = true, // list-panes: every pane in the session
                    "-F" if n == "list-panes" => format = Some(a.value("-F")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            match n {
                "list-windows" => Cmd::ListWindows { target },
                "list-panes" => Cmd::ListPanes { target, all, session, format },
                "kill-session" => Cmd::KillSession { target, all_but },
                "kill-window" => Cmd::KillWindow { target, all_but },
                _ => Cmd::KillPane { target, all_but },
            }
        }
        "kill-server" => {
            // `-r` (keepane's own, used by `restart-server`): attached clients
            // are told the server is coming back, and attach again.
            let mut restarting = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-r" => restarting = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::KillServer { restarting }
        }
        "has-session" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::HasSession { target: target.ok_or("has-session: -t required")? }
        }
        "rename-session" | "rename-window" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let name = a.next().ok_or_else(|| format!("{n}: name required"))?.to_string();
            a.none_left(n)?;
            if n == "rename-session" { Cmd::RenameSession { target, name } } else { Cmd::RenameWindow { target, name } }
        }
        "new-window" => {
            let (mut name, mut cwd, mut target, mut detached) = (None, None, None, false);
            let mut env = Vec::new();
            while a.is_flag() {
                match a.next().unwrap() {
                    "-n" => name = Some(a.value("-n")?.to_string()),
                    "-c" => cwd = Some(a.value("-c")?.to_string()),
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-d" => detached = true,
                    "-e" => env.push(env_arg(n, a.value("-e")?)?),
                    "-a" => {} // windows are always appended at the end
                    f => return Err(bad_flag(n, f)),
                }
            }
            Cmd::NewWindow { name, cwd, target, argv: a.rest(), detached, env }
        }
        "select-window" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            if target.is_none()
                && let Some(w) = a.next()
            {
                target = Some(Target::parse(&format!(":{w}")));
            }
            a.none_left(n)?;
            Cmd::SelectWindow { target: target.ok_or("select-window: -t required")? }
        }
        "swap-window" | "move-window" => {
            let (mut src, mut dst) = (None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-s" => src = Some(Target::parse(a.value("-s")?)),
                    "-t" => dst = Some(Target::parse(a.value("-t")?)),
                    "-d" | "-k" | "-a" | "-b" | "-r" => {} // tmux flags without a keepane meaning
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::SwapWindow { src, dst, move_it: n == "move-window" }
        }
        "next-window" | "previous-window" | "last-window" => {
            let (mut target, mut alert) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-a" if n != "last-window" => alert = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            match n {
                "next-window" => Cmd::NextWindow { target, alert },
                "previous-window" => Cmd::PreviousWindow { target, alert },
                _ => Cmd::LastWindow { target },
            }
        }
        "split-window" => {
            let (mut horizontal, mut cwd, mut target) = (false, None, None);
            let (mut detached, mut before, mut full) = (false, false, false);
            let mut count: u16 = 1;
            let mut env = Vec::new();
            while a.is_flag() {
                let flag = a.next().unwrap();
                // Allow tmux-style combined single-letter flags: -hd, -bf, ...
                if flag.len() > 2 && flag[1..].chars().all(|c| "hvdbf".contains(c)) {
                    for c in flag[1..].chars() {
                        match c {
                            'h' => horizontal = true,
                            'v' => horizontal = false,
                            'd' => detached = true,
                            'b' => before = true,
                            _ => full = true,
                        }
                    }
                    continue;
                }
                match flag {
                    "-h" => horizontal = true,
                    "-v" => horizontal = false,
                    "-c" => cwd = Some(a.value("-c")?.to_string()),
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-d" => detached = true,
                    "-b" => before = true,
                    "-f" => full = true,
                    "-e" => env.push(env_arg(n, a.value("-e")?)?),
                    "-N" => {
                        let v = a.value("-N")?;
                        count =
                            v.parse().ok().filter(|n| (1..=64).contains(n)).ok_or_else(|| {
                                format!("split-window: -N takes a number of panes, 1 to 64 (not '{v}')")
                            })?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            Cmd::SplitWindow { horizontal, cwd, target, argv: a.rest(), detached, before, full, count, env }
        }
        "select-pane" => {
            let mut sel = None;
            // -T/-m/-M are a different command underneath: they name or mark
            // a pane rather than moving to one.
            let (mut title, mut mark, mut unmark, mut mark_target) = (None, false, false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-T" => title = Some(a.value("-T")?.to_string()),
                    "-m" => mark = true,
                    "-M" => unmark = true,
                    "-L" => sel = Some(PaneSel::Dir(Dir::Left)),
                    "-R" => sel = Some(PaneSel::Dir(Dir::Right)),
                    "-U" => sel = Some(PaneSel::Dir(Dir::Up)),
                    "-D" => sel = Some(PaneSel::Dir(Dir::Down)),
                    "-l" => sel = Some(PaneSel::Last),
                    "-t" => {
                        // With -m/-M/-T the value is a pane target; on its own
                        // it selects a pane (a direction word or an index).
                        let v = a.value("-t")?;
                        mark_target = Some(Target::parse(v));
                        sel = match v {
                            "next" | ":.+" | "+" => Some(PaneSel::Next),
                            "prev" | "previous" | ":.-" | "-" => Some(PaneSel::Prev),
                            "last" | ":.!" | "!" => Some(PaneSel::Last),
                            // A full name reaches into any window; a bare
                            // number is a pane of the current one.
                            other if other.contains(':') || other.contains('.') => {
                                Some(PaneSel::Target(Target::parse(other)))
                            }
                            other => other.trim_start_matches('%').parse().ok().map(PaneSel::Index),
                        };
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            if title.is_some() || mark || unmark {
                return Ok(Cmd::PaneTitle { target: mark_target, title, mark, unmark });
            }
            match sel {
                Some(sel) => Cmd::SelectPane { sel },
                None if mark_target.is_some() => {
                    return Err("select-pane: bad target (use a pane index, next, prev or last)".into());
                }
                None => return Err("select-pane: direction or -t required".into()),
            }
        }
        "resize-pane" => {
            let (mut dir, mut amount, mut zoom, mut target) = (None, 1u16, false, None);
            let (mut width, mut height) = (None, None);
            while a.is_flag() {
                let f = a.next().unwrap();
                match f {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-x" => width = Some(a.value("-x")?.to_string()),
                    "-y" => height = Some(a.value("-y")?.to_string()),
                    "-M" => {} // tmux: resize with the mouse
                    "-L" | "-R" | "-U" | "-D" => {
                        dir = Some(match f {
                            "-L" => Dir::Left,
                            "-R" => Dir::Right,
                            "-U" => Dir::Up,
                            _ => Dir::Down,
                        });
                        if let Some(v) = a.peek()
                            && let Ok(v) = v.parse::<u16>()
                        {
                            amount = v;
                            a.next();
                        }
                    }
                    "-Z" => zoom = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            if let Some(v) = a.peek()
                && let Ok(v) = v.parse::<u16>()
            {
                amount = v;
                a.next();
            }
            a.none_left(n)?;
            if dir.is_none() && !zoom && width.is_none() && height.is_none() {
                return Err("resize-pane: direction, -x/-y or -Z required".into());
            }
            Cmd::ResizePane { dir, amount, zoom, target, width, height }
        }
        "resize-window" => {
            let (mut target, mut width, mut height, mut adjust) = (None, None, None, None);
            let (mut largest, mut smallest) = (false, false);
            let size = |flag: &str, v: &str| -> Result<u16, String> {
                v.parse::<u16>().ok().filter(|n| *n > 0).ok_or_else(|| format!("resize-window: bad {flag} '{v}'"))
            };
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-x" => width = Some(size("-x", a.value("-x")?)?),
                    "-y" => height = Some(size("-y", a.value("-y")?)?),
                    f @ ("-U" | "-D" | "-L" | "-R") => {
                        let dir = match f {
                            "-U" => Dir::Up,
                            "-D" => Dir::Down,
                            "-L" => Dir::Left,
                            _ => Dir::Right,
                        };
                        let n = if a.is_flag() {
                            1
                        } else {
                            match a.next() {
                                None => 1,
                                Some(v) => size(f, v)?,
                            }
                        };
                        adjust = Some((dir, n));
                    }
                    "-A" => largest = true,
                    "-a" => smallest = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ResizeWindow { target, width, height, adjust, largest, smallest }
        }
        "swap-pane" => {
            let (mut up, mut target, mut source) = (false, None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-U" => up = true,
                    "-D" => up = false,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-s" => source = Some(Target::parse(a.value("-s")?)),
                    "-d" | "-Z" => {} // the active pane stays put either way; zoom is not touched
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::SwapPane { up, target, source }
        }
        "next-layout" | "previous-layout" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::SelectLayout {
                name: None,
                next: n == "next-layout",
                prev: n == "previous-layout",
                spread: false,
                target,
            }
        }
        "rotate-window" => {
            let (mut down, mut target) = (false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-D" => down = true,
                    "-U" => down = false,
                    "-Z" => {}
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::RotateWindow { down, target }
        }
        "refresh-client" => {
            let mut pan = None;
            while a.is_flag() {
                let f = a.next().unwrap();
                match f {
                    // Pan the view by the amount that follows (1 without one).
                    "-U" | "-D" | "-L" | "-R" => {
                        let dir = match f {
                            "-U" => Dir::Up,
                            "-D" => Dir::Down,
                            "-L" => Dir::Left,
                            _ => Dir::Right,
                        };
                        let n = if a.is_flag() {
                            1
                        } else {
                            match a.next() {
                                None => 1,
                                Some(v) => v.parse::<u16>().map_err(|_| format!("refresh-client: bad amount '{v}'"))?,
                            }
                        };
                        pan = Some((dir, n.max(1)));
                    }
                    // tmux's other flags (client size, flags, targets) mean
                    // nothing here: every client draws itself.
                    "-C" | "-t" | "-A" | "-B" | "-f" | "-l" => {
                        a.value(f)?;
                    }
                    "-c" | "-S" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::RefreshClient { pan }
        }
        "send-prefix" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-2" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::SendPrefix { target }
        }
        "passthrough" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let on = match a.next() {
                None => None,
                Some("on") => Some(true),
                Some("off") => Some(false),
                Some(v) => return Err(format!("{n}: '{v}' is not on or off")),
            };
            a.none_left(n)?;
            Cmd::Passthrough { target, on }
        }
        "list-commands" => {
            while a.is_flag() {
                a.next();
            }
            a.none_left(n)?;
            Cmd::ListCommands
        }
        "list-clients" => {
            while a.is_flag() {
                let f = a.next().unwrap();
                if matches!(f, "-t" | "-F") {
                    a.value(f)?;
                }
            }
            a.none_left(n)?;
            Cmd::ListClients
        }
        "last-pane" => {
            while a.is_flag() {
                let f = a.next().unwrap();
                if f == "-t" {
                    a.value(f)?;
                }
            }
            a.none_left(n)?;
            Cmd::SelectPane { sel: PaneSel::Last }
        }
        "select-layout" => {
            let (mut next, mut prev, mut spread, mut target) = (false, false, false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-n" => next = true,
                    "-p" => prev = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-E" => spread = true,
                    "-o" => {} // tmux: back to the previous layout
                    f => return Err(bad_flag(n, f)),
                }
            }
            let name = a.next().map(str::to_string);
            a.none_left(n)?;
            if name.is_none() && !next && !prev && !spread {
                return Err("select-layout: layout name, -n, -p or -E required".into());
            }
            Cmd::SelectLayout { name, next, prev, spread, target }
        }
        "join-pane" => {
            let (mut src, mut dst, mut horizontal, mut before) = (None, None, false, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-h" => horizontal = true,
                    "-v" => horizontal = false,
                    "-b" => before = true,
                    "-s" => src = Some(Target::parse(a.value("-s")?)),
                    "-t" => dst = Some(Target::parse(a.value("-t")?)),
                    "-d" | "-f" => {}
                    "-l" | "-p" => {
                        a.value("-l")?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::JoinPane { src, dst, horizontal, before }
        }
        "find-window" => {
            while a.is_flag() {
                let f = a.next().unwrap();
                if f == "-t" {
                    a.value(f)?;
                }
            }
            let pattern = a.rest().join(" ");
            if pattern.is_empty() {
                return Err("find-window: pattern required".into());
            }
            Cmd::FindWindow { pattern }
        }
        "break-pane" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" | "-s" => target = Some(Target::parse(a.value("-t")?)),
                    "-d" | "-P" => {} // tmux flags without a keepane meaning
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::BreakPane { target }
        }
        "send-keys" => {
            let (mut target, mut literal, mut copy_cmd) = (None, false, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-l" => literal = true,
                    "-X" => copy_cmd = true,
                    "-R" | "-M" | "-N" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            if copy_cmd {
                let mut rest = a.rest().into_iter();
                let name = rest.next().ok_or("send-keys -X: command name required")?;
                return Ok(Cmd::CopyCommand { target, name, arg: rest.next() });
            }
            Cmd::SendKeys { target, keys: a.rest(), literal }
        }
        "copy-mode" => {
            let (mut page_up, mut target) = (false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-u" => page_up = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-e" | "-M" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::CopyMode { page_up, target }
        }
        "paste-buffer" => {
            let (mut name, mut target, mut bracketed) = (None, None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-b" => name = Some(a.value("-b")?.to_string()),
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-p" => bracketed = true,
                    "-d" | "-r" => {}
                    "-s" => {
                        a.value("-s")?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::PasteBuffer { name, target, bracketed }
        }
        "set-buffer" | "load-buffer" | "save-buffer" | "show-buffer" | "delete-buffer" => {
            let (mut name, mut append) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-b" => name = Some(a.value("-b")?.to_string()),
                    "-a" => append = true,
                    "-w" | "-n" => {} // tmux: also set the clipboard / new name
                    f => return Err(bad_flag(n, f)),
                }
            }
            match n {
                "set-buffer" => {
                    let data = a.rest().join(" ");
                    Cmd::SetBuffer { name, data, append }
                }
                "load-buffer" => {
                    let path = a.next().ok_or("load-buffer: path required")?.to_string();
                    a.none_left(n)?;
                    Cmd::LoadBuffer { name, path }
                }
                "save-buffer" => {
                    let path = a.next().ok_or("save-buffer: path required")?.to_string();
                    a.none_left(n)?;
                    Cmd::SaveBuffer { name, path, append }
                }
                "show-buffer" => {
                    a.none_left(n)?;
                    Cmd::ShowBuffer { name }
                }
                _ => {
                    a.none_left(n)?;
                    Cmd::DeleteBuffer { name }
                }
            }
        }
        "list-buffers" => {
            while a.is_flag() {
                let f = a.next().unwrap();
                if f == "-F" {
                    a.value(f)?;
                }
            }
            a.none_left(n)?;
            Cmd::ListBuffers
        }
        "choose-buffer" => {
            while a.is_flag() {
                a.next();
            }
            a.none_left(n)?;
            Cmd::ChooseBuffer
        }
        "choose-jobs" => {
            a.none_left(n)?;
            Cmd::ChooseJobs
        }
        "choose-marks" => {
            a.none_left(n)?;
            Cmd::ChooseMarks
        }
        "choose-ssh" => {
            a.none_left(n)?;
            Cmd::ChooseSsh
        }
        "choose-history" => {
            let mut search = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-s" => search = Some(a.value("-s")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            if search.as_deref().is_some_and(|s| s.trim().is_empty()) {
                return Err(format!("{n}: -s takes something to look for"));
            }
            Cmd::ChooseHistory { search }
        }
        "undo-kill" => {
            a.none_left(n)?;
            Cmd::UndoKill
        }
        "focus-pane" => {
            let id = a.next().ok_or("focus-pane: pane id required (%N, as list-panes shows it)")?;
            let pane: u32 = id
                .strip_prefix('%')
                .unwrap_or(id)
                .parse()
                .map_err(|_| format!("focus-pane: bad pane id '{id}' (%N, as list-panes shows it)"))?;
            a.none_left(n)?;
            Cmd::FocusPane { pane }
        }
        "choose-client" => {
            while a.is_flag() {
                let f = a.next().unwrap();
                if matches!(f, "-t" | "-F" | "-f" | "-O") {
                    a.value(f)?;
                }
            }
            a.none_left(n)?;
            Cmd::ChooseClient
        }
        "display-menu" => {
            let mut title = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-T" => title = Some(a.value("-T")?.to_string()),
                    // Placement and the client to show it on: keepane draws the
                    // menu over the window of the client that asked for it.
                    "-x" | "-y" | "-c" | "-t" => {
                        a.value("-x")?;
                    }
                    "-O" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            let words = a.rest();
            if words.is_empty() {
                return Err("display-menu: at least one item required".into());
            }
            let mut items = Vec::new();
            let mut i = 0;
            while i < words.len() {
                let name = words[i].clone();
                if name.is_empty() {
                    // A separator takes no key and no command.
                    items.push(MenuItem { name, key: None, cmd: None });
                    i += 1;
                    continue;
                }
                let key = words.get(i + 1).ok_or("display-menu: item needs a key and a command")?;
                let raw = words.get(i + 2).ok_or("display-menu: item needs a command")?;
                let key = if key.is_empty() { None } else { Some(key.clone()) };
                let cmd = if raw.is_empty() { None } else { Some(Box::new(parse(&tokenize(raw)?)?)) };
                items.push(MenuItem { name, key, cmd });
                i += 3;
            }
            Cmd::DisplayMenu { title, items }
        }
        "display-popup" => {
            let (mut close, mut close_on_exit) = (false, false);
            let (mut width, mut height, mut x, mut y, mut cwd) = (None, None, None, None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-C" => close = true,
                    "-E" | "-EE" => close_on_exit = true,
                    "-w" => width = Some(a.value("-w")?.to_string()),
                    "-h" => height = Some(a.value("-h")?.to_string()),
                    "-x" => x = Some(a.value("-x")?.to_string()),
                    "-y" => y = Some(a.value("-y")?.to_string()),
                    "-d" => cwd = Some(a.value("-d")?.to_string()),
                    // Whose client it is, its title and styles: the popup is
                    // the asking client's, drawn in the pane border style.
                    "-c" | "-t" | "-T" | "-s" | "-S" | "-b" | "-e" => {
                        a.value("-c")?;
                    }
                    "-B" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            let argv = a.rest();
            Cmd::DisplayPopup { close, close_on_exit, width, height, x, y, cwd, argv }
        }
        "pipe-pane" => {
            let (mut target, mut toggle, mut input, mut output) = (None, false, false, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-o" => toggle = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-O" => output = true,
                    "-I" => input = true,
                    "-IO" | "-OI" => (input, output) = (true, true),
                    f => return Err(bad_flag(n, f)),
                }
            }
            if !input {
                output = true; // tmux: -O when neither is given
            }
            let command = a.rest().join(" ");
            Cmd::PipePane {
                target,
                command: if command.is_empty() { None } else { Some(command) },
                toggle,
                input,
                output,
            }
        }
        "wait-for" => {
            let (mut lock, mut unlock, mut signal) = (false, false, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-L" => lock = true,
                    "-U" => unlock = true,
                    "-S" => signal = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            let channel = a.next().ok_or("wait-for: channel required")?.to_string();
            a.none_left(n)?;
            if [lock, unlock, signal].iter().filter(|x| **x).count() > 1 {
                return Err("wait-for: -L, -S and -U are exclusive".into());
            }
            Cmd::WaitFor { channel, lock, unlock, signal }
        }
        "wait-output" => {
            let (mut target, mut all, mut ignore_case, mut wait) = (None, false, false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-a" => all = true,
                    "-i" => ignore_case = true,
                    "-w" => wait = Some(duration(n, a.value("-w")?)?),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let texts = a.rest();
            if texts.is_empty() {
                return Err(format!("{n}: text required"));
            }
            if texts.iter().any(String::is_empty) {
                return Err(format!("{n}: an empty text matches everything"));
            }
            Cmd::WaitOutput { target, all, ignore_case, wait, texts }
        }
        "web-start" => {
            let mut o = crate::web::Options::default();
            while a.is_flag() {
                match a.next().unwrap() {
                    "-p" => {
                        let v = a.value("-p")?;
                        o.port = Some(v.parse().map_err(|_| format!("{n}: not a port: {v}"))?);
                    }
                    "-b" => {
                        let v = a.value("-b")?;
                        crate::web::add_binds(&mut o.bind, v).map_err(|e| format!("{n}: {e}"))?;
                    }
                    "-r" => o.read_only = true,
                    "-k" => o.keep_key = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::WebStart(o)
        }
        "share" => {
            let usage = "share PATH [--for TIME] [--once] | share [-l [-J]] | share stop ID|--all | share extend ID [--for TIME] | share again ID";
            let (mut words, mut for_secs, mut once, mut list, mut all, mut json) =
                (Vec::new(), None, false, false, false, false);
            while let Some(w) = a.next() {
                match w {
                    "-l" => list = true,
                    "-J" => json = true,
                    "--once" => once = true,
                    "--all" => all = true,
                    "--for" => {
                        let v = a.value("--for")?;
                        let d = crate::share::parse_for(v).map_err(|e| format!("{n}: {e}"))?;
                        for_secs = Some(d.map_or(0, |d| d.as_secs()));
                    }
                    f if f.starts_with('-') && f.len() > 1 => return Err(bad_flag(n, f)),
                    v => words.push(v.to_string()),
                }
            }
            let adding = once || for_secs.is_some();
            let number =
                |id: &str| id.parse::<u32>().map_err(|_| format!("{n}: '{id}' is not a share's number (share -l)"));
            if json && !(words.is_empty() && !adding && !all) {
                return Err(format!("{n}: -J goes with -l"));
            }
            match words.as_slice() {
                [] if !adding && !all => Cmd::Share(ShareWhat::List { json }),
                [extend, id] if extend == "extend" && !once && !all && !list => {
                    Cmd::Share(ShareWhat::Extend { id: number(id)?, for_secs })
                }
                [again, id] if again == "again" && !adding && !all && !list => {
                    Cmd::Share(ShareWhat::Again(number(id)?))
                }
                [stop] if stop == "stop" && all && !adding && !list => Cmd::Share(ShareWhat::Stop(None)),
                [stop, id] if stop == "stop" && !all && !adding && !list => {
                    let id = id.parse().map_err(|_| format!("{n} stop: '{id}' is not a share's number (share -l)"))?;
                    Cmd::Share(ShareWhat::Stop(Some(id)))
                }
                [stop] if stop == "stop" && !list => return Err(format!("{n} stop: a share's number, or --all")),
                [path] if !list && !all => Cmd::Share(ShareWhat::Add { path: path.clone(), for_secs, once }),
                _ => return Err(format!("usage: {usage}")),
            }
        }
        n if n.starts_with("chat-") => Cmd::Chat(parse_chat(n, &mut a)?),
        "web-share-open" | "web-share-sent" => {
            let (token, peer) = (a.next(), a.next());
            // The sent's note, or the open's mode.
            let note = a.next().unwrap_or("").to_string();
            a.none_left(n)?;
            let (Some(token), Some(peer)) = (token, peer) else {
                return Err(format!("{n}: a token and the address that asked"));
            };
            let (token, peer) = (token.to_string(), peer.to_string());
            if n == "web-share-open" {
                Cmd::ShareOpen { token, peer, mode: note }
            } else {
                Cmd::ShareSent { token, peer, note }
            }
        }
        "web-uploaded" => {
            let (pane, path, bytes, peer) = (a.next(), a.next(), a.next(), a.next());
            a.none_left(n)?;
            let (Some(pane), Some(path), Some(bytes), Some(peer)) = (pane, path, bytes, peer) else {
                return Err(format!("{n}: a pane, the file's path, its size and the address that sent it"));
            };
            let bytes = bytes.parse().map_err(|_| format!("{n}: '{bytes}' is not a size in bytes"))?;
            Cmd::WebUploaded { pane: pane.into(), path: path.into(), bytes, peer: peer.into() }
        }
        "board-pick" => {
            let page = match a.next() {
                None => None,
                Some(p) => Some(
                    p.parse::<u8>()
                        .ok()
                        .filter(|p| (1..=BOARD_PAGES_MOST).contains(p))
                        .ok_or_else(|| format!("{n}: '{p}' is not a page (1 to {BOARD_PAGES_MOST})"))?,
                ),
            };
            let row = a.next().map(String::from).unwrap_or_default();
            a.none_left(n)?;
            if row.len() > BOARD_ROW_MOST || row.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(format!("{n}: a row is one word of at most {BOARD_ROW_MOST} bytes"));
            }
            Cmd::BoardPick { place: page.map(|p| (p, row)) }
        }
        "show-settings" => {
            let mut json = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ShowSettings { json }
        }
        "save-settings" => {
            let mut keys = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-k" => keys = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            let names = a.rest();
            if names.is_empty() && !keys {
                return Err(format!("{n}: name the options to write (or -k for the keys)"));
            }
            let mut out = Vec::new();
            for o in names {
                let name = crate::config::resolve_name(&o)?;
                if !name.starts_with('@') && !crate::config::SHOWABLE.contains(&name.as_str()) {
                    return Err(format!("{n}: no option {o}"));
                }
                out.push(name);
            }
            Cmd::SettingsSave { names: out, keys }
        }
        "rebind-key" => {
            let mut swap = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-s" => swap = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            let from = a.next().ok_or_else(|| format!("{n}: the key to move, then where to"))?.to_string();
            let to = a.next().ok_or_else(|| format!("{n}: and where to move it"))?.to_string();
            a.none_left(n)?;
            for k in [&from, &to] {
                if crate::keys::Key::parse(k).is_none() {
                    return Err(format!("{n}: unknown key {k}"));
                }
            }
            Cmd::RebindKey { from, to, swap }
        }
        "list-themes" => {
            let mut json = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ListThemes { json }
        }
        "show-format" => {
            let (mut target, mut json) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            Cmd::ShowFormat { target, json, format: a.rest().join(" ") }
        }
        "pick-theme" => {
            a.none_left(n)?;
            Cmd::PickTheme
        }
        "show-bindings" => {
            let mut json = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-J" => json = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ShowBindings { json }
        }
        "reload-settings" | "settings" => {
            a.none_left(n)?;
            if n == "settings" { Cmd::Settings } else { Cmd::SettingsReload }
        }
        "web-status" | "web-stop" | "web-resume" => {
            a.none_left(n)?;
            match n {
                "web-status" => Cmd::WebStatus,
                "web-stop" => Cmd::WebStop,
                _ => Cmd::WebResume,
            }
        }
        "web-fit" => {
            let (mut target, mut cols, mut rows, mut undo) = (None, None, None, false);
            let size = |flag: &str, v: &str| -> Result<u16, String> {
                v.parse::<u16>().ok().filter(|n| *n > 0).ok_or_else(|| format!("{n}: {flag} takes a size, not '{v}'"))
            };
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-x" => cols = Some(size("-x", a.value("-x")?)?),
                    "-y" => rows = Some(size("-y", a.value("-y")?)?),
                    "-u" => undo = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            let size = match (cols, rows, undo) {
                (Some(c), Some(r), false) => Some((c, r)),
                (None, None, true) => None,
                _ => return Err(format!("{n}: -x cols -y rows, or -u")),
            };
            Cmd::WebFit { target, size }
        }
        "web-tails" => {
            let lines = a.next().and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=MAX_TAILS).contains(n));
            a.none_left(n)?;
            Cmd::WebTails { lines: lines.ok_or_else(|| format!("{n}: how many lines, 1 to {MAX_TAILS}"))? }
        }
        "link-id" | "link-list" | "link-rekey" => {
            let json = n == "link-list" && a.peek() == Some("-J");
            if json {
                a.next();
            }
            a.none_left(n)?;
            match n {
                "link-id" => Cmd::LinkId,
                "link-list" if json => Cmd::LinkMachines,
                "link-list" => Cmd::LinkList,
                _ => Cmd::LinkRekey,
            }
        }
        "feishu-status" => {
            a.none_left(n)?;
            Cmd::FeishuStatus
        }
        "feishu-allow" | "feishu-remove" => {
            let (mut user, mut shell, mut screen, mut remote) = (None, None, None, None);
            while let Some(w) = a.next() {
                match w {
                    "--remote" if n == "feishu-allow" => remote = Some(true),
                    "--no-remote" if n == "feishu-allow" => remote = Some(false),
                    "--shell" if n == "feishu-allow" => shell = Some(true),
                    "--no-shell" if n == "feishu-allow" => shell = Some(false),
                    "--screen" if n == "feishu-allow" => screen = Some(true),
                    "--no-screen" if n == "feishu-allow" => screen = Some(false),
                    f if f.starts_with('-') => return Err(bad_flag(n, f)),
                    v if user.is_none() => user = Some(v.to_string()),
                    v => return Err(format!("{n}: what is '{v}'?")),
                }
            }
            let Some(user) = user else {
                return Err(format!("{n}: the account's open_id (ou_…, what the bot answers a stranger)"));
            };
            if !crate::feishu::valid_open_id(&user) {
                return Err(format!("{n}: '{user}' is not an open_id (ou_…)"));
            }
            if n == "feishu-allow" {
                Cmd::FeishuAllow { user, shell, screen, remote }
            } else {
                Cmd::FeishuRemove { user }
            }
        }
        "link-add" => {
            let url =
                a.next().ok_or("link-add: the other machine's `keepane web` address (http://host:port/#k=...)")?;
            let url = url.to_string();
            a.none_left(n)?;
            Cmd::LinkAdd { url }
        }
        "link-panes" | "link-remove" | "link-info" | "link-connect" | "link-disconnect" => {
            let addr = a.next().ok_or_else(|| format!("{n}: host:port required"))?.to_string();
            a.none_left(n)?;
            if !crate::link::valid_hostport(&addr) {
                return Err(format!("{n}: '{addr}' is not host:port"));
            }
            match n {
                "link-panes" => Cmd::LinkPanes { addr },
                "link-info" => Cmd::LinkInfo { addr },
                "link-connect" => Cmd::LinkConnect { addr, off: false },
                "link-disconnect" => Cmd::LinkConnect { addr, off: true },
                _ => Cmd::LinkRemove { addr },
            }
        }
        "link-capture" => {
            let mut history = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-S" => {
                        let v = a.value("-S")?;
                        history = Some(
                            v.trim_start_matches('-')
                                .parse::<u32>()
                                .map_err(|_| format!("{n}: -S takes a number of lines, not '{v}'"))?,
                        );
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            let target = a.next().ok_or_else(|| format!("{n}: host:port/pane required"))?.to_string();
            a.none_left(n)?;
            if crate::link::split_remote(&target).is_none() {
                return Err(format!("{n}: '{target}' is not host:port/pane"));
            }
            Cmd::LinkCapture { target, history }
        }
        "link-start" => {
            let addr = a.next().ok_or_else(|| format!("{n}: host:port required"))?.to_string();
            if !crate::link::valid_hostport(&addr) {
                return Err(format!("{n}: '{addr}' is not host:port"));
            }
            let (mut session, mut name, mut mode, mut cwd) = (None, None, None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-s" => session = Some(a.value("-s")?.to_string()),
                    "-n" => name = Some(a.value("-n")?.to_string()),
                    "-m" => {
                        let m = a.value("-m")?;
                        if crate::server::actor::WorkMode::parse(m).is_none() {
                            return Err(format!("{n}: -m is normal, shell or ai, not '{m}'"));
                        }
                        mode = Some(m.to_string());
                    }
                    "-c" => cwd = Some(a.value("-c")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let argv: Vec<String> = a.rest();
            Cmd::LinkPane(Box::new(LinkPane { addr, session, name, mode, cwd, argv }))
        }
        "link-kill" => {
            let target = a.next().ok_or_else(|| format!("{n}: host:port/pane required"))?.to_string();
            a.none_left(n)?;
            if crate::link::split_remote(&target).is_none() {
                return Err(format!("{n}: '{target}' is not host:port/pane"));
            }
            Cmd::LinkKill { target }
        }
        "link-view" | "link-keys" | "link-attach" => {
            // The flags before or after the words (how they print is after).
            let (mut since, mut client, mut session, mut x, mut y) = (None, None, None, None, None);
            let mut words: Vec<String> = Vec::new();
            let number = |flag: &str, v: &str| -> Result<u32, String> {
                v.parse::<u32>().map_err(|_| format!("{n}: {flag} takes a number, not '{v}'"))
            };
            let side = |flag: &str, v: &str| -> Result<u16, String> {
                v.parse::<u16>().ok().filter(|s| *s > 0).ok_or_else(|| format!("{n}: {flag} takes a size, not '{v}'"))
            };
            while let Some(w) = a.next() {
                match w {
                    "-s" if n == "link-view" => since = Some(a.value("-s")?.to_string()),
                    "-c" if n != "link-attach" => client = Some(number("-c", a.value("-c")?)?),
                    "-t" if n == "link-attach" => session = Some(a.value("-t")?.to_string()),
                    "-x" if n != "link-keys" => x = Some(side("-x", a.value("-x")?)?),
                    "-y" if n != "link-keys" => y = Some(side("-y", a.value("-y")?)?),
                    // Key records are JSON, never a flag.
                    f if f.starts_with('-') => return Err(bad_flag(n, f)),
                    v => words.push(v.to_string()),
                }
            }
            let size = match (x, y) {
                (Some(x), Some(y)) => Some((x, y)),
                (None, None) => None,
                _ => return Err(format!("{n}: -x and -y go together")),
            };
            let want = if n == "link-keys" { 2 } else { 1 };
            if words.len() > want {
                return Err(format!("{n}: unexpected argument '{}'", words[want]));
            }
            let mut words = words.into_iter();
            let on_client = client.is_some() || n == "link-attach";
            let what = if on_client { "host:port" } else { "host:port/pane" };
            let target = words.next().ok_or_else(|| format!("{n}: {what} required"))?;
            let fits = if on_client {
                crate::link::valid_hostport(&target)
            } else {
                crate::link::split_remote(&target).is_some()
            };
            if !fits {
                return Err(format!("{n}: '{target}' is not {what}"));
            }
            match n {
                "link-view" => {
                    if size.is_some() && client.is_none() {
                        return Err(format!("{n}: -x and -y go with -c (a pane is seen at its own size)"));
                    }
                    Cmd::LinkView { target, since, client, size }
                }
                "link-keys" => {
                    let keys = words.next().ok_or_else(|| format!("{n}: the keys (JSON) required"))?;
                    if serde_json::from_str::<Vec<crate::keys::KeyRecord>>(&keys).is_err() {
                        return Err(format!("{n}: the keys are a JSON list of key records"));
                    }
                    Cmd::LinkKeys { target, keys, client }
                }
                _ => {
                    let size = size.ok_or_else(|| format!("{n}: -x and -y required (the terminal's size)"))?;
                    Cmd::LinkAttach { addr: target, session, size }
                }
            }
        }
        "link-clone" | "link-push" => {
            let (mut words, mut tell, mut list) = (Vec::new(), None, false);
            while let Some(w) = a.next() {
                match w {
                    "--tell" => tell = Some(a.value("--tell")?.to_string()),
                    "-l" if n == "link-push" => list = true,
                    f if f.starts_with('-') && words.is_empty() => return Err(bad_flag(n, f)),
                    v => words.push(v.to_string()),
                }
            }
            if words.len() > 2 {
                return Err(format!("{n}: host:port and a path there, at most"));
            }
            let mut words = words.into_iter();
            let (addr, path) = (words.next(), words.next());
            if let Some(addr) = &addr
                && !crate::link::valid_hostport(addr)
            {
                return Err(format!("{n}: '{addr}' is not host:port (the other machine's keepane web address)"));
            }
            if list && (addr.is_some() || tell.is_some()) {
                return Err(format!("{n}: -l takes nothing else"));
            }
            if n == "link-clone" {
                let addr =
                    addr.ok_or_else(|| format!("{n}: host:port required (the other machine's keepane web address)"))?;
                Cmd::LinkClone { addr, path, tell }
            } else {
                Cmd::LinkPush { addr, path, tell, list }
            }
        }
        "link-allow" => {
            let (mut addr, mut full, mut lan) = (None, None, false);
            while let Some(w) = a.next() {
                match w {
                    "--full" => full = Some(true),
                    "--none" => full = Some(false),
                    "--lan" => lan = true,
                    f if link_old_flag(f) => return Err(link_old_said(n)),
                    f if f.starts_with('-') => return Err(bad_flag(n, f)),
                    v if addr.is_none() => addr = Some(v.to_string()),
                    v => return Err(format!("{n}: what is '{v}'?")),
                }
            }
            let Some(addr) = addr else { return Err(format!("{n}: host:port required")) };
            if !crate::link::valid_hostport(&addr) {
                return Err(format!("{n}: '{addr}' is not host:port"));
            }
            let Some(full) = full else {
                return Err(format!(
                    "{n}: --full (all of this machine) or --none (nothing); parts of it: `link share`"
                ));
            };
            if lan && !full {
                return Err(format!("{n}: --lan goes with --full"));
            }
            Cmd::LinkAllow { addr, full, lan }
        }
        "link-share" | "link-unshare" => {
            let (mut addr, mut targets, mut all) = (None, Vec::new(), false);
            while let Some(w) = a.next() {
                match w {
                    "--all" => all = true,
                    f if f.starts_with("--") => return Err(bad_flag(n, f)),
                    v if addr.is_none() => addr = Some(v.to_string()),
                    v => targets.push(v.to_string()),
                }
            }
            let Some(addr) = addr else { return Err(format!("{n}: host:port required")) };
            if !crate::link::valid_hostport(&addr) {
                return Err(format!("{n}: '{addr}' is not host:port"));
            }
            if all != targets.is_empty() {
                return Err(if n == "link-share" {
                    format!(
                        "{n}: what to share, to see only: a session (work), a window (work:logs), a pane (%worker), or --all"
                    )
                } else {
                    format!("{n}: what to take back (a session, work:window, %pane), or --all")
                });
            }
            if let Some(t) = targets.iter().find(|t| crate::link::split_remote(t).is_some()) {
                return Err(format!("{n}: '{t}' is on another machine: share what is here"));
            }
            Cmd::LinkShare { addr, targets, share: n == "link-share" }
        }
        "link-send-agents" => {
            let (mut words, mut sessions, mut dry, mut list) = (Vec::new(), Vec::new(), false, false);
            while let Some(w) = a.next() {
                match w {
                    "-s" => sessions.push(a.value("-s")?.to_string()),
                    "-n" => dry = true,
                    "-l" => list = true,
                    f if f.starts_with('-') => return Err(bad_flag(n, f)),
                    v => words.push(v.to_string()),
                }
            }
            if list && (!words.is_empty() || !sessions.is_empty() || dry) {
                return Err(format!("{n}: -l takes nothing else"));
            }
            // The machine first when it reads as one; a directory otherwise.
            let mut words = words.into_iter().peekable();
            let addr = words.next_if(|w| crate::link::valid_hostport(w));
            let dir = words.next();
            if let Some(w) = words.next() {
                return Err(format!("{n}: what is '{w}'? (host:port, then a directory)"));
            }
            Cmd::LinkSendAgents { addr, dir, sessions, dry, list }
        }
        "link-trust" => {
            // `--full` and `--lan` are the flags: a key is base64url, and one
            // in 64 starts with `-`, so any other word is a word (and is
            // checked as a key or an address below).
            let (mut words, mut full, mut lan) = (Vec::new(), false, false);
            while let Some(w) = a.next() {
                match w {
                    "--full" => full = true,
                    "--lan" => lan = true,
                    f if link_old_flag(f) => return Err(link_old_said(n)),
                    v => words.push(v.to_string()),
                }
            }
            if lan && !full {
                return Err(format!("{n}: --lan goes with --full"));
            }
            let [addr, key] = <[String; 2]>::try_from(words)
                .map_err(|_| format!("{n}: host:port and the machine's public key (its `keepane link id`)"))?;
            if !crate::link::valid_hostport(&addr) {
                return Err(format!("{n}: '{addr}' is not host:port"));
            }
            if !crate::link::valid_public(&key) {
                return Err(format!("{n}: '{key}' is not a keepane link public key"));
            }
            Cmd::LinkTrust { addr, key, full, lan }
        }
        "link-inbound" => {
            let peer = a.next().ok_or("link-inbound: peer address required")?.to_string();
            let request = a.next().ok_or("link-inbound: the request (JSON) required")?.to_string();
            a.none_left(n)?;
            Cmd::LinkInbound { peer, request }
        }
        "clock-mode" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::ClockMode { target }
        }
        "if-shell" => {
            let mut format = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-F" => format = true,
                    "-b" => {} // background: keepane runs it inline either way
                    "-t" => {
                        a.value("-t")?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            let condition = a.next().ok_or("if-shell: condition required")?.to_string();
            let then_raw = a.next().ok_or("if-shell: command required")?.to_string();
            let else_raw = a.next().map(str::to_string);
            a.none_left(n)?;
            let parse_sub = |s: &str| -> Result<Cmd, String> { parse(&tokenize(s)?) };
            Cmd::IfShell {
                format,
                condition,
                then_cmd: Box::new(parse_sub(&then_raw)?),
                else_cmd: match else_raw {
                    Some(e) => Some(Box::new(parse_sub(&e)?)),
                    None => None,
                },
            }
        }
        "display-panes" => {
            while a.is_flag() {
                match a.next().unwrap() {
                    "-b" | "-N" => {} // tmux: background / no key wait
                    "-d" => {
                        a.value("-d")?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::DisplayPanes
        }
        "command-prompt" => {
            let (mut prompt, mut initial) = (None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-p" => prompt = Some(a.value("-p")?.to_string()),
                    "-I" => initial = Some(a.value("-I")?.to_string()),
                    "-1" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            let rest = a.rest();
            let template = if rest.is_empty() { None } else { Some(rest.join(" ")) };
            Cmd::CommandPrompt { prompt, initial, template }
        }
        "display-message" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    // -c names a client; there is one per connection here.
                    "-c" => {
                        a.value("-c")?;
                    }
                    // -p (print), -d (delay), -I (stdin): every message is
                    // printed to a script and shown to a terminal.
                    _ => {}
                }
            }
            Cmd::DisplayMessage { msg: a.rest().join(" "), target }
        }
        "confirm-before" => {
            let mut prompt = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-p" => prompt = Some(a.value("-p")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let rest = a.rest();
            let inner = if rest.len() == 1 { tokenize(&rest[0])? } else { rest };
            Cmd::ConfirmBefore { prompt, cmd: Box::new(parse(&inner)?) }
        }
        "bind-key" => {
            let (mut table, mut repeat) = (KeyTable::Prefix, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-n" => table = KeyTable::Root,
                    "-r" => repeat = true,
                    "-T" => table = key_table(n, a.value("-T")?)?,
                    f => return Err(bad_flag(n, f)),
                }
            }
            let key = a.next().ok_or("bind-key: key required")?.to_string();
            let rest = a.rest();
            let inner = if rest.len() == 1 { tokenize(&rest[0])? } else { rest };
            Cmd::BindKey { table, key, repeat, cmd: Box::new(parse(&inner)?) }
        }
        "unbind-key" => {
            let mut table = KeyTable::Prefix;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-n" => table = KeyTable::Root,
                    "-T" => table = key_table(n, a.value("-T")?)?,
                    f => return Err(bad_flag(n, f)),
                }
            }
            let key = a.next().ok_or("unbind-key: key required")?.to_string();
            a.none_left(n)?;
            Cmd::UnbindKey { table, key }
        }
        "set-option" => {
            // -g / -s / -w are accepted and ignored; -a appends, and tmux
            // users write it combined ("set -ag status-right ...").
            let (mut append, mut unset, mut target) = (false, false, None);
            while a.is_flag() {
                let flag = a.next().unwrap();
                if flag == "-t" {
                    target = Some(Target::parse(a.value("-t")?));
                    continue;
                }
                if flag.contains('a') {
                    append = true;
                }
                // `-u` (`set -gu NAME`): back to the default.
                if flag.contains('u') {
                    unset = true;
                }
            }
            // An option name may be abbreviated the way a command name is:
            // `set sync` is `set synchronize-panes`. Expanding it here means
            // everything downstream sees the real name.
            let name = crate::config::resolve_name(a.next().ok_or("set-option: option name required")?)?;
            let value = a.rest().join(" ");
            if unset {
                if !value.is_empty() || append {
                    return Err(format!("{n}: -u takes an option's name alone"));
                }
                if name == "synchronize-panes" {
                    // A window's, off by default.
                    Cmd::SetOption { name, value: "off".into(), append: false, target }
                } else {
                    Cmd::UnsetOption { name }
                }
            } else {
                Cmd::SetOption { name, value, append, target }
            }
        }
        "switch-client" => {
            let (mut next, mut prev, mut last, mut target) = (false, false, false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-n" => next = true,
                    "-p" => prev = true,
                    "-l" => last = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-Z" | "-E" | "-r" => {}
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::SwitchClient { next, prev, last, target }
        }
        "list-keys" => {
            a.none_left(n)?;
            Cmd::ListKeys
        }
        "choose-tree" | "choose-window" | "choose-session" => {
            let (mut sessions, mut windows) = (n == "choose-session", n == "choose-window");
            while a.is_flag() {
                // Combined flags as tmux configs write them: -Zw, -Zs.
                let flag = a.next().unwrap();
                if flag.len() < 2 || !flag[1..].chars().all(|c| "swZNGr".contains(c)) {
                    return Err(bad_flag(n, flag));
                }
                for c in flag[1..].chars() {
                    match c {
                        's' => sessions = true,
                        'w' => windows = true,
                        _ => {} // -Z -N -G -r: tmux flags without a keepane meaning
                    }
                }
            }
            a.none_left(n)?;
            Cmd::ChooseTree { sessions, windows }
        }
        "show-options" => {
            let (mut value_only, mut quiet) = (false, false);
            while a.is_flag() {
                let flag = a.next().unwrap();
                // Combined flags as tmux users write them: -gqv, -gv, ...
                if flag.len() > 2 && flag[1..].chars().all(|c| "gswpqv".contains(c)) {
                    value_only |= flag.contains('v');
                    quiet |= flag.contains('q');
                    continue;
                }
                match flag {
                    "-v" => value_only = true,
                    "-q" => quiet = true,
                    "-g" | "-s" | "-w" | "-p" => {}
                    "-t" => {
                        a.value("-t")?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            let name = a.next().map(crate::config::resolve_name).transpose()?;
            a.none_left(n)?;
            Cmd::ShowOptions { name, value_only, quiet }
        }
        "run-shell" => {
            let (mut background, mut target) = (false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-b" => background = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-C" => {} // tmux: run as a keepane command; here everything is a shell command
                    f => return Err(bad_flag(n, f)),
                }
            }
            let rest = a.rest();
            if rest.is_empty() {
                return Err("run-shell: command required".into());
            }
            Cmd::RunShell { command: rest.join(" "), background, target }
        }
        "set-hook" => {
            let mut unset = false;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-u" | "-gu" | "-ug" => unset = true,
                    "-g" | "-a" | "-R" => {}
                    "-t" => {
                        a.value("-t")?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            let hook = a.next().ok_or("set-hook: hook name required")?.to_string();
            if unset {
                a.none_left(n)?;
                Cmd::SetHook { hook, cmd: None }
            } else {
                let rest = a.rest();
                if rest.is_empty() {
                    return Err("set-hook: command required".into());
                }
                let inner = if rest.len() == 1 { tokenize(&rest[0])? } else { rest };
                Cmd::SetHook { hook, cmd: Some(Box::new(parse(&inner)?)) }
            }
        }
        "show-hooks" => {
            while a.is_flag() {
                a.next();
            }
            Cmd::ShowHooks
        }
        "load-plugin" => {
            let path = a.next().ok_or("load-plugin: name or path required")?.to_string();
            a.none_left(n)?;
            Cmd::LoadPlugin { path }
        }
        "list-plugins" => {
            a.none_left(n)?;
            Cmd::ListPlugins
        }
        "save-session" => {
            let (mut target, mut all) = (None, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-a" => all = true,
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::SaveSession { target, all }
        }
        "restore-session" | "resume" => {
            let (mut attach, mut prev, mut name) = (n == "resume", false, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-a" => attach = true,
                    "--prev" => prev = true,
                    // `resume -t name` reads naturally next to attach -t.
                    "-t" => name = Some(a.value("-t")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            if name.is_none() {
                name = a.next().map(str::to_string);
            }
            a.none_left(n)?;
            if prev && name.is_none() {
                return Err(format!("{n} --prev: which session (its name)"));
            }
            Cmd::RestoreSession { name, attach, prev }
        }
        "list-saved" => {
            a.none_flags(n)?;
            a.none_left(n)?;
            Cmd::ListSaved
        }
        "delete-saved" => {
            a.none_flags(n)?;
            let name = a.next().ok_or("delete-saved: name required")?.to_string();
            a.none_left(n)?;
            Cmd::DeleteSaved { name }
        }
        "clear-history" => {
            a.none_left(n)?;
            Cmd::ClearHistory
        }
        "set-cwd" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let dir = a.next().map(str::to_string);
            a.none_left(n)?;
            Cmd::SetCwd { target, dir }
        }
        "capture-pane" => {
            let (mut target, mut history, mut escapes, mut join) = (None, 0usize, false, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-S" => {
                        let v = a.value("-S")?;
                        history = match v {
                            "-" => usize::MAX,
                            v => {
                                v.trim_start_matches('-').parse().map_err(|_| format!("capture-pane: bad -S '{v}'"))?
                            }
                        };
                    }
                    "-e" => escapes = true,
                    "-J" => join = true,
                    "-p" => {} // always printed
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::CapturePane { target, history, escapes, join }
        }
        "source-file" => {
            let path = a.next().ok_or("source-file: path required")?.to_string();
            a.none_left(n)?;
            Cmd::SourceFile { path }
        }
        "voice" => {
            a.none_left(n)?;
            Cmd::Voice
        }
        "version" => {
            a.none_left(n)?;
            Cmd::Version
        }
        "start-server" => {
            // Any command starts the server; this one does nothing else, so
            // that a `.tmux.conf` beginning with it still loads.
            while a.is_flag() {
                a.next();
            }
            a.none_left(n)?;
            Cmd::StartServer
        }
        "record" => {
            let mut target = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let path = a.next().map(str::to_string);
            a.none_left(n)?;
            Cmd::Record { target, path }
        }
        "find-text" => {
            let (mut target, mut case_sensitive, mut per_pane, mut history) = (None, false, 3usize, false);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-C" => case_sensitive = true,
                    "-i" => case_sensitive = false,
                    "-H" => history = true,
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-n" => {
                        per_pane = a.value("-n")?.parse().map_err(|_| "find-text: -n takes a number".to_string())?;
                    }
                    f => return Err(bad_flag(n, f)),
                }
            }
            let pattern = a.rest().join(" ");
            // Whitespace alone would match most lines of most panes, which
            // is never what anyone meant to ask for.
            if pattern.trim().is_empty() {
                return Err("find-text: pattern required".into());
            }
            Cmd::FindText { pattern, target, case_sensitive, per_pane: per_pane.clamp(1, 100), history }
        }
        "jobs" => {
            let (mut target, mut format) = (None, None);
            while a.is_flag() {
                match a.next().unwrap() {
                    "-t" => target = Some(Target::parse(a.value("-t")?)),
                    "-F" => format = Some(a.value("-F")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            a.none_left(n)?;
            Cmd::Jobs { target, format }
        }
        "notify" => {
            let mut title = None;
            while a.is_flag() {
                match a.next().unwrap() {
                    "-T" => title = Some(a.value("-T")?.to_string()),
                    f => return Err(bad_flag(n, f)),
                }
            }
            let message = a.rest().join(" ");
            if message.is_empty() {
                return Err("notify: message required".into());
            }
            Cmd::Notify { title, message }
        }
        _ => unreachable!(),
    };
    Ok(cmd)
}

/// Parse a full command line (as typed at the `:` prompt or in a config file).
pub fn parse_line(line: &str) -> Result<Option<Cmd>, String> {
    let words = tokenize(line)?;
    if words.is_empty() {
        return Ok(None);
    }
    parse(&words).map(Some)
}

/// What a bare `keepane` runs: `new -A` with no name, which goes back where
/// a person was last, else brings the saved ones back, else makes one.
pub fn bare_start() -> Vec<String> {
    vec!["new-session".into(), "-A".into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name a command can be typed as reaches a parser arm: a name
    /// that resolves but has no arm used to panic the server (`set-w` was
    /// `set-window-option`, which only the alias table knew). Missing
    /// arguments are an error, never a panic.
    #[test]
    fn every_command_name_and_prefix_parses_without_panic() {
        let mut names: Vec<String> = ALIASES.iter().map(|(a, _)| a.to_string()).collect();
        for c in COMMANDS {
            for i in 1..=c.len() {
                names.push(c[..i].to_string());
            }
        }
        for n in &names {
            let words = vec![n.clone()];
            let r = std::panic::catch_unwind(|| parse(&words));
            assert!(r.is_ok(), "parse({n:?}) panicked");
        }
        assert_eq!(canonical_name("set-w").unwrap(), "set-option");
        assert_eq!(canonical_name("show-w").unwrap(), "show-options");
        assert_eq!(canonical_name("move-p").unwrap(), "join-pane");
        assert!(matches!(p("set-w -g mouse on"), Cmd::SetOption { .. }));
    }

    /// Which commands take an option name, and where it sits among flags.
    #[test]
    fn option_name_position() {
        for c in ["set", "setw", "set-option", "set-o", "show", "showw", "show-options", "show-window-options"] {
            assert!(takes_option_name(c), "{c}");
        }
        for c in ["set-hook", "set-buffer", "show-buffer", "split-window", "s"] {
            assert!(!takes_option_name(c), "{c}");
        }
        assert!(positional_args(&[]).is_empty());
        assert!(positional_args(&["-g", "-s"]).is_empty());
        assert_eq!(positional_args(&["-g", "-t", "work", "mouse"]), vec!["mouse"]);
        assert_eq!(positional_args(&["-gq", "status", "on"]), vec!["status", "on"]);
    }

    /// A bare `keepane`: `new -A`, no name, attached (not a new session each time).
    #[test]
    fn a_bare_start_goes_into_what_is_there() {
        assert!(matches!(
            parse(&bare_start()),
            Ok(Cmd::NewSession { attach_existing: true, name: None, detached: false, .. })
        ));
    }

    /// `-J` on trace-message and show-task: the record as JSON (the
    /// dashboard's form), in any place among the words, and back as written.
    #[test]
    fn records_as_json() {
        assert_eq!(p("trace-message 5 -J"), Cmd::TraceMessage { id: 5, wait: None, json: true, target: None });
        assert_eq!(p("trace-message -J 5"), Cmd::TraceMessage { id: 5, wait: None, json: true, target: None });
        assert_eq!(p("trace-message 5 -w 3"), Cmd::TraceMessage { id: 5, wait: Some(3), json: false, target: None });
        assert_eq!(p("show-task 12 -J"), Cmd::ShowTask { id: 12, json: true, target: None });
        assert_eq!(p("show-task -J 12"), Cmd::ShowTask { id: 12, json: true, target: None });
        assert_eq!(p("show-task 12"), Cmd::ShowTask { id: 12, json: false, target: None });
        // The pane a message or a task is about (another machine's: asked
        // there), written back as read so it goes there as it is.
        for line in [
            "trace-message 5 -t %3 -J",
            "show-task 12 -t %3 -J",
            "drop-message -t %3 7",
            "drop-message -t %3 -u",
            "move-message -t %3 7 top",
        ] {
            assert_eq!(p(line).to_string(), line);
        }
        assert_eq!(p("move-message 7 up"), Cmd::MoveMessage { id: 7, to: MoveTo::Up, target: None });
        assert_eq!(p("list-marks -J -t %3"), Cmd::ListMarks { target: Some(Target::parse("%3")), json: true });
        assert_eq!(p("list-marks"), Cmd::ListMarks { target: None, json: false });
        assert_eq!(
            p("show-changes -s 12 -J -t %3"),
            Cmd::ShowChanges { since: Some(12), target: Some(Target::parse("%3")), json: true, snapshot: false }
        );
        assert_eq!(p("show-changes -S"), Cmd::ShowChanges { since: None, target: None, json: false, snapshot: true });
        assert!(parse_line("show-changes -s x").unwrap_err().contains("bad number"));
        assert!(parse_line("show-changes -S -s 3").unwrap_err().contains("no -s or -t"));
        assert!(parse_line("show-changes -S -t %1").unwrap_err().contains("no -s or -t"));
        assert_eq!(p("list-agents -J"), Cmd::ListAgents { json: true });
        assert_eq!(p("list-agents"), Cmd::ListAgents { json: false });
        assert_eq!(p("status-line -J -t work"), Cmd::StatusLine { target: Some(Target::parse("work")), json: true });
        assert_eq!(p("status-line"), Cmd::StatusLine { target: None, json: false });
        assert!(parse_line("list-agents -x").is_err() && parse_line("list-agents x").is_err());
        assert_eq!(p("ssh-hosts -J"), Cmd::SshHosts { json: true });
        assert_eq!(p("ssh-hosts"), Cmd::SshHosts { json: false });
        assert_eq!(p("choose-ssh"), Cmd::ChooseSsh);
        assert!(parse_line("ssh-hosts -x").is_err() && parse_line("choose-ssh x").is_err());
        let all = [
            "trace-message 5 -w 3 -J",
            "show-task 12 -J",
            "show-task 12",
            "list-marks -J -t %3",
            "list-marks",
            "show-changes -J -s 4 -t %2",
            "show-changes -J -S",
            "link-mirror 100.64.0.2:7681",
            "link-mirror 100.64.0.2:7681 --stop",
            "show-mirror",
            "show-mirror -J -t %3 100.64.0.2:7681",
            "show-changes",
        ];
        for s in all.into_iter().chain([
            "list-agents -J",
            "list-agents",
            "ssh-hosts -J",
            "ssh-hosts",
            "choose-ssh",
            "trace-pane -J -t %3",
            "trace-pane",
            "list-dir -a -t 10.0.0.2:7681/%3 \"C:\\Users\\me\\My Docs\"",
            "list-dir /home/me",
            "preview-file -a -w 70 -i nerd -t %3 \"/home/me/a b.md\"",
            "git-view -w 60 -i emoji -t %3 /home/me/repo \"claude --continue\"",
            "git-view -w 80 -i emoji /home/me/repo",
            "status-line -J -t work",
            "status-line",
        ]) {
            assert_eq!(p(&p(s).to_string()), p(s), "{s}");
        }
        assert!(parse_line("show-task 12 -x").unwrap_err().contains("unknown flag"));
        assert!(parse_line("show-task -J").unwrap_err().contains("task id required"));
    }

    fn p(s: &str) -> Cmd {
        parse_line(s).unwrap_or_else(|e| panic!("{s:?}: {e}")).unwrap()
    }

    #[test]
    fn tokenizer() {
        assert_eq!(tokenize(r#"a "b c" 'd e' f\ g # comment"#).unwrap(), vec!["a", "b c", "d e", "f g"]);
        assert_eq!(tokenize(r#""x\"y""#).unwrap(), vec!["x\"y"]);
        assert_eq!(tokenize(r"C:\src\new C:\ok").unwrap(), vec![r"C:\src\new", r"C:\ok"]);
        assert_eq!(tokenize(r#""C:\src\new" "a\\b""#).unwrap(), vec![r"C:\src\new", r"a\b"]);
        assert_eq!(tokenize(r"trailing\").unwrap(), vec![r"trailing\"]);
        assert_eq!(tokenize("").unwrap(), Vec::<String>::new());
        assert_eq!(tokenize("   # only comment").unwrap(), Vec::<String>::new());
        assert!(tokenize("\"open").is_err());
    }

    #[test]
    fn quote_roundtrip() {
        for s in ["plain", "with space", "q\"uote", "", "semi;colon", "back\\slash", "#W", "C:\\src\\new", "a\\\\b"] {
            let q = quote(s);
            assert_eq!(tokenize(&q).unwrap(), vec![s], "quote({s:?}) = {q}");
        }
    }

    #[test]
    fn targets() {
        let t = |session: Option<&str>, window: Option<&str>, pane: Option<usize>| Target {
            session: session.map(String::from),
            window: window.map(String::from),
            pane,
            pane_id: None,
            pane_name: None,
            remote: None,
        };
        assert_eq!(Target::parse("main"), t(Some("main"), None, None));
        assert_eq!(Target::parse("main:2"), t(Some("main"), Some("2"), None));
        assert_eq!(Target::parse(":2"), t(None, Some("2"), None));
        assert_eq!(Target::parse("s:w.3"), t(Some("s"), Some("w"), Some(3)));
        // A pane by its id, and it prints back the same way.
        assert_eq!(Target::parse("%12"), Target { pane_id: Some(12), ..Default::default() });
        assert_eq!(target_string(&Target::parse("%12")), "%12");
        // Not a number after %: a pane by its name.
        assert_eq!(Target::parse("%builder"), Target { pane_name: Some("builder".into()), ..Default::default() });
        // A full address: where the pane is expected, and the pane.
        let full = Target::parse("$1:@3.%7");
        assert_eq!(
            full,
            Target { session: Some("$1".into()), window: Some("@3".into()), pane_id: Some(7), ..Default::default() }
        );
        for s in ["%12", "%builder", "$1:@3.%7", "work:2.%tester", "s:w.3", ":2"] {
            assert_eq!(target_string(&Target::parse(s)), s);
        }
    }

    #[test]
    fn parse_new_session() {
        assert_eq!(
            p("new -s main -n shell -d -- wsl.exe -d Ubuntu"),
            Cmd::NewSession {
                name: Some("main".into()),
                window_name: Some("shell".into()),
                cwd: None,
                detached: true,
                argv: vec!["wsl.exe".into(), "-d".into(), "Ubuntu".into()],
                attach_existing: false,
                size: (None, None),
                env: Vec::new(),
            }
        );
        assert_eq!(
            p("new-session"),
            Cmd::NewSession {
                name: None,
                window_name: None,
                cwd: None,
                detached: false,
                argv: vec![],
                attach_existing: false,
                size: (None, None),
                env: Vec::new(),
            }
        );
        assert!(matches!(p("new -A -s x"), Cmd::NewSession { attach_existing: true, detached: false, .. }));
        assert!(matches!(p("new -Ad -s x"), Cmd::NewSession { attach_existing: true, detached: true, .. }));
        // -x/-y size a detached session; either alone is fine, nonsense is not.
        assert!(matches!(p("new -d -x 20 -y 4"), Cmd::NewSession { size: (Some(20), Some(4)), .. }));
        assert!(matches!(p("new -d -y 50"), Cmd::NewSession { size: (None, Some(50)), .. }));
        let err = parse_line("new -d -x 2").unwrap_err();
        assert!(err.contains("at least 10"), "{err}");
        let err = parse_line("new -d -y big").unwrap_err();
        assert!(err.contains("at least 3"), "{err}");
        assert_eq!(p("new -d -x 20 -y 4").to_string(), "new-session -d -x 20 -y 4");
    }

    #[test]
    fn double_dash_ends_flags() {
        // The default `,` binding expands to exactly this.
        assert_eq!(p("rename-window -- shell"), Cmd::RenameWindow { target: None, name: "shell".into() });
        assert_eq!(p("rename-session -- -weird"), Cmd::RenameSession { target: None, name: "-weird".into() });
        assert!(matches!(p("new-window -- -x"), Cmd::NewWindow { argv, .. } if argv == vec!["-x".to_string()]));
        assert!(
            matches!(p("send-keys -- -l"), Cmd::SendKeys { keys, literal: false, .. } if keys == vec!["-l".to_string()])
        );
        assert!(
            matches!(p("split-window -h -- pwsh -NoLogo"), Cmd::SplitWindow { horizontal: true, argv, .. } if argv.len() == 2)
        );
    }

    #[test]
    fn parse_plugin_commands() {
        assert_eq!(
            p("run-shell -b pwsh -c \"Get-Date\""),
            Cmd::RunShell { command: "pwsh -c Get-Date".into(), background: true, target: None }
        );
        assert_eq!(p("run \"echo hi\""), Cmd::RunShell { command: "echo hi".into(), background: false, target: None });
        assert!(parse_line("run-shell").is_err());
        assert_eq!(
            p("set-hook -g after-new-window rename-window hooked"),
            Cmd::SetHook {
                hook: "after-new-window".into(),
                cmd: Some(Box::new(Cmd::RenameWindow { target: None, name: "hooked".into() }))
            }
        );
        assert_eq!(
            p("set-hook -g after-new-window \"rename-window hooked\""),
            Cmd::SetHook {
                hook: "after-new-window".into(),
                cmd: Some(Box::new(Cmd::RenameWindow { target: None, name: "hooked".into() }))
            }
        );
        assert_eq!(p("set-hook -gu after-new-window"), Cmd::SetHook { hook: "after-new-window".into(), cmd: None });
        assert_eq!(p("load-plugin demo"), Cmd::LoadPlugin { path: "demo".into() });
        assert_eq!(
            p("show-options -gqv @theme"),
            Cmd::ShowOptions { name: Some("@theme".into()), value_only: true, quiet: true }
        );
        assert_eq!(p("show -g"), Cmd::ShowOptions { name: None, value_only: false, quiet: false });
        assert_eq!(p("resume"), Cmd::RestoreSession { name: None, attach: true, prev: false });
        assert_eq!(p("resume work"), Cmd::RestoreSession { name: Some("work".into()), attach: true, prev: false });
        assert_eq!(p("resume -t work"), Cmd::RestoreSession { name: Some("work".into()), attach: true, prev: false });
        assert_eq!(p("restore-session"), Cmd::RestoreSession { name: None, attach: false, prev: false });
        assert_eq!(p("save -t work"), Cmd::SaveSession { target: Some(Target::parse("work")), all: false });
        assert_eq!(p("save -a"), Cmd::SaveSession { target: None, all: true });
        assert_eq!(p("saved"), Cmd::ListSaved);
        assert_eq!(p("forget old"), Cmd::DeleteSaved { name: "old".into() });
        assert!(parse_line("save-session -x").is_err());
        assert!(parse_line("delete-saved").is_err());
        assert_eq!(
            p("show-option -v mouse"),
            Cmd::ShowOptions { name: Some("mouse".into()), value_only: true, quiet: false }
        );
    }

    #[test]
    fn parse_flags_that_change_behaviour() {
        assert!(matches!(p("neww -d"), Cmd::NewWindow { detached: true, .. }));
        assert!(matches!(
            p("splitw -hdb"),
            Cmd::SplitWindow { horizontal: true, detached: true, before: true, full: false, .. }
        ));
        assert!(matches!(p("splitw -f -v"), Cmd::SplitWindow { horizontal: false, full: true, .. }));
        assert!(matches!(p("killw -a"), Cmd::KillWindow { all_but: true, .. }));
        assert!(matches!(p("killp -a -t :.1"), Cmd::KillPane { all_but: true, .. }));
        assert!(matches!(p("kill-session -a"), Cmd::KillSession { all_but: true, .. }));
        // A paired machine disconnected and connected again; the machines
        // as JSON. Each written back as it was typed.
        assert!(matches!(p("link-disconnect 10.0.0.2:7681"), Cmd::LinkConnect { off: true, .. }));
        assert!(matches!(p("link-connect 10.0.0.2:7681"), Cmd::LinkConnect { off: false, .. }));
        assert!(matches!(p("link-list -J"), Cmd::LinkMachines));
        assert!(matches!(p("link-list"), Cmd::LinkList));
        for line in ["link-disconnect 10.0.0.2:7681", "link-connect 10.0.0.2:7681", "link-list -J"] {
            assert_eq!(p(line).to_string(), line);
        }
        assert!(parse_line("link-connect nothost").is_err() && parse_line("link-list -x").is_err());
        assert!(matches!(p("send -l Enter"), Cmd::SendKeys { literal: true, .. }));
    }

    /// tmux's prompt-history commands: its aliases, `-T` one of its two
    /// types (anything else refused), and back to text as typed.
    #[test]
    fn the_prompt_history_commands_parse() {
        assert_eq!(p("showphist"), Cmd::PromptHistory { clear: false, kind: None });
        assert_eq!(p("clearphist -T command"), Cmd::PromptHistory { clear: true, kind: Some("command") });
        assert_eq!(p("show-prompt-history -T search").to_string(), "show-prompt-history -T search");
        assert_eq!(parse_line("showphist -T target").unwrap_err(), "invalid type: target", "gone in tmux 3.8");
        assert_eq!(p("clear-prompt-history").to_string(), "clear-prompt-history");
        assert_eq!(parse_line("showphist -T bogus").unwrap_err(), "invalid type: bogus");
        assert!(parse_line("showphist -T").unwrap_err().contains("missing value"));
        assert!(parse_line("clearphist extra").unwrap_err().contains("unexpected argument"));
        assert!(parse_line("clear-").unwrap_err().starts_with("ambiguous command"), "clear-history or this");
    }

    /// The completion table and the parser agree: every command is in the
    /// table, and every flag in it is one the parser takes (the parser may
    /// still complain about what follows, never about the flag itself).
    #[test]
    fn the_flag_table_matches_the_parser() {
        for c in COMMANDS {
            assert!(FLAGS.iter().any(|(n, _)| n == c), "{c} has no entry in FLAGS");
        }
        let mut bad = Vec::new();
        for (cmd, flags) in FLAGS {
            assert!(COMMANDS.contains(cmd), "{cmd} is in FLAGS but not a command");
            for f in *flags {
                // `-x`, or a word for a field (`--re`).
                assert!(f.len() == 2 || (f.starts_with("--") && f.len() > 3), "{cmd}: flag {f}");
                assert!(f.starts_with('-'), "{cmd}: flag {f}");
                let words: Vec<String> = [cmd, f, "1", "x"].iter().map(|s| s.to_string()).collect();
                // Refused as a flag, or as a word too many (a command
                // that takes none).
                if let Err(e) = parse(&words)
                    && (e.contains("unknown flag") || e.contains(&format!("unexpected argument '{f}'")))
                {
                    bad.push(format!("{cmd} {f}: {e}"));
                }
            }
        }
        assert!(bad.is_empty(), "flags the parser does not take:\n{}", bad.join("\n"));
        assert_eq!(complete_command("spl"), vec!["split-window"]);
        assert_eq!(complete_command("list-s"), vec!["list-saved", "list-sessions"]);
        assert!(complete_command("zzz").is_empty());
        assert_eq!(common_prefix(["list-saved", "list-sessions"]), "list-s");
        assert_eq!(common_prefix(["abc"]), "abc");
        assert_eq!(common_prefix(["abc", "xyz"]), "");
        assert_eq!(common_prefix(std::iter::empty::<&str>()), "");
        assert_eq!(flags_of("split-window").len(), 9);
        assert!(flags_of("nope").is_empty());
    }

    #[test]
    fn unambiguous_prefixes_are_command_names() {
        // tmux habits: att, splitw, lsp, neww, ...
        assert!(matches!(p("att"), Cmd::AttachSession { .. }));
        assert!(matches!(p("attach-s"), Cmd::AttachSession { .. }));
        assert!(matches!(p("spl -h"), Cmd::SplitWindow { horizontal: true, .. }));
        assert!(matches!(p("resize-p -Z"), Cmd::ResizePane { zoom: true, .. }));
        assert!(matches!(p("resizew -x 100"), Cmd::ResizeWindow { width: Some(100), .. }));
        assert!(parse_line("resi -Z").unwrap_err().starts_with("ambiguous command: resi"), "pane or window");
        assert!(matches!(p("choose-t"), Cmd::ChooseTree { .. }));
        assert!(matches!(p("swap-p -U"), Cmd::SwapPane { up: true, .. }));
        // The short aliases still win over the prefix rule.
        assert!(matches!(p("ls"), Cmd::ListSessions));
        assert!(matches!(p("new -d"), Cmd::NewSession { detached: true, .. }));
        // Ambiguity is an error, not a guess.
        let e = parse_line("kill").unwrap_err();
        assert!(e.starts_with("ambiguous command: kill (could be kill-pane, kill-server"), "{e}");
        assert!(parse_line("list-s").unwrap_err().starts_with("ambiguous command"));
        assert_eq!(parse_line("nosuchthing").unwrap_err(), "unknown command: nosuchthing");
    }

    #[test]
    fn parse_choose_tree() {
        assert_eq!(p("choose-tree"), Cmd::ChooseTree { sessions: false, windows: false });
        assert_eq!(p("choose-tree -Zw"), Cmd::ChooseTree { sessions: false, windows: true });
        assert_eq!(p("choose-window"), Cmd::ChooseTree { sessions: false, windows: true });
        assert_eq!(p("choose-session"), Cmd::ChooseTree { sessions: true, windows: false });
        assert_eq!(p("choose-tree -s -w").to_string(), "choose-tree -s -w");
        assert!(parse_line("choose-tree -x").is_err());
        assert!(parse_line("choose-tree extra").is_err());
    }

    #[test]
    fn parse_pane_commands() {
        assert_eq!(p("select-pane -L"), Cmd::SelectPane { sel: PaneSel::Dir(Dir::Left) });
        assert_eq!(p("selectp -t next"), Cmd::SelectPane { sel: PaneSel::Next });
        assert_eq!(
            p("resize-pane -R 5"),
            Cmd::ResizePane { dir: Some(Dir::Right), amount: 5, zoom: false, target: None, width: None, height: None }
        );
        assert_eq!(
            p("resizep -Z"),
            Cmd::ResizePane { dir: None, amount: 1, zoom: true, target: None, width: None, height: None }
        );
        assert_eq!(
            p("splitw -h -c C:\\src"),
            Cmd::SplitWindow {
                horizontal: true,
                cwd: Some("C:\\src".into()),
                target: None,
                argv: vec![],
                detached: false,
                before: false,
                full: false,
                count: 1,
                env: Vec::new()
            }
        );
        assert!(matches!(p("splitw -N 3 -d"), Cmd::SplitWindow { count: 3, detached: true, .. }));
        assert_eq!(p("splitw -N 3 -d").to_string(), "split-window -v -N 3 -d");
        for bad in ["splitw -N 0", "splitw -N 65", "splitw -N x", "splitw -N"] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
        assert!(parse_line("resize-pane").is_err());
        assert!(parse_line("select-pane -X").is_err());
    }

    #[test]
    fn pane_commands_take_a_target() {
        // tmux scripts address a pane from outside the session; every pane
        // command must accept -t, and print it back.
        let t = |s: &str| Some(Target::parse(s));
        assert_eq!(
            p("resize-pane -Z -t work:1"),
            Cmd::ResizePane { dir: None, amount: 1, zoom: true, target: t("work:1"), width: None, height: None }
        );
        assert_eq!(
            p("resizep -L 5 -t work:1.0"),
            Cmd::ResizePane {
                dir: Some(Dir::Left),
                amount: 5,
                zoom: false,
                target: t("work:1.0"),
                width: None,
                height: None
            }
        );
        assert_eq!(p("swap-pane -U -t work"), Cmd::SwapPane { up: true, target: t("work"), source: None });
        // A tmux layout string is one word to the parser, braces and all.
        let s = "bf3a,80x24,0,0{40x24,0,0,0,39x24,41,0[39x12,41,0,1,39x11,41,13,2]}";
        assert!(matches!(p(&format!("select-layout {s}")), Cmd::SelectLayout { name: Some(n), .. } if n == s));
        // The pair form: -s and -t are two panes; it prints back without -U/-D.
        let pair = p("swap-pane -s v:0.1 -t v:1.0");
        assert_eq!(pair, Cmd::SwapPane { up: false, target: t("v:1.0"), source: t("v:0.1") });
        assert_eq!(pair.to_string(), "swap-pane -s v:0.1 -t v:1.0");
        assert_eq!(p(&pair.to_string()), pair);
        assert_eq!(p("break-pane -t work:2"), Cmd::BreakPane { target: t("work:2") });
        assert_eq!(p("break-pane"), Cmd::BreakPane { target: None });
        assert_eq!(p("resize-pane -Z -t work:1").to_string(), "resize-pane -Z -t work:1");
        assert_eq!(p("swap-pane -D -t w:0.1").to_string(), "swap-pane -D -t w:0.1");
        assert_eq!(p("break-pane -t work:2").to_string(), "break-pane -t work:2");
        // Unknown flags are still rejected rather than silently dropped.
        assert!(parse_line("break-pane -x").is_err());
        assert!(parse_line("break-pane extra").is_err());
        assert!(parse_line("swap-pane -t").is_err());
    }

    #[test]
    fn window_navigation_takes_a_session_and_rejects_junk() {
        assert_eq!(p("next-window"), Cmd::NextWindow { target: None, alert: false });
        assert_eq!(p("next -t work"), Cmd::NextWindow { target: Some(Target::parse("work")), alert: false });
        assert_eq!(p("prev -t work"), Cmd::PreviousWindow { target: Some(Target::parse("work")), alert: false });
        assert_eq!(p("next-window -a"), Cmd::NextWindow { target: None, alert: true });
        assert_eq!(p("previous-window -a").to_string(), "previous-window -a");
        assert!(parse_line("last-window -a").is_err(), "last-window has no alert search");
        assert_eq!(p("last -t work"), Cmd::LastWindow { target: Some(Target::parse("work")) });
        assert_eq!(p("next-window -t work").to_string(), "next-window -t work");
        // Commands that take nothing say so instead of ignoring the argument.
        for junk in ["next-window -x", "paste-buffer -x", "list-keys extra", "version -v", "clear-history now"] {
            assert!(parse_line(junk).is_err(), "{junk} should be rejected");
        }
    }

    #[test]
    fn parse_nested_commands() {
        assert_eq!(
            p("confirm-before -p \"kill-window? (y/n)\" kill-window"),
            Cmd::ConfirmBefore {
                prompt: Some("kill-window? (y/n)".into()),
                cmd: Box::new(Cmd::KillWindow { target: None, all_but: false })
            }
        );
        assert_eq!(
            p("bind-key -n M-h select-pane -L"),
            Cmd::BindKey {
                table: KeyTable::Root,
                key: "M-h".into(),
                repeat: false,
                cmd: Box::new(Cmd::SelectPane { sel: PaneSel::Dir(Dir::Left) })
            }
        );
        assert_eq!(
            p("bind h \"select-pane -L\""),
            Cmd::BindKey {
                table: KeyTable::Prefix,
                key: "h".into(),
                repeat: false,
                cmd: Box::new(Cmd::SelectPane { sel: PaneSel::Dir(Dir::Left) })
            }
        );
        assert_eq!(
            p("bind -r C-h resize-pane -L 5"),
            Cmd::BindKey {
                table: KeyTable::Prefix,
                key: "C-h".into(),
                repeat: true,
                cmd: Box::new(Cmd::ResizePane {
                    dir: Some(Dir::Left),
                    amount: 5,
                    zoom: false,
                    target: None,
                    width: None,
                    height: None
                })
            }
        );
        assert_eq!(p("bind -r C-h resize-pane -L 5").to_string(), "bind-key -r C-h resize-pane -L 5");
        assert_eq!(
            p("set -g prefix C-a"),
            Cmd::SetOption { name: "prefix".into(), value: "C-a".into(), append: false, target: None }
        );
        assert_eq!(
            p("set -ag status-right \" | x\""),
            Cmd::SetOption { name: "status-right".into(), value: " | x".into(), append: true, target: None }
        );
        // `set -w -t v:1 synchronize-panes on`: the window it applies to.
        assert_eq!(
            p("set -w -t v:1 synchronize-panes on"),
            Cmd::SetOption {
                name: "synchronize-panes".into(),
                value: "on".into(),
                append: false,
                target: Some(Target::parse("v:1"))
            }
        );
        assert_eq!(p("set -w -t v:1 synchronize-panes on").to_string(), "set-option -t v:1 synchronize-panes on");
    }

    #[test]
    fn display_roundtrip() {
        let cmds = [
            "new-session -s main -n shell -d wsl.exe -d Ubuntu",
            "attach-session -d -t main",
            "split-window -h -c C:\\src",
            "select-pane -L",
            "resize-pane -Z",
            "resize-pane -U 3",
            "send-keys -t main:1 ls Enter",
            "send-keys -l Enter",
            "new-session -s x -d -A",
            "new-window -d -n w",
            "split-window -v -d -b -f",
            "kill-window -a -t :2",
            "kill-pane -a",
            "kill-session -a -t x",
            "capture-pane -p -S -100 -t w:1",
            "web-tails 4",
            "pane-wait -q",
            "pane-ready -q --session 0193-ab --transcript \"C:\\Users\\me\\.codex\\sessions\\a b.jsonl\" --model gpt-5.5",
            "pane-ready -q --status aborted",
            "pane-ready -t %3",
            "feishu-status",
            "feishu-allow ou_ab12",
            "feishu-allow ou_ab12 --shell --no-screen",
            "feishu-allow ou_ab12 --remote",
            "feishu-allow ou_ab12 --no-remote --screen",
            "feishu-remove ou_ab12",
            "pane-wait -t %3 -- \"Claude needs your permission to use Bash\"",
            "run-shell -b -t w:1 \"pwsh -c Get-Date\"",
            "set-hook -g after-new-window \"rename-window hooked\"",
            "set-hook -gu after-new-window",
            "load-plugin \"C:\\plugins\\demo\"",
            "list-plugins",
            "show-hooks -g",
            "show-options -g -v -q @x",
            "show-options -g",
            "save-session -a",
            "save-session -t work",
            "restore-session -a",
            "restore-session \"my session\"",
            "list-saved",
            "delete-saved old",
            "set-cwd",
            "set-cwd -t w:0.1 \"C:\\my dir\"",
            "confirm-before -p \"kill? (y/n)\" \"kill-window\"",
            "bind-key -n M-h select-pane -L",
            "set-option prefix C-a",
            "display-message \"hello world\"",
            "select-window -t :3",
            "rename-window \"my win\"",
            "copy-mode -u",
            "command-prompt -p (rename-window) -I \"#W\" \"rename-window -- %%\"",
            "capture-pane -p -e -t w:1",
            "capture-pane -p -e -J -t w:1",
            "select-layout -E -t w:1",
            "choose-client",
            "pipe-pane -o -t w:1 \"cat > log\"",
            "pipe-pane",
            "wait-for -S done",
            "wait-for -L lock",
            "wait-for chan",
            "display-popup -E -w 50% -h 20 -d C:\\src pwsh.exe",
            "display-popup -C",
            "display-menu -T pane Split h \"split-window -h\" \"\" Kill x kill-pane",
            "next-window -a",
            "previous-window -a",
            "chat-say review --file a.png --file \"C:\\my notes\\b c.md\" look at these",
            "chat-say review --file only.pdf",
            "chat-say review -- --flag-like text",
            "chat-dir review",
            "chat-group-files review -J",
            "chat-group-file-rm review 2026-11-26/185/whale.png",
            "chat-pick",
            "chat-pick review",
            "chat-pick 100.1.2.3:7681/0190a-1",
            "board-pick",
            "board-pick 2",
            "board-pick 1 %15",
            "board-pick 1 100.1.2.3:7681/%4",
            "board-pick 3 12",
            "set-option -gu mouse",
            "set -u @mine",
            "show-settings",
            "show-settings -J",
            "save-settings mouse history-limit",
            "save-settings -k",
            "save-settings -k mouse",
            "rebind-key c C-n",
            "rebind-key -s c x",
            "rebind-key % \"\\\"\"",
            "show-bindings",
            "show-bindings -J",
            "list-themes",
            "list-themes -J",
            "pick-theme",
            "show-format '#{pane_index}: #[bold]x'",
            "show-format -J -t work '#{session_name}'",
            "reload-settings",
            "settings",
            "chat-say review --re 42 sounds good",
            "chat-say review --file a.png --re 7",
            "chat-read review --thread 42 -J",
        ];
        for c in cmds {
            let parsed = p(c);
            let shown = parsed.to_string();
            assert_eq!(p(&shown), parsed, "roundtrip of {c:?} via {shown:?}");
        }
    }

    /// `send-message --in` / `--at`: how long, or when; one of them, once;
    /// not with `-w`; read back as written. `due_time` makes them a time: a
    /// time of day already past is tomorrow's, a day and time past is
    /// refused, and so is one more than 30 days ahead.
    #[test]
    fn a_message_is_scheduled_by_how_long_or_when() {
        let due = |s: &str| match p(s) {
            Cmd::SendMessage { due, .. } => due,
            other => panic!("{other:?}"),
        };
        assert_eq!(due("send-message --to %b --in 90 hi"), Some(Due::In(90)));
        assert_eq!(due("send-message --to %b --in 30m hi"), Some(Due::In(1800)));
        assert_eq!(due("send-message --to %b --in 2H hi"), Some(Due::In(7200)));
        assert_eq!(due("send-message --to %b --in 1d hi"), Some(Due::In(86_400)));
        assert_eq!(due("send-message --to %b --at 14:30 hi"), Some(Due::At("14:30".into())));
        assert_eq!(due("send-message --to %b --at \"2026-11-23 09:00\" hi"), Some(Due::At("2026-11-23 09:00".into())));
        assert_eq!(due("send-message --to %b hi"), None);
        for bad in [
            "send-message --to %b --in 0 hi",
            "send-message --to %b --in 31d hi",
            "send-message --to %b --in 5x hi",
            "send-message --to %b --in soon hi",
            "send-message --to %b --at 25:00 hi",
            "send-message --to %b --at tomorrow hi",
            "send-message --to %b --in 5m --at 14:30 hi",
            "send-message --to %b --in 5m -w 10 hi",
        ] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
        for c in ["send-message --to %b --in 600s -- hi", "send-message --to %b --at \"2026-11-23 09:00\" -- hi"] {
            let parsed = p(c);
            assert_eq!(p(&parsed.to_string()), parsed, "{c}");
        }
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 11, 22, 15, 0, 0).unwrap();
        let at = |d: Due| due_time(&d, now).map(|t| t.format("%Y-%m-%d %H:%M").to_string());
        assert_eq!(at(Due::In(90 * 60)), Ok("2026-11-22 16:30".into()));
        assert_eq!(at(Due::At("16:00".into())), Ok("2026-11-22 16:00".into()), "later today");
        assert_eq!(at(Due::At("14:30".into())), Ok("2026-11-23 14:30".into()), "past today: tomorrow");
        assert_eq!(at(Due::At("15:00".into())), Ok("2026-11-23 15:00".into()), "now itself: tomorrow");
        assert_eq!(at(Due::At("2026-11-24 09:00".into())), Ok("2026-11-24 09:00".into()));
        assert!(at(Due::At("2026-11-22 14:00".into())).unwrap_err().contains("has passed"));
        assert!(at(Due::At("2027-01-01 09:00".into())).unwrap_err().contains("more than 30 days"));
    }

    /// `chat-say --file`: as many as sent, before the text, which may then
    /// be empty; one with no path, or nothing at all to say, refused.
    #[test]
    fn chat_say_takes_files() {
        let Cmd::Chat(ChatCmd::Say { channel, text, files, .. }) =
            p("chat-say review --file a.png --file b.md hi there")
        else {
            panic!("a chat-say");
        };
        assert_eq!((channel.as_str(), text.as_str()), ("review", "hi there"));
        assert_eq!(files, ["a.png", "b.md"]);
        let Cmd::Chat(ChatCmd::Say { text, files, .. }) = p("chat-say review --file a.png") else { panic!() };
        assert!(text.is_empty() && files == ["a.png"], "a file alone");
        let Cmd::Chat(ChatCmd::Say { re, text, .. }) = p("chat-say review --re 42 --file a.png ok") else { panic!() };
        assert_eq!((re, text.as_str()), (Some(42), "ok"), "--re and --file in any order");
        let Cmd::Chat(ChatCmd::Read { thread, .. }) = p("chat-read review --thread 9") else { panic!() };
        assert_eq!(thread, Some(9));
        for bad in [
            "chat-say review --re 0 x",
            "chat-say review --re x y",
            "chat-say review --re",
            "chat-read review --thread 0",
        ] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
        for bad in ["chat-say review", "chat-say review --file", "chat-say review --file \"\" hi"] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn parse_menus_pipes_and_waiting() {
        // A menu is triples of name/key/command; an empty name on its own is
        // a separator, as in tmux.
        let Cmd::DisplayMenu { title, items } =
            p("display-menu -T \"pane #P\" Split h \"split-window -h\" \"\" Kill x kill-pane")
        else {
            panic!("not a menu")
        };
        assert_eq!(title.as_deref(), Some("pane #P"));
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].name, "Split");
        assert_eq!(items[0].key.as_deref(), Some("h"));
        assert_eq!(
            items[0].cmd.as_deref(),
            Some(&Cmd::SplitWindow {
                horizontal: true,
                cwd: None,
                target: None,
                argv: Vec::new(),
                detached: false,
                before: false,
                full: false,
                count: 1,
                env: Vec::new(),
            })
        );
        assert!(items[1].cmd.is_none() && items[1].name.is_empty(), "the separator: {:?}", items[1]);
        assert_eq!(items[2].name, "Kill");
        // A half-written item is an error, not a silently dropped entry.
        assert!(parse_line("display-menu Split h").is_err());
        assert!(parse_line("display-menu").is_err());
        // The nested command is parsed now, not when the key is pressed.
        assert!(parse_line("display-menu Bad k frobnicate").is_err());

        assert_eq!(
            p("pipe-pane -o -t x cat"),
            Cmd::PipePane {
                target: Some(Target::parse("x")),
                command: Some("cat".into()),
                toggle: true,
                input: false,
                output: true
            }
        );
        assert_eq!(
            p("pipe-pane"),
            Cmd::PipePane { target: None, command: None, toggle: false, input: false, output: true }
        );
        // -I, -O and both; -O alone is the default and prints back as nothing.
        let i = p("pipe-pane -I cmd.exe /c echo hi");
        assert!(matches!(i, Cmd::PipePane { input: true, output: false, .. }), "{i:?}");
        assert_eq!(i.to_string(), "pipe-pane -I \"cmd.exe /c echo hi\"");
        assert!(matches!(p("pipe-pane -O x"), Cmd::PipePane { input: false, output: true, .. }));
        let both = p("pipe-pane -IO x");
        assert!(matches!(both, Cmd::PipePane { input: true, output: true, .. }));
        assert_eq!(both.to_string(), "pipe-pane -I -O x");
        assert_eq!(p(&both.to_string()), both);

        assert_eq!(p("wait-for -S x"), Cmd::WaitFor { channel: "x".into(), lock: false, unlock: false, signal: true });
        assert!(parse_line("wait-for").is_err());
        assert!(parse_line("wait-for -L -U x").unwrap_err().contains("exclusive"));
        assert!(parse_line("wait-for a b").is_err());

        assert!(parse_line("set-environment A=B c").unwrap_err().contains("bad name"));
        assert!(parse_line("set-environment '' c").unwrap_err().contains("bad name"));
        assert_eq!(p("setenv -u X"), Cmd::SetEnvironment { name: "X".into(), value: None, remove: true, target: None });
        // -t: one pane's own; not with -g. Written back as read.
        let one = p("set-environment -t %3 KP a b");
        assert_eq!(
            one,
            Cmd::SetEnvironment {
                name: "KP".into(),
                value: Some("a b".into()),
                remove: false,
                target: Some(Target::parse("%3"))
            }
        );
        assert!(parse_line("set-environment -g -t %3 KP v").unwrap_err().contains("not both"));
        for line in
            ["set-environment -t %3 KP v", "set-environment -t %3 -u KP", "setenv -g KP v", "show-environment -t dev"]
        {
            let c = p(line);
            assert_eq!(p(&c.to_string()), c, "{line}");
        }
        assert_eq!(
            p("showenv -t dev X"),
            Cmd::ShowEnvironment { name: Some("X".into()), target: Some(Target::parse("dev")) }
        );
        assert_eq!(p("showenv -g"), Cmd::ShowEnvironment { name: None, target: None });
        // -e NAME=value where a pane is made (and respawned): the value may
        // hold '=' and spaces; a word without '=' or with no name is refused.
        let kv = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert!(
            matches!(p("new -d -e A=1 -e B=x=y"), Cmd::NewSession { env, .. } if env == [kv("A", "1"), kv("B", "x=y")])
        );
        assert!(
            matches!(p("neww -e 'A=a b' vim"), Cmd::NewWindow { env, argv, .. } if env == [kv("A", "a b")] && argv == ["vim"])
        );
        assert!(
            matches!(p("splitw -h -e A= -d"), Cmd::SplitWindow { env, detached: true, .. } if env == [kv("A", "")])
        );
        assert!(matches!(p("respawnw -k -e A=1"), Cmd::RespawnPane { env, window: true, .. } if env == [kv("A", "1")]));
        for line in
            ["new -d -e A=1 -e 'B=x y' sh", "neww -d -e A=1", "splitw -h -e A=1 -t %2 vim", "respawnp -k -e A=1"]
        {
            let c = p(line);
            assert_eq!(p(&c.to_string()), c, "{line}");
        }
        for bad in ["neww -e A", "neww -e =1", "splitw -e", "new -e noequals", "respawnp -e ''"] {
            let e = parse_line(bad).unwrap_err();
            assert!(e.contains("-e") && (e.contains("NAME=value") || e.contains("value")), "{bad}: {e}");
        }

        let w = p("wait-output -t dev -i -w 2m Listening 'ready in'");
        assert_eq!(
            w,
            Cmd::WaitOutput {
                target: Some(Target::parse("dev")),
                all: false,
                ignore_case: true,
                wait: Some(120),
                texts: vec!["Listening".into(), "ready in".into()],
            }
        );
        assert_eq!(p(&w.to_string()), w);
        // A text that looks like a flag goes after --.
        let dash = p("wait-output -a -- -->");
        assert_eq!(dash.to_string(), "wait-output -a -- -->");
        assert_eq!(p(&dash.to_string()), dash);
        assert!(parse_line("wait-output").unwrap_err().contains("text required"));
        assert!(parse_line("wait-output -t x").unwrap_err().contains("text required"));
        assert!(parse_line("wait-output ''").unwrap_err().contains("empty"));
        assert!(parse_line("wait-output -w soon x").is_err());
        assert!(parse_line("wait-output -x y").unwrap_err().contains("unknown flag"));

        // Prefixes and aliases reach the new commands.
        assert!(matches!(p("menu Kill x kill-pane"), Cmd::DisplayMenu { .. }));
        assert!(matches!(p("popup -E pwsh.exe"), Cmd::DisplayPopup { close_on_exit: true, .. }));
        assert!(matches!(p("pipep cat"), Cmd::PipePane { .. }));
        assert!(matches!(p("wait x"), Cmd::WaitFor { .. }));
        assert!(matches!(p("choose-c"), Cmd::ChooseClient));
        assert!(matches!(p("choose-j"), Cmd::ChooseJobs));
        assert!(matches!(p("focus-pane %7"), Cmd::FocusPane { pane: 7 }));
        // select-pane takes a full target as well as a bare pane number.
        assert!(matches!(p("select-pane -t 2"), Cmd::SelectPane { sel: PaneSel::Index(2) }));
        match p("select-pane -t v:0.1") {
            Cmd::SelectPane { sel: PaneSel::Target(t) } => assert_eq!(t, Target::parse("v:0.1")),
            other => panic!("{other:?}"),
        }
        assert_eq!(p("select-pane -t v:0.1").to_string(), "select-pane -t v:0.1");
        assert!(matches!(p("select-pane -t :.1"), Cmd::SelectPane { sel: PaneSel::Target(_) }));
        assert!(matches!(p("focusp 7"), Cmd::FocusPane { pane: 7 }));
        assert_eq!(p("focus-pane 7").to_string(), "focus-pane %7");
        assert!(parse_line("focus-pane").unwrap_err().contains("pane id required"));
        assert!(parse_line("focus-pane %x").unwrap_err().contains("bad pane id"));
        assert!(parse_line("focus-pane %1 %2").unwrap_err().contains("unexpected argument"));
        assert!(parse_line("choose-jobs extra").unwrap_err().contains("unexpected argument"));
        // Commands that exist must be in the table, or a prefix of them is
        // "unknown" and `list-commands` does not mention them.
        assert!(matches!(p("copy-m"), Cmd::CopyMode { .. }));
        assert!(matches!(p("unb x"), Cmd::UnbindKey { .. }));
        assert!(matches!(p("start-s"), Cmd::StartServer));
        // tmux's window-scoped spellings are the same command here.
        assert_eq!(p("setw -g mode-keys vi"), p("set -g mode-keys vi"));
        // The three key tables; copy-mode (emacs) is taken as copy-mode-vi,
        // and a table keepane does not have is refused, not bound elsewhere.
        assert!(matches!(p("bind -T root M-x kill-pane"), Cmd::BindKey { table: KeyTable::Root, .. }));
        assert!(matches!(p("bind -T prefix x kill-pane"), Cmd::BindKey { table: KeyTable::Prefix, .. }));
        let vi = p("bind -T copy-mode-vi v send -X begin-selection");
        assert!(
            matches!(&vi, Cmd::BindKey { table: KeyTable::Copy, cmd, .. } if matches!(**cmd, Cmd::CopyCommand { .. }))
        );
        assert_eq!(vi.to_string(), "bind-key -T copy-mode-vi v send-keys -X begin-selection");
        assert_eq!(p(&vi.to_string()), vi, "list-keys output reads back");
        assert!(matches!(p("bind -T copy-mode y send -X copy-selection"), Cmd::BindKey { table: KeyTable::Copy, .. }));
        assert!(matches!(p("unbind -T copy-mode-vi v"), Cmd::UnbindKey { table: KeyTable::Copy, .. }));
        let e = parse_line("bind -T off-pane x kill-pane").unwrap_err();
        assert!(e.contains("off-pane") && e.contains("not supported"), "{e}");
        assert!(matches!(p("showw -gv mouse"), Cmd::ShowOptions { .. }));
        for name in COMMANDS {
            // Listed means the parser knows it (it may still want arguments)
            // and the name resolves to itself rather than being ambiguous.
            let err = parse_line(name).err().unwrap_or_default();
            assert!(!err.contains("unknown command"), "{name}: {err}");
            assert_eq!(resolve_prefix(name).unwrap(), *name, "{name} does not resolve to itself");
        }
        // "display" alone is the message command, as in tmux.
        assert!(matches!(p("display hi"), Cmd::DisplayMessage { .. }));
        // -t names the pane the format is answered for; -p and -c x are
        // taken (with -c's value) and never end up in the message.
        match p("display-message -p -c c0 -t small:0 '#{pane_width}'") {
            Cmd::DisplayMessage { msg, target: Some(t) } => {
                assert_eq!(msg, "#{pane_width}");
                assert_eq!(t, Target::parse("small:0"));
            }
            other => panic!("{other:?}"),
        }
        assert!(parse_line("display-message -t").unwrap_err().contains("-t"));
        assert!(parse_line("displ hi").unwrap_err().contains("ambiguous"));
    }

    #[test]
    fn unknown_command() {
        assert!(parse_line("frobnicate").is_err());
        assert_eq!(parse_line("").unwrap(), None);
    }

    /// `link-allow` is one of two levels, `--full` (with `--lan` for any
    /// network) or `--none`; the last of the two words wins; written back
    /// it reads the same. The five permissions of 0.55 say what took their
    /// place. `link-share` takes targets here; `link-unshare` those or
    /// `--all`.
    #[test]
    fn link_view_and_keys_read_and_print_back() {
        for line in [
            "link-view 10.0.0.1:7681/%5",
            "link-view 10.0.0.1:7681/%5 -s '3 80x24 false'",
            r#"link-keys 10.0.0.1:7681/%5 '[{"down":true,"repeat":1,"vk":0,"sc":0,"ch":97,"ctrl":0}]'"#,
        ] {
            let cmd = parse_line(line).unwrap().unwrap();
            assert_eq!(parse_line(&cmd.to_string()).unwrap().unwrap(), cmd, "{line}");
        }
        match parse_line("link-view -s x 10.0.0.1:7681/%5").unwrap().unwrap() {
            Cmd::LinkView { since, .. } => assert_eq!(since.as_deref(), Some("x"), "-s before the pane too"),
            other => panic!("{other:?}"),
        }
        assert!(parse_line("link-view %5").unwrap_err().contains("host:port/pane"));
        assert!(parse_line("link-view 10.0.0.1:7681/%5 extra").unwrap_err().contains("unexpected"));
        assert!(parse_line("link-view 10.0.0.1:7681/%5 -x").is_err());
        assert!(parse_line("link-keys 10.0.0.1:7681/%5 'not json'").unwrap_err().contains("key records"));
        assert!(parse_line("link-keys 10.0.0.1:7681/%5").unwrap_err().contains("keys"));
    }

    #[test]
    fn link_attach_and_the_client_forms_read_and_print_back() {
        for line in [
            "link-attach 10.0.0.1:7681 -x 120 -y 40",
            "link-attach 10.0.0.1:7681 -t work -x 120 -y 40",
            "link-view 10.0.0.1:7681 -c 2147483648 -x 120 -y 40",
            "link-view 10.0.0.1:7681 -c 2147483648 -x 120 -y 40 -s '9 120x40 false'",
            "link-view 10.0.0.1:7681 -c 7",
            r#"link-keys 10.0.0.1:7681 -c 7 '[{"down":true,"repeat":1,"vk":0,"sc":0,"ch":97,"ctrl":0}]'"#,
        ] {
            let cmd = parse_line(line).unwrap().unwrap();
            assert_eq!(parse_line(&cmd.to_string()).unwrap().unwrap(), cmd, "{line}");
        }
        // Flags in any place.
        match parse_line("link-attach -x 80 -t work 10.0.0.1:7681 -y 24").unwrap().unwrap() {
            Cmd::LinkAttach { addr, session, size } => {
                assert_eq!((addr.as_str(), session.as_deref(), size), ("10.0.0.1:7681", Some("work"), (80, 24)));
            }
            other => panic!("{other:?}"),
        }
        let err = |line: &str| parse_line(line).unwrap_err();
        assert!(err("link-attach 10.0.0.1:7681").contains("-x and -y required"));
        assert!(err("link-attach 10.0.0.1:7681 -x 80").contains("go together"));
        assert!(err("link-attach 10.0.0.1:7681 -x 0 -y 24").contains("a size"));
        assert!(err("link-attach 10.0.0.1:7681/%5 -x 80 -y 24").contains("not host:port"));
        assert!(err("link-attach 10.0.0.1:7681 extra -x 80 -y 24").contains("unexpected"));
        assert!(err("link-attach 10.0.0.1:7681 -s x -x 80 -y 24").contains("-s"), "no -s on attach");
        // A client is on a machine, not a pane; a pane is seen at its size.
        assert!(err("link-view 10.0.0.1:7681/%5 -c 7").contains("not host:port"));
        assert!(err("link-view 10.0.0.1:7681 -c x").contains("a number"));
        assert!(err("link-view 10.0.0.1:7681/%5 -x 80 -y 24").contains("go with -c"));
        assert!(err("link-keys 10.0.0.1:7681 '[]'").contains("host:port/pane"), "no -c: a pane");
        assert!(err("link-keys 10.0.0.1:7681 -c 7 -x 80 '[]'").contains("-x"), "no size on keys");
    }

    #[test]
    fn link_allow_is_a_level_and_share_takes_targets() {
        let allow = |line: &str| match parse_line(line).unwrap().unwrap() {
            Cmd::LinkAllow { full, lan, .. } => (full, lan),
            other => panic!("{other:?}"),
        };
        assert_eq!(allow("link-allow 10.0.0.1:7681 --full"), (true, false));
        assert_eq!(allow("link-allow 10.0.0.1:7681 --full --lan"), (true, true));
        assert_eq!(allow("link-allow 10.0.0.1:7681 --lan --full"), (true, true));
        assert_eq!(allow("link-allow 10.0.0.1:7681 --none"), (false, false));
        assert_eq!(allow("link-allow 10.0.0.1:7681 --full --none"), (false, false), "the last wins");
        for line in [
            "link-allow 10.0.0.1:7681 --full",
            "link-allow 10.0.0.1:7681 --full --lan",
            "link-allow 10.0.0.1:7681 --none",
        ] {
            assert_eq!(parse_line(line).unwrap().unwrap().to_string(), line);
        }
        assert!(parse_line("link-allow 10.0.0.1:7681").unwrap_err().contains("--full"));
        assert!(parse_line("link-allow 10.0.0.1:7681 --none --lan").unwrap_err().contains("--lan goes with --full"));
        for old in ["--shell", "--no-screen", "--panes", "--push", "--no-agents", "--all"] {
            let e = parse_line(&format!("link-allow 10.0.0.1:7681 {old}")).unwrap_err();
            assert!(e.contains("two levels") && e.contains("link share"), "{old}: {e}");
        }
        let share = |line: &str| match parse_line(line).unwrap().unwrap() {
            Cmd::LinkShare { targets, share, .. } => (targets, share),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            share("link-share 10.0.0.1:7681 work work:logs %worker"),
            (vec!["work".into(), "work:logs".into(), "%worker".into()], true)
        );
        assert_eq!(share("link-unshare 10.0.0.1:7681 work"), (vec!["work".into()], false));
        assert_eq!(share("link-unshare 10.0.0.1:7681 --all"), (vec![], false));
        for line in [
            "link-share 10.0.0.1:7681 work %worker",
            "link-unshare 10.0.0.1:7681 --all",
            "link-unshare 10.0.0.1:7681 work:logs",
        ] {
            assert_eq!(parse_line(line).unwrap().unwrap().to_string(), line);
        }
        assert!(parse_line("link-share 10.0.0.1:7681").unwrap_err().contains("what to share"));
        assert_eq!(
            parse_line("link-share 10.0.0.1:7681 --all").unwrap().unwrap().to_string(),
            "link-share 10.0.0.1:7681 --all"
        );
        assert!(parse_line("link-share 10.0.0.1:7681 work --all").unwrap_err().contains("or --all"));
        assert!(parse_line("link-share 10.0.0.1:7681").unwrap_err().contains("or --all"), "nothing named");
        assert!(parse_line("link-unshare 10.0.0.1:7681").unwrap_err().contains("or --all"));
        assert!(parse_line("link-unshare 10.0.0.1:7681 work --all").unwrap_err().contains("or --all"));
        assert!(parse_line("link-share 10.0.0.1:7681 10.0.0.2:7681/%7").unwrap_err().contains("another machine"));
    }

    /// A secret's value never stays in a command line kept: set, appended,
    /// by a short name, after a `;`, in a line that does not read; a line
    /// with no secret comes back as it was, byte for byte.
    #[test]
    fn a_kept_line_holds_no_secret() {
        for (line, want) in [
            ("set -g feishu-app-secret abc123", "set-option feishu-app-secret (set)"),
            ("set -g feishu-app-s abc123", "set-option feishu-app-secret (set)"),
            ("set-option -g done-webhook-secret \"a b c\"", "set-option done-webhook-secret (set)"),
            ("set -ga feishu-app-secret abc123", "set-option -a feishu-app-secret (set)"),
            ("new -d -s x ; set -g feishu-app-secret abc123", "new -d -s x ; set-option feishu-app-secret (set)"),
            ("set -g feishu-app-secret \"abc123", "set -g feishu-app-secret (set)"),
            // Ambiguous (feishu-app-id or -secret): refused, but kept without it.
            ("set -g feishu-app abc123", "set -g feishu-app (set)"),
            // An environment variable that looks like a secret, the table's
            // or a pane's, or given where a pane is made.
            ("setenv GITHUB_TOKEN abc123", "set-environment -g GITHUB_TOKEN (set)"),
            ("set-environment -t %3 MY_PASS \"a b c\"", "set-environment -t %3 MY_PASS (set)"),
            ("neww -e EDITOR=vim -e API_KEY=abc123 vim", "new-window -e EDITOR=vim -e API_KEY=(set) vim"),
            ("splitw -e DB=postgres://u:abc123@h/db", "split-window -v -e DB=(set)"),
            // A webhook's address: its host, not the token in its path.
            ("set -g done-webhook https://h.example/hook/abc123", "set-option done-webhook https://h.example/…"),
            ("set -g done-webhook \"https://h.example/abc123", "set -g done-webhook (set)"),
        ] {
            let kept = redact_secrets(line);
            assert_eq!(kept, want, "{line}");
            assert!(!kept.contains("abc123") && !kept.contains("a b c"), "{line}");
        }
        for line in [
            "set -g mouse on",
            "set -g feishu-app-id cli_x",
            "send-message --to %1 feishu-app-secret abc",
            "x \"y",
            "setenv EDITOR vim",
            "setenv -u GITHUB_TOKEN",
            "neww -e EDITOR=vim",
            "set -g done-webhook https://h.example",
        ] {
            assert_eq!(redact_secrets(line), line, "no secret set: as it was");
        }
    }

    /// `set -u` puts an option back to its default, which it never did:
    /// `-u` was dropped like `-g`, and `set -gu mouse` flipped the mouse.
    #[test]
    fn set_u_is_back_to_the_default_and_takes_a_name_alone() {
        let p = |line: &str| parse_line(line).unwrap().unwrap();
        assert_eq!(p("set -gu mouse"), Cmd::UnsetOption { name: "mouse".into() });
        assert_eq!(p("set-option -ug hist"), Cmd::UnsetOption { name: "history-limit".into() }, "a short name");
        assert_eq!(p("set -u @mine"), Cmd::UnsetOption { name: "@mine".into() });
        assert_eq!(
            p("setw -u sync"),
            Cmd::SetOption { name: "synchronize-panes".into(), value: "off".into(), append: false, target: None },
            "a window's synchronize-panes: off"
        );
        // Without -u nothing changed.
        assert_eq!(
            p("set -g mouse"),
            Cmd::SetOption { name: "mouse".into(), value: String::new(), append: false, target: None }
        );
        for bad in ["set -gu mouse on", "set -gau status-right x"] {
            assert!(parse_line(bad).unwrap_err().contains("-u takes an option's name alone"), "{bad}");
        }
        assert_eq!(
            p("save-settings hist mouse"),
            Cmd::SettingsSave { names: vec!["history-limit".into(), "mouse".into()], keys: false }
        );
        assert_eq!(p("save-settings -k"), Cmd::SettingsSave { names: vec![], keys: true });
        assert!(parse_line("save-settings").unwrap_err().contains("name the options"));
        assert!(parse_line("save-settings no-such-option").is_err());
        assert!(parse_line("reload-settings now").is_err());
        assert!(parse_line("show-settings -x").is_err());
        assert_eq!(p("rebind-key -s c C-n"), Cmd::RebindKey { from: "c".into(), to: "C-n".into(), swap: true });
        for bad in ["rebind-key", "rebind-key c", "rebind-key c NoSuchKey", "rebind-key c x y", "rebind-key -x c d"] {
            assert!(parse_line(bad).is_err(), "{bad}");
        }
    }

    /// `board-pick`: a page from 1 to 9 and one word for the row; nothing
    /// else is taken.
    #[test]
    fn board_pick_takes_a_page_and_one_row() {
        let place = |line: &str| match parse_line(line).unwrap().unwrap() {
            Cmd::BoardPick { place } => place,
            other => panic!("{other:?}"),
        };
        assert_eq!(place("board-pick"), None);
        assert_eq!(place("board-pick 3"), Some((3, String::new())));
        assert_eq!(place("board-pick 1 %7"), Some((1, "%7".into())));
        assert_eq!(place("board-pick 9 x"), Some((9, "x".into())));
        let long = "x".repeat(BOARD_ROW_MOST);
        assert_eq!(place(&format!("board-pick 1 {long}")), Some((1, long.clone())));
        for (line, why) in [
            ("board-pick 0", "not a page"),
            ("board-pick 10", "not a page"),
            ("board-pick one", "not a page"),
            ("board-pick -1", "not a page"),
            ("board-pick 1 %7 more", "unexpected argument"),
            ("board-pick 1 \"a b\"", "one word"),
            (&format!("board-pick 1 {long}x"), "one word"),
        ] {
            let e = parse_line(line).unwrap_err();
            assert!(e.contains(why), "{line}: {e}");
        }
    }
}
