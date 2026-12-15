//! Records a scripted keepane session and writes one JSON file per frame.
//!
//! The real `keepane.exe` runs inside a ConPTY, exactly as under Windows
//! Terminal; this program plays a fixed sequence of keystrokes into it, parses
//! the VT stream it sends back and dumps the screen as coloured text runs.
//! `installer/../tools/render-frames.ps1` turns those into PNGs, and ffmpeg
//! turns the PNGs into the GIF used by the README and the site.
//!
//! It is a test so that it runs the same way the console tests do, and it is
//! ignored by default because it is a recording, not an assertion. The whole
//! job (every recording, the frames, the GIF and MP4, and every still that
//! `still()` marks, into docs/img) is one command:
//!
//! ```powershell
//! pwsh -File tools/make-demos.ps1
//! ```

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const COLS: u16 = 96;
const ROWS: u16 = 26;
/// Wall-clock distance between recorded frames.
const FRAME_MS: u64 = 200;

#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_demo() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT").unwrap_or_else(|_| "target/demo-frames".into());
    let mut d = Demo::start("demo", &out_dir, "");
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(3);

    // It starts as one command in an ordinary terminal.
    rec.type_line(&format!("keepane -L {socket} new -s dev"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(4);

    // Two shells side by side. Inside a pane, keepane commands need no -L.
    rec.key("\x02%");
    rec.hold(3);
    rec.type_line("keepane list-panes");
    rec.hold(5);

    // Three.
    rec.key("\x02\"");
    rec.hold(3);
    rec.type_line("1..3 | ForEach-Object { \"build step $_ ok\" }");
    rec.hold(5);
    rec.still("panes");

    // One line typed into every pane at once: `set sync` at the command
    // prompt, the option's name completed with Tab.
    rec.key("\x02:");
    rec.hold(2);
    rec.type_text("set sync");
    rec.hold(2);
    rec.key("\t");
    rec.wait_for("sync completed", |s| s.contents().contains("set synchronize-panes"), 10);
    rec.hold(4);
    rec.key("\r");
    rec.hold(2);
    rec.type_line("echo 'typed once, run in every pane'");
    rec.wait_for("three echoes", |s| s.contents().matches("typed once, run in every pane").count() >= 6, 20);
    rec.hold(6);
    rec.still("sync");
    // An on/off option given no value flips: sync is off again.
    rec.key("\x02:");
    rec.hold(1);
    rec.type_line("set sync");
    rec.hold(3);

    // vim keys move between them, and repeat without the prefix again:
    // left, back right, then down into the pane below.
    rec.key("\x02h");
    rec.hold(3);
    rec.key("\x02l");
    rec.hold(1);
    // Within repeat-time, so this bare j moves a pane instead of typing one.
    rec.key("j");
    rec.hold(4);

    // Zoom one pane full screen and come back.
    rec.key("\x02z");
    rec.hold(4);
    rec.still("zoom");
    rec.key("\x02z");
    rec.hold(3);

    // Unsure of a key: the prefix, a pause, and a panel says what they do.
    rec.key("\x02");
    rec.wait_for("the key panel", |s| s.contents().contains("split side by side"), 10);
    rec.hold(6);
    rec.still("keys");
    // The pane menu, from there: every pane command behind one key.
    rec.key(">");
    rec.hold(5);
    rec.still("menu");
    rec.key("\x1b");
    rec.hold(2);

    // A variable for every pane, the shells already open included (at
    // their next prompt); prefix e shows them, with what keepane sets.
    rec.key("\x02:");
    rec.hold(1);
    rec.type_line("setenv -g API_URL http://localhost:8080");
    rec.hold(2);
    rec.key("\x02e");
    rec.wait_for("the environment", |s| s.contents().contains("keepane sets in every pane"), 10);
    rec.hold(6);
    rec.still("environment");
    rec.key("q");
    rec.hold(1);
    rec.key("\r");
    rec.hold(1);
    rec.type_line("$env:API_URL");
    rec.wait_for(
        "the variable",
        |s| !s.contents().contains("keepane sets in every pane") && s.contents().contains("http://localhost:8080"),
        10,
    );
    rec.hold(5);

    // A second window, and the picker that switches between them.
    rec.key("\x02c");
    rec.hold(3);
    rec.type_line("cmd.exe /c ver");
    rec.hold(4);
    rec.key("\x02w");
    rec.hold(5);
    rec.still("picker");
    rec.key("j");
    rec.hold(3);
    rec.key("\r");
    rec.hold(4);

    // Detach: back to the plain shell, everything still running.
    rec.key("\x02d");
    rec.hold(5);
    rec.still("detach");

    // Attach again, exactly where it was left.
    rec.type_line(&format!("keepane -L {socket} attach"));
    rec.hold(4);
    rec.key("\x020");
    rec.hold(8);
    rec.still("attach");

    d.finish();
}

/// The second recording: what a background job looks like when it finishes
/// somewhere you are not looking, and the two windows over the window.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_alerts() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT2").unwrap_or_else(|_| "target/demo-frames-2".into());
    // The alert flags are off by default, as in tmux; this is the recording
    // of what turning them on looks like.
    let mut d = Demo::start("demo2", &out_dir, "set -g monitor-activity on\nset -g remain-on-exit on\n");
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s ops"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(3);

    // A second window with a job in it that takes a while.
    rec.key("\x02c");
    rec.wait_for("window 1", |s| s.contents().contains("1:pwsh*"), 20);
    rec.hold(2);
    rec.type_line("Start-Sleep -Seconds 6; 'deploy finished'");
    rec.hold(2);

    // Walk away from it: back to window 0, carry on working.
    rec.key("\x020");
    rec.hold(3);
    rec.type_line("keepane list-windows");
    rec.hold(4);

    // The job finishes over there: the status line grows a # on window 1,
    // and so does the listing.
    rec.wait_for("activity flag", |s| s.contents().contains("1:pwsh-#"), 30);
    rec.hold(4);
    rec.type_line("keepane list-windows");
    rec.hold(6);
    rec.still("alert");

    // C-b M-n goes straight to the window that has something to say.
    rec.key("\x02\x1bn");
    rec.wait_for("the finished job", |s| s.contents().contains("deploy finished"), 20);
    rec.hold(6);

    // A job in a pane of its own that falls over: remain-on-exit keeps the
    // pane, what it printed, and the code it died with.
    rec.type_line("keepane split-window -v cmd.exe /c \"echo tests failed & exit 3\"");
    rec.wait_for("the exit note", |s| s.contents().contains("exited with 3"), 20);
    rec.hold(7);

    // A popup: a program in a box over the window, gone when it is done.
    rec.key("\x02:");
    rec.hold(2);
    rec.type_line("display-popup -w 60% -h 40% cmd.exe /c keepane list-windows");
    rec.wait_for("the popup", |s| s.contents().contains("press any key"), 20);
    rec.hold(7);
    rec.still("popup");
    rec.key(" ");
    rec.hold(3);

    d.finish();
}

/// The third recording: each command's time at the end of its line, the
/// history log read back a day at a time, and a pane closed by mistake
/// coming back.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_history() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT3").unwrap_or_else(|_| "target/demo-frames-3".into());
    let mut d = Demo::start("demo3", &out_dir, "");
    // Earlier days, so the picker shows what a few days of use leave: a
    // second session's pane over three days, another pane yesterday.
    let history = d.tmp.join("sessions").join("history");
    let today = chrono::Local::now().date_naive();
    let seed = |session: &str, key: &str, days_ago: u64, text: &str| {
        let dir = history.join(session).join(key);
        std::fs::create_dir_all(&dir).expect("history dir");
        let day = today - chrono::Days::new(days_ago);
        std::fs::write(dir.join(format!("{}.log", day.format("%Y-%m-%d"))), text).expect("history file");
    };
    let build = "── 09:12:03 · 3m41s · ✓ ──\nPS> cargo build --release\n   Compiling keepane v0.12.0\n    \
                 Finished `release` profile [optimized] target(s) in 3m 41s\n";
    seed("ops", "0.0", 1, &build.repeat(40));
    seed("ops", "0.0", 2, &build.repeat(25));
    seed("ops", "0.0", 5, &build.repeat(60));
    seed("dev", "0.1", 1, "── 17:40:12 · 1.2s · ✗ 1 ──\nPS> npm test\n2 tests failed\n");
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s dev"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(3);

    // C-b C-t: when each command started, how long it took, how it ended,
    // in the blank end of its line.
    rec.key("\x02\x14");
    rec.wait_for("times on", |s| s.contents().contains("pane-timestamps on"), 10);
    rec.hold(4);
    let stamped = |n: usize| move |s: &vt100::Screen| s.contents().matches(['✓', '✗']).count() >= n;
    rec.type_line("Start-Sleep 2; 'build ok'");
    rec.wait_for("first time", stamped(1), 20);
    rec.hold(4);
    rec.type_line("cmd /c \"echo 2 tests failed & exit 1\"");
    rec.wait_for("second time", stamped(2), 20);
    rec.hold(4);
    rec.type_line("1..4 | ForEach-Object { \"step $_ done\" }");
    rec.wait_for("third time", stamped(3), 20);
    rec.hold(6);
    rec.still("timestamps");

    // C-b Y: the commands every pane ran, newest first; y copies what one
    // printed, r runs it again, Enter goes to it.
    rec.key("\x02Y");
    rec.wait_for("the command picker", |s| s.contents().contains("r run again"), 10);
    rec.hold(4);
    rec.key("j");
    rec.hold(4);
    rec.still("commands");
    rec.key("\x1b");
    rec.hold(2);

    // Enough output to scroll: what leaves the screen goes to today's file.
    rec.type_line("1..40 | ForEach-Object { \"log line $_\" }");
    rec.wait_for(
        "the long one",
        |s| {
            let rows: Vec<String> = s.rows(0, COLS).collect();
            rows.iter().position(|r| r.trim() == "log line 40").is_some_and(|i| rows[i + 1].starts_with("PS>"))
        },
        20,
    );
    rec.hold(4);
    // What scrolled off reaches today's file on the server's next tick (once
    // a second): there before the picker looks for it.
    let file = history.join("dev").join("0.0").join(format!("{}.log", today.format("%Y-%m-%d")));
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while !file.exists() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }

    // C-b /: the pane positions with history, and their days.
    rec.key("\x02/");
    rec.wait_for("the history picker", |s| s.contents().contains("today"), 10);
    rec.hold(6);
    // Enter: that day in the viewer, at the end; [ goes back a command.
    rec.key("\r");
    rec.wait_for("the viewer", |s| s.contents().contains("q quit"), 10);
    rec.hold(5);
    rec.key("[");
    rec.hold(4);
    rec.key("[");
    rec.hold(6);
    rec.still("viewer");
    rec.key("q");
    rec.hold(3);

    // / in the picker: every day of every pane, searched.
    rec.key("\x02/");
    rec.wait_for("the history picker again", |s| s.contents().contains("today"), 10);
    rec.hold(2);
    rec.key("/");
    rec.hold(1);
    rec.type_line("failed");
    rec.wait_for("the hits", |s| s.contents().contains("/ look again"), 10);
    rec.hold(6);
    rec.still("history-search");
    rec.key("\x1b");
    rec.hold(2);

    // A pane closed by mistake: C-b u within ten seconds brings it back,
    // with what it was running.
    rec.type_line("Clear-Host");
    rec.hold(2);
    rec.key("\x02%");
    rec.hold(3);
    rec.type_line("'a job worth keeping'");
    rec.hold(3);
    rec.key("\x02x");
    rec.wait_for("the confirmation", |s| s.contents().contains("(y/n)"), 10);
    rec.hold(3);
    rec.key("y");
    rec.wait_for("the undo hint", |s| s.contents().contains("undo-kill"), 10);
    rec.hold(5);
    rec.key("\x02u");
    rec.wait_for("the pane back", |s| s.contents().contains("a job worth keeping"), 10);
    rec.hold(8);

    d.finish();
}

#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_messages() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT4").unwrap_or_else(|_| "target/demo-frames-4".into());
    let mut d = Demo::start("demo4", &out_dir, "");
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(2);
    // A second pane; the first one becomes "builder", taking commands.
    rec.key("\x02%");
    rec.hold(3);
    rec.type_line("keepane rename-pane -t :.0 builder");
    rec.hold(2);
    // A pane's mode is set in it, or by a person: at the C-b : prompt.
    rec.key("\x02:");
    rec.hold(1);
    rec.type_text("set-work-mode -t %builder shell");
    rec.hold(2);
    rec.key("\r");
    rec.hold(3);
    rec.type_line("keepane send-message -t %builder \"git status --short; 'tests: 42 passed'\"");
    rec.wait_for("it ran there", |s| s.contents().contains("tests: 42 passed"), 20);
    rec.hold(5);
    rec.type_line("keepane trace-message 1");
    rec.wait_for("its record", |s| s.contents().contains("output:"), 10);
    rec.hold(8);
    rec.still("messages");

    // An agent's pane with work waiting for it (no agent says ready here).
    rec.type_line("keepane create-pane -k window -n agent -m ai");
    rec.type_line(
        "keepane send-message -t %agent 'review the diff'; keepane send-message -t %agent 'then run the tests'",
    );
    rec.hold(4);

    // C-b v: every pane at a glance.
    rec.key("\x02v");
    rec.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"), 15);
    rec.hold(6);
    rec.key("j");
    rec.hold(2);
    rec.key("j");
    rec.wait_for("its inbox", |s| s.contents().contains("review the diff"), 10);
    rec.hold(6);
    // The inbox: the second message first.
    rec.key("2");
    rec.hold(2);
    rec.key("j");
    rec.hold(2);
    rec.key("t");
    rec.wait_for("moved", |s| s.contents().contains("done: move-message"), 10);
    rec.hold(4);
    // Read in full on the right.
    rec.key("\r");
    rec.wait_for("its record", |s| s.contents().contains("Text ─"), 10);
    rec.hold(6);
    rec.still("dashboard");
    rec.key("q");
    rec.hold(4);

    d.finish();
}

/// Stand-in agents for the recordings (tests/demo-agent.mjs): `claude` and
/// `codex` on the PATH run it from where the real agents' packages live, so
/// keepane knows them as it knows the real ones; their transcripts go to a
/// folder of the recording's own (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`), their
/// tokens are priced by a fixed list. Set for the processes started after.
fn stand_in_agents() -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("keepane-demo-agents-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/demo-agent.mjs");
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).expect("agents' bin");
    for (name, at) in [("claude", "@anthropic-ai/claude-code/cli.mjs"), ("codex", "@openai/codex/bin/codex.mjs")] {
        let file = root.join("node_modules").join(at);
        std::fs::create_dir_all(file.parent().unwrap()).expect("agent's package");
        std::fs::copy(script, &file).expect("the stand-in agent");
        std::fs::write(bin.join(format!("{name}.cmd")), format!("@node \"{}\" %*\r\n", file.display())).expect("shim");
    }
    let prices = root.join("prices.json");
    std::fs::write(
        &prices,
        r#"{"claude-opus-5-5": {"input_cost_per_token": 4e-06, "output_cost_per_token": 2e-05,
             "cache_read_input_token_cost": 2e-07, "cache_creation_input_token_cost": 5e-06, "max_input_tokens": 1000000},
           "claude-haiku-4-5": {"input_cost_per_token": 1e-06, "output_cost_per_token": 5e-06,
             "cache_read_input_token_cost": 1e-07, "cache_creation_input_token_cost": 1.25e-06, "max_input_tokens": 200000},
           "gpt-5.5": {"input_cost_per_token": 5e-06, "output_cost_per_token": 3e-05,
             "cache_read_input_token_cost": 5e-07, "max_input_tokens": 1050000}}"#,
    )
    .expect("price list");
    let path = std::env::var("PATH").unwrap_or_default();
    unsafe {
        std::env::set_var("PATH", format!("{};{path}", bin.display()));
        std::env::set_var("CLAUDE_CONFIG_DIR", root.join("claude"));
        std::env::set_var("CODEX_HOME", root.join("codex"));
        std::env::set_var("KEEPANE_PRICE_LIST", &prices);
    }
    root
}

/// The seventh recording: three agents at work, what each has used and
/// cost on its pane's border, then all of them in the dashboard.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_agents() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT7").unwrap_or_else(|_| "target/demo-frames-7".into());
    stand_in_agents();
    let conf = "set -g pane-border-status top\n\
                set -g pane-border-format \" #{pane_index} #{?agent,#{agent_model} · #{agent_cost} · ctx #{agent_context},#{pane_current_command}} \"\n";
    let mut d = Demo::start("demo7", &out_dir, conf);
    let (rec, socket) = (&mut d.rec, d.socket.clone());
    let working = |n: usize| move |s: &vt100::Screen| s.contents().matches("demo stand-in").count() >= n;

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s agents"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(2);
    // Three agents, each in a folder of its own.
    rec.type_line("mkdir \\api,\\web,\\docs | Out-Null; cd \\api; claude work claude-opus-5-5 14");
    rec.wait_for("the first agent", working(1), 20);
    rec.hold(2);
    rec.key("\x02%");
    rec.hold(2);
    rec.type_line("cd \\web; codex work gpt-5.5 14");
    rec.wait_for("the second agent", working(2), 20);
    rec.hold(2);
    rec.key("\x02\"");
    rec.hold(2);
    rec.type_line("cd \\docs; claude work claude-haiku-4-5 14");
    rec.wait_for("the third agent", working(3), 20);
    // Each border: the model, the cost so far, how full the context is.
    rec.until("three costs", |s| s.contents().matches(" · $").count() >= 3, 20);
    rec.hold(12);
    rec.still("agents-borders");

    // C-b v: all of them in one place, the total in the title.
    rec.key("\x02v");
    rec.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"), 15);
    rec.hold(6);
    rec.key("j");
    rec.hold(5);
    rec.key("j");
    rec.hold(5);
    rec.still("agents");
    // T: the first agent's steps as a waterfall, each kind its colour, the
    // failed test run red.
    rec.key("k");
    rec.hold(2);
    rec.key("k");
    rec.hold(2);
    rec.key("T");
    // Read from the bottom: the latest steps, a test run among them.
    rec.wait_for("the trace", |s| s.contents().contains("$ cargo test"), 15);
    rec.hold(8);
    rec.still("trace");
    rec.key("q");
    rec.hold(3);

    // And for a script: list-agents.
    rec.key("\x02c");
    rec.wait_for("window 1", |s| s.contents().contains("1:pwsh*"), 20);
    rec.hold(2);
    rec.type_line("keepane list-agents");
    rec.wait_for("the list", |s| s.contents().contains("agents:0.2"), 10);
    rec.hold(10);
    rec.still("list-agents");

    d.finish();
}

/// The chat recording's screen: wider than the others, for the channel list
/// beside the bubbles.
const CHAT_COLS: u16 = 120;
const CHAT_ROWS: u16 = 34;

/// A real channel for the recordings (tests/fixtures/chat-unifyterm, with
/// the person's consent): two agents, UnifyTerm's and keepane's, working out
/// a bug between their programs, and the person asking them. Put where the
/// server started by the recording reads it (its sessions directory).
fn load_channel(tmp: &std::path::Path, socket: &str) {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/chat-unifyterm");
    let entry: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture.join("channel.json")).expect("channel.json"))
            .expect("channel.json is JSON");
    let id = entry["id"].as_str().expect("the channel's id");
    let dir = tmp.join("sessions").join("chat").join(socket);
    std::fs::create_dir_all(dir.join(id)).expect("the channel's folder");
    std::fs::write(dir.join("channels.json"), serde_json::to_string(&[&entry]).unwrap()).expect("channels.json");
    for day in std::fs::read_dir(&fixture).expect("the fixture") {
        let day = day.unwrap().path();
        if day.extension().is_some_and(|e| e == "jsonl") {
            std::fs::copy(&day, dir.join(id).join(day.file_name().unwrap())).expect("a day of the channel");
        }
    }
}

/// The twelfth recording: the dashboard's chat page (`C-b v`, `>`) over that
/// channel, its two members online in panes of their names.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_chat() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT12").unwrap_or_else(|_| "target/demo-frames-12".into());
    // Every line kept, however old the take is next to the channel.
    let mut d = Demo::start_sized("demo12", &out_dir, "set -g chat-days 0\n", CHAT_COLS, CHAT_ROWS);
    load_channel(&d.tmp, &d.socket);
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s Dfine"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(2);
    // Panes of the members' names: the channel finds them there, online.
    rec.type_line("keepane rename-pane uni-term");
    rec.hold(2);
    rec.type_line("keepane create-pane -h -n keepane | Out-Null; clear");
    rec.hold(4);
    rec.key("\x02v");
    rec.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"), 15);
    rec.hold(3);
    rec.key(">");
    rec.wait_for("the channel", |s| s.contents().contains("#unifyterm-keepane"), 15);
    // "· 2", not "· 1/2 online": both found.
    rec.until("both online", |s| s.contents().contains("Members · 2 "), 15);
    rec.hold(8);
    rec.still("chat");
    rec.key("q");
    rec.hold(3);

    d.finish();
}

/// The eighth recording: a test fails; `C-b y` takes what it printed; a
/// message hands it to an agent, which fixes it; the test passes.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_fix() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT8").unwrap_or_else(|_| "target/demo-frames-8".into());
    stand_in_agents();
    let mut d = Demo::start("demo8", &out_dir, "set -g pane-timestamps on\n");
    // The project's test: it fails until the agent has fixed the code.
    std::fs::write(
        d.tmp.join("project").join("test.ps1"),
        "'running 12 tests'\n\
         if (Test-Path fixed) { 'test result: ok. 12 passed; 0 failed'; exit 0 }\n\
         'test parse::empty_line ... FAILED'\n\
         ''\n\
         \"thread 'parse::empty_line' panicked at src/parse.rs:41:9:\"\n\
         'assertion `left == right` failed'\n\
         '  left: [\"a\", \"\", \"b\"]'\n\
         ' right: [\"a\", \"b\"]'\n\
         ''\n\
         'test result: FAILED. 11 passed; 1 failed'\n\
         exit 1\n",
    )
    .expect("test.ps1");
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s fix"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(2);
    // An agent beside the shell, waiting for work (an `ai` pane).
    rec.key("\x02%");
    rec.hold(2);
    rec.type_line("claude fixer");
    rec.wait_for("the agent waiting", |s| s.contents().contains("waiting for a message"), 20);
    rec.hold(3);
    rec.key("\x02h");
    rec.hold(2);

    // The test fails.
    rec.type_line("./test.ps1");
    rec.wait_for("the failure", |s| s.contents().contains("1 failed"), 20);
    rec.hold(6);
    // C-b y: what the last command printed, to a buffer (and the clipboard).
    rec.key("\x02y");
    rec.wait_for("copied", |s| s.contents().contains("copied"), 10);
    rec.hold(6);
    // Handed to the agent, which fixes it and says it is free again.
    rec.type_line("keepane send-message --to %claude \"fix this: $(keepane show-buffer)\"");
    rec.until("fixed", |s| s.contents().contains("fixed: parse_line"), 30);
    rec.hold(6);
    // The test passes.
    rec.type_line("./test.ps1");
    rec.wait_for("passing", |s| s.contents().contains("12 passed; 0 failed"), 20);
    rec.hold(10);
    rec.still("fix");

    d.finish();
}

/// The ninth recording: a session at work, the server gone as a reboot
/// takes it, and a plain `keepane` bringing it all back (a server that
/// starts restores the saved sessions, `restore-on-start`).
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_resume() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT9").unwrap_or_else(|_| "target/demo-frames-9".into());
    let mut d = Demo::start("demo9", &out_dir, "");
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(2);
    // A day's work: the repository, a build, a server's log.
    rec.type_line("git status");
    rec.wait_for("git", |s| s.contents().contains("No commits yet"), 20);
    rec.hold(3);
    rec.key("\x02%");
    rec.hold(2);
    rec.type_line(
        "keepane rename-pane builder; 1..5 | % { \"   Compiling crate$_ v0.$_.0\" }; '    Finished release in 41s'",
    );
    rec.wait_for("the build", |s| s.contents().contains("Finished release"), 20);
    rec.hold(3);
    rec.key("\x02\"");
    rec.hold(2);
    rec.type_line("mkdir \\logs | Out-Null; cd \\logs; 'listening on :8080', 'GET /health 200', 'GET /api/v1 200'");
    rec.wait_for("the log", |s| s.contents().contains("GET /api/v1 200"), 20);
    rec.hold(4);
    rec.still("before-reboot");
    // C-b C-s saves now (a shutdown, a restart or a log-off saves by itself).
    rec.key("\x02\x13");
    rec.hold(4);

    // The machine restarts: the server and every program in it are gone.
    rec.type_line("keepane kill-server");
    rec.wait_for("back in the plain shell", |s| s.contents().contains("server exited"), 20);
    rec.hold(3);
    rec.type_line("# after the reboot: nothing running. Start keepane again:");
    rec.hold(3);
    // Everything back: the panes, their names and folders, what they showed.
    rec.type_line(&format!("keepane -L {socket}"));
    rec.wait_for("resumed", |s| s.contents().contains("Finished release") && s.contents().contains("0:pwsh*"), 30);
    rec.hold(10);
    rec.still("resume");

    d.finish();
}

/// The machines `ssh` reached (`C-b @`): a book of earlier ones, and one a
/// pane is on now. The `ssh` there is a stand-in (cmd.exe under that name,
/// its command line an ssh one, showing a remote-looking prompt): nothing
/// connects anywhere. Only its picture is used.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_ssh() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT11").unwrap_or_else(|_| "target/demo-frames-11".into());
    let mut d = Demo::start("demo11", &out_dir, "");
    // The book as some weeks of use leave it.
    let now = chrono::Utc::now().timestamp();
    let book = serde_json::json!({
        "imported": true,
        "hosts": [
            { "name": "web-1.prod", "user": "deploy", "last": now - 2 * 3600, "count": 14, "source": "used" },
            { "name": "db-primary", "user": "postgres", "real": "10.0.4.12", "last": now - 26 * 3600, "count": 6, "source": "used" },
            { "name": "build-box", "user": "ci", "port": 2222, "last": now - 3 * 86_400, "count": 31, "source": "used" },
            { "name": "pi.local", "user": "pi", "last": now - 15 * 86_400, "count": 3, "source": "used" },
            { "name": "jump.corp", "count": 2, "source": "used" },
            { "name": "staging", "user": "deploy", "real": "10.0.8.30", "count": 0, "source": "config" },
            { "name": "github.com", "count": 0, "source": "seen" },
        ],
    });
    let ssh_dir = d.tmp.join("sessions").join("ssh");
    std::fs::create_dir_all(&ssh_dir).expect("ssh dir");
    std::fs::write(ssh_dir.join("ssh-hosts.json"), book.to_string()).expect("ssh book");
    let bin = d.tmp.join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    let fake = bin.join("ssh.exe");
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    std::fs::copy(format!(r"{sys}\System32\cmd.exe"), &fake).expect("stand-in ssh");
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s ops"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(2);
    rec.type_line("'release 0.48 built, ready to deploy'");
    rec.wait_for("the work", |s| s.contents().contains("ready to deploy"), 20);
    rec.hold(2);
    // A window on the web server.
    let fake = fake.to_string_lossy().into_owned();
    let status = keepane_at(&d.exe, &socket, &d.project())
        .args(["new-window", "-d", "-n", "web-1", &fake, "deploy@web-1.prod"])
        .args(["/k", "prompt deploy@web-1:~$$$S"])
        .status()
        .expect("new-window");
    assert!(status.success());
    let rec = &mut d.rec;
    rec.wait_for("its window", |s| s.contents().contains("1:web-1"), 20);
    // The watcher looks every two seconds.
    rec.hold(20);
    rec.key("\x02@");
    rec.wait_for("the machines", |s| s.contents().contains("7 machines") && s.contents().contains("now"), 20);
    rec.hold(4);
    rec.key("j");
    rec.hold(4);
    rec.still("ssh");
    rec.key("q");
    rec.hold(2);

    d.finish();
}

/// The sixth recording: `C-b w`, the chart of every session, window and
/// pane, moved through with hjkl; `a` opens all of it, `v` turns it into
/// the tree and the list.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_chart() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT6").unwrap_or_else(|_| "target/demo-frames-6".into());
    let mut d = Demo::start("demo6", &out_dir, "");
    let (rec, socket) = (&mut d.rec, d.socket.clone());
    let project = d.tmp.join("project");
    let kp = |args: &[&str]| {
        let out = keepane_at(&d.exe, &socket, &project).args(args).output().expect("keepane");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s dev -n edit"));
    rec.wait_for("session", |s| s.contents().contains("0:edit*"), 30);
    // Something to look at: a second pane with a name, a second window, two
    // more sessions.
    kp(&["split-window", "-h", "-t", "dev:edit"]);
    kp(&["rename-pane", "-t", "dev:edit.1", "builder"]);
    kp(&["set-work-mode", "-t", "dev:edit.1", "shell"]);
    kp(&["new-window", "-d", "-t", "dev", "-n", "logs"]);
    kp(&["new", "-d", "-s", "ops", "-n", "deploy"]);
    kp(&["split-window", "-d", "-t", "ops:deploy"]);
    kp(&["new", "-d", "-s", "notes", "-n", "todo"]);
    rec.hold(3);
    // C-b w: the chart, on the pane you are in.
    rec.key("\x02w");
    rec.wait_for("the chart", |s| s.contents().contains("hjkl move"), 10);
    rec.hold(6);
    rec.still("chart");
    // h and l along the panes, k up to the window and the session, l to the
    // next session (its rows come along), j down again.
    for k in ["h", "l", "k", "k", "l", "j", "j", "h", "k", "k"] {
        rec.key(k);
        rec.hold(3);
    }
    rec.hold(2);
    // a: every node at once.
    rec.key("a");
    rec.wait_for("all of it", |s| s.contents().contains("a branch"), 10);
    rec.hold(8);
    rec.still("chart-all");
    rec.key("a");
    rec.hold(3);
    // v: the tree, the list, the chart again.
    rec.key("v");
    rec.wait_for("the tree", |s| s.contents().contains("v list"), 10);
    rec.hold(6);
    rec.key("v");
    rec.wait_for("the list", |s| s.contents().contains("v chart"), 10);
    rec.hold(6);
    rec.key("v");
    rec.wait_for("the chart again", |s| s.contents().contains("hjkl move"), 10);
    rec.hold(4);
    rec.key("q");
    rec.hold(3);

    d.finish();
}

/// The tour's terminal: room for four panes, and for the QR code.
const TOUR_COLS: u16 = 100;
const TOUR_ROWS: u16 = 30;

/// A small MCP client, as an agent (Claude Code, Codex...) would call keepane:
/// `keepane mcp` over stdio, one JSON-RPC call at a time, each shown as it
/// goes and what came back.
const MCP_CLIENT: &str = r#"# What an agent does over MCP, one call at a time.
$p = [System.Diagnostics.Process]::new()
$p.StartInfo.FileName = (Get-Command keepane).Source
$p.StartInfo.Arguments = 'mcp'
$p.StartInfo.RedirectStandardInput = $true
$p.StartInfo.RedirectStandardOutput = $true
$p.StartInfo.UseShellExecute = $false
[void]$p.Start()
$script:id = 0
function Call($method, $params) {
    $script:id++
    $p.StandardInput.WriteLine((@{ jsonrpc = '2.0'; id = $script:id; method = $method; params = $params } | ConvertTo-Json -Compress -Depth 6))
    ($p.StandardOutput.ReadLine() | ConvertFrom-Json).result
}
function Tool($name, $arguments, [scriptblock]$show) {
    Write-Host "-> $name " -NoNewline -ForegroundColor Cyan
    Write-Host (($arguments.GetEnumerator() | ForEach-Object { "$($_.Key)=$($_.Value)" }) -join ' ') -ForegroundColor DarkGray
    $r = Call 'tools/call' @{ name = $name; arguments = $arguments }
    Write-Host "<- $(& $show $r.content[0].text)" -ForegroundColor Green
    Start-Sleep -Milliseconds 900
}
$init = Call 'initialize' @{ protocolVersion = '2025-06-18'; capabilities = @{}; clientInfo = @{ name = 'agent'; version = '1' } }
$p.StandardInput.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized"}')
Write-Host "-> initialize" -ForegroundColor Cyan
Write-Host "<- $($init.serverInfo.name) $($init.serverInfo.version), $((Call 'tools/list' @{}).tools.Count) tools" -ForegroundColor Green
Start-Sleep -Milliseconds 900
Tool split_pane ([ordered]@{ target = '%lead'; name = 'tests'; mode = 'shell' }) { param($t) ($t -split "`n")[0] }
Tool send_message ([ordered]@{ to = '%tests'; text = 'git status -sb'; wait_seconds = 10 }) { param($t) ($t -split "`n")[0] }
Tool list_panes ([ordered]@{}) { param($t) (($t -split "`n") | Where-Object { $_ } | ForEach-Object { $f = $_ -split "`t"; "%$($f[2]) $($f[3])" }) -join ', ' }
$p.StandardInput.Close()
[void]$p.WaitForExit(3000)
"#;

/// The tour for the README's top and the announcement: four chapters, the
/// terminal on the left and, beside it, what the chapter shows, then the
/// phone itself.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_tour() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT5").unwrap_or_else(|_| "target/demo-frames-5".into());
    // Each pane's name, work mode and inbox on its top border.
    // Every chat line kept, however old the take is next to the channel.
    let conf = "set -g pane-border-status top\n\
                set -g pane-border-format \" #{pane_name} · #{pane_work_mode} · inbox #{pane_inbox} \"\n\
                set -g chat-days 0\n";
    let mut d = Demo::start_sized("tour", &out_dir, conf, TOUR_COLS, TOUR_ROWS);
    load_channel(&d.tmp, &d.socket);
    // A project with a little history, and the MCP client in it.
    let project = d.tmp.join("project");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "user.name=demo", "-c", "user.email=demo@example.com"])
            .args(args)
            .current_dir(&project)
            .status()
            .expect("git");
    };
    for (file, message) in
        [("README.md", "init"), ("greet.ps1", "add greet"), ("greet.tests.ps1", "add tests for greet")]
    {
        std::fs::write(project.join(file), format!("# {message}\n")).unwrap();
        git(&["add", file]);
        git(&["commit", "-q", "-m", message]);
    }
    std::fs::write(project.join("agent.ps1"), MCP_CLIENT).unwrap();
    let (rec, socket) = (&mut d.rec, d.socket.clone());

    // 1. Panes are actors.
    rec.caption(
        1,
        "Panes are actors",
        &[
            "Each pane has an inbox,",
            "and panes send each other",
            "messages. Its work mode",
            "says what a message does:",
            "",
            "normal  you type in it",
            "shell   it runs as a command",
            "ai      its agent gets a prompt",
        ],
    );
    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.hold(2);
    rec.type_line("keepane rename-pane lead");
    rec.hold(2);
    rec.type_line("keepane create-pane -h -n build -m shell");
    rec.hold(3);
    rec.type_line("keepane create-pane -t %build -n agent -m ai");
    rec.hold(4);
    rec.type_line("keepane send-message --to %build 'git log --oneline -3'");
    rec.until("it ran there", |s| s.contents().contains("add tests for greet"), 20);
    rec.hold(5);
    rec.type_line("keepane send-message --to %agent 'review the last commit'");
    rec.until("queued for the agent", |s| s.contents().contains("ai · inbox 1"), 10);
    rec.hold(5);
    rec.type_line("keepane trace-message 1");
    rec.until("its record", |s| s.contents().contains("output:"), 10);
    rec.hold(10);

    // 2. MCP.
    rec.caption(
        2,
        "MCP for agents",
        &[
            "keepane mcp gives an agent",
            "tools to make sessions,",
            "windows and panes, and to",
            "send, read and trace",
            "messages between them.",
            "",
            "Here a small MCP client",
            "does what an agent would.",
        ],
    );
    rec.type_line("clear");
    rec.hold(1);
    rec.type_line("./agent.ps1");
    rec.until("the new pane", |s| s.contents().contains("tests · shell"), 20);
    rec.until("the list", |s| s.contents().contains("%tests shell"), 20);
    rec.hold(10);

    // 3. Watching.
    rec.caption(
        3,
        "See every pane",
        &[
            "prefix v: the dashboard.",
            "Every pane's state now:",
            "mode, busy or idle, inbox,",
            "what it is doing.",
            "",
            "And what happened before:",
            "each pane's events, each",
            "message from send to done.",
        ],
    );
    rec.key("\x02v");
    rec.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"), 15);
    rec.hold(5);
    // Down the list to a pane: the main panel's title names the chosen one.
    let choose = |rec: &mut Recorder, name: &str| {
        // Row by row: ConPTY marks its rows wrapped, so `contents()` runs
        // the whole screen together.
        let chosen = |s: &vt100::Screen| {
            s.rows(0, TOUR_COLS).any(|l| l.split("[4] %").nth(1).is_some_and(|t| t.contains(&format!(" {name} "))))
        };
        for _ in 0..8 {
            if chosen(rec.parser.screen()) {
                return;
            }
            rec.key("j");
            rec.hold(1);
        }
        rec.wait_for(name, chosen, 5);
    };
    // The builder: what happened to it.
    choose(rec, "build");
    rec.hold(2);
    rec.key("]");
    rec.key("]");
    rec.hold(1);
    rec.hold(9);
    // The agent: its inbox.
    rec.key("[");
    rec.key("[");
    choose(rec, "agent");
    rec.wait_for("its inbox", |s| s.contents().contains("review the last"), 10);
    rec.hold(8);
    rec.key("q");
    rec.hold(2);

    // 4. The group chat, over a real channel (load_channel).
    rec.caption(
        4,
        "Agents talk in channels",
        &[
            "keepane chat: channels",
            "where panes and you talk.",
            "Name one with @ and it",
            "is told at once, with",
            "what came before.",
            "",
            "Members stay after a",
            "restart: online, offline,",
            "left.",
        ],
    );
    // The channel's two members, UnifyTerm's agent and keepane's: in panes
    // of their names (a window of their own) the channel finds them online.
    rec.type_line(
        "keepane create-pane -k window -n uni-term | Out-Null; keepane create-pane -t %uni-term -h -n keepane | Out-Null",
    );
    rec.hold(3);
    rec.key("\x02v");
    rec.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"), 15);
    rec.hold(2);
    rec.key(">");
    rec.wait_for("the channel", |s| s.contents().contains("#unifyterm-keepane"), 15);
    rec.until("both online", |s| s.contents().contains("Members · 2 "), 15);
    rec.hold(6);
    // Up to where it began (UnifyTerm's agent asking, 23:28), two pages a
    // frame, then back down unrecorded: until the screen stays as it was.
    // Every frame of scrolling text is a whole new picture in the GIF.
    let page_to_end = |rec: &mut Recorder, key: &str, shown: bool| {
        for _ in 0..200 {
            let before = rec.parser.screen().contents();
            rec.key(key);
            rec.key(key);
            if shown {
                rec.hold(1);
            } else {
                rec.pump(Duration::from_millis(250));
            }
            if rec.parser.screen().contents() == before {
                return;
            }
        }
        panic!("the channel's lines did not end");
    };
    page_to_end(rec, "\x1b[5~", true);
    rec.wait_for("where it began", |s| s.contents().contains("23:28"), 5);
    rec.hold(8);
    page_to_end(rec, "\x1b[6~", false);
    rec.hold(3);
    // The person says something: "@uni" lists who to name, Tab puts it in.
    rec.key("s");
    rec.hold(2);
    rec.type_text("@uni");
    rec.hold(4);
    rec.key("\t");
    rec.hold(2);
    rec.type_text("the tour uses this channel");
    rec.hold(2);
    rec.key("\r");
    rec.wait_for("said", |s| s.contents().contains("the tour uses this"), 10);
    rec.hold(10);
    rec.key("q");
    rec.hold(2);
    // Back to the first window (a no-op if it never left).
    rec.key("\x020");
    rec.hold(2);

    // 5. The phone.
    rec.caption(
        5,
        "On your phone",
        &[
            "keepane web, then scan.",
            "On the Wi-Fi, or through",
            "Tailscale from anywhere:",
            "every window and pane,",
            "live. Type on the phone;",
            "it runs on the computer.",
        ],
    );
    rec.key("\x02z");
    rec.type_line("clear");
    rec.type_line("keepane web --bind 127.0.0.1 --port 7690");
    rec.wait_for("the code", |s| s.contents().contains("Scan with"), 20);
    rec.hold(8);
    let status =
        std::process::Command::new(&d.exe).args(["-L", &socket, "web", "status"]).output().expect("web status");
    let status = String::from_utf8_lossy(&status.stdout).to_string();
    let url = keepane::web::status_url(&status).expect("serving").to_string();
    let rec = &mut d.rec;
    let mut phone = Phone::start(&out_dir);
    let title = "On your phone";
    phone.step(&format!("{{\"do\":\"open\",\"url\":{}}}", json_string(&url)));
    let shot = phone.shot();
    rec.phone(5, title, &shot);
    rec.hold(8);
    phone.step("{\"do\":\"tap\",\"name\":\"build\"}");
    let shot = phone.shot();
    rec.phone(5, title, &shot);
    rec.hold(6);
    for part in ["git log ", "--oneline ", "-1"] {
        phone.step(&format!("{{\"do\":\"type\",\"text\":{}}}", json_string(part)));
        let shot = phone.shot();
        rec.phone(5, title, &shot);
        rec.hold(2);
    }
    // Send puts the text in; Send again (the box empty) is the Enter.
    phone.step("{\"do\":\"send\"}");
    phone.step("{\"do\":\"send\"}");
    phone.step("{\"do\":\"wait\",\"text\":\"git log --oneline -1\"}");
    std::thread::sleep(Duration::from_millis(600));
    let shot = phone.shot();
    rec.phone(5, title, &shot);
    rec.hold(8);
    // The group chat on the phone (its button is on the list's bar): the
    // same channel, the person's line in it.
    phone.step("{\"do\":\"back\"}");
    phone.step("{\"do\":\"chat\"}");
    let shot = phone.shot();
    rec.phone(5, title, &shot);
    rec.hold(4);
    phone.step("{\"do\":\"channel\",\"name\":\"unifyterm-keepane\"}");
    let shot = phone.shot();
    rec.phone(5, title, &shot);
    rec.hold(10);
    // Back on the computer: it ran in %build.
    rec.key("\x02z");
    rec.hold(6);
    rec.type_line("clear");
    rec.type_line("keepane web status");
    // "1 connected": the phone (in the chat now, so watching no pane).
    rec.wait_for("who is on it", |s| s.contents().contains(" connected"), 15);
    rec.hold(10);
    drop(phone);
    d.finish();
}

// The 1.10 promo video (target/intro-video-2): one recording per part, each
// an ignored test like the others. The machine is called "laptop" on screen
// (`#H`, the machine names of links), never this one's name; the stand-in
// agent shows what is typed into it (DEMO_AGENT_ECHO).

/// The promo's language, for what is said into the microphone: zh or en.
fn promo_lang() -> String {
    std::env::var("KEEPANE_PROMO_LANG").unwrap_or_else(|_| "zh".into())
}

/// Where the promo's files are (the microphone's recordings).
fn promo_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/intro-video-2")
}

fn promo_start(socket: &str, out_dir: &str, conf: &str, cols: u16, rows: u16) -> Demo {
    // (The machine is "laptop" for every recording: Demo::start_sized.)
    unsafe { std::env::set_var("DEMO_AGENT_ECHO", "1") };
    Demo::start_sized(socket, out_dir, conf, cols, rows)
}

/// Speech to text as installed on this machine (`keepane voice` put it
/// under %LOCALAPPDATA%\keepane\asr): the real CrispASR hears the clip.
fn asr_conf() -> String {
    let base = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").expect("LOCALAPPDATA")).join("keepane/asr");
    let bin = base.join("crispasr-windows-x86_64-cpu/crispasr.exe");
    let model = std::fs::read_dir(&base)
        .expect("keepane/asr")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|e| e == "gguf"))
        .expect("a speech model in keepane/asr");
    assert!(bin.exists(), "{}", bin.display());
    format!("set -g web-asr-bin '{}'\nset -g web-asr-model '{}'\n", bin.display(), model.display())
}

/// Right Ctrl as Windows Terminal sends it (win32-input-mode, which ConPTY
/// reads into a key record): down (the enhanced key, right Ctrl pressed) or
/// up.
fn right_ctrl(down: bool) -> String {
    format!("\x1b[17;29;0;{};{};1_", u8::from(down), if down { 0x0104 } else { 0x0100 })
}

/// Esc pressed and let go, as a key record (a bare ESC byte waits for more).
const ESC_KEY: &str = "\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_";

/// Part 2: speak into a pane. Right Ctrl held over the agent's pane, the
/// words typed there without Enter; Enter, and it works; a tap that records
/// until the next, cancelled by Esc.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_promo_voice() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT_PVOICE").unwrap_or_else(|_| "target/promo-voice".into());
    stand_in_agents();
    let mic = promo_dir().join(format!("mic/mic-{}.wav", promo_lang()));
    assert!(mic.exists(), "{}", mic.display());
    unsafe { std::env::set_var("KEEPANE_MIC_FILE", &mic) };
    let conf = format!(
        "{}set -g pane-border-status top\nset -g pane-border-format \" #{{pane_name}} \"\nset -g display-time 5000\n",
        asr_conf()
    );
    let mut d = promo_start("pvoice", &out_dir, &conf, TOUR_COLS, TOUR_ROWS);
    let (rec, socket) = (&mut d.rec, d.socket.clone());
    // Setting up off the picture: the take starts with the agent waiting.
    rec.quiet = true;

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    // Speech to text starts on first use and loads its model: once off the
    // picture, its words cleared from the prompt.
    rec.key(&right_ctrl(true));
    rec.wait_for("warm-up recording", |s| s.contents().contains("recording 0:02"), 20);
    rec.key(&right_ctrl(false));
    rec.wait_for("warm-up heard", |s| s.contents().contains("✓ into"), 120);
    rec.key("\x03");
    rec.type_line("keepane rename-pane shell; clear");
    rec.pump(Duration::from_millis(1500));
    rec.hold(3);
    rec.key("\x02%");
    rec.hold(2);
    rec.type_line("claude fixer");
    rec.until("the agent", |s| s.contents().contains("waiting for a message"), 20);
    rec.quiet = false;
    rec.hold(6);

    // Held: the box over the pane, the time, the sound.
    rec.key(&right_ctrl(true));
    rec.until("recording", |s| s.contents().contains("● recording"), 10);
    rec.until("said", |s| s.contents().contains("recording 0:04"), 10);
    rec.key(&right_ctrl(false));
    rec.until("typed there", |s| s.contents().contains("✓ into"), 60);
    rec.hold(10);
    rec.key("\r");
    rec.until("fixed", |s| s.contents().contains("fixed: parse_line"), 30);
    rec.hold(8);

    // A tap: it records until the next; Esc cancels it.
    rec.key(&right_ctrl(true));
    rec.key(&right_ctrl(false));
    rec.until("tapped on", |s| s.contents().contains("Right Ctrl again"), 10);
    rec.hold(10);
    rec.key(ESC_KEY);
    rec.until("cancelled", |s| s.contents().contains("cancelled"), 10);
    rec.hold(8);

    d.finish();
}

/// The phone beside the terminal in this frame on (compose.ps1 reads `side`).
fn promo_phone(rec: &mut Recorder, phone: &mut Phone, frames: u32) {
    let shot = phone.shot();
    rec.phone(0, "", &shot);
    rec.hold(frames);
}

/// Part 3: the phone page. `keepane web` and its code; the phone opens the
/// agent's pane, holds the microphone (the browser hears the clip as its
/// microphone, the computer's speech to text hears it), the words go there;
/// then a light theme, the page following it.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_promo_phone() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT_PPHONE").unwrap_or_else(|_| "target/promo-phone".into());
    stand_in_agents();
    let lang = promo_lang();
    let mic = promo_dir().join(format!("mic/mic-{lang}.wav"));
    assert!(mic.exists(), "{}", mic.display());
    unsafe {
        std::env::set_var("KEEPANE_PHONE_MIC", &mic);
        std::env::set_var("KEEPANE_PHONE_LANG", if lang == "zh" { "zh-CN" } else { "en" });
        // The page follows the terminal's theme (its "term" look).
        std::env::set_var("KEEPANE_PHONE_MODE", "term");
    }
    let conf = format!("{}set -g pane-border-status top\nset -g pane-border-format \" #{{pane_name}} \"\n", asr_conf());
    let mut d = promo_start("pphone", &out_dir, &conf, TOUR_COLS, TOUR_ROWS);
    let (rec, socket) = (&mut d.rec, d.socket.clone());
    rec.quiet = true;

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.type_line("keepane rename-pane shell; clear");
    rec.pump(Duration::from_millis(800));
    rec.key("\x02%");
    rec.pump(Duration::from_millis(800));
    rec.type_line("claude fixer");
    rec.wait_for("the agent", |s| s.contents().contains("waiting for a message"), 20);
    rec.key("\x02o");
    rec.key("\x02z");
    rec.pump(Duration::from_millis(800));
    rec.quiet = false;
    rec.hold(3);
    rec.type_line("keepane web --bind 127.0.0.1 --port 7691");
    rec.until("the code", |s| s.contents().contains("Scan with"), 20);
    rec.hold(10);
    let status =
        std::process::Command::new(&d.exe).args(["-L", &socket, "web", "status"]).output().expect("web status");
    let url = keepane::web::status_url(&String::from_utf8_lossy(&status.stdout)).expect("serving").to_string();
    let rec = &mut d.rec;
    rec.key("\x02z");
    rec.hold(2);
    let mut phone = Phone::start(&out_dir);
    phone.step(&format!("{{\"do\":\"open\",\"url\":{}}}", json_string(&url)));
    phone.step("{\"do\":\"goto\",\"place\":\"panes\"}");
    promo_phone(rec, &mut phone, 8);
    phone.step("{\"do\":\"tap\",\"name\":\"claude\"}");
    promo_phone(rec, &mut phone, 6);
    // Held: the page records what the microphone hears.
    // As long as the clip (the browser plays it round again after).
    let wav = std::fs::read(&mic).expect("the clip");
    let byte_rate = u32::from_le_bytes(wav[28..32].try_into().unwrap()) as f64;
    let clip = Duration::from_secs_f64((wav.len() - 44) as f64 / byte_rate);
    phone.step("{\"do\":\"press\"}");
    let pressed = Instant::now();
    while pressed.elapsed() + Duration::from_millis(700) < clip {
        promo_phone(rec, &mut phone, 2);
    }
    std::thread::sleep(clip.saturating_sub(pressed.elapsed()));
    phone.step("{\"do\":\"release\"}");
    rec.until("said there", |s| s.contents().contains("bug"), 20);
    promo_phone(rec, &mut phone, 10);
    // Send (the box empty): Enter, and the agent works.
    phone.step("{\"do\":\"send\"}");
    rec.until("fixed", |s| s.contents().contains("fixed: parse_line"), 30);
    promo_phone(rec, &mut phone, 8);

    // A light theme: the terminal and the page with it (typed in the shell).
    let _ = std::process::Command::new(&d.exe).args(["-L", &socket, "select-pane", "-t", "work:0.0"]).status();
    let rec = &mut d.rec;
    rec.hold(2);
    rec.type_line("keepane set -g theme synth-day; clear");
    rec.hold(4);
    // The page asks for the theme every ten seconds: the wait not shown.
    rec.pump(Duration::from_secs(11));
    promo_phone(rec, &mut phone, 12);
    drop(phone);
    d.finish();
}

/// A second machine for the promo, off the picture: a server of its own
/// (its own files, called "build-box"), serving its web port on this
/// machine only. Killed and its files removed when dropped.
struct OtherMachine {
    exe: String,
    socket: String,
    dir: std::path::PathBuf,
    /// Its panes' folder as a drive of its own: no path of this machine on
    /// the screen.
    drive: Option<Drive>,
}

impl OtherMachine {
    fn start(exe: &str, socket: &str, port: u16) -> OtherMachine {
        let dir = std::env::temp_dir().join(format!("keepane-{socket}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("work")).expect("the other machine's folder");
        let drive = Drive::map(&dir.join("work"));
        let prompt = dir.join("prompt.ps1");
        std::fs::write(
            &prompt,
            format!(
                "function global:prompt {{ 'PS> ' }}\nSet-Location {}\\\n{}\n",
                drive.0,
                keepane::config::PROMPT_HOOK
            ),
        )
        .expect("prompt");
        let theme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/themes/paper-dark.conf")).unwrap();
        std::fs::write(
            dir.join("keepane.conf"),
            format!(
                "set -g default-command \"pwsh.exe -NoLogo -NoProfile -NoExit -File {}\"\n{theme}\n",
                prompt.display()
            ),
        )
        .expect("config");
        let m = OtherMachine { exe: exe.to_string(), socket: socket.to_string(), dir, drive: Some(drive) };
        let _ = m.cli(&["kill-server"]);
        assert!(m.cli(&["new", "-d", "-s", "ci"]), "its server");
        assert!(m.cli(&["web-start", "-p", &port.to_string(), "-b", "127.0.0.1"]), "its web port");
        m
    }

    fn command(&self, args: &[&str]) -> std::process::Command {
        let mut c = std::process::Command::new(&self.exe);
        c.args(["-L", &self.socket])
            .args(args)
            .current_dir(self.dir.join("work"))
            .env("COMPUTERNAME", "build-box")
            .env("KEEPANE_SESSIONS_DIR", self.dir.join("sessions"))
            .env("KEEPANE_LOG_DIR", self.dir.join("logs"))
            .env("KEEPANE_CONFIG", self.dir.join("keepane.conf"))
            .env_remove("KEEPANE")
            .env_remove("KEEPANE_PANE");
        c
    }

    fn cli(&self, args: &[&str]) -> bool {
        self.command(args).status().is_ok_and(|s| s.success())
    }

    fn out(&self, args: &[&str]) -> String {
        String::from_utf8_lossy(&self.command(args).output().expect("keepane").stdout).into_owned()
    }
}

impl Drop for OtherMachine {
    fn drop(&mut self) {
        let _ = self.cli(&["kill-server"]);
        std::thread::sleep(Duration::from_millis(500));
        drop(self.drive.take());
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Part 4: panes on another machine. Paired off the picture (each trusts
/// the other's key, all of it given); its sessions under its name in the
/// tree, a message to its agent, then the dashboard: its panes, busy, the
/// inbox.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_promo_machines() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT_PMACH").unwrap_or_else(|_| "target/promo-machines".into());
    stand_in_agents();
    let zh = promo_lang() == "zh";
    let conf = "set -g pane-border-status top\nset -g pane-border-format \" #{pane_name} \"\n";
    let mut d = promo_start("pmach", &out_dir, conf, TOUR_COLS, TOUR_ROWS);
    let exe = d.exe.clone();
    let other = OtherMachine::start(&exe, "pmach-buildbox", 7693);
    // On the build box: the tests running, an agent waiting for work.
    assert!(other.cli(&["rename-pane", "-t", "ci:0.0", "tests"]));
    assert!(other.cli(&[
        "send-keys",
        "-t",
        "ci:0.0",
        "1..400 | % { \"test case_$_ ... ok\"; Start-Sleep -Milliseconds 300 }",
        "Enter"
    ]));
    assert!(other.cli(&["split-window", "-h", "-t", "ci:0.0"]));
    assert!(other.cli(&["rename-pane", "-t", "ci:0.1", "claude"]));
    assert!(other.cli(&["set-work-mode", "-t", "ci:0.1", "ai"]));
    assert!(other.cli(&["send-keys", "-t", "ci:0.1", "claude fixer", "Enter"]));
    let (rec, socket) = (&mut d.rec, d.socket.clone());
    rec.quiet = true;

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.type_line("keepane rename-pane shell; clear");
    rec.pump(Duration::from_millis(800));
    // Paired: each machine trusts the other's key and gives it all.
    let project = d.project();
    let here = |args: &[&str]| {
        let o = keepane_at(&exe, &socket, &project).args(args).output().expect("keepane");
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    here(&["web-start", "-p", "7692", "-b", "127.0.0.1"]);
    let key_here = here(&["link-id"]).split_whitespace().next().unwrap().to_string();
    let key_there = other.out(&["link-id"]).split_whitespace().next().unwrap().to_string();
    here(&["link-trust", "127.0.0.1:7693", &key_there]);
    assert!(other.cli(&["link-trust", "127.0.0.1:7692", &key_here]));
    here(&["link-allow", "127.0.0.1:7693", "--full"]);
    assert!(other.cli(&["link-allow", "127.0.0.1:7692", "--full"]));
    let rec = &mut d.rec;
    rec.quiet = false;
    rec.hold(3);

    // The tree: this machine's sessions, then the build box's.
    rec.key("\x02w");
    rec.until("the build box", |s| s.contents().contains("build-box"), 15);
    rec.hold(6);
    // Over to the build box: its session, window and panes.
    rec.key("l");
    rec.hold(10);
    rec.key("q");
    rec.hold(2);

    // A message to its agent, from here.
    rec.type_line("clear");
    let task = if zh {
        "修一下解析器的 bug，然后跑一遍测试"
    } else {
        "fix the blank line bug, then run the tests"
    };
    rec.type_line(&format!("keepane send-message --to 127.0.0.1:7693/%claude '{task}'"));
    rec.until("sent", |s| s.contents().contains("forwarded") || s.contents().contains("delivered"), 15);
    rec.hold(8);

    // The dashboard: the build box's panes with these, busy, the inbox.
    rec.key("\x02v");
    rec.until("the dashboard", |s| s.contents().contains("[1] Panes"), 15);
    rec.hold(4);
    for _ in 0..3 {
        rec.key("j");
        rec.hold(4);
    }
    rec.hold(8);
    rec.key("q");
    rec.hold(2);
    drop(other);
    d.finish();
}

/// Part 5: the group chat. A channel on this machine; one member here, one
/// on the build box (joined over link); their lines in bubbles, then the
/// messenger look; a reply in a thread, a file, the person's line.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_promo_chat() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT_PCHAT").unwrap_or_else(|_| "target/promo-chat".into());
    let zh = promo_lang() == "zh";
    let lines = if zh {
        [
            "parse_line 修好了：空行不再算一个字段，补了两个测试。",
            "收到，我在 build-box 上跑全量测试。",
            "412 个测试全过。Linux 上也没问题。",
            "好，报告附上。",
            "测试报告",
            "辛苦了，合并吧",
        ]
    } else {
        [
            "parse_line is fixed: a blank line is no field now, two tests added.",
            "On it: running the whole suite on build-box.",
            "All 412 tests pass. Linux is fine too.",
            "Great, here is the report.",
            "Test report",
            "thanks, merge it",
        ]
    };
    let mut d = promo_start("pchat", &out_dir, "set -g chat-days 0\n", CHAT_COLS, CHAT_ROWS);
    let exe = d.exe.clone();
    let other = OtherMachine::start(&exe, "pchat-buildbox", 7695);
    let socket = d.socket.clone();
    let project = d.project();
    let here = |args: &[&str]| {
        let o = keepane_at(&exe, &socket, &project).args(args).output().expect("keepane");
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    // Typed into a pane off the picture (its own window), as its program would.
    let type_here = |pane: &str, line: &str| here(&["send-keys", "-t", pane, line, "Enter"]);
    let said = |text: &str| {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let all = String::from_utf8_lossy(
                &std::process::Command::new(&exe)
                    .args(["-L", &socket, "chat-read", "release", "--all", "--peek", "-J"])
                    .output()
                    .expect("chat-read")
                    .stdout,
            )
            .into_owned();
            if all.contains(text) {
                return all;
            }
            assert!(Instant::now() < deadline, "not said: {text}\n{all}");
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    let rec = &mut d.rec;
    rec.quiet = true;
    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.type_line("keepane rename-pane shell; clear");
    rec.pump(Duration::from_millis(800));

    // Off the picture: paired, the channel, its two members.
    here(&["web-start", "-p", "7694", "-b", "127.0.0.1"]);
    let key_here = here(&["link-id"]).split_whitespace().next().unwrap().to_string();
    let key_there = other.out(&["link-id"]).split_whitespace().next().unwrap().to_string();
    here(&["link-trust", "127.0.0.1:7695", &key_there]);
    assert!(other.cli(&["link-trust", "127.0.0.1:7694", &key_here]));
    here(&["link-allow", "127.0.0.1:7695", "--full"]);
    assert!(other.cli(&["link-allow", "127.0.0.1:7694", "--full"]));
    let topic = if zh { "parse_line 空行 bug" } else { "the parse_line blank line bug" };
    here(&["chat-new", "release", "--topic", topic]);
    here(&["new-window", "-d", "-t", "work:1", "-n", "team"]);
    here(&["rename-pane", "-t", "work:1.0", "fixer"]);
    type_here("work:1.0", "keepane chat-join release --as fixer; clear");
    assert!(other.cli(&["rename-pane", "-t", "ci:0.0", "reviewer"]));
    assert!(other.cli(&[
        "send-keys",
        "-t",
        "ci:0.0",
        "keepane chat-join 127.0.0.1:7694/release --as reviewer; clear",
        "Enter"
    ]));
    let deadline = Instant::now() + Duration::from_secs(20);
    while !here(&["chat-who", "release"]).contains("reviewer") {
        assert!(Instant::now() < deadline, "the build box's member did not join");
        std::thread::sleep(Duration::from_millis(200));
    }
    type_here("work:1.0", &format!("keepane chat-say release '{}'", lines[0]));
    said(lines[0]);
    let there_say = |text: &str| {
        assert!(other.cli(&[
            "send-keys",
            "-t",
            "ci:0.0",
            &format!("keepane chat-say 127.0.0.1:7694/release '{text}'"),
            "Enter"
        ]));
    };
    there_say(lines[1]);
    said(lines[1]);

    // The chat page: bubbles, the members online.
    rec.key("\x02v");
    rec.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"), 15);
    rec.key(">");
    rec.until("the channels", |s| s.contents().contains("#release"), 15);
    rec.hold(2);
    for _ in 0..4 {
        if rec.parser.screen().contents().contains("[4] #release") {
            break;
        }
        rec.key("j");
        rec.hold(2);
    }
    rec.until("the channel", |s| s.contents().contains("[4] #release"), 5);
    rec.quiet = false;
    rec.hold(8);
    there_say(lines[2]);
    said(lines[2]);
    rec.hold(8);

    // The messenger look: names above filled bubbles, the person's right.
    here(&["set", "-g", "chat-layout", "im"]);
    rec.hold(10);

    // A reply in the build box member's thread, with a file.
    let all = said(lines[2]);
    let v: serde_json::Value = serde_json::from_str(&all).expect("chat-read -J");
    let seq = v["lines"]
        .as_array()
        .and_then(|ls| ls.iter().find(|x| x["text"].as_str() == Some(lines[2]))?["seq"].as_u64())
        .unwrap_or_else(|| panic!("the line's number: {all}"));
    type_here("work:1.0", &format!("keepane chat-say release --re {seq} '{}'", lines[3]));
    said(lines[3]);
    rec.hold(8);
    let report = if zh { "测试报告.md" } else { "test-report.md" };
    type_here(
        "work:1.0",
        &format!("'# {}' | Set-Content {report}; keepane chat-say release --file {report} '{}'", lines[4], lines[4]),
    );
    said(report);
    rec.hold(10);

    // The person says something, from the board.
    rec.key("s");
    rec.hold(2);
    rec.type_text("@fixer ");
    rec.type_text(lines[5]);
    rec.hold(2);
    rec.key("\r");
    rec.until("said", |s| s.contents().contains(lines[5]), 10);
    rec.hold(12);
    rec.key("q");
    rec.hold(2);
    drop(other);
    d.finish();
}

/// Part 6: sharing. `keepane share` of a folder: its link and code; the
/// phone opens it (the folder's page, a picture, a video in the browser's
/// player); a file for once; the phone page's Shares.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_promo_share() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT_PSHARE").unwrap_or_else(|_| "target/promo-share".into());
    let zh = promo_lang() == "zh";
    unsafe {
        std::env::set_var("KEEPANE_PHONE_LANG", if zh { "zh-CN" } else { "en" });
        std::env::set_var("KEEPANE_PHONE_MODE", "term");
    }
    let mut d = promo_start("pshare", &out_dir, "", TOUR_COLS, TOUR_ROWS);
    // What is shared: a folder of pictures and a video, and notes.
    let img = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/img");
    // Away from the user's folders: `share` says the path it resolved, and
    // a drive letter stands for it on the screen.
    let public = std::path::PathBuf::from(std::env::var("PUBLIC").unwrap_or_else(|_| r"C:\Users\Public".into()))
        .join("keepane-demo");
    let _ = std::fs::remove_dir_all(&public);
    let folder = public.join("screenshots");
    std::fs::create_dir_all(&folder).unwrap();
    for f in ["dashboard.png", "chart.png", "keepane-clock.mp4"] {
        std::fs::copy(img.join(f), folder.join(f)).expect("a picture");
    }
    let notes = if zh {
        "# 发布说明\n\n- 语音输入\n- 手机页面重做\n"
    } else {
        "# Release notes\n\n- Speak in the terminal\n- A new phone page\n"
    };
    std::fs::write(public.join("notes.md"), notes).unwrap();
    let shared = Drive::map(&public);
    let exe = d.exe.clone();
    let socket = d.socket.clone();
    let project = d.project();
    let here = |args: &[&str]| {
        let o = keepane_at(&exe, &socket, &project).args(args).output().expect("keepane");
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let rec = &mut d.rec;
    rec.quiet = true;
    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.type_line("clear");
    // The page on this machine only: the links on its address.
    let status = here(&["web-start", "-p", "7696", "-b", "127.0.0.1"]);
    let page = keepane::web::status_url(&status).expect("serving").to_string();
    rec.pump(Duration::from_millis(800));
    rec.quiet = false;
    rec.hold(2);
    rec.type_line(&format!("keepane share {}\\screenshots", shared.0));
    rec.until("the code", |s| s.contents().contains("/s/"), 15);
    rec.hold(12);
    let shares: serde_json::Value = serde_json::from_str(&here(&["share", "-l", "-J"])).expect("share -l -J");
    let link = shares["shares"]
        .as_array()
        .and_then(|a| a.iter().find_map(|s| s["links"].as_array()?.first()?.as_str().map(String::from)))
        .unwrap_or_else(|| panic!("a link: {shares}"));

    let mut phone = Phone::start(&out_dir);
    phone.step(&format!("{{\"do\":\"visit\",\"url\":{}}}", json_string(&link)));
    promo_phone(rec, &mut phone, 8);
    phone.step(&format!("{{\"do\":\"visit\",\"url\":{}}}", json_string(&format!("{link}?f=dashboard.png"))));
    promo_phone(rec, &mut phone, 8);
    phone.step(&format!(
        "{{\"do\":\"visit\",\"url\":{},\"ms\":2000}}",
        json_string(&format!("{link}?f=keepane-clock.mp4"))
    ));
    promo_phone(rec, &mut phone, 8);

    // For once: it asks first, and ends when seen.
    rec.type_line("clear");
    rec.type_line(&format!("keepane share {}\\notes.md --once", shared.0));
    rec.until("the second code", |s| s.contents().contains("/s/"), 15);
    rec.hold(8);
    let shares: serde_json::Value = serde_json::from_str(&here(&["share", "-l", "-J"])).expect("share -l -J");
    let once = shares["shares"]
        .as_array()
        .and_then(|a| {
            a.iter()
                .filter(|s| s["once"] == true)
                .find_map(|s| s["links"].as_array()?.first()?.as_str().map(String::from))
        })
        .unwrap_or_else(|| panic!("the link for once: {shares}"));
    phone.step(&format!("{{\"do\":\"visit\",\"url\":{}}}", json_string(&once)));
    promo_phone(rec, &mut phone, 8);
    phone.step(&format!("{{\"do\":\"open\",\"url\":{}}}", json_string(&page)));
    phone.step("{\"do\":\"goto\",\"place\":\"shares\"}");
    promo_phone(rec, &mut phone, 12);
    drop(phone);
    d.finish();
    drop(shared);
    let _ = std::fs::remove_dir_all(&public);
}

/// Part 7: the settings board (prefix g), then the themes one by one as the
/// cursor goes (`pick-theme`), down to the Y2K ones, an agent beside.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_promo_themes() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT_PTHEME").unwrap_or_else(|_| "target/promo-themes".into());
    stand_in_agents();
    let conf = "set -g pane-border-status top\nset -g pane-border-format \" #{pane_name} \"\n";
    let mut d = promo_start("ptheme", &out_dir, conf, TOUR_COLS, TOUR_ROWS);
    let socket = d.socket.clone();
    let rec = &mut d.rec;
    rec.quiet = true;
    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.type_line(&format!("keepane -L {socket} new -s work"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    rec.type_line("keepane rename-pane shell; clear");
    rec.pump(Duration::from_millis(800));
    rec.key("\x02%");
    rec.pump(Duration::from_millis(800));
    rec.type_line("keepane set-work-mode ai; claude fixer");
    rec.wait_for("the agent", |s| s.contents().contains("waiting for a message"), 20);
    rec.key("\x02o");
    rec.quiet = false;
    rec.hold(3);

    // The settings board: every option by group, keys too.
    rec.key("\x02g");
    rec.until("the settings", |s| s.contents().contains("Settings") || s.contents().contains("settings"), 15);
    rec.hold(6);
    for _ in 0..6 {
        rec.key("j");
        rec.hold(2);
    }
    rec.hold(6);
    rec.key("q");
    rec.hold(2);

    // The themes, each shown as the cursor reaches it.
    // From the command prompt (prefix :): the menu is the client's.
    rec.key("\x02:");
    rec.hold(2);
    rec.type_line("pick-theme");
    rec.hold(6);
    for i in 0..16 {
        rec.key("j");
        // The light ones and the Y2K ones a little longer.
        rec.hold(if (3..11).contains(&i) { 3 } else { 6 });
    }
    rec.hold(4);
    // Back up to the first Y2K theme, chosen.
    for _ in 0..3 {
        rec.key("k");
        rec.hold(3);
    }
    rec.key("\r");
    rec.hold(6);
    // Over to the agent's pane: the status line says it as a friend list does.
    rec.key("\x02o");
    rec.hold(14);
    d.finish();
}

/// The clock (prefix t) over a pane running a build: each time it is put
/// on, the next of what moves under it (`clock-mode-animation cycle`, set), the
/// monitor, the rain, the bars, all going with the machine.
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_clock() {
    let out_dir = std::env::var("KEEPANE_DEMO_OUT10").unwrap_or_else(|_| "target/demo-frames-10".into());
    let mut d = Demo::start("clockdemo", &out_dir, "");
    // A stand-in build: lines to print, cores kept busy (each thread in a
    // rhythm of its own, so the load rises and falls), a file written now
    // and then for the disks.
    std::fs::write(
        d.tmp.join("project").join("build.ps1"),
        r#"$t0 = [DateTime]::UtcNow
$n = [Environment]::ProcessorCount
$jobs = 1..$n | ForEach-Object {
    Start-ThreadJob -ThrottleLimit $n -ArgumentList $_, $n, $t0 {
        param($k, $n, $t0)
        while (($s = ([DateTime]::UtcNow - $t0).TotalSeconds) -lt 70) {
            # One load for all: up and down every 10 s, more cores busy the higher it is.
            $level = (1 - [Math]::Cos($s / 10 * 2 * [Math]::PI)) / 2
            if ($k / $n -le $level) {
                $busy = [DateTime]::UtcNow.AddMilliseconds(100)
                while ([DateTime]::UtcNow -lt $busy) { $x = 0; for ($i = 0; $i -lt 5000; $i++) { $x += $i } }
            } else {
                Start-Sleep -Milliseconds 100
            }
        }
    }
}
$file = Join-Path $env:TEMP "keepane-demo-build.bin"
$block = [byte[]]::new(16MB)
$crates = 'serde', 'tokio', 'vt100', 'chrono', 'unicode-width', 'portable-pty', 'sha2', 'qrcode', 'ed25519-dalek', 'keepane'
for ($i = 1; $i -le 800; $i++) {
    "   Compiling $($crates[$i % $crates.Count]) v0.$($i % 9).$($i % 7)"
    if ($i % 10 -eq 0) {
        # Through to the disk, not into the cache: the disks' bar moves.
        $fs = [IO.FileStream]::new($file, 'Create', 'Write', 'None', 4096, [IO.FileOptions]::WriteThrough)
        $fs.Write($block, 0, $block.Length)
        $fs.Dispose()
    }
    Start-Sleep -Milliseconds 80
}
$jobs | Stop-Job
Remove-Item $file -ErrorAction SilentlyContinue
"    Finished release""#,
    )
    .expect("build script");
    let (rec, socket) = (&mut d.rec, d.socket.clone());
    let project = d.tmp.join("project");
    let kp = |args: &[&str]| {
        let out = keepane_at(&d.exe, &socket, &project).args(args).output().expect("keepane");
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };

    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.hold(2);
    rec.type_line(&format!("keepane -L {socket} new -s build"));
    rec.wait_for("session", |s| s.contents().contains("0:pwsh*"), 30);
    // Somewhere for messages to go, out of sight: a pane that runs what
    // it is sent.
    kp(&["new", "-d", "-s", "ops"]);
    kp(&["rename-pane", "-t", "ops:0.0", "tests"]);
    kp(&["set-work-mode", "-t", "ops:0.0", "shell"]);
    // The kinds in turn, not at random: the same film each time.
    kp(&["set", "-g", "clock-mode-animation", "cycle"]);
    rec.hold(3);
    rec.type_line(".\\build.ps1");
    rec.until("the build", |s| s.contents().contains("Compiling"), 30);
    rec.hold(6);

    // The monitor: the heart beats with the cores, the disk breathes; a
    // message makes it beat early, and counts by it.
    rec.key("\x02t");
    rec.until("the monitor", |s| s.contents().contains("♥"), 10);
    rec.hold(16);
    kp(&["send-message", "-t", "%tests", "echo 'tests: 42 passed'"]);
    rec.hold(12);
    rec.still("clock-pulse");
    kp(&["send-message", "-t", "%tests", "echo 'lint: clean'"]);
    rec.hold(12);
    // q puts the clock away; the build went on under it.
    rec.key("q");
    rec.hold(4);

    // The rain: a message falls as a white drop headed by an envelope.
    rec.key("\x02t");
    rec.until("the rain", |s| s.contents().chars().any(|c| ('\u{ff66}'..='\u{ff9d}').contains(&c)), 10);
    rec.hold(10);
    kp(&["send-message", "-t", "%tests", "echo 'docs: built'"]);
    rec.hold(10);
    kp(&["send-message", "-t", "%tests", "echo 'bench: 3% faster'"]);
    rec.hold(15);
    rec.key("q");
    rec.hold(4);

    // The bars: a bar a core, memory, the disks, the network, each pane's
    // output, then messages, the CPU's watts, swap, context switches.
    rec.key("\x02t");
    rec.until("the bars", |s| s.contents().contains("OUT "), 10);
    rec.hold(14);
    kp(&["send-message", "-t", "%tests", "echo 'tests: 42 passed'"]);
    rec.hold(14);
    kp(&["send-message", "-t", "%tests", "echo 'release: ready'"]);
    rec.hold(16);
    rec.still("clock-bars");
    rec.key("q");
    rec.hold(5);

    // The sea by moonlight, a message drifting ashore; then the same in
    // dots (`clock-mode-look`).
    kp(&["set", "-g", "clock-mode-animation", "sea"]);
    rec.key("\x02t");
    rec.until("the sea", |s| s.contents().contains("\\__/"), 10);
    rec.hold(10);
    kp(&["send-message", "-t", "%tests", "echo 'deploy: done'"]);
    rec.hold(10);
    kp(&["set", "-g", "clock-mode-look", "dots"]);
    rec.hold(14);
    kp(&["set", "-g", "clock-mode-look", "plain"]);
    rec.key("q");
    rec.hold(4);

    // The cat asleep; a message wakes it.
    kp(&["set", "-g", "clock-mode-animation", "cat"]);
    rec.key("\x02t");
    rec.until("the cat", |s| s.contents().contains("-.-"), 10);
    rec.hold(14);
    kp(&["send-message", "-t", "%tests", "echo 'tests: 42 passed'"]);
    rec.hold(16);
    rec.key("q");
    rec.hold(5);

    // A dinosaur running the build's desert, a message falling to it.
    kp(&["set", "-g", "clock-mode-animation", "dino"]);
    rec.key("\x02t");
    rec.until("the dinosaur", |s| s.contents().contains("▀▄██▛"), 10);
    rec.hold(12);
    kp(&["send-message", "-t", "%tests", "echo 'tests: 42 passed'"]);
    rec.hold(12);
    rec.key("q");
    rec.hold(4);

    // A neon grid under a striped sun, quicker with the cores.
    kp(&["set", "-g", "clock-mode-animation", "synthwave"]);
    rec.key("\x02t");
    rec.until("the grid", |s| s.contents().contains("━━━━"), 10);
    rec.hold(14);
    rec.key("q");
    rec.hold(5);

    d.finish();
}

/// Everything a recording needs: a pty running a plain shell with keepane on
/// the PATH, a scratch directory, and the frame recorder itself.
struct Demo {
    rec: Recorder,
    tmp: std::path::PathBuf,
    exe: String,
    socket: String,
    /// Where the panes work, where keepane keeps its files, where its
    /// program is; given back when the demo is dropped.
    _drives: [Drive; 3],
}

/// A drive letter standing for the recording's project directory (`subst`,
/// no administrator rights needed), so the paths on screen are short and
/// say nothing about this machine. Given back when the recording ends,
/// however it ends.
struct Drive(String);

impl Drive {
    fn map(dir: &std::path::Path) -> Drive {
        for letter in ['W', 'V', 'U', 'T', 'S', 'R', 'Q'] {
            let d = format!("{letter}:");
            if std::path::Path::new(&format!("{d}\\")).exists() {
                continue;
            }
            let ok = std::process::Command::new("subst").arg(&d).arg(dir).status().is_ok_and(|s| s.success());
            if ok {
                return Drive(d);
            }
        }
        panic!("no free drive letter for the recording");
    }
}

impl Drop for Drive {
    fn drop(&mut self) {
        let _ = std::process::Command::new("subst").args([self.0.as_str(), "/d"]).status();
    }
}

impl Demo {
    fn start(socket: &str, out_dir: &str, extra_conf: &str) -> Demo {
        Demo::start_sized(socket, out_dir, extra_conf, COLS, ROWS)
    }

    fn start_sized(socket: &str, out_dir: &str, extra_conf: &str, cols: u16, rows: u16) -> Demo {
        let exe = env!("CARGO_BIN_EXE_keepane").to_string();
        // The pictures are public: the machine is "laptop" on screen (`#H`,
        // a person's `you@...` in a channel), never this one's name.
        unsafe { std::env::set_var("COMPUTERNAME", "laptop") };
        std::fs::create_dir_all(out_dir).expect("create out dir");
        // A recording that failed half way leaves its server behind; start
        // from nothing so the take is the same every time.
        let _ = std::process::Command::new(&exe).args(["-L", socket, "kill-server"]).status();
        let tmp = std::env::temp_dir().join(format!("keepane-{socket}-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).expect("temp dir");
        // A project to work in: a git repository (its branch is on the status
        // line) on a drive of its own.
        let project = tmp.join("project");
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(project.join("README.md"), "# demo\n").expect("project file");
        let _ = std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&project).status();
        let drive = Drive::map(&project);
        // keepane's own files (sessions, the shells' start files) and its
        // program on drives of their own too: prefix e shows where they are.
        let data = Drive::map(&tmp);
        let exe_dir = std::path::Path::new(&exe).parent().unwrap().to_path_buf();
        let bin = Drive::map(&exe_dir);
        // And a PATH of the system's directories and the tools the
        // recordings run (git, node, pwsh), not this machine's whole PATH.
        // What a recording put in front itself (the stand-in agents, under
        // the temp directory) stays in front.
        let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let temp = std::env::temp_dir();
        let own = std::env::var("PATH").unwrap_or_default();
        let mut path: Vec<String> = own
            .split(';')
            .filter(|p| !p.is_empty() && std::path::Path::new(p).starts_with(&temp))
            .map(String::from)
            .collect();
        path.extend([
            format!(r"{}\", bin.0),
            format!(r"{sys}\system32"),
            sys.clone(),
            format!(r"{sys}\System32\Wbem"),
            format!(r"{sys}\System32\WindowsPowerShell\v1.0"),
            format!(r"{sys}\System32\OpenSSH"),
        ]);
        for tool in ["pwsh.exe", "git.exe", "node.exe"] {
            let found = std::process::Command::new("where.exe").arg(tool).output().ok();
            let first =
                found.as_ref().and_then(|o| String::from_utf8_lossy(&o.stdout).lines().next().map(String::from));
            if let Some(dir) = first.as_deref().and_then(|f| std::path::Path::new(f.trim()).parent()) {
                let dir = dir.to_string_lossy().into_owned();
                if !path.contains(&dir) {
                    path.push(dir);
                }
            }
        }
        let path = path.join(";");

        // A short prompt, so the recording shows keepane rather than path names.
        let prompt = tmp.join("prompt.ps1");
        // No prediction and no shared history: a recording must show keepane,
        // never whatever this machine's shell history happens to hold.
        // A shell started with a script of its own gets no prompt hook from
        // keepane, so the script installs it: the panes report their commands
        // (`pane-timestamps`, the history log) as a plain pwsh does.
        std::fs::write(
            &prompt,
            // The project's drive, so that `list-panes` (which prints each
            // pane's directory) and the status line show a short path. Only
            // the shell the recording starts in goes there and is cleared: a
            // pane starts where keepane puts it, a resumed one with what it
            // showed before.
            format!(
                "function global:prompt {{ 'PS> ' }}\n\
                 $Host.UI.RawUI.WindowTitle = 'pwsh'\n\
                 try {{ Set-PSReadLineOption -PredictionSource None -HistorySaveStyle SaveNothing }} catch {{}}\n\
                 if (-not $env:KEEPANE) {{ Set-Location {}\\ }}\n\
                 {}\n\
                 if (-not $env:KEEPANE) {{ Clear-Host }}\n",
                drive.0,
                keepane::config::PROMPT_HOOK
            ),
        )
        .expect("prompt script");
        let shell = format!("pwsh.exe -NoLogo -NoProfile -NoExit -File {}", prompt.display());
        let conf = tmp.join("keepane.conf");
        // The recordings wear the Paper Dark theme from themes/, status line
        // and all: the branch, the directory, the machine's load, the clock.
        // The focus frame is slowed down so that the pictures, taken five
        // times a second, catch it moving (160 ms, the default, falls
        // between two of them).
        // The look: KEEPANE_DEMO_THEME names a theme file (paper for the light
        // pictures), paper-dark when it is not set.
        let name = std::env::var("KEEPANE_DEMO_THEME").unwrap_or_else(|_| "paper-dark".into());
        let theme = std::fs::read_to_string(format!("{}/themes/{name}.conf", env!("CARGO_MANIFEST_DIR")))
            .unwrap_or_else(|e| panic!("themes/{name}.conf: {e}"));
        std::fs::write(
            &conf,
            format!("set -g default-command \"{shell}\"\n{theme}\nset -g animation-time 600\n{extra_conf}"),
        )
        .expect("config");

        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).expect("openpty");
        // The recording starts in a plain shell: keepane is started from it, and
        // detaching comes back to it.
        let mut cmd = CommandBuilder::new("pwsh.exe");
        cmd.args(["-NoLogo", "-NoProfile", "-NoExit", "-File", &prompt.to_string_lossy()]);
        cmd.env("PATH", &path);
        cmd.env("KEEPANE_SESSIONS_DIR", format!(r"{}\sessions", data.0));
        cmd.env("KEEPANE_LOG_DIR", format!(r"{}\logs", data.0));
        cmd.env("KEEPANE_CONFIG", conf.to_string_lossy().to_string());
        cmd.env_remove("KEEPANE");
        cmd.env_remove("KEEPANE_PANE");
        let child = pair.slave.spawn_command(cmd).expect("spawn keepane");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("reader");
        let writer = pair.master.take_writer().expect("writer");
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        // Never drop the master on this thread: ClosePseudoConsole waits for
        // conhost, which may be blocked writing to us.
        std::mem::forget(pair.master);

        let rec = Recorder {
            parser: vt100::Parser::new(rows, cols, 200),
            rx,
            writer,
            out_dir: out_dir.to_string(),
            frame: 0,
            raw: Vec::new(),
            child,
            side: String::new(),
            quiet: false,
        };
        Demo { rec, tmp, exe, socket: socket.to_string(), _drives: [drive, data, bin] }
    }

    /// The recording's project folder (its own drive on the screen).
    fn project(&self) -> std::path::PathBuf {
        self.tmp.join("project")
    }

    /// Kill the server (and with it every pane) and the scratch directory.
    fn finish(mut self) {
        self.kill_server();
        let _ = self.rec.child.kill();
        let _ = std::fs::remove_dir_all(&self.tmp);
        println!("wrote {} frames to {}", self.rec.frame, self.rec.out_dir);
    }

    fn kill_server(&self) {
        let _ = std::process::Command::new(&self.exe)
            .args(["-L", &self.socket, "kill-server"])
            .env("KEEPANE_SESSIONS_DIR", self.tmp.join("sessions").to_string_lossy().to_string())
            .status();
    }
}

/// A recording that fails half way still takes its server down: left
/// running, it holds target\release\keepane.exe and the next build fails.
impl Drop for Demo {
    fn drop(&mut self) {
        self.kill_server();
    }
}

/// keepane for a recording's server, run from the recording's project folder:
/// a pane it makes (`new-window`, `split-window`) starts there, not in the
/// folder the test runs in (the repository, where the panes' programs would
/// leave their files).
fn keepane_at(exe: &str, socket: &str, dir: &std::path::Path) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    c.args(["-L", socket]).current_dir(dir);
    c
}

struct Recorder {
    parser: vt100::Parser,
    rx: mpsc::Receiver<Vec<u8>>,
    writer: Box<dyn Write + Send>,
    out_dir: String,
    frame: u32,
    raw: Vec<u8>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    /// What the panel beside the terminal shows in each frame from now (a
    /// JSON object, "side" in the frame), for the tour; empty: no panel.
    side: String,
    /// Set: the steps go on, no frame kept (a take's setting up, off the
    /// picture).
    quiet: bool,
}

impl Recorder {
    /// Drain the pty for `d`, answering the cursor-position requests ConPTY
    /// makes before it lets a child run.
    fn pump(&mut self, d: Duration) {
        let end = Instant::now() + d;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            match self.rx.recv_timeout(left) {
                Ok(b) => {
                    self.raw.extend_from_slice(&b);
                    self.parser.process(&b);
                    let n = b.windows(4).filter(|w| *w == b"\x1b[6n").count();
                    for _ in 0..n {
                        let (r, c) = self.parser.screen().cursor_position();
                        let reply = format!("\x1b[{};{}R", r + 1, c + 1);
                        self.writer.write_all(reply.as_bytes()).expect("answer DSR");
                        self.writer.flush().expect("flush DSR");
                    }
                }
                Err(_) => break,
            }
        }
    }

    fn wait_for(&mut self, what: &str, pred: impl Fn(&vt100::Screen) -> bool, secs: u64) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !pred(self.parser.screen()) {
            assert!(
                Instant::now() < deadline,
                "timeout waiting for {what}:\n{}\nraw ({} bytes): {:?}\nchild: {:?}",
                self.parser.screen().contents(),
                self.raw.len(),
                String::from_utf8_lossy(&self.raw[..self.raw.len().min(600)]),
                self.child.try_wait()
            );
            self.pump(Duration::from_millis(100));
        }
    }

    /// Wait as `wait_for` does, recording the frames meanwhile: what shows
    /// up while waiting (a script printing line by line) is in the picture.
    fn until(&mut self, what: &str, pred: impl Fn(&vt100::Screen) -> bool, secs: u64) {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while !pred(self.parser.screen()) {
            assert!(Instant::now() < deadline, "timeout waiting for {what}:\n{}", self.parser.screen().contents());
            self.hold(1);
        }
    }

    /// Record `n` frames, one every FRAME_MS.
    fn hold(&mut self, n: u32) {
        for _ in 0..n {
            self.pump(Duration::from_millis(FRAME_MS));
            self.snapshot();
        }
    }

    fn key(&mut self, s: &str) {
        let _ = self.writer.write_all(s.as_bytes());
        let _ = self.writer.flush();
        self.pump(Duration::from_millis(120));
    }

    /// Type text the way a person does, without pressing Enter.
    fn type_text(&mut self, text: &str) {
        for (i, ch) in text.chars().enumerate() {
            let mut buf = [0u8; 4];
            let _ = self.writer.write_all(ch.encode_utf8(&mut buf).as_bytes());
            let _ = self.writer.flush();
            self.pump(Duration::from_millis(45));
            // A frame every few characters keeps the typing visible.
            if i % 4 == 0 {
                self.snapshot();
            }
        }
        self.snapshot();
    }

    /// Type a line the way a person does, then press Enter.
    fn type_line(&mut self, text: &str) {
        self.type_text(text);
        let _ = self.writer.write_all(b"\r");
        let _ = self.writer.flush();
        self.pump(Duration::from_millis(120));
    }

    /// One frame: every row as runs of identically styled text.
    fn snapshot(&mut self) {
        if self.quiet {
            return;
        }
        self.frame += 1;
        let path = format!("{}/f{:04}.json", self.out_dir, self.frame);
        std::fs::write(path, self.frame_json()).expect("write frame");
    }

    /// The screen as it is now, kept as the still `name` (the site's and
    /// the README's pictures are cut here, so a new take re-cuts them).
    fn still(&mut self, name: &str) {
        let path = format!("{}/still-{name}.json", self.out_dir);
        std::fs::write(path, self.frame_json()).expect("write still");
    }

    fn frame_json(&self) -> String {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let mut json = String::with_capacity(8192);
        let _ = write!(json, "{{\"cols\":{cols},\"rows\":{rows},\"lines\":[");
        for y in 0..rows {
            if y > 0 {
                json.push(',');
            }
            json.push('[');
            let mut first = true;
            let mut run = String::new();
            let mut run_style: Option<(String, String, bool, bool, bool, bool)> = None;
            let mut x = 0;
            while x < cols {
                let Some(cell) = screen.cell(y, x) else {
                    x += 1;
                    continue;
                };
                let wide = cell.is_wide();
                let style = (
                    color(cell.fgcolor()),
                    color(cell.bgcolor()),
                    cell.bold(),
                    cell.inverse(),
                    cell.dim(),
                    cell.underline(),
                );
                let text = cell.contents();
                let mut text = if text.is_empty() { " ".to_string() } else { text.to_string() };
                // A wide character (Chinese, most emoji) takes two cells: a NUL
                // holds the second, so the renderer counts one cell per
                // character and draws nothing for the NUL.
                if wide {
                    text.push('\0');
                }
                match &run_style {
                    Some(s) if *s == style => run.push_str(&text),
                    Some(s) => {
                        push_run(&mut json, &mut first, s, &run);
                        run.clear();
                        run.push_str(&text);
                        run_style = Some(style);
                    }
                    None => {
                        run.push_str(&text);
                        run_style = Some(style);
                    }
                }
                x += if wide { 2 } else { 1 };
            }
            if let Some(s) = &run_style {
                push_run(&mut json, &mut first, s, &run);
            }
            json.push(']');
        }
        let (cy, cx) = screen.cursor_position();
        let _ = write!(json, "],\"cursor\":[{cx},{cy}],\"cursor_visible\":{}", !screen.hide_cursor());
        if !self.side.is_empty() {
            let _ = write!(json, ",\"side\":{}", self.side);
        }
        json.push('}');
        json
    }

    /// The panel beside the terminal from the next frame on: a chapter's
    /// number, title and a few lines saying what it shows.
    fn caption(&mut self, n: u32, title: &str, lines: &[&str]) {
        let lines: Vec<String> = lines.iter().map(|l| json_string(l)).collect();
        self.side = format!("{{\"n\":{n},\"title\":{},\"lines\":[{}]}}", json_string(title), lines.join(","));
    }

    /// The panel shows the phone: the chapter's title over its picture.
    fn phone(&mut self, n: u32, title: &str, picture: &str) {
        self.side = format!("{{\"n\":{n},\"title\":{},\"phone\":{}}}", json_string(title), json_string(picture));
    }
}

/// `keepane web` in a phone-sized Edge (tools/phone-driver.mjs), one step at
/// a time, with a picture after each for the tour's panel.
struct Phone {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: std::io::BufReader<std::process::ChildStdout>,
    dir: String,
    shots: u32,
}

impl Phone {
    fn start(dir: &str) -> Phone {
        // puppeteer-core lives where tools/make-demos.ps1 put it; the driver
        // is copied beside it so that its import resolves there.
        let npm = std::env::var("KEEPANE_PHONE_NPM")
            .unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/target/phone-shots/npm").into());
        let driver = std::path::Path::new(&npm).join("phone-driver.mjs");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/phone-driver.mjs"), &driver)
            .expect("copy the phone driver (run tools/make-demos.ps1, which installs puppeteer-core)");
        let edge = [
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists())
        .expect("Microsoft Edge");
        let mut child = std::process::Command::new("node")
            .arg(&driver)
            .arg(edge)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("node");
        let stdin = child.stdin.take();
        let stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        Phone { child, stdin, stdout, dir: dir.to_string(), shots: 0 }
    }

    /// One step; the driver answers when it is done.
    fn step(&mut self, json: &str) {
        use std::io::BufRead;
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{json}").expect("to the phone driver");
        stdin.flush().unwrap();
        let mut answer = String::new();
        self.stdout.read_line(&mut answer).expect("from the phone driver");
        assert_eq!(answer.trim(), "ok", "phone: {json}");
    }

    /// A picture of the phone's screen now; its path.
    fn shot(&mut self) -> String {
        self.shots += 1;
        let path = format!("{}/phone-{:03}.png", self.dir, self.shots);
        self.step(&format!("{{\"do\":\"shot\",\"path\":{}}}", json_string(&path)));
        path
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        if let Some(mut stdin) = self.stdin.take() {
            let _ = writeln!(stdin, "{{\"do\":\"quit\"}}");
        }
        // Closed now; a driver that still does not end is ended.
        let deadline = Instant::now() + Duration::from_secs(5);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
    }
}

fn push_run(json: &mut String, first: &mut bool, style: &(String, String, bool, bool, bool, bool), text: &str) {
    if !*first {
        json.push(',');
    }
    *first = false;
    let _ = write!(
        json,
        "{{\"fg\":\"{}\",\"bg\":\"{}\",\"b\":{},\"i\":{},\"d\":{},\"u\":{},\"t\":{}}}",
        style.0,
        style.1,
        style.2,
        style.3,
        style.4,
        style.5,
        json_string(text)
    );
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// "default", "0".."255" or "#rrggbb".
fn color(c: vt100::Color) -> String {
    match c {
        vt100::Color::Default => "default".into(),
        vt100::Color::Idx(i) => i.to_string(),
        vt100::Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
    }
}

/// One still of the theme KEEPANE_DEMO_THEME names (paper-dark when not
/// set): two windows, three panes, to see a theme's colours and shapes
/// before and after a change. Not in make-demos.ps1 (no picture of the docs).
///
/// ```powershell
/// $env:KEEPANE_DEMO_THEME = "y2k-sky"; $env:KEEPANE_DEMO_OUT = "target/theme-frames"
/// cargo test --release --test demo_frames -- --ignored --exact record_theme_still
/// pwsh -File tools/render-frames.ps1 -In target/theme-frames -Out target/theme-png -Only 0
/// ```
#[test]
#[ignore = "recording, not an assertion; run with --ignored"]
fn record_theme_still() {
    let theme = std::env::var("KEEPANE_DEMO_THEME").unwrap_or_else(|_| "paper-dark".into());
    let out_dir = std::env::var("KEEPANE_DEMO_OUT").unwrap_or_else(|_| "target/theme-frames".into());
    let mut d = Demo::start("themes", &out_dir, "");
    let (rec, socket) = (&mut d.rec, d.socket.clone());
    rec.wait_for("shell", |s| s.contents().contains("PS>"), 30);
    rec.type_line(&format!("keepane -L {socket} new -s dev"));
    rec.wait_for("session", |s| s.contents().contains("dev"), 30);
    rec.hold(3);
    rec.key("\x02c");
    rec.hold(3);
    rec.key("\x020");
    rec.hold(3);
    rec.key("\x02%");
    rec.hold(3);
    rec.type_line("git status --short; 'clean'");
    rec.hold(3);
    rec.key("\x02\"");
    rec.hold(3);
    rec.type_line("1..3 | ForEach-Object { \"build step $_ ok\" }");
    rec.hold(6);
    rec.still(&theme);
    d.finish();
}
