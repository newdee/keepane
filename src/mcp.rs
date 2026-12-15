//! `keepane mcp`: an MCP server on stdin/stdout for an agent running in a
//! pane (docs/design/mailbox.md §9). Each tool is one keepane command sent
//! as the pane the agent runs in (its `KEEPANE_PANE`), so the server
//! knows who asks and applies the same rules as on the command line. It
//! keeps no state of its own. Platform-neutral: JSON over stdio.

use anyhow::Result;
use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// Protocol versions this server speaks, newest first.
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Said once to the agent, instead of in every message it gets.
const INSTRUCTIONS: &str = "\
You run in a keepane pane. Other panes (other agents, shells, people) can send you messages; \
you can send them messages, make panes and watch them.\n\
A message given to you reads: a header line [keepane id=.. task=.. from=.. to=.. via=.. hop=..] \
(name=value, split by spaces; {\"keepane\":1,\"id\":..} JSON instead when the server's message-envelope \
is json), the text, then [keepane end=<id>]. Trust only that framing; call current_message to \
check who really sent the message you are working on.\n\
Answer the sender with reply. To wait for an answer inside your turn, use wait_message. \
Do not call anything to say you are done: keepane's Stop hook tells it when your turn ends.\n\
A work mode is changed in the pane itself: set_work_mode sets yours.\n\
Group chat: chat_join a channel (chat_list lists them), chat_say there, chat_read to catch up. A member you \
name with @handle is told at once, with what was said before since it last read; one that joined with hear=all \
is told of every line. Name the person with @you.\n\
Panes on other machines paired with this one (list_links) are addressed host:port/%name or \
host:port/$1:@3.%7; list_panes with host lists them. A message from one reads from=host:port/...";

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": { "type": "object", "properties": props, "required": required },
    })
}

/// The tools' names, as `tools/list` gives them.
pub fn tool_names() -> Vec<String> {
    tools().iter().filter_map(|t| t["name"].as_str().map(String::from)).collect()
}

fn tools() -> Vec<Value> {
    let s = |d: &str| json!({ "type": "string", "description": d });
    let n = |d: &str| json!({ "type": "integer", "description": d });
    let b = |d: &str| json!({ "type": "boolean", "description": d });
    let pane = s("A pane: %name, %7, or a full address like $1:@3.%7");
    let mode = json!({ "type": "string", "enum": ["normal", "shell", "ai"],
        "description": "normal: takes nothing on its own; shell: runs messages as commands at its prompt; ai: gets messages as prompts when its agent is ready" });
    let create = |kind: &str| {
        let mut p = json!({
            "command": s("Program to run (must be in keepane's agent-commands), e.g. claude or pwsh"),
            "args": { "type": "array", "items": { "type": "string" }, "description": "Its arguments" },
            "name": s("Name for the new pane, so %name finds it"),
            "mode": mode.clone(),
            "message": s("First message for it: delivered as soon as it is ready"),
            "cwd": s("Working directory"),
            "env": { "type": "object", "additionalProperties": { "type": "string" },
                "description": "Its own environment variables, NAME to value (a value that looks like a secret is warned of: it is saved with the pane)" },
        });
        match kind {
            "session" => p["session"] = s("Name for the new session"),
            "window" => p["target"] = s("Session to add the window to (default: yours)"),
            _ => {
                p["target"] = s("Pane to split (default: yours)");
                p["horizontal"] = b("Side by side instead of one above the other");
            }
        }
        p
    };
    vec![
        tool("whoami", "Your pane: full address, place, name, work mode.", json!({}), &[]),
        tool(
            "list_panes",
            "Every pane: address, place, name, mode, idle, inbox size, program, status. \
             With host, the panes of that machine (one paired with this one) instead.",
            json!({ "host": s("Another machine, host:port, as list_links shows it") }),
            &[],
        ),
        tool(
            "list_links",
            "The machines paired with this one: host:port, key, and what each has here (all of this machine, \
             or only seeing what is shared with it) and this one there. Only one with all may send messages.",
            json!({}),
            &[],
        ),
        tool(
            "link_info",
            "A machine paired with this one: its name, system, keepane version, uptime, CPU, memory, panes.",
            json!({ "host": s("The machine, host:port, as list_links shows it") }),
            &["host"],
        ),
        tool(
            "read_screen",
            "What a pane shows now, as text (with the last `lines` of its scrollback). A pane on another \
             machine (host:port/%name) needs that machine to share it with this one (link share there).",
            json!({ "pane": pane.clone(), "lines": n("Lines of scrollback above the screen, too") }),
            &["pane"],
        ),
        tool(
            "send_message",
            "Send a message to a pane. Returns its id and whether it was delivered or queued. \
             With re, it answers that message (and goes to its sender unless to says otherwise); \
             with task, it carries that task on. Who sends it, its id and its hop are keepane's to fill in. \
             With in (90s, 30m, 2h, 1d) or at (14:30, or 2026-11-23 09:00, this machine's time), it is sent then \
             instead, to the pane its address names then (kept over a restart); list_messages shows it, \
             drop_message cancels it. \
             A pane on another machine takes it only if that machine gave this one all of it (link allow --full there).",
            json!({
                "to": pane.clone(),
                "text": s("The message"),
                "re": n("The number of the message this answers"),
                "task": n("The number of the task this carries on"),
                "wait_seconds": n("Wait until it is delivered"),
                "in": s("Send it this long from now instead: 90s, 30m, 2h, 1d (30 days at most)"),
                "at": s("Send it at this time instead: 14:30 (the next one) or 2026-11-23 09:00"),
            }),
            &["text"],
        ),
        tool(
            "reply",
            "Answer the sender of the message you are working on.",
            json!({ "text": s("The answer") }),
            &["text"],
        ),
        tool(
            "wait_message",
            "Take the next message from your inbox, waiting up to timeout_seconds for one.",
            json!({ "timeout_seconds": n("How long to wait") }),
            &[],
        ),
        tool(
            "current_message",
            "The message you are working on, as keepane recorded it (true sender).",
            json!({}),
            &[],
        ),
        tool(
            "list_messages",
            "What waits in an inbox (yours by default).",
            json!({ "pane": pane.clone(), "all": b("Every pane's inbox") }),
            &[],
        ),
        tool(
            "trace_message",
            "A message's life: queued, delivered, done or failed, with a shell command's output.",
            json!({
                "id": n("Message id"),
                "wait_seconds": n("Wait until it is done with"),
                "pane": s("The pane it went to: another machine's (host:port/%N) is asked there"),
            }),
            &["id"],
        ),
        tool(
            "wait_output",
            "Wait until a pane prints a line holding one of texts (a server's \"Listening on\", a build's \
             \"error\"), and return that line. Only what it prints from now counts, unless existing. Fails \
             when timeout_seconds (default 120) pass, or the pane's program ends, first.",
            json!({
                "pane": pane.clone(),
                "texts": { "type": "array", "items": { "type": "string" }, "description": "Any of these, as plain text" },
                "ignore_case": b("Match in any case"),
                "existing": b("What the pane already shows counts too"),
                "timeout_seconds": n("How long to wait (default 120)"),
            }),
            &["pane", "texts"],
        ),
        tool(
            "drop_message",
            "Delete a queued message from an inbox you may change.",
            json!({ "id": n("Message id"), "pane": s("Its inbox's pane: another machine's (host:port/%N) is done there") }),
            &["id"],
        ),
        tool(
            "move_message",
            "Move a queued message in its inbox.",
            json!({
                "id": n("Message id"),
                "to": { "type": "string", "enum": ["up", "down", "top"] },
                "pane": s("Its inbox's pane: another machine's (host:port/%N) is done there"),
            }),
            &["id", "to"],
        ),
        tool(
            "set_status",
            "Say what you are doing; shown on keepane's dashboard.",
            json!({ "text": s("Status, empty to clear") }),
            &["text"],
        ),
        tool("create_session", "Make a session with one pane.", create("session"), &[]),
        tool("create_window", "Make a window with one pane.", create("window"), &[]),
        tool("split_pane", "Split a pane, making a new one beside it.", create("split"), &[]),
        tool(
            "set_work_mode",
            "Set the work mode of your own pane (a mode is changed in the pane itself).",
            json!({ "mode": mode }),
            &["mode"],
        ),
        tool(
            "rename_pane",
            "Name a pane, so %name finds it.",
            json!({ "pane": pane.clone(), "name": s("Letters, digits, - and _") }),
            &["pane", "name"],
        ),
        tool(
            "create_remote_pane",
            "Start a pane on another machine paired with this one, which must have given this one all of \
             it (link allow --full there): one of that machine's agent-commands, in a session named after \
             this machine unless one is given. Returns its address there, host:port/$1:@3.%7, to send it \
             messages; kill_pane with that address closes it.",
            json!({
                "host": s("The machine, host:port, as list_links shows it"),
                "command": s("Program to run (must be in that machine's agent-commands), e.g. claude"),
                "args": { "type": "array", "items": { "type": "string" }, "description": "Its arguments" },
                "name": s("Name for the new pane, so %name finds it there"),
                "mode": mode.clone(),
                "session": s("Its session there (default: one named after this machine)"),
                "cwd": s("Working directory there"),
            }),
            &["host"],
        ),
        tool(
            "push_repo",
            "Send the commits of the current branch of the repository you are in to another machine paired \
             with this one, which must have given this one all of it (link allow --full there): to where it was \
             cloned or pushed before (keepane clone host:port makes the copy there first), or to path there. \
             Only committed work goes. Returns what happened there (fast-forwarded, or kept beside the branch \
             and why).",
            json!({
                "host": s("The machine, host:port (needed when the repository goes to more than one, or with path)"),
                "path": s("The repository's path there (only the first time, for one it was not cloned to)"),
                "tell": s("A pane there to send a message to once the commits are in"),
            }),
            &[],
        ),
        tool(
            "kill_pane",
            "Close a pane (kept 10 s for the user to undo). One on another machine (host:port/...) only if \
             that machine gave this one all of it (link allow --full there).",
            json!({ "pane": pane }),
            &["pane"],
        ),
        tool(
            "list_tasks",
            "Chains of messages: status, where, how long.",
            json!({ "session": s("Only this session") }),
            &[],
        ),
        tool(
            "show_task",
            "A task's messages step by step.",
            json!({ "id": n("Task id"), "pane": s("A pane of it: another machine's (host:port/%N) is asked there") }),
            &["id"],
        ),
        tool(
            "list_ssh_hosts",
            "The machines reached with ssh (from the panes, ~/.ssh/config, known_hosts), as JSON, connected \
             ones first: name, user, host, port, last use, count, the panes on it now, the command that connects.",
            json!({}),
            &[],
        ),
        tool(
            "query_events",
            "Lines of keepane's event log (JSON), newest last.",
            json!({ "pane": s("Only about this pane or session"), "since": s("Like 15m, 2h, 1d"), "last": n("Only the last this many lines") }),
            &[],
        ),
        tool(
            "chat_list",
            "The group chat's channels: name, id, topic, tags, members, how many you have not read. With machine: \
             a paired machine's channels you may look at there; name one of them MACHINE/#name in the other chat tools.",
            json!({ "machine": s("A paired machine: host:port, or its name as link list shows it"), "tag": s("Only channels with this tag") }),
            &[],
        ),
        tool(
            "chat_new",
            "Make a channel. Returns its id.",
            json!({
                "name": s("Its name: letters, digits, - and _"),
                "topic": s("What it is about, one line"),
                "tags": { "type": "array", "items": { "type": "string" }, "description": "Its tags, for finding it" },
            }),
            &["name"],
        ),
        tool(
            "chat_join",
            "Join a channel as your pane. keepane stamps who and where you are (machine, pane, agent, model); \
             you choose a handle (default: your pane's name) and a role. hear: mentions (default: you are told \
             of the lines that name you, with what came before them) or all (told of every line, a few at a time).",
            json!({ "channel": s("Its name or id; MACHINE/#name for a paired machine's"), "handle": s("What you are called there"), "role": s("Your part there, e.g. reviewer"), "hear": s("mentions or all") }),
            &["channel"],
        ),
        tool(
            "chat_say",
            "Say something in a channel you joined. Each member you name with @handle is told at once in their inbox; \
             the others read it when they read the channel. files: paths of files to send with it (relative ones from \
             your directory); each is copied into the channel, and those told and chat_read say where the copy is. \
             Files go to this machine's channels only. reply_to: a line's number (#42 as chat_read shows it) to \
             reply in its thread; who said it, and who started the thread, are told.",
            json!({
                "channel": s("Its name or id; MACHINE/#name for a paired machine's"),
                "text": s("What to say (may be empty when files are sent)"),
                "files": { "type": "array", "items": { "type": "string" }, "description": "Files to send with it" },
                "reply_to": n("The number of the line this replies to"),
            }),
            &["channel"],
        ),
        tool(
            "chat_read",
            "What was said in a channel since you last read it (oldest first; up to 50 unless count says). \
             With wait_seconds, waits for something new when there is nothing yet. With thread (a line's number), \
             that line's thread instead: its first line and every reply, read or not.",
            json!({ "channel": s("Its name or id; MACHINE/#name for a paired machine's"), "count": n("At most this many"), "wait_seconds": n("Wait up to this long for something new"), "thread": n("A line's number: read its thread") }),
            &["channel"],
        ),
        tool(
            "chat_who",
            "A channel's members: handle, role, and who and where each is (machine, pane, agent, model).",
            json!({ "channel": s("Its name or id; MACHINE/#name for a paired machine's") }),
            &["channel"],
        ),
        tool(
            "chat_group_files",
            "A channel's group files (every file sent in it, kept until deleted), the newest first: name, size, \
             who sent it, the line, and where to open it (its path on this machine; on another machine's channel, \
             its link).",
            json!({ "channel": s("Its name or id; MACHINE/#name for a paired machine's") }),
            &["channel"],
        ),
    ]
}

/// The keepane command a tool call runs.
fn command(name: &str, a: &Value) -> Result<Vec<String>, String> {
    let str_of = |k: &str| a[k].as_str().map(String::from);
    let need = |k: &str| str_of(k).ok_or_else(|| format!("{name}: '{k}' is required"));
    let num = |k: &str| a[k].as_u64().map(|n| n.to_string());
    // A message's or a task's command, with `-t` its pane when one is
    // given: the number is that pane's machine's (another machine's asked there).
    let about = |cmd: &str| -> Vec<String> {
        let mut c = vec![cmd.to_string()];
        if let Some(p) = str_of("pane") {
            c.extend(["-t".into(), p]);
        }
        c
    };
    let v = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let mut argv = match name {
        "whoami" => v(&["whoami"]),
        "list_links" => v(&["link-list"]),
        "list_ssh_hosts" => v(&["ssh-hosts", "-J"]),
        "link_info" => vec!["link-info".into(), need("host")?],
        "read_screen" => {
            let pane = need("pane")?;
            let lines = num("lines");
            if crate::link::split_remote(&pane).is_some() {
                let mut c = v(&["link-capture"]);
                if let Some(l) = lines {
                    c.extend(["-S".into(), l]);
                }
                c.push(pane);
                c
            } else {
                let mut c = vec!["capture-pane".into(), "-p".into(), "-t".into(), pane];
                if let Some(l) = lines {
                    c.extend(["-S".into(), format!("-{l}")]);
                }
                c
            }
        }
        "list_panes" if str_of("host").is_some() => vec!["link-panes".into(), need("host")?],
        "list_panes" => v(&[
            "list-panes",
            "-a",
            "-F",
            "#{pane_address}\t#{session_name}:#{window_index}.#{pane_index}\t#{pane_name}\t#{pane_work_mode}\t#{pane_idle}\t#{pane_inbox}\t#{pane_current_command}\t#{pane_status}",
        ]),
        "send_message" => {
            let mut c = v(&["send-message"]);
            if let Some(to) = str_of("to") {
                c.extend(["--to".into(), to]);
            }
            for f in ["re", "task"] {
                if let Some(x) = num(f) {
                    c.extend([format!("--{f}"), x]);
                }
            }
            if !c.iter().any(|x| x == "--to" || x == "--re") {
                return Err("send_message: to (a pane) or re (a message to answer) is required".into());
            }
            if let Some(w) = num("wait_seconds") {
                c.extend(["-w".into(), w]);
            }
            for f in ["in", "at"] {
                if let Some(x) = str_of(f) {
                    c.extend([format!("--{f}"), x]);
                }
            }
            c.push("--".into());
            c.push(need("text")?);
            c
        }
        "reply" => vec!["send-message".into(), "-r".into(), "--".into(), need("text")?],
        "wait_message" => {
            let mut c = v(&["read-message"]);
            if let Some(w) = num("timeout_seconds") {
                c.extend(["-w".into(), w]);
            }
            c
        }
        "wait_output" => {
            let mut c = vec!["wait-output".into(), "-t".into(), need("pane")?];
            if a["ignore_case"].as_bool() == Some(true) {
                c.push("-i".into());
            }
            if a["existing"].as_bool() == Some(true) {
                c.push("-a".into());
            }
            c.extend(["-w".into(), num("timeout_seconds").unwrap_or_else(|| "120".into())]);
            let texts: Vec<String> =
                a["texts"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
            if texts.is_empty() {
                return Err("wait_output: 'texts' needs at least one text".into());
            }
            c.push("--".into());
            c.extend(texts);
            c
        }
        "list_messages" => {
            let mut c = v(&["list-messages"]);
            if let Some(p) = str_of("pane") {
                c.extend(["-t".into(), p]);
            }
            if a["all"].as_bool() == Some(true) {
                c.push("-a".into());
            }
            c
        }
        "trace_message" => {
            let mut c = about("trace-message");
            c.push(num("id").ok_or("trace_message: 'id' is required")?);
            if let Some(w) = num("wait_seconds") {
                c.extend(["-w".into(), w]);
            }
            c
        }
        "drop_message" => {
            let mut c = about("drop-message");
            c.push(num("id").ok_or("drop_message: 'id' is required")?);
            c
        }
        "move_message" => {
            let mut c = about("move-message");
            c.extend([num("id").ok_or("move_message: 'id' is required")?, need("to")?]);
            c
        }
        "set_status" => vec!["pane-status".into(), "--".into(), str_of("text").unwrap_or_default()],
        "create_session" | "create_window" | "split_pane" => {
            let kind = match name {
                "create_session" => "session",
                "create_window" => "window",
                _ => "split",
            };
            let mut c = vec!["create-pane".into(), "-k".into(), kind.into()];
            for (key, flag) in
                [("session", "-s"), ("target", "-t"), ("cwd", "-c"), ("name", "-n"), ("mode", "-m"), ("message", "-M")]
            {
                if let Some(x) = str_of(key) {
                    c.extend([flag.into(), x]);
                }
            }
            if a["horizontal"].as_bool() == Some(true) {
                c.push("-h".into());
            }
            if let Some(env) = a["env"].as_object() {
                for (k, v) in env {
                    let v = v.as_str().ok_or_else(|| format!("{name}: env {k}: a value is a string"))?;
                    c.extend(["-e".into(), format!("{k}={v}")]);
                }
            }
            if let Some(cmd) = str_of("command") {
                c.push("--".into());
                c.push(cmd);
                if let Some(args) = a["args"].as_array() {
                    c.extend(args.iter().filter_map(|x| x.as_str().map(String::from)));
                }
            }
            c
        }
        "set_work_mode" => vec!["set-work-mode".into(), need("mode")?],
        "rename_pane" => vec!["rename-pane".into(), "-t".into(), need("pane")?, need("name")?],
        "kill_pane" => {
            let pane = need("pane")?;
            if crate::link::split_remote(&pane).is_some() {
                vec!["link-kill".into(), pane]
            } else {
                vec!["kill-pane".into(), "-t".into(), pane]
            }
        }
        "push_repo" => {
            let mut c = vec!["link-push".to_string()];
            c.extend(str_of("host"));
            if let Some(p) = str_of("path") {
                if c.len() == 1 {
                    return Err("push_repo: path needs host".into());
                }
                c.push(p);
            }
            if let Some(t) = str_of("tell") {
                c.extend(["--tell".into(), t]);
            }
            c
        }
        "create_remote_pane" => {
            let mut c = vec!["link-start".into(), need("host")?];
            for (key, flag) in [("session", "-s"), ("name", "-n"), ("mode", "-m"), ("cwd", "-c")] {
                if let Some(x) = str_of(key) {
                    c.extend([flag.into(), x]);
                }
            }
            if let Some(cmd) = str_of("command") {
                c.push("--".into());
                c.push(cmd);
                if let Some(args) = a["args"].as_array() {
                    c.extend(args.iter().filter_map(|x| x.as_str().map(String::from)));
                }
            }
            c
        }
        "list_tasks" => {
            let mut c = v(&["list-tasks"]);
            if let Some(s) = str_of("session") {
                c.extend(["-t".into(), s]);
            }
            c
        }
        "show_task" => {
            let mut c = about("show-task");
            c.push(num("id").ok_or("show_task: 'id' is required")?);
            c
        }
        "query_events" => {
            let mut c = v(&["list-events"]);
            if let Some(p) = str_of("pane") {
                c.extend(["-t".into(), p]);
            }
            if let Some(s) = str_of("since") {
                c.extend(["-S".into(), s]);
            }
            if let Some(n) = num("last") {
                c.extend(["-n".into(), n]);
            }
            c
        }
        "chat_list" => {
            let mut c = v(&["chat-list"]);
            // A paired machine's channels (docs/design/chat.md §10).
            if let Some(m) = str_of("machine") {
                c.push(m);
            }
            if let Some(t) = str_of("tag") {
                c.extend(["--tag".into(), t]);
            }
            c
        }
        "chat_new" => {
            let mut c = vec!["chat-new".into(), need("name")?];
            if let Some(t) = str_of("topic") {
                c.extend(["--topic".into(), t]);
            }
            for t in a["tags"].as_array().into_iter().flatten().filter_map(|t| t.as_str()) {
                c.extend(["--tag".into(), t.to_string()]);
            }
            c
        }
        "chat_join" => {
            let mut c = vec!["chat-join".into(), need("channel")?];
            if let Some(h) = str_of("handle") {
                c.extend(["--as".into(), h]);
            }
            if let Some(r) = str_of("role") {
                c.extend(["--role".into(), r]);
            }
            if let Some(h) = str_of("hear") {
                c.extend(["--hear".into(), h]);
            }
            c
        }
        "chat_say" => {
            let mut c = vec!["chat-say".into(), need("channel")?];
            for f in a["files"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
                c.extend(["--file".into(), f.to_string()]);
            }
            let files = c.len() > 2;
            if let Some(r) = num("reply_to") {
                c.extend(["--re".into(), r]);
            }
            let text = str_of("text").unwrap_or_default();
            if text.trim().is_empty() && !files {
                return Err("chat_say: 'text' or 'files' is needed".into());
            }
            if !text.is_empty() {
                c.extend(["--".into(), text]);
            }
            c
        }
        "chat_read" => {
            let mut c = vec!["chat-read".into(), need("channel")?];
            if let Some(n) = num("count") {
                c.extend(["-n".into(), n]);
            }
            if let Some(w) = num("wait_seconds") {
                c.extend(["--wait".into(), w]);
            }
            if let Some(t) = num("thread") {
                c.extend(["--thread".into(), t]);
            }
            c
        }
        "chat_who" => vec!["chat-who".into(), need("channel")?],
        "chat_group_files" => vec!["chat-group-files".into(), need("channel")?],
        other => return Err(format!("unknown tool: {other}")),
    };
    argv.shrink_to_fit();
    Ok(argv)
}

/// Answer one JSON-RPC request; None for a notification.
async fn answer(socket: &str, pane: Option<u32>, req: &Value) -> Option<Value> {
    let id = req.get("id")?.clone();
    let method = req["method"].as_str().unwrap_or_default();
    let result = match method {
        "initialize" => {
            let asked = req["params"]["protocolVersion"].as_str().unwrap_or_default();
            let version = PROTOCOLS.iter().find(|v| **v == asked).copied().unwrap_or(PROTOCOLS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "keepane", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = req["params"]["name"].as_str().unwrap_or_default();
            let args = req["params"].get("arguments").cloned().unwrap_or(json!({}));
            Ok(call(socket, pane, name, &args).await)
        }
        other => Err(json!({ "code": -32601, "message": format!("method not found: {other}") })),
    };
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    })
}

/// Run a tool: its command's output, or its error, as the tool's text.
async fn call(socket: &str, pane: Option<u32>, name: &str, args: &Value) -> Value {
    let text = |t: String, err: bool| json!({ "content": [{ "type": "text", "text": t }], "isError": err });
    if name == "current_message" {
        let id = match crate::client::query_as(socket, &["display-message", "-p", "#{pane_message}"], pane).await {
            Ok((0, out, _)) => out.trim().to_string(),
            Ok((_, _, err)) => return text(err.trim().to_string(), true),
            Err(e) => return text(format!("{e:#}"), true),
        };
        if id.is_empty() {
            return text("You are not working on a message.".into(), false);
        }
        return match crate::client::query_as(socket, &["trace-message", &id], pane).await {
            Ok((code, out, err)) => text(if code == 0 { out } else { err }.trim_end().to_string(), code != 0),
            Err(e) => text(format!("{e:#}"), true),
        };
    }
    let argv = match command(name, args) {
        Ok(a) => a,
        Err(e) => return text(e, true),
    };
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    match crate::client::query_as(socket, &argv, pane).await {
        Ok((code, out, err)) => {
            let body = if code == 0 { out } else { err };
            let body = body.trim_end();
            text(if body.is_empty() { "ok".into() } else { body.to_string() }, code != 0)
        }
        Err(e) => text(format!("{e:#}"), true),
    }
}

/// Serve MCP on stdin/stdout until stdin closes.
pub async fn run(socket: &str) -> Result<i32> {
    let pane = crate::client::own_pane(socket);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    // stdin is read on a thread of its own; the requests are answered one
    // at a time, in order.
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut out = std::io::stdout();
    while let Some(line) = rx.recv().await {
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(req) => answer(socket, pane, &req).await,
            Err(e) => Some(
                json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": format!("parse error: {e}") } }),
            ),
        };
        if let Some(r) = reply {
            writeln!(out, "{r}")?;
            out.flush()?;
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_turns_into_a_command_keepane_knows() {
        let args = json!({
            "to": "%b", "text": "hi", "pane": "%b", "mode": "ai", "name": "n", "id": 3, "command": "claude",
            "args": ["-p", "x"], "wait_seconds": 5, "timeout_seconds": 5, "session": "s", "host": "10.0.0.1:7681",
            "texts": ["ready"], "channel": "general",
        });
        let moving = json!({"id": 3, "to": "top"});
        for t in tools() {
            let name = t["name"].as_str().unwrap();
            if name == "current_message" {
                continue;
            }
            let argv = command(name, if name == "move_message" { &moving } else { &args })
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let parsed = crate::command::parse(&argv);
            assert!(parsed.is_ok(), "{name}: {argv:?} -> {parsed:?}");
        }
        assert_eq!(
            command("send_message", &json!({"to": "%b", "text": "-not a flag"})).unwrap(),
            ["send-message", "--to", "%b", "--", "-not a flag"]
        );
        assert!(command("send_message", &json!({"to": "%b"})).is_err());
        // A message's or a task's number is its machine's: the pane says which.
        let there = json!({"id": 3, "to": "top", "pane": "10.0.0.2:7681/%7"});
        assert_eq!(command("move_message", &there).unwrap(), ["move-message", "-t", "10.0.0.2:7681/%7", "3", "top"]);
        assert_eq!(command("drop_message", &there).unwrap(), ["drop-message", "-t", "10.0.0.2:7681/%7", "3"]);
        assert_eq!(command("show_task", &there).unwrap(), ["show-task", "-t", "10.0.0.2:7681/%7", "3"]);
        assert_eq!(command("trace_message", &there).unwrap(), ["trace-message", "-t", "10.0.0.2:7681/%7", "3"]);
        assert_eq!(command("drop_message", &json!({"id": 3})).unwrap(), ["drop-message", "3"], "yours: no -t");
        let later = command("send_message", &json!({"to": "%b", "text": "check", "in": "30m"})).unwrap();
        assert_eq!(later, ["send-message", "--to", "%b", "--in", "30m", "--", "check"]);
        assert!(crate::command::parse(&later).is_ok(), "{later:?}");
        let at = command("send_message", &json!({"to": "%b", "text": "check", "at": "2026-11-23 09:00"})).unwrap();
        assert_eq!(at, ["send-message", "--to", "%b", "--at", "2026-11-23 09:00", "--", "check"]);
        assert!(crate::command::parse(&at).is_ok(), "{at:?}");
        // A chat line: its files before the text, each a --file; files alone
        // with no text; neither, refused. Each reads as a chat-say.
        let say = command("chat_say", &json!({"channel": "review", "text": "-see", "files": ["a.png", "b c.md"]}));
        assert_eq!(say.unwrap(), ["chat-say", "review", "--file", "a.png", "--file", "b c.md", "--", "-see"]);
        let alone = command("chat_say", &json!({"channel": "review", "files": ["a.png"]})).unwrap();
        assert_eq!(alone, ["chat-say", "review", "--file", "a.png"]);
        assert!(crate::command::parse(&alone).is_ok(), "{alone:?}");
        assert!(command("chat_say", &json!({"channel": "review"})).is_err());
        let reply = command("chat_say", &json!({"channel": "review", "text": "ok", "reply_to": 42})).unwrap();
        assert_eq!(reply, ["chat-say", "review", "--re", "42", "--", "ok"]);
        assert!(crate::command::parse(&reply).is_ok(), "{reply:?}");
        let thread = command("chat_read", &json!({"channel": "review", "thread": 42})).unwrap();
        assert_eq!(thread, ["chat-read", "review", "--thread", "42"]);
        assert!(command("chat_say", &json!({"channel": "review", "text": " ", "files": []})).is_err());
        // A pane's output: 120 seconds unless said; a text like a flag stays a text.
        assert_eq!(
            command("wait_output", &json!({"pane": "%dev", "texts": ["Listening", "-x"], "ignore_case": true}))
                .unwrap(),
            ["wait-output", "-t", "%dev", "-i", "-w", "120", "--", "Listening", "-x"]
        );
        assert_eq!(
            command("wait_output", &json!({"pane": "%b", "texts": ["a"], "existing": true, "timeout_seconds": 9}))
                .unwrap(),
            ["wait-output", "-t", "%b", "-a", "-w", "9", "--", "a"]
        );
        assert!(command("wait_output", &json!({"pane": "%b", "texts": []})).is_err());
        assert!(command("wait_output", &json!({"texts": ["a"]})).is_err());
        // Another machine: its panes, its screen (link.md); this one's screen.
        assert_eq!(command("list_panes", &json!({"host": "10.0.0.1:7681"})).unwrap(), ["link-panes", "10.0.0.1:7681"]);
        assert_eq!(
            command("read_screen", &json!({"pane": "10.0.0.1:7681/%b", "lines": 50})).unwrap(),
            ["link-capture", "-S", "50", "10.0.0.1:7681/%b"]
        );
        assert_eq!(
            command("read_screen", &json!({"pane": "%b", "lines": 50})).unwrap(),
            ["capture-pane", "-p", "-t", "%b", "-S", "-50"]
        );
        assert!(command("link_info", &json!({})).is_err());
        // A pane started on another machine, and closed there by its address.
        assert_eq!(
            command(
                "create_remote_pane",
                &json!({"host": "10.0.0.1:7681", "name": "w", "mode": "ai", "command": "claude", "args": ["-c"]})
            )
            .unwrap(),
            ["link-start", "10.0.0.1:7681", "-n", "w", "-m", "ai", "--", "claude", "-c"]
        );
        assert!(command("create_remote_pane", &json!({})).is_err(), "host required");
        assert_eq!(
            command("kill_pane", &json!({"pane": "10.0.0.1:7681/%7"})).unwrap(),
            ["link-kill", "10.0.0.1:7681/%7"]
        );
        assert_eq!(command("kill_pane", &json!({"pane": "%7"})).unwrap(), ["kill-pane", "-t", "%7"]);
        // Commits to another machine: where they went before, or a path there.
        assert_eq!(command("push_repo", &json!({})).unwrap(), ["link-push"]);
        assert_eq!(
            command("push_repo", &json!({"host": "10.0.0.1:7681", "path": "~/p", "tell": "%w"})).unwrap(),
            ["link-push", "10.0.0.1:7681", "~/p", "--tell", "%w"]
        );
        assert!(command("push_repo", &json!({"path": "~/p"})).is_err(), "a path needs its machine");
        // Answering a message, carrying a task on: by their numbers.
        assert_eq!(
            command("send_message", &json!({"re": 7, "task": 3, "text": "done"})).unwrap(),
            ["send-message", "--re", "7", "--task", "3", "--", "done"]
        );
        assert!(command("send_message", &json!({"text": "to nobody"})).is_err(), "to or re is needed");
        // Text that looks like a flag stays text, for every tool that sends some.
        for (tool, args) in [
            ("reply", json!({"text": "-x"})),
            ("set_status", json!({"text": "-x"})),
            ("send_message", json!({"to": "%b", "text": "-x"})),
        ] {
            let argv = command(tool, &args).unwrap();
            assert_eq!(argv[argv.len() - 2..], ["--", "-x"], "{tool}: {argv:?}");
            assert!(crate::command::parse(&argv).is_ok(), "{tool}: {argv:?}");
        }
        assert_eq!(
            command("create_window", &json!({"command": "claude", "args": ["--model", "x"], "mode": "ai"})).unwrap(),
            ["create-pane", "-k", "window", "-m", "ai", "--", "claude", "--model", "x"]
        );
        // Its own environment: each as -e NAME=value, a value with = and
        // spaces kept whole; a value that is not a string refused.
        let argv =
            command("split_pane", &json!({"env": {"NODE_ENV": "test", "Q": "a = b"}, "command": "pwsh"})).unwrap();
        assert_eq!(argv, ["create-pane", "-k", "split", "-e", "NODE_ENV=test", "-e", "Q=a = b", "--", "pwsh"]);
        let Ok(crate::command::Cmd::CreatePane(c)) = crate::command::parse(&argv) else { panic!("{argv:?}") };
        assert_eq!(c.env, [("NODE_ENV".to_string(), "test".to_string()), ("Q".into(), "a = b".into())]);
        assert!(command("create_session", &json!({"env": {"N": 3}})).is_err());
    }

    #[tokio::test]
    async fn it_speaks_the_protocol_without_a_server() {
        let init =
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}});
        let r = answer("no-such-socket", None, &init).await.unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "keepane");
        let r =
            answer("x", None, &json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": {}})).await.unwrap();
        assert_eq!(r["result"]["protocolVersion"], PROTOCOLS[0], "an unknown version gets the newest");
        assert!(answer("x", None, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await.is_none());
        let r = answer("x", None, &json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"})).await.unwrap();
        assert!(r["result"]["tools"].as_array().unwrap().len() >= 20);
        let r = answer("x", None, &json!({"jsonrpc": "2.0", "id": 4, "method": "nope"})).await.unwrap();
        assert_eq!(r["error"]["code"], -32601);
        // A tool whose arguments are wrong is the tool's error, not the protocol's.
        let call = json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "send_message", "arguments": {}}});
        let r = answer("x", None, &call).await.unwrap();
        assert_eq!(r["result"]["isError"], true);
    }
}
