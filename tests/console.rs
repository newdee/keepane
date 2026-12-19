#![cfg(windows)]
//! Runs the real `keepane.exe` client inside a ConPTY, so the console code path
//! (raw mode, ReadConsoleInputW, WriteConsoleW, alternate screen) is exercised
//! exactly as under Windows Terminal.

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
// NOTE: never drop a ConPTY master on the thread that also drains its output:
// ClosePseudoConsole waits for conhost, which may be blocked writing to us.
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The sessions directory of the test that asks: one a test (libtest runs
/// each on a thread named after it). A session a test's server saves as it
/// ends keeps its name taken (`new -s t`: "t is saved"), and a test that ends
/// removes its directory, so a directory shared by the tests made one's
/// outcome hang on which others ran before it. What earlier runs left goes
/// once it is an hour old (a run going on beside this one keeps its own).
fn sessions_dir() -> String {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    SWEPT.call_once(|| {
        let mine = format!("keepane-console-sessions-{}-", std::process::id());
        for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if name.starts_with("keepane-console-sessions-")
                && !name.starts_with(&mine)
                && age.is_some_and(|a| a > Duration::from_secs(3600))
            {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    });
    let test: String = std::thread::current()
        .name()
        .unwrap_or("main")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    std::env::temp_dir()
        .join(format!("keepane-console-sessions-{}-{test}", std::process::id()))
        .to_string_lossy()
        .into_owned()
}

/// An empty config file for the servers these tests start, so what they
/// check does not depend on the machine's own `~/.keepane.conf` (a theme there
/// changes the status line they look for). The first config file that
/// exists wins, so this has to be a file, not a path to nothing.
/// The servers' logs: under the test's own directory, never the real
/// server.log.
fn log_dir() -> String {
    std::path::Path::new(&sessions_dir()).join("logs").to_string_lossy().into_owned()
}

fn empty_config() -> String {
    // Nothing but: what a test's earlier server saved not brought back by
    // the next one it starts.
    let p = std::env::temp_dir().join(format!("keepane-console-base-{}.conf", std::process::id()));
    if !p.exists() {
        std::fs::write(&p, "set -g restore-on-start off\n").unwrap();
    }
    p.to_string_lossy().into_owned()
}

/// The real client binary with the test environment.
fn keepane() -> std::process::Command {
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_keepane"));
    c.env("KEEPANE_SESSIONS_DIR", sessions_dir());
    c.env("KEEPANE_CONFIG", empty_config());
    c.env("KEEPANE_LOG_DIR", log_dir());
    c.env("KEEPANE_NO_UPDATE_CHECK", "1");
    c
}

struct Term {
    parser: vt100::Parser,
    rx: mpsc::Receiver<Vec<u8>>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    raw: Vec<u8>,
    /// The `-L` socket the client was started with: its server is stopped
    /// when the test ends, passing or not, so a failed test does not leave
    /// a server holding target\debug\keepane.exe open (which fails the next
    /// build).
    socket: Option<String>,
}

impl Drop for Term {
    fn drop(&mut self) {
        if let Some(s) = &self.socket {
            let _ = keepane().args(["-L", s, "kill-server"]).output();
        }
    }
}

impl Term {
    fn spawn(args: &[&str], cols: u16, rows: u16) -> Term {
        Term::spawn_env(args, cols, rows, &[])
    }

    fn spawn_env(args: &[&str], cols: u16, rows: u16, env: &[(&str, &str)]) -> Term {
        let pty = native_pty_system();
        let pair = pty.openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_keepane"));
        cmd.args(args);
        cmd.env_remove("KEEPANE_PANE"); // make sure we do not look nested
        cmd.env_remove("KEEPANE");
        cmd.env("KEEPANE_SESSIONS_DIR", sessions_dir()); // keep autosave out of the real directory
        cmd.env("KEEPANE_CONFIG", empty_config()); // and the machine's config out of the test
        cmd.env("KEEPANE_LOG_DIR", log_dir()); // and its server.log
        cmd.env("KEEPANE_NO_UPDATE_CHECK", "1"); // and GitHub
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = pair.slave.spawn_command(cmd).unwrap();
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().unwrap();
        let writer = pair.master.take_writer().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        // Keep the master alive for the life of the test.
        std::mem::forget(pair.master);
        let socket = args.windows(2).find(|w| w[0] == "-L").map(|w| w[1].to_string());
        Term { parser: vt100::Parser::new(rows, cols, 200), rx, writer, child, raw: Vec::new(), socket }
    }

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
                    // ConPTY (INHERIT_CURSOR) asks where the cursor is before
                    // it lets the child run; a real terminal answers, so do we.
                    let n = b.windows(4).filter(|w| w == b"\x1b[6n").count();
                    for _ in 0..n {
                        let (r, c) = self.parser.screen().cursor_position();
                        self.send(&format!("\x1b[{};{}R", r + 1, c + 1));
                    }
                }
                Err(_) => break,
            }
        }
    }

    fn wait_for(&mut self, what: &str, pred: impl Fn(&vt100::Screen) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !pred(self.parser.screen()) {
            assert!(
                Instant::now() < deadline,
                "timeout waiting for {what}\nscreen:\n{}\nraw ({} bytes): {:?}\nchild: {:?}",
                self.parser.screen().contents(),
                self.raw.len(),
                String::from_utf8_lossy(&self.raw[..self.raw.len().min(2000)]),
                self.child.try_wait()
            );
            self.pump(Duration::from_millis(100));
        }
    }

    fn send(&mut self, s: &str) {
        self.writer.write_all(s.as_bytes()).unwrap();
        self.writer.flush().unwrap();
    }

    fn wait_exit(&mut self) -> u32 {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(Some(st)) = self.child.try_wait() {
                self.pump(Duration::from_millis(200));
                return st.exit_code();
            }
            assert!(Instant::now() < deadline, "client did not exit\n{}", self.parser.screen().contents());
            self.pump(Duration::from_millis(100));
        }
    }

    fn row(&self, y: u16) -> String {
        self.parser.screen().rows(0, self.parser.screen().size().1).nth(y as usize).unwrap_or_default()
    }
}

/// Chinese typed into the client, as a terminal hands an input method's
/// text to a console (UTF-8 through ConPTY, key records to the client),
/// reaches the pane as typed: sent whole, as a phrase is committed, or a
/// character at a time (issue #2: characters came out as 翻).
#[test]
fn chinese_typed_into_the_client_reaches_the_pane_as_typed() {
    let socket = format!("console-zh-{}", std::process::id());
    let mut t = Term::spawn(&["-L", &socket, "new", "-s", "z", "cmd.exe", "/q", "/k", "prompt keepane$g"], 100, 24);
    t.wait_for("prompt", |s| s.contents().contains("keepane>"));
    let pane = |socket: &str| {
        let out = keepane().args(["-L", socket, "capture-pane", "-p", "-t", "z"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let text = "生产的严重及高危漏洞，并复现，将存在的";
    let wait_echo = |t: &mut Term, mark: &str| {
        let want = format!("{mark}{text}");
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let shown = pane(&socket);
            if shown.matches(&want).count() >= 2 {
                break;
            }
            assert!(Instant::now() < deadline, "{want:?} not echoed as typed; the pane:\n{shown}");
            t.pump(Duration::from_millis(100));
        }
    };
    // A phrase at once.
    t.send(&format!("echo A{text}\r"));
    wait_echo(&mut t, "A");
    // A character at a time.
    t.send("echo B");
    for c in text.chars() {
        t.send(&c.to_string());
        t.pump(Duration::from_millis(20));
    }
    t.send("\r");
    wait_echo(&mut t, "B");
    let _ = keepane().args(["-L", &socket, "kill-server"]).output();
}

#[test]
fn real_client_in_conpty() {
    let socket = format!("console-{}", std::process::id());
    let mut t = Term::spawn(&["-L", &socket, "new", "-s", "t", "cmd.exe", "/q", "/k", "prompt keepane$g"], 80, 24);

    // Attached: shell prompt in the pane, status line at the bottom.
    t.wait_for("prompt", |s| s.contents().contains("keepane>"));
    // The default look: the session on a block, then the window tabs.
    t.wait_for("status", |s| {
        let row = s.rows(0, 80).nth(23).unwrap();
        row.starts_with(" t ") && row.contains(" 0:cmd* ")
    });
    assert!(t.parser.screen().alternate_screen(), "client should use the alternate screen");
    // The default right side at 80 columns: the clock; the directory and
    // the machine's load are left out under 100 and 120 columns (the e2e
    // test `a_narrow_client_leaves_the_least_off_the_status_line` widens).
    let row = t.row(23);
    assert!(!row.contains("CPU ") && !row.contains("MEM "), "narrow: no machine on the right: {row:?}");
    assert!(row.trim_end().rsplit(' ').next().is_some_and(|w| w.len() == 5 && w.as_bytes()[2] == b':'), "{row:?}");
    // In Paper Dark's colours: the session on its cinnabar block, the pane
    // on the dark paper.
    let cell = t.parser.screen().cell(23, 1).unwrap();
    assert_eq!(cell.bgcolor(), vt100::Color::Rgb(0xdd, 0x62, 0x5e), "{row:?}");
    let pane = t.parser.screen().cell(0, 79).unwrap();
    assert_eq!(pane.bgcolor(), vt100::Color::Rgb(0x17, 0x17, 0x16));

    // Keystrokes travel: pty -> conhost -> ReadConsoleInputW -> server -> pane.
    t.send("echo typed-in-conpty\r");
    t.wait_for("echo", |s| s.contents().matches("typed-in-conpty").count() >= 2);

    // A keepane command run inside a pane talks to the server that owns the pane,
    // without -L: $KEEPANE names the socket, as $TMUX does for tmux.
    t.send("keepane ls\r");
    t.wait_for("ls from inside the pane", |s| s.contents().contains("t: 1 windows"));

    // Prefix + % splits; a vertical border shows up in the middle.
    t.send("\x02%");
    t.wait_for("split", |s| (0..23).all(|y| s.cell(y, 40).is_some_and(|c| c.contents() == "┃")));

    // Resize the console: the status line follows the new height and the
    // pane shells are told the new size.
    // (ResizePseudoConsole is not exposed through the forgotten master, so
    // this is covered by the pipe-level e2e test instead.)

    // A repeatable binding (`bind -r`, the default for pane movement) keeps
    // working without the prefix: one C-b, then two bare h's, walks left twice.
    let out = keepane().args(["-L", &socket, "split-window", "-h", "-t", "t"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let panes = || {
        let out = keepane().args(["-L", &socket, "list-panes", "-t", "t"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let active = || panes().lines().position(|l| l.contains("(active)")).unwrap();
    t.pump(Duration::from_millis(300));
    assert_eq!(panes().lines().count(), 3, "three panes now:\n{}", panes());
    assert_eq!(active(), 2, "the new pane is active");
    t.send("\x02h");
    t.send("h");
    t.pump(Duration::from_millis(300));
    assert_eq!(active(), 0, "the bare h repeated the binding");

    // Prefix + d detaches; the client restores the main screen and prints why.
    t.send("\x02d");
    let code = t.wait_exit();
    assert_eq!(code, 0);
    assert!(!t.parser.screen().alternate_screen(), "main screen should be restored");
    assert!(t.parser.screen().contents().contains("[detached (from session t)]"), "{}", t.parser.screen().contents());
    // Raw stream must contain the alt-screen exit and cursor restore.
    let raw = String::from_utf8_lossy(&t.raw);
    assert!(raw.contains("\x1b[?1049l"), "alternate screen never left");

    // The session survived the detach; kill it through the CLI.
    let out = keepane().args(["-L", &socket, "ls"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.starts_with("t: 1 windows"), "{stdout}");
    let out = keepane().args(["-L", &socket, "kill-server"]).output().unwrap();
    assert!(out.status.success());
    let _ = std::fs::remove_dir_all(sessions_dir());
}

/// The two answers the binary gives without a server at all.
#[test]
fn version_and_help_answer_locally_and_reject_junk() {
    let out = keepane().arg("-V").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.trim(), format!("keepane {}", env!("CARGO_PKG_VERSION")));

    let out = keepane().arg("-h").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("usage: keepane"));

    // A typo must not look like it worked.
    for args in [vec!["version", "-v"], vec!["help", "me"]] {
        let out = keepane().args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?} should fail");
        assert!(String::from_utf8_lossy(&out.stderr).contains("takes no arguments"), "{args:?}");
    }
}

/// The picker driven through the real keyboard path: ConPTY -> conhost ->
/// ReadConsoleInputW in the client -> win32 input records -> server.
#[test]
fn choose_tree_through_the_real_keyboard() {
    let socket = format!("choose-{}", std::process::id());
    let mut t = Term::spawn(&["-L", &socket, "new", "-s", "t", "cmd.exe", "/q", "/k", "prompt keepane$g"], 80, 24);
    t.wait_for("prompt", |s| s.contents().contains("keepane>"));
    // Windows 0, 1, 2 with 0 still current (-d), all running the same shell.
    for _ in 0..2 {
        let out = keepane()
            .args(["-L", &socket, "new-window", "-d", "-t", "t", "cmd.exe", "/q", "/k", "prompt keepane$g"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    t.wait_for("three windows", |s| s.rows(0, 80).nth(23).unwrap().contains("2:cmd"));

    // prefix w opens the list (set to the plain one here) with the cursor on
    // the current pane (3 of 7: the session, 3 windows, a pane each).
    let out = keepane().args(["-L", &socket, "set", "-g", "choose-tree-style", "list"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    t.send("\x02w");
    t.wait_for("picker", |s| s.contents().contains("[3/7] j/k move"));
    assert!(t.row(0).starts_with("(0) - t: 3 windows (attached)"), "{:?}", t.row(0));
    assert!(t.row(1).starts_with("(1)   - 0: cmd*"), "{:?}", t.row(1));
    // g to the top, j down, k back up, G to the bottom: the hint tracks it.
    t.send("g");
    t.wait_for("g", |s| s.contents().contains("[1/7]"));
    t.send("j");
    t.wait_for("j", |s| s.contents().contains("[2/7]"));
    t.send("k");
    t.wait_for("k", |s| s.contents().contains("[1/7]"));
    t.send("G");
    t.wait_for("G", |s| s.contents().contains("[7/7]"));
    // Enter on the last window's pane makes that window current.
    t.send("\r");
    t.wait_for("selected", |s| !s.contents().contains("j/k move") && s.rows(0, 80).nth(23).unwrap().contains("2:cmd*"));
    // The shell never saw any of it.
    let out = keepane().args(["-L", &socket, "capture-pane", "-p", "-t", "t:0"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.trim(), "keepane>", "picker keys leaked into the pane: {text:?}");

    t.send("\x02d");
    assert_eq!(t.wait_exit(), 0);
    let out = keepane().args(["-L", &socket, "kill-server"]).output().unwrap();
    assert!(out.status.success());
    let _ = std::fs::remove_dir_all(sessions_dir());
}

/// `pane-timestamps` through the whole path: PowerShell with keepane's prompt
/// hook reports each command, the server pins it to its line, and the
/// client shows the time at the right end of that line, in cells that were
/// blank, without the pane changing size. `prefix C-t` turns it off again.
#[test]
fn command_times_show_at_the_end_of_their_lines() {
    let socket = format!("stamps-{}", std::process::id());
    let mut t = Term::spawn(&["-L", &socket, "new", "-s", "t", "pwsh", "-NoLogo", "-NoProfile"], 100, 20);
    t.wait_for("prompt", |s| s.contents().contains("PS "));
    let out = keepane().args(["-L", &socket, "set", "-g", "pane-timestamps", "on"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    t.send("echo stamped\r");
    let stamped =
        |s: &vt100::Screen| s.rows(0, 100).any(|r| r.contains("> echo stamped") && r.trim_end().ends_with('✓'));
    t.wait_for("a time on the command's line", stamped);
    let row = (0..19).map(|y| t.row(y)).find(|r| r.contains("> echo stamped")).unwrap();
    // HH:MM:SS, how long, how it went, ending in the pane's last column.
    let tail: Vec<&str> = row.split_whitespace().rev().take(3).collect();
    assert_eq!(tail[0], "✓", "{row:?}");
    assert!(tail[1].ends_with('s'), "a duration: {row:?}");
    assert!(tail[2].len() == 8 && tail[2].as_bytes()[2] == b':', "a time: {row:?}");
    assert_eq!(row.chars().count(), 100, "{row:?}");
    // The pane itself did not change: same size, and its text is what the
    // shell printed, no time in it.
    let size = keepane().args(["-L", &socket, "display", "-p", "-t", "t", "#{pane_width}"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&size.stdout).trim(), "100");
    let text = keepane().args(["-L", &socket, "capture-pane", "-p", "-t", "t"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&text.stdout).contains('✓'));
    // A failing command is marked so.
    t.send("cmd /c exit 3\r");
    t.wait_for("a failure", |s| s.rows(0, 100).any(|r| r.contains("> cmd /c exit 3") && r.trim_end().ends_with('✗')));
    // prefix C-t: off, and says so.
    t.send("\x02\x14");
    t.wait_for("off", |s| s.contents().contains("pane-timestamps off"));
    t.wait_for("no times", |s| !s.contents().contains('✓'));
    t.send("\x02d");
    assert_eq!(t.wait_exit(), 0);
}

/// The history log, from the pane to the viewer: output that scrolls off
/// is written to today's file, `prefix /` lists the pane's position with
/// that day under it, and Enter opens it in `keepane view` in a popup, at the
/// end, with the command's times before it; q closes it.
#[test]
fn history_is_kept_and_read_back_in_a_popup() {
    let socket = format!("hist-{}", std::process::id());
    // A directory of its own: other tests remove the shared one when they
    // end, history and all.
    let dir = own_dir("hist");
    let mut t = Term::spawn_env(
        &["-L", &socket, "new", "-s", "hist", "pwsh", "-NoLogo", "-NoProfile"],
        100,
        20,
        &[("KEEPANE_SESSIONS_DIR", &dir)],
    );
    t.wait_for("prompt", |s| s.contents().contains("PS "));
    t.send("1..60 | % { \"kept $_\" }\r");
    t.wait_for("output", |s| s.contents().contains("kept 60"));
    let file = std::path::Path::new(&dir)
        .join("history")
        .join("hist")
        .join("0.0")
        .join(format!("{}.log", chrono::Local::now().format("%Y-%m-%d")));
    let deadline = Instant::now() + Duration::from_secs(10);
    while !std::fs::read_to_string(&file).is_ok_and(|s| s.contains("kept 40")) {
        assert!(Instant::now() < deadline, "not logged: {}", file.display());
        t.pump(Duration::from_millis(100));
    }
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains(" ✓ ──\nPS "), "the command's times before it:\n{text}");
    t.send("\x02/");
    t.wait_for("the picker", |s| s.contents().contains("- hist:0.0") && s.contents().contains("today"));
    t.send("\r");
    t.wait_for("the viewer", |s| s.contents().contains("q quit") && s.contents().contains("kept 40"));
    t.send("q");
    t.wait_for("closed", |s| !s.contents().contains("q quit"));
    t.send("\x02d");
    assert_eq!(t.wait_exit(), 0);
    drop(t);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn nested_new_is_refused_and_detached_flag_allowed() {
    let socket = format!("nested-{}", std::process::id());
    // Start a server with a session, then run a client pretending to be inside a pane.
    let out = keepane().args(["-L", &socket, "new", "-d", "-s", "outer", "cmd.exe", "/c", "pause"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    // Inside a pane (KEEPANE_PANE set), `new` without -d is refused like tmux does.
    let mut t = Term::spawn_env(&["-L", &socket, "new", "-s", "inner"], 80, 24, &[("KEEPANE_PANE", "1")]);
    let code = t.wait_exit();
    assert_eq!(code, 1);
    let said = "sessions should be nested with care, unset KEEPANE_PANE to force";
    assert!(t.parser.screen().contents().contains(said), "{}", t.parser.screen().contents());
    // A pane of this server (KEEPANE names it): the server refuses, the same words.
    let here = [("KEEPANE", socket.as_str()), ("KEEPANE_PANE", "0")];
    let mut t = Term::spawn_env(&["-L", &socket, "new", "-s", "inner"], 80, 24, &here);
    assert_eq!(t.wait_exit(), 1);
    assert!(t.parser.screen().contents().contains(said), "{}", t.parser.screen().contents());
    // As it says: KEEPANE_PANE unset (KEEPANE kept), `new` attaches.
    let mut t = Term::spawn_env(&["-L", &socket, "new", "-s", "forced"], 80, 24, &[("KEEPANE", socket.as_str())]);
    t.wait_for("attached", |s| s.contents().contains("forced   0:"));
    t.send("\x02d");
    assert_eq!(t.wait_exit(), 0);
    // With -d it is allowed.
    let mut t = Term::spawn_env(&["-L", &socket, "new", "-d", "-s", "inner"], 80, 24, &[("KEEPANE_PANE", "1")]);
    assert_eq!(t.wait_exit(), 0);
    let out = keepane().args(["-L", &socket, "ls"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("outer:") && stdout.contains("inner:"), "{stdout}");
    let _ = keepane().args(["-L", &socket, "kill-server"]).output();
    let _ = std::fs::remove_dir_all(sessions_dir());
}

/// A sessions directory of its own: another test removes the shared one
/// when it ends, and these save and restore across a server restart.
fn own_dir(tag: &str) -> String {
    std::env::temp_dir().join(format!("keepane-console-{tag}-{}", std::process::id())).to_string_lossy().into_owned()
}

/// Stops a test's server when the test ends, failed assertions included:
/// a real server process outlives a panicking test otherwise, and holds
/// target\debug\keepane.exe so the next build cannot replace it.
struct StopServer(String, String);

impl Drop for StopServer {
    fn drop(&mut self) {
        let _ = run_in(&self.0, &self.1, &["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_in(dir: &str, socket: &str, args: &[&str]) -> (i32, String, String) {
    let out = keepane().env("KEEPANE_SESSIONS_DIR", dir).args(["-L", socket]).args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < deadline, "timeout waiting for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// `restart-server` with real processes: the sessions that were running
/// come back in a new server (a new process) with their history, a session
/// that was saved and then killed does not, and a client attached in a
/// terminal is attached again by itself, without exiting.
#[test]
fn restart_server_moves_the_sessions_and_the_attached_client_follows() {
    let dir = own_dir("restart");
    let socket = format!("restart-{}", std::process::id());
    let _stop = StopServer(dir.clone(), socket.clone());
    let run = |args: &[&str]| run_in(&dir, &socket, args);
    run(&["new", "-d", "-s", "keep", "cmd.exe", "/q", "/k", "prompt keep$g"]);
    run(&["new", "-d", "-s", "gone"]);
    run(&["save-session", "-a"]);
    run(&["kill-session", "-t", "gone"]); // saved, but not running: must stay gone
    run(&["send-keys", "-t", "keep:0", "echo before-restart", "Enter"]);
    wait_until("the echo", || run(&["capture-pane", "-p", "-t", "keep:0"]).1.matches("before-restart").count() >= 2);
    let pid_before = run(&["display-message", "-p", "-t", "keep", "#{pid}"]).1.trim().to_string();

    let mut t = Term::spawn_env(&["-L", &socket, "attach", "-t", "keep"], 80, 24, &[("KEEPANE_SESSIONS_DIR", &dir)]);
    t.wait_for("attached", |s| s.rows(0, 80).nth(23).unwrap().starts_with(" keep "));

    let (code, out, err) = run(&["restart-server"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("1 of 1 session(s) restored: keep"), "{out}");
    let pid_after = run(&["display-message", "-p", "-t", "keep", "#{pid}"]).1.trim().to_string();
    assert!(!pid_after.is_empty() && pid_after != pid_before, "a new server: {pid_before} -> {pid_after}");
    let (_, ls, _) = run(&["ls"]);
    assert!(ls.contains("keep:") && !ls.contains("gone:"), "{ls}");
    assert!(run(&["capture-pane", "-p", "-t", "keep:0"]).1.contains("before-restart"), "history came back");

    // The attached client never exited: it said the server was restarting
    // (so the screen below is a new attach, not the old one still up) and
    // it is on the new server now.
    let notice = b"server restarting: attaching to keep again";
    let deadline = Instant::now() + Duration::from_secs(20);
    while !t.raw.windows(notice.len()).any(|w| w == notice) {
        assert!(Instant::now() < deadline, "no restart notice:\n{}", t.parser.screen().contents());
        t.pump(Duration::from_millis(100));
    }
    t.wait_for("attached again", |s| {
        s.rows(0, 80).nth(23).unwrap().starts_with(" keep ") && s.contents().contains("before-restart")
    });
    // The pane's text was drawn again after the notice cleared the screen.
    let at = t.raw.windows(notice.len()).rposition(|w| w == notice).unwrap();
    let after = &t.raw[at + notice.len()..];
    let redrawn = b"before-restart";
    assert!(after.windows(redrawn.len()).any(|w| w == redrawn), "no redraw after the notice");
    assert!(t.child.try_wait().unwrap().is_none(), "the client is still running");
    t.send("echo after-restart\r");
    wait_until("typing reaches the new server", || {
        run(&["capture-pane", "-p", "-t", "keep:0"]).1.matches("after-restart").count() >= 2
    });
    // A plain kill-server is not a restart: the client leaves, as before.
    run(&["kill-server"]);
    t.wait_exit();
    assert!(t.parser.screen().contents().contains("[server exited"), "{}", t.parser.screen().contents());
    // Nothing to restart: says so.
    let (code, out, _) = run(&["restart-server"]);
    assert_eq!(code, 0);
    assert!(out.contains("nothing to restart"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Attached to a server of another version, the terminal's title says so,
/// and so does the client when it detaches. Needs an older keepane.exe to be
/// the server: set KEEPANE_OLD_EXE to one (the installed release, say) and run
/// with --ignored.
#[test]
#[ignore]
fn the_title_says_when_the_server_is_another_version() {
    let Some(old) = std::env::var_os("KEEPANE_OLD_EXE") else { return };
    let dir = own_dir("mismatch");
    let socket = format!("mismatch-{}", std::process::id());
    let old_keepane = || {
        let mut c = std::process::Command::new(&old);
        c.env("KEEPANE_SESSIONS_DIR", &dir)
            .env("KEEPANE_CONFIG", empty_config())
            .env("KEEPANE_LOG_DIR", log_dir())
            .args(["-L", &socket]);
        c
    };
    let out = old_keepane().args(["new", "-d", "-s", "m"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v = String::from_utf8_lossy(&std::process::Command::new(&old).arg("-V").output().unwrap().stdout)
        .trim()
        .trim_start_matches("keepane ")
        .to_string();
    assert_ne!(v, env!("CARGO_PKG_VERSION"), "KEEPANE_OLD_EXE must be another version");
    let mut t = Term::spawn_env(&["-L", &socket, "attach", "-t", "m"], 80, 24, &[("KEEPANE_SESSIONS_DIR", &dir)]);
    t.wait_for("attached", |s| s.rows(0, 80).nth(23).unwrap().starts_with(" m "));
    let want = format!("keepane: m [server {v}: run keepane restart-server]");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !String::from_utf8_lossy(&t.raw).contains(&want) {
        assert!(Instant::now() < deadline, "no title {want:?} in {:?}", String::from_utf8_lossy(&t.raw));
        t.pump(Duration::from_millis(100));
    }
    let _ = old_keepane().arg("kill-server").output();
    t.wait_exit();
    let text = String::from_utf8_lossy(&t.raw);
    assert!(text.contains("restart-server` moves your sessions"), "{}", t.parser.screen().contents());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Run from inside a pane of the server it restarts, `restart-server`
/// would die with that pane halfway; it goes on outside the pane instead
/// and leaves its result in restart.log.
#[test]
fn restart_server_from_inside_a_pane_finishes_outside_it() {
    let dir = own_dir("restart-in-pane");
    let socket = format!("restartin-{}", std::process::id());
    let _stop = StopServer(dir.clone(), socket.clone());
    let run = |args: &[&str]| run_in(&dir, &socket, args);
    run(&["new", "-d", "-s", "inner", "cmd.exe", "/q", "/k", "prompt in$g"]);
    wait_until("prompt", || run(&["capture-pane", "-p", "-t", "inner:0"]).1.contains("in>"));
    let pid_before = run(&["display-message", "-p", "-t", "inner", "#{pid}"]).1.trim().to_string();
    // The pane's PATH starts with this keepane.exe's directory.
    run(&["send-keys", "-t", "inner:0", "keepane restart-server", "Enter"]);
    let log = std::path::Path::new(&dir).join("restart.log");
    wait_until("restart.log", || std::fs::read_to_string(&log).is_ok_and(|t| t.contains("restored")));
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("1 of 1 session(s) restored: inner"), "{text}");
    let pid_after = run(&["display-message", "-p", "-t", "inner", "#{pid}"]).1.trim().to_string();
    assert!(pid_after != pid_before, "a new server: {pid_before} -> {pid_after}");
    run(&["kill-server"]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `keepane show-keys` through the real console path: the prefix shows as
/// C-b with the record it came in, and q ends it.
#[test]
fn show_keys_reports_the_prefix_and_quits_on_q() {
    let mut t = Term::spawn(&["show-keys"], 80, 24);
    t.wait_for("banner", |s| s.contents().contains("q quits"));
    t.send("\x02");
    t.wait_for("the prefix", |s| s.contents().contains("->  C-b"));
    t.send("q");
    assert_eq!(t.wait_exit(), 0);
    // The alternate screen is gone; what was pressed stays, to copy.
    let s = t.parser.screen();
    assert!(!s.alternate_screen(), "back on the main screen");
    assert!(s.contents().contains("->  C-b") && s.contents().contains("->  q"), "{}", s.contents());
}

/// prefix v opens the dashboard on the pane it was pressed in, not on the
/// first pane of the list, the first time; then on the pane the last
/// dashboard was left on (`board-pick`), also one run in a pane.
#[test]
fn prefix_v_opens_the_dashboard_on_the_current_pane() {
    let socket = format!("dash-{}", std::process::id());
    let mut t = Term::spawn(&["-L", &socket, "new", "-s", "t", "cmd.exe", "/q", "/k", "prompt keepane$g"], 100, 30);
    t.wait_for("prompt", |s| s.contents().contains("keepane>"));
    let kp = |args: &[&str]| {
        let out = keepane().args(["-L", &socket]).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    // Two panes, the second one current.
    kp(&["split-window", "-h", "-t", "t", "cmd.exe", "/q", "/k", "prompt keepane$g"]);
    kp(&["rename-pane", "-t", "t:0.0", "alpha"]);
    kp(&["rename-pane", "-t", "t:0.1", "beta"]);
    // The highlighted row: the chosen pane in the focused list, in the
    // default theme's `mode-style` (paper-dark's `@pick` ground; reverse
    // video where a theme names no colour).
    let lit = |c: &vt100::Cell| c.inverse() || c.bgcolor() == vt100::Color::Rgb(0x3f, 0x26, 0x24);
    let picked = |s: &vt100::Screen| -> Option<String> {
        let (rows, cols) = s.size();
        (0..rows)
            .find(|&y| (0..cols).any(|x| s.cell(y, x).is_some_and(lit)))
            .map(|y| (0..cols).filter_map(|x| s.cell(y, x)).filter(|c| lit(c)).map(|c| c.contents()).collect())
    };
    let only =
        |s: &vt100::Screen, name: &str, other: &str| picked(s).is_some_and(|r| r.contains(name) && !r.contains(other));
    // Nothing kept yet: the pane it was pressed in (beta); then alpha picked.
    t.pump(Duration::from_millis(300));
    t.send("\x02v");
    t.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"));
    t.wait_for("beta, pressed in", |s| only(s, "beta", "alpha"));
    t.send("k");
    t.wait_for("alpha picked", |s| only(s, "alpha", "beta"));
    t.send("q");
    t.wait_for("the dashboard gone", |s| !s.contents().contains("[1] Panes"));
    // Pressed in beta again: alpha, where the last was left.
    t.pump(Duration::from_millis(300));
    t.send("\x02v");
    t.wait_for("the dashboard again", |s| s.contents().contains("[1] Panes"));
    t.wait_for("alpha, where it was left", |s| only(s, "alpha", "beta"));
    t.send("q");
    t.wait_for("the dashboard gone", |s| !s.contents().contains("[1] Panes"));
    // Run in a pane (beta): the same.
    t.pump(Duration::from_millis(300));
    t.send("keepane dashboard\r");
    t.wait_for("the dashboard in beta", |s| s.contents().contains("[1] Panes"));
    t.wait_for("alpha, where it was left", |s| only(s, "alpha", "beta"));
    t.send("q");
    t.wait_for("the dashboard gone", |s| !s.contents().contains("[1] Panes"));

    t.send("\x02d");
    assert_eq!(t.wait_exit(), 0);
}

/// prefix g opens the settings board in a popup: a change is set at once
/// and marked until written; with no settings file (the config was named)
/// `w` says so; a box zooms and comes back; quitting with a change not
/// written asks first.
#[test]
fn prefix_g_opens_the_settings_board() {
    let socket = format!("settings-{}", std::process::id());
    let mut t = Term::spawn(&["-L", &socket, "new", "-s", "t", "cmd.exe", "/q", "/k", "prompt keepane$g"], 100, 30);
    t.wait_for("prompt", |s| s.contents().contains("keepane>"));
    let mouse = || {
        let out = keepane().args(["-L", &socket, "show-options", "-gv", "mouse"]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    assert_eq!(mouse(), "on");
    t.pump(Duration::from_millis(300));
    t.send("\x02g");
    t.wait_for("the board", |s| s.contents().contains("[1] Look") && s.contents().contains("[4] Windows and panes"));
    t.wait_for("its options", |s| s.contents().contains("history-limit"));
    // Box 4's first option is mouse: Space turns it off at once.
    t.send("4");
    t.send(" ");
    t.wait_for("said and marked", |s| s.contents().contains("mouse: off") && s.contents().contains("1 not written"));
    assert_eq!(mouse(), "off");
    t.send("w");
    t.wait_for("no file to write", |s| s.contents().contains("no settings file"));
    // Zoomed: the table; back: the boxes.
    t.send("z");
    t.wait_for("zoomed", |s| s.contents().contains("set by") && !s.contents().contains("[1] Look"));
    t.send("z");
    t.wait_for("back", |s| s.contents().contains("[1] Look"));
    t.send("q");
    t.wait_for("asked first", |s| s.contents().contains("1 change not written"));
    t.send("q");
    t.wait_for("the board gone", |s| !s.contents().contains("[1] Look"));
    assert_eq!(mouse(), "off", "it lasts until the server restarts");
    t.send("\x02d");
    assert_eq!(t.wait_exit(), 0);
}

/// A kill-on-close job like the one OpenSSH puts each session in: whatever
/// is still inside when the handle closes is ended with it.
struct Job(windows_sys::Win32::Foundation::HANDLE);

impl Job {
    fn new(breakaway_ok: bool) -> Job {
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            assert!(!job.is_null(), "CreateJobObjectW");
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags =
                JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | if breakaway_ok { JOB_OBJECT_LIMIT_BREAKAWAY_OK } else { 0 };
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            assert!(ok != 0, "SetInformationJobObject");
            Job(job)
        }
    }

    /// Run `cmd /c line` inside the job (put there before it starts) and
    /// wait for it; its exit code.
    fn run(&self, line: &str) -> u32 {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        use windows_sys::Win32::System::Threading::*;
        let mut cmd: Vec<u16> =
            std::ffi::OsStr::new(&format!("cmd.exe /d /c {line}")).encode_wide().chain(std::iter::once(0)).collect();
        unsafe {
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let ok = CreateProcessW(
                std::ptr::null(),
                cmd.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                0,
                CREATE_SUSPENDED | CREATE_NO_WINDOW,
                std::ptr::null(),
                std::ptr::null(),
                &si,
                &mut pi,
            );
            assert!(ok != 0, "CreateProcessW: {}", std::io::Error::last_os_error());
            assert!(AssignProcessToJobObject(self.0, pi.hProcess) != 0, "AssignProcessToJobObject");
            ResumeThread(pi.hThread);
            WaitForSingleObject(pi.hProcess, INFINITE);
            let mut code = 0u32;
            GetExitCodeProcess(pi.hProcess, &mut code);
            CloseHandle(pi.hThread);
            CloseHandle(pi.hProcess);
            code
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// A server started from inside a session's job (OpenSSH runs each session
/// in one, kill-on-close) leaves it when the job allows that, so closing
/// the connection does not take the sessions down; when the job does not
/// allow it, the server still starts, inside it, as before.
#[test]
fn a_server_started_inside_a_job_outlives_it_when_the_job_allows() {
    for (breakaway_ok, survives) in [(true, true), (false, false)] {
        let socket = format!("job-{}-{}", std::process::id(), breakaway_ok);
        let alive = || keepane().args(["-L", &socket, "ls"]).output().unwrap().status.success();
        let job = Job::new(breakaway_ok);
        let line = format!(
            // A session of its own each time: the one before is saved as its
            // server ends, which keeps its name.
            "set \"KEEPANE=\"&& set \"KEEPANE_PANE=\"&& set \"KEEPANE_SESSIONS_DIR={}\"&& set \"KEEPANE_CONFIG={}\"&& set \"KEEPANE_LOG_DIR={}\"&& \"{}\" -L {} new -d -s t-{breakaway_ok} cmd.exe",
            sessions_dir(),
            empty_config(),
            log_dir(),
            env!("CARGO_BIN_EXE_keepane"),
            socket
        );
        assert_eq!(job.run(&line), 0, "new -d inside the job (breakaway_ok {breakaway_ok})");
        assert!(alive(), "the server runs (breakaway_ok {breakaway_ok})");
        drop(job);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(alive(), survives, "after the job closed (breakaway_ok {breakaway_ok})");
        let _ = keepane().args(["-L", &socket, "kill-server"]).output();
    }
}

/// kitty's pictures reach keepane through the console host it ships
/// (build.rs puts it beside the test programs once `tools/fetch-conpty.ps1`
/// has fetched it); Windows' own drops them. Without it these tests say so
/// rather than fail on a missing picture.
fn needs_the_shipped_console_host() {
    let exe = std::path::PathBuf::from(env!("CARGO_BIN_EXE_keepane"));
    let dir = exe.parent().unwrap();
    for f in ["conpty.dll", "OpenConsole.exe"] {
        assert!(
            dir.join(f).is_file(),
            "{f} is not beside {}: run `pwsh tools/fetch-conpty.ps1`, then build again (third-party/conpty/README.md)",
            exe.display()
        );
    }
}
/// kitty's pictures (docs/design/kitty-graphics.md) through both consoles,
/// as keepane runs under UnifyTerm on Windows: a program in a pane writes a
/// picture into the pane's console, the server keeps it, and the client
/// writes it on through its own console to a terminal that says it shows
/// them; one that does not gets a label. As text the picture is blank.
#[test]
fn a_kitty_picture_goes_through_both_consoles() {
    needs_the_shipped_console_host();
    let socket = format!("console-kitty-{}", std::process::id());
    let dir = own_dir("kitty");
    std::fs::create_dir_all(&dir).unwrap();
    let _stop = StopServer(dir.clone(), socket.clone());
    // 8×8 pixels on 4 columns: 2 rows.
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08".to_vec();
    png.extend_from_slice(b"\x08\x06\0\0\0rest-of-the-file");
    let picture = std::path::Path::new(&dir).join("picture.txt");
    let data = keepane::server::kitty::base64_encode(&png);
    std::fs::write(&picture, format!("before\r\n\x1b_Ga=T,f=100,i=7,c=4,q=2;{data}\x1b\\after\r\n")).unwrap();
    let shown = picture.to_string_lossy().into_owned();
    let mut t = Term::spawn_env(
        &["-L", &socket, "new", "-s", "k", "cmd.exe", "/q", "/k", "type", &shown],
        80,
        24,
        &[("KEEPANE_SESSIONS_DIR", &dir), ("TERM_PROGRAM", "WezTerm")],
    );
    t.wait_for("the text after the picture", |s| s.contents().contains("after"));
    t.pump(Duration::from_millis(500));
    let raw = String::from_utf8_lossy(&t.raw).into_owned();
    let cell = raw.find('\u{10EEEE}').unwrap_or_else(|| panic!("no placeholder reached the terminal: {raw:?}"));
    let sent = raw.find("\x1b_Ga=t,t=d,f=100,i=").unwrap_or_else(|| panic!("the picture never reached the terminal"));
    assert!(sent < cell, "the picture before its cells");
    assert!(raw.contains(",c=4,r=2,q=2\x1b\\"), "the virtual placement");
    // On disk once it has lasted two seconds.
    let images = std::path::Path::new(&dir).join("images");
    wait_until("the picture on disk", || std::fs::read_dir(&images).map(|d| d.count()).unwrap_or(0) == 1);
    let (code, text, _) = run_in(&dir, &socket, &["capture-pane", "-p", "-t", "k"]);
    assert_eq!(code, 0);
    assert!(text.contains("before") && text.contains("after"), "{text}");
    assert!(!text.contains('\u{10EEEE}'), "as text the picture is blank: {text:?}");
    t.send("\x02d");
    t.wait_exit();
    // A terminal that shows no pictures: a label, no picture sent.
    let mut t = Term::spawn_env(
        &["-L", &socket, "attach", "-t", "k"],
        80,
        24,
        &[("KEEPANE_SESSIONS_DIR", &dir), ("TERM_PROGRAM", "plain"), ("KITTY_WINDOW_ID", ""), ("TERM", "")],
    );
    t.wait_for("the label", |s| s.contents().contains("▧ im"));
    let raw = String::from_utf8_lossy(&t.raw).into_owned();
    assert!(!raw.contains("\x1b_G") && !raw.contains('\u{10EEEE}'), "no picture, no placeholder: {raw:?}");
    t.send("\x02d");
    t.wait_exit();
}

/// A picture comes back after `restart-server`: the pane's saved output
/// brings its placeholders back, its saved table which file each is, and
/// the client attached again is sent the picture again.
#[test]
fn a_kitty_picture_comes_back_after_a_server_restart() {
    needs_the_shipped_console_host();
    let socket = format!("console-kitty-restart-{}", std::process::id());
    let dir = own_dir("kitty-restart");
    std::fs::create_dir_all(&dir).unwrap();
    let _stop = StopServer(dir.clone(), socket.clone());
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08".to_vec();
    png.extend_from_slice(b"\x08\x06\0\0\0rest-of-the-file");
    let picture = std::path::Path::new(&dir).join("picture.txt");
    let data = keepane::server::kitty::base64_encode(&png);
    std::fs::write(&picture, format!("before\r\n\x1b_Ga=T,f=100,i=7,c=4,q=2;{data}\x1b\\after\r\n")).unwrap();
    let shown = picture.to_string_lossy().into_owned();
    let run = |args: &[&str]| run_in(&dir, &socket, args);
    run(&["new", "-d", "-s", "k", "cmd.exe", "/q", "/k", "type", &shown]);
    wait_until("the text after the picture", || run(&["capture-pane", "-p", "-t", "k"]).1.contains("after"));
    let mut t = Term::spawn_env(
        &["-L", &socket, "attach", "-t", "k"],
        80,
        24,
        &[("KEEPANE_SESSIONS_DIR", &dir), ("TERM_PROGRAM", "WezTerm")],
    );
    t.wait_for("attached", |s| s.contents().contains("after"));
    // The file goes: a resumed pane runs its command again, and that must not
    // be what brings the picture back (its saved output and table must).
    std::fs::remove_file(&picture).unwrap();
    let (code, out, err) = run(&["restart-server"]);
    assert_eq!(code, 0, "{out}{err}");
    let notice = b"server restarting: attaching to k again";
    let deadline = Instant::now() + Duration::from_secs(20);
    while !t.raw.windows(notice.len()).any(|w| w == notice) {
        assert!(Instant::now() < deadline, "no restart notice:\n{}", t.parser.screen().contents());
        t.pump(Duration::from_millis(100));
    }
    let sent = b"\x1b_Ga=t,t=d,f=100,i=";
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let at = t.raw.windows(notice.len()).rposition(|w| w == notice).unwrap();
        let after = &t.raw[at + notice.len()..];
        if after.windows(sent.len()).any(|w| w == sent) && String::from_utf8_lossy(after).contains('\u{10EEEE}') {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the picture never came back: {:?}",
            String::from_utf8_lossy(&t.raw[at..]).chars().take(3000).collect::<String>()
        );
        t.pump(Duration::from_millis(100));
    }
    t.send("\x02d");
    t.wait_exit();
}

/// The board draws a PNG with kitty's protocol in its preview ([0] Files):
/// keepane takes it from the board's pane and sends it to a terminal that
/// shows pictures.
#[test]
fn the_board_shows_a_png_with_kitty_pictures() {
    needs_the_shipped_console_host();
    let socket = format!("console-kitty-board-{}", std::process::id());
    let dir = own_dir("kitty-board");
    let files = std::path::Path::new(&dir).join("pics");
    std::fs::create_dir_all(&files).unwrap();
    let _stop = StopServer(dir.clone(), socket.clone());
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x40\0\0\0\x20".to_vec();
    png.extend_from_slice(b"\x08\x06\0\0\0rest-of-the-file");
    std::fs::write(files.join("a.png"), &png).unwrap();
    let cwd = files.to_string_lossy().into_owned();
    let mut t = Term::spawn_env(
        &["-L", &socket, "new", "-s", "b", "-c", &cwd, "cmd.exe", "/q", "/k", "prompt keepane$g"],
        120,
        34,
        &[("KEEPANE_SESSIONS_DIR", &dir), ("TERM_PROGRAM", "WezTerm")],
    );
    t.wait_for("prompt", |s| s.contents().contains("keepane>"));
    let before = t.raw.len();
    t.send("\x02v");
    t.wait_for("the dashboard", |s| s.contents().contains("[1] Panes"));
    t.send("0");
    let sent = b"\x1b_Ga=t,t=d,f=100,i=";
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let after = &t.raw[before..];
        if after.windows(sent.len()).any(|w| w == sent) && String::from_utf8_lossy(after).contains('\u{10EEEE}') {
            break;
        }
        assert!(Instant::now() < deadline, "no picture from the board:\n{}", t.parser.screen().contents());
        t.pump(Duration::from_millis(100));
    }
    t.send("q");
    t.wait_for("the dashboard gone", |s| !s.contents().contains("[1] Panes"));
}
