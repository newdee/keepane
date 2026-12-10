//! End-to-end tests: run the server in-process, talk to it over the named
//! pipe exactly like the real client, and check the rendered frames.

use keepane::ipc::{
    ClientMsg, KeyRecord, MouseRecord, PROTOCOL_VERSION, ServerMsg, pipe_name, read_frame, write_frame,
};
use keepane::keys::{LEFT_ALT_PRESSED, LEFT_CTRL_PRESSED, SHIFT_PRESSED, VK_ESCAPE, VK_RETURN};
use keepane::platform::ipc::{Stream as NamedPipeClient, connect as open_pipe};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadHalf, WriteHalf};

const COLS: u16 = 80;
const ROWS: u16 = 24;

/// A shell with the prompt `keepane>` and nothing else of the user's (on
/// Unix the prompt comes from `PS1`, which `Harness::start` sets).
#[cfg(windows)]
const PROMPT_SHELL: &str = "cmd.exe /q /k prompt keepane$g";
#[cfg(unix)]
const PROMPT_SHELL: &str = "/bin/sh";
/// The name a window running `PROMPT_SHELL` gets.
#[cfg(windows)]
const SH: &str = "cmd";
#[cfg(unix)]
const SH: &str = "sh";

/// A shell like `PROMPT_SHELL` with the prompt `<p>>`.
#[cfg(windows)]
fn shell(p: &str) -> Vec<String> {
    ["cmd.exe", "/q", "/k", &format!("prompt {p}$g")].map(String::from).to_vec()
}
#[cfg(unix)]
fn shell(p: &str) -> Vec<String> {
    ["/bin/sh", "-c", &format!("PS1='{p}>' exec /bin/sh")].map(String::from).to_vec()
}

/// `shell(p)` as one command line, for `display-popup -E`.
#[cfg(windows)]
fn shell_line(p: &str) -> String {
    format!("cmd.exe /q /k \"prompt {p}$g\"")
}
#[cfg(unix)]
fn shell_line(p: &str) -> String {
    // `'p''ip>'` is `pip>` to sh, and the typed line never shows `pip>`
    // itself, so seeing it means the popup's shell is up.
    let (first, rest) = p.split_at(1);
    format!("/bin/sh -c \"PS1='{first}''{rest}>' exec /bin/sh\"")
}

/// A program that exits at once with `code`.
#[cfg(windows)]
fn exits(code: u32) -> Vec<String> {
    ["cmd.exe", "/c", "exit", &code.to_string()].map(String::from).to_vec()
}
#[cfg(unix)]
fn exits(code: u32) -> Vec<String> {
    ["/bin/sh", "-c", &format!("exit {code}")].map(String::from).to_vec()
}

/// A program that exits with `code` after about a second. On Windows it is
/// cmd.exe waiting on ping's one-second interval: Windows PowerShell can take
/// longer than that just to start on a busy runner.
#[cfg(windows)]
fn exits_after_a_second(code: u32) -> Vec<String> {
    ["cmd.exe", "/c", "ping", "-n", "2", "127.0.0.1", ">nul", "&", "exit", &code.to_string()].map(String::from).to_vec()
}
#[cfg(unix)]
fn exits_after_a_second(code: u32) -> Vec<String> {
    ["/bin/sh", "-c", &format!("sleep 1; exit {code}")].map(String::from).to_vec()
}

/// A program that prints `text` and exits.
#[cfg(windows)]
fn says(text: &str) -> String {
    format!("cmd.exe /c echo {text}")
}
#[cfg(unix)]
fn says(text: &str) -> String {
    format!("/bin/sh -c 'echo {text}'")
}

/// A command line for `run-shell` and `#()` that prints `text` (`text` may
/// hold the shell's own variables).
#[cfg(windows)]
fn prints(text: &str) -> String {
    format!("pwsh -NoProfile -Command Write-Output {text}")
}
#[cfg(unix)]
fn prints(text: &str) -> String {
    format!("echo {text}")
}

/// A command line that prints `<word>1` to `<word><n>`, a line each.
#[cfg(windows)]
fn count_to(n: u32, word: &str) -> String {
    format!("for /l %i in (1,1,{n}) do @echo {word}%i")
}
#[cfg(unix)]
fn count_to(n: u32, word: &str) -> String {
    format!("for i in $(seq 1 {n}); do echo {word}$i; done")
}

/// A command line that does nothing and shows `text`.
fn remark(text: &str) -> String {
    if cfg!(windows) { format!("rem {text}") } else { format!(": {text}") }
}

/// A command line that makes the prompt `<word>>` with `<word>` in red.
#[cfg(windows)]
fn red_prompt(word: &str) -> String {
    format!("prompt $e[31m{word}$e[0m$g")
}
#[cfg(unix)]
fn red_prompt(word: &str) -> String {
    format!("PS1=\"$(printf '\\033[31m{word}\\033[0m>')\"")
}

/// The environment variable `name` as `PROMPT_SHELL` expands it.
#[cfg(windows)]
fn var(name: &str) -> String {
    format!("%{name}%")
}
#[cfg(unix)]
fn var(name: &str) -> String {
    format!("${name}")
}

/// `pre` followed by `tail`, as a command's argv.
fn args<'a>(pre: &[&'a str], tail: &'a [String]) -> Vec<&'a str> {
    pre.iter().copied().chain(tail.iter().map(String::as_str)).collect()
}

struct Harness {
    socket: String,
    _server: tokio::task::JoinHandle<()>,
    sessions_dir: std::path::PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.sessions_dir);
    }
}

/// The history log of every server in this process goes to a directory of
/// this run's own, never the real one (`KEEPANE_HISTORY_DIR` is read when a
/// pane first logs, long after this). One a run: the servers clear out only
/// days past `history-days`, so one shared by every run grew a file a test
/// socket a day (2,152 by 2026-10-31) and `find-text -H`, which reads them
/// all, ran past its tests' waits. What earlier runs left goes once it is an
/// hour old (a run going on beside this one keeps its own).
fn keep_history_out() {
    static SWEPT: std::sync::Once = std::sync::Once::new();
    let root = std::env::temp_dir().join("keepane-test-history");
    let dir = root.join(std::process::id().to_string());
    SWEPT.call_once(|| {
        for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
            let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            if e.path() != dir && age.is_some_and(|a| a > Duration::from_secs(3600)) {
                let _ = std::fs::remove_dir_all(e.path()).or_else(|_| std::fs::remove_file(e.path()));
            }
        }
    });
    unsafe { std::env::set_var("KEEPANE_HISTORY_DIR", dir) };
}

impl Harness {
    async fn start(name: &str) -> Harness {
        Harness::start_with(name, "").await
    }

    /// `start`, the server reading `config` as its config file at start.
    async fn start_with(name: &str, config_text: &str) -> Harness {
        test_process_env();
        let socket = format!("test-{name}-{}", std::process::id());
        Harness::start_server(name, socket, config_text).await
    }
}

/// The agent definition every test server reads: a program called
/// `toyagent` (a copy of cmd.exe or bash, `toy_agent`), free on `idle`,
/// busy on `busy`, waiting for you when its screen says "toy asks".
const TOY_AGENT: &str = "name = \"toy\"\nformat = 1\n\n[detect]\nprograms = [\"toyagent\"]\n\n\
                         [events]\nready = [\"idle\"]\nbusy = [\"busy\"]\n\n[screen]\nwaiting = [\"toy asks\"]\n";

/// A program named `toyagent`: a copy of the system's shell under that name,
/// in this process's temporary directory.
fn toy_agent() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("keepane-test-toy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (from, to) = if cfg!(windows) {
        (
            std::path::PathBuf::from(
                std::env::var("ComSpec").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
            ),
            dir.join("toyagent.exe"),
        )
    } else {
        // bash, not sh: macOS's sh starts bash, dash or zsh in its place, and
        // the process would be named that.
        (std::path::PathBuf::from("/bin/bash"), dir.join("toyagent"))
    };
    if !to.exists() {
        std::fs::copy(&from, &to).unwrap();
        // macOS 27 kills a copy of a system program that still carries
        // Apple's signature as it starts ("Killed: 9"); signed again ad hoc,
        // it runs, under its own name (a symlink would be named bash).
        #[cfg(target_os = "macos")]
        {
            let signed = std::process::Command::new("codesign").args(["--force", "-s", "-"]).arg(&to).status();
            assert!(signed.as_ref().is_ok_and(|s| s.success()), "codesign the toy agent: {signed:?}");
        }
    }
    to
}

/// What every server a test starts in this process must see, before it
/// starts: no toasts, no update check, the sessions directory a temporary
/// one (never the real one, which a server writes to as it starts, before a
/// test can point `sessions-dir` elsewhere), keepane.exe as the replay
/// helper, history out of the real directory, a plain prompt.
fn test_process_env() {
    {
        // No toasts from tests: a toast registers the running binary as the
        // keepane:// handler on the developer's machine.
        unsafe { std::env::set_var("KEEPANE_NO_TOAST", "1") };
        // Nor asks of GitHub whether a newer keepane is out.
        unsafe { std::env::set_var("KEEPANE_NO_UPDATE_CHECK", "1") };
        // Nor writes the real sessions directory (saved sessions, the pane
        // number counter) before a test points `sessions-dir` elsewhere: a
        // config that makes a session at start comes before that.
        let fallback = std::env::temp_dir().join(format!("keepane-test-sessions-{}", std::process::id()));
        // Empty at the start of each run: the event log is under it
        // (`events_dir`), a server reads back the last two days of it, and a
        // process number comes round again (2026-11-17: a run found the
        // events one of 11-16 with its number had left, and two tests read
        // messages that were not theirs). What older runs left goes too.
        static SWEPT: std::sync::Once = std::sync::Once::new();
        SWEPT.call_once(|| {
            let _ = std::fs::remove_dir_all(&fallback);
            for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
                let ours = e.file_name().to_string_lossy().starts_with("keepane-test-sessions-");
                let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
                if ours && e.path() != fallback && age.is_some_and(|a| a > Duration::from_secs(3600)) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        });
        unsafe { std::env::set_var("KEEPANE_SESSIONS_DIR", fallback) };
        // The replay helper is keepane.exe; this test binary is not it.
        unsafe { std::env::set_var("KEEPANE_EXE", env!("CARGO_BIN_EXE_keepane")) };
        // Agent definitions: the test's own (`toy`), never the developer's
        // ~/.keepane/agents. Every server here reads the same directory.
        let agents = std::env::temp_dir().join(format!("keepane-test-agents-{}", std::process::id()));
        // Written once: rewritten as each test starts, another test's server
        // could read it half written (empty), and that test fail.
        static AGENTS: std::sync::Once = std::sync::Once::new();
        AGENTS.call_once(|| {
            let _ = std::fs::create_dir_all(&agents);
            let _ = std::fs::write(agents.join("toy.toml"), TOY_AGENT);
        });
        unsafe { std::env::set_var("KEEPANE_AGENTS_DIR", agents) };
        keep_history_out();
        // `PROMPT_SHELL`'s prompt, and none of the user's start-up file.
        #[cfg(unix)]
        unsafe {
            std::env::set_var("PS1", "keepane>");
            std::env::remove_var("ENV");
        }
    }
}

impl Harness {
    /// A server on `socket` for test `name`, started in this process with
    /// `config_text` after an empty config of its own.
    async fn start_server(name: &str, socket: String, config_text: &str) -> Harness {
        let s = socket.clone();
        // Process ids come round again, and with them the names below: what
        // an earlier run left under them (saved sessions, link keys and
        // permissions) must not leak into this one.
        let _ = std::fs::remove_dir_all(
            std::env::temp_dir().join(format!("keepane-test-sessions-{}-{name}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(keepane::link::dir(&socket));
        // An empty config, not the machine's `~/.keepane.conf`: a theme there
        // changes the status line these tests read.
        // The saved sessions of other tests (in the directory every server
        // starts with, before a test points `sessions-dir` elsewhere) are not
        // brought back: a test that wants a restore says so.
        let config = std::env::temp_dir().join(format!("keepane-test-{name}-{}.conf", std::process::id()));
        std::fs::write(&config, format!("set -g restore-on-start off\n{config_text}")).unwrap();
        let options = keepane::server::RunOptions { force_restore: false, config: Some(config) };
        let server = tokio::spawn(async move {
            if let Err(e) = keepane::server::run_with(s, options).await {
                panic!("server: {e:#}");
            }
        });
        let pipe = pipe_name(&socket);
        let deadline = Instant::now() + Duration::from_secs(20);
        while open_pipe(&pipe).is_err() {
            assert!(Instant::now() < deadline, "server did not come up");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Autosave must never touch the real sessions directory from a test.
        let dir = std::env::temp_dir().join(format!("keepane-test-sessions-{}-{name}", std::process::id()));
        let h = Harness { socket, _server: server, sessions_dir: dir.clone() };
        // Make every implicitly spawned pane a predictable `keepane>` prompt.
        let (code, _, err) = h.cli(&["set", "-g", "default-command", PROMPT_SHELL]).await;
        assert_eq!(code, 0, "{err}");
        let (code, _, err) = h.cli(&["set", "-g", "sessions-dir", &dir.to_string_lossy()]).await;
        assert_eq!(code, 0, "{err}");
        // Nor the machine's own themes (~/.keepane/themes): an empty folder.
        // (Nothing reads it before a theme is set.)
        let themes = std::env::temp_dir().join(format!("keepane-test-themes-{}", std::process::id()));
        let (code, _, err) = h.cli(&["set", "-g", "theme-path", &themes.to_string_lossy()]).await;
        assert_eq!(code, 0, "{err}");
        // tmux's plain status line, which these tests read as text: the
        // default look (Paper Dark) is tests/console.rs's to check.
        let plain = concat!(env!("CARGO_MANIFEST_DIR"), "/themes/plain.conf");
        let (code, _, err) = h.cli(&["source-file", plain]).await;
        assert_eq!(code, 0, "{err}");
        h
    }

    async fn connect(&self) -> Conn {
        let pipe = pipe_name(&self.socket);
        let deadline = Instant::now() + Duration::from_secs(10);
        let c = loop {
            match open_pipe(&pipe) {
                Ok(c) => break c,
                Err(e) => {
                    assert!(Instant::now() < deadline, "server {} not reachable: {e}", self.socket);
                    tokio::time::sleep(Duration::from_millis(20)).await
                }
            }
        };
        let (rd, wr) = tokio::io::split(c);
        Conn { rd, wr, screen: vt100::Parser::new(ROWS, COLS, 0) }
    }

    /// `wait_capture` with rows the pane wrapped joined into the line that
    /// was printed (`capture-pane -J`): for a line that may be wider than
    /// the pane (a long prompt and what was typed after it).
    async fn wait_joined(&self, target: &str, what: &str, pred: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let (_, out, _) = self.cli(&["capture-pane", "-p", "-J", "-t", target]).await;
            if pred(&out) {
                return out;
            }
            assert!(Instant::now() < deadline, "timeout waiting for {what} in {target}; pane:\n{out}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Poll `capture-pane` until the pane's text satisfies `pred`.
    async fn wait_capture(&self, target: &str, what: &str, pred: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let (_, out, _) = self.cli(&["capture-pane", "-p", "-t", target]).await;
            if pred(&out) {
                return out;
            }
            assert!(Instant::now() < deadline, "timeout waiting for {what} in {target}; pane:\n{out}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Poll `show-buffer` until the newest buffer satisfies `pred` (keys
    /// that copy and the query travel different connections).
    async fn wait_buffer(&self, what: &str, pred: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, out, _) = self.cli(&["show-buffer"]).await;
            if pred(&out) {
                return out;
            }
            assert!(Instant::now() < deadline, "timeout waiting for {what}; buffer: {out:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Poll `list-panes -t target` until its text satisfies `pred`.
    async fn wait_list(&self, target: &str, what: &str, pred: impl Fn(&str) -> bool) -> String {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, out, _) = self.cli(&["list-panes", "-t", target]).await;
            if pred(&out) {
                return out;
            }
            assert!(Instant::now() < deadline, "timeout waiting for {what} in {target}:\n{out}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    /// Run a command until its (code, stdout) satisfy `ok` (10 s at most).
    async fn wait_for_cli(&self, what: &str, argv: &[&str], ok: impl Fn(i32, &str) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (code, out, _) = self.cli(argv).await;
            if ok(code, &out) {
                return;
            }
            assert!(Instant::now() < deadline, "timeout waiting for {what}: {code} {out}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Run a CLI-style command; returns (code, stdout text, stderr text).
    async fn cli(&self, argv: &[&str]) -> (i32, String, String) {
        self.cli_in(None, argv).await
    }

    /// `cli`, run in directory `dir` (where the server finds a repository).
    async fn cli_at(&self, dir: &std::path::Path, argv: &[&str]) -> (i32, String, String) {
        let mut c = self.connect().await;
        c.send(ClientMsg::Command {
            version: PROTOCOL_VERSION,
            argv: argv.iter().map(|s| s.to_string()).collect(),
            cwd: dir.to_string_lossy().into_owned(),
            cols: COLS,
            rows: ROWS,
            interactive: false,
            pane_env: None,
        })
        .await;
        let mut out = String::new();
        let mut err = String::new();
        loop {
            match c.next().await {
                ServerMsg::Text(t) => out.push_str(&t),
                ServerMsg::Error(e) => err.push_str(&e),
                ServerMsg::Done { code } => return (code, out, err),
                other => panic!("unexpected {other:?}"),
            }
        }
    }
    /// `cli`, as run by a program inside pane `pane` (`KEEPANE_PANE`).
    async fn cli_in(&self, pane: Option<u32>, argv: &[&str]) -> (i32, String, String) {
        let mut c = self.connect().await;
        c.command_from(argv, false, pane).await;
        let mut out = String::new();
        let mut err = String::new();
        loop {
            match c.next().await {
                ServerMsg::Text(t) => out.push_str(&t),
                ServerMsg::Error(e) => err.push_str(&e),
                ServerMsg::Done { code } => return (code, out, err),
                other => panic!("unexpected {other:?}"),
            }
        }
    }
}

struct Conn {
    rd: ReadHalf<NamedPipeClient>,
    wr: WriteHalf<NamedPipeClient>,
    screen: vt100::Parser,
}

impl Conn {
    async fn send(&mut self, m: ClientMsg) {
        write_frame(&mut self.wr, &m).await.unwrap();
    }

    async fn command(&mut self, argv: &[&str], interactive: bool) {
        self.command_from(argv, interactive, None).await;
    }

    /// A command as a program in pane `pane_env` runs it (`KEEPANE_PANE`).
    async fn command_from(&mut self, argv: &[&str], interactive: bool, pane_env: Option<u32>) {
        self.send(ClientMsg::Command {
            version: PROTOCOL_VERSION,
            argv: argv.iter().map(|s| s.to_string()).collect(),
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            cols: COLS,
            rows: ROWS,
            interactive,
            pane_env,
        })
        .await;
    }

    /// The next message, however long the command it answers may wait
    /// (`-w 30` is the longest any test asks for).
    async fn next(&mut self) -> ServerMsg {
        tokio::time::timeout(Duration::from_secs(40), read_frame::<_, ServerMsg>(&mut self.rd))
            .await
            .expect("timeout waiting for server")
            .unwrap()
            .expect("server closed")
    }

    /// Attach with a command and pump until `Attached`, then the `SetMouse`
    /// that every attach must be followed by; returns (session, mouse).
    async fn attach_full(&mut self, argv: &[&str]) -> (String, bool) {
        self.command(argv, true).await;
        let session = loop {
            match self.next().await {
                ServerMsg::Attached { session } => break session,
                ServerMsg::Error(e) => panic!("attach failed: {e}"),
                ServerMsg::Output(b) => self.screen.process(&b),
                _ => {}
            }
        };
        let mouse = loop {
            match self.next().await {
                ServerMsg::SetMouse(m) => break m,
                ServerMsg::Output(b) => self.screen.process(&b),
                other => panic!("expected SetMouse after Attached, got {other:?}"),
            }
        };
        (session, mouse)
    }

    async fn attach(&mut self, argv: &[&str]) -> String {
        self.attach_full(argv).await.0
    }

    /// Pump until a `SetMouse` arrives; returns its value.
    async fn wait_set_mouse(&mut self) -> bool {
        loop {
            match self.next().await {
                ServerMsg::SetMouse(m) => return m,
                ServerMsg::Output(b) => self.screen.process(&b),
                _ => {}
            }
        }
    }

    /// Pump output until the rendered screen satisfies `pred`.
    async fn wait_for(&mut self, what: &str, pred: impl Fn(&vt100::Screen) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !pred(self.screen.screen()) {
            assert!(
                Instant::now() < deadline,
                "timeout waiting for {what}; screen:\n{}",
                self.screen.screen().contents()
            );
            match tokio::time::timeout(Duration::from_millis(500), read_frame::<_, ServerMsg>(&mut self.rd)).await {
                Ok(Ok(Some(ServerMsg::Output(b)))) => self.screen.process(&b),
                Ok(Ok(Some(ServerMsg::Detached { reason }))) => panic!("detached: {reason}"),
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => panic!("server closed"),
                Ok(Err(e)) => panic!("{e}"),
                Err(_) => {}
            }
        }
    }

    /// Read what the server draws for `d`, so that a check of what is not
    /// on the screen looks at the screen as it is now, not as last read.
    async fn pump_for(&mut self, d: Duration) {
        let until = Instant::now() + d;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match tokio::time::timeout(left, read_frame::<_, ServerMsg>(&mut self.rd)).await {
                Ok(Ok(Some(ServerMsg::Output(b)))) => self.screen.process(&b),
                Ok(Ok(Some(_))) => {}
                Ok(Ok(None)) => panic!("server closed"),
                Ok(Err(e)) => panic!("{e}"),
                Err(_) => break,
            }
        }
    }

    async fn wait_detached(&mut self) -> String {
        loop {
            match self.next().await {
                ServerMsg::Detached { reason } => return reason,
                ServerMsg::Output(b) => self.screen.process(&b),
                _ => {}
            }
        }
    }

    async fn key(&mut self, vk: u16, ch: char, ctrl: u32) {
        let rec = KeyRecord { down: true, repeat: 1, vk, sc: 0, ch: ch as u16, ctrl };
        self.send(ClientMsg::Key(rec)).await;
        self.send(ClientMsg::Key(KeyRecord { down: false, ..rec })).await;
    }

    async fn type_str(&mut self, s: &str) {
        for c in s.chars() {
            let vk = if c.is_ascii_alphabetic() {
                c.to_ascii_uppercase() as u16
            } else if c == ' ' {
                0x20
            } else {
                0
            };
            self.key(vk, c, 0).await;
        }
    }

    async fn enter(&mut self) {
        self.key(VK_RETURN, '\r', 0).await;
    }

    /// Prefix (C-b) followed by a key.
    /// Clear what is typed at `PROMPT_SHELL`'s prompt: Escape for cmd, the
    /// terminal's line kill (Ctrl-U) for sh, which takes an Escape as text.
    async fn clear_line(&mut self) {
        if cfg!(windows) {
            self.key(VK_ESCAPE, '\x1b', 0).await;
        } else {
            self.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
        }
    }

    async fn prefix(&mut self, ch: char) {
        self.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
        let (vk, ctrl) = match ch {
            '\t' => (0x09, 0),
            c if c.is_ascii_uppercase() => (c as u16, SHIFT_PRESSED),
            c if c.is_ascii_alphabetic() => (c.to_ascii_uppercase() as u16, 0),
            _ => (0, 0),
        };
        self.key(vk, ch, ctrl).await;
    }

    fn text(&self) -> String {
        self.screen.screen().contents()
    }

    /// How many frames (output messages) arrive in `ms` milliseconds, each
    /// drawn on the screen.
    async fn frames_for(&mut self, ms: u64) -> usize {
        let end = Instant::now() + Duration::from_millis(ms);
        let mut n = 0;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match tokio::time::timeout(left, read_frame::<_, ServerMsg>(&mut self.rd)).await {
                Ok(Ok(Some(ServerMsg::Output(b)))) => {
                    self.screen.process(&b);
                    n += 1;
                }
                Ok(Ok(Some(_))) => {}
                Ok(_) => panic!("server closed"),
                Err(_) => break,
            }
        }
        n
    }

    fn row(&self, y: u16) -> String {
        self.screen.screen().rows(0, COLS).nth(y as usize).unwrap_or_default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cli_lifecycle() {
    let h = Harness::start("cli").await;
    let (code, _, err) = h.cli(&["ls"]).await;
    assert_eq!(code, 1);
    assert_eq!(err, "no sessions");

    let (code, _, err) = h.cli(&args(&["new", "-d", "-s", "main"], &shell(""))).await;
    assert_eq!(code, 0, "{err}");
    let (code, out, _) = h.cli(&["ls"]).await;
    assert_eq!(code, 0);
    assert!(out.starts_with("main: 1 windows"), "{out}");

    let (code, _, err) = h.cli(&["new", "-d", "-s", "main"]).await;
    assert_eq!(code, 1);
    assert_eq!(err, "duplicate session: main");

    let (code, _, _) = h.cli(&["has-session", "-t", "main"]).await;
    assert_eq!(code, 0);
    let (code, _, _) = h.cli(&["has-session", "-t", "nope"]).await;
    assert_eq!(code, 1);

    // A program that cannot be started is an error, not a dead session.
    let (code, _, err) = h.cli(&["new", "-d", "-s", "bad", "definitely-not-a-program-xyz.exe"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("definitely-not-a-program-xyz.exe"), "{err}");
    let (code, _, _) = h.cli(&["has-session", "-t", "bad"]).await;
    assert_eq!(code, 1);

    // Non-ASCII session and window names survive the round trip.
    let (code, _, err) = h.cli(&["new", "-d", "-s", "会话", "-n", "窗口"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["list-windows", "-t", "会话"]).await;
    assert!(out.starts_with("0: 窗口*"), "{out}");
    let (code, _, _) = h.cli(&["kill-session", "-t", "会话"]).await;
    assert_eq!(code, 0);

    let (code, _, err) = h.cli(&args(&["new-window", "-t", "main", "-n", "second"], &exits(0))).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, _) = h.cli(&["rename-session", "-t", "main", "renamed"]).await;
    assert_eq!(code, 0);
    let (_, out, _) = h.cli(&["ls"]).await;
    assert!(out.starts_with("renamed:"), "{out}");

    let (code, _, _) = h.cli(&["kill-session", "-t", "renamed"]).await;
    assert_eq!(code, 0);
    // The server exits when its last session dies.
    let deadline = Instant::now() + Duration::from_secs(20);
    while open_pipe(&pipe_name(&h.socket)).is_ok() {
        assert!(Instant::now() < deadline, "server should have exited");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn attach_type_split_detach() {
    let h = Harness::start("attach").await;
    let mut c = h.connect().await;
    let session = c.attach(&["new", "-s", "w"]).await;
    assert_eq!(session, "w");

    // Status line at the bottom names the session and window.
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let status = c.row(ROWS - 1);
    assert!(status.starts_with(&format!("[w] 0:{SH}*")), "status: {status:?}");

    // Typing reaches the shell via win32-input-mode.
    c.type_str("echo hello-from-keepane").await;
    c.enter().await;
    c.wait_for("echo output", |s| s.contents().matches("hello-from-keepane").count() >= 2).await;

    // Split: a vertical border appears and both halves get a prompt.
    c.prefix('%').await;
    c.wait_for("split border", |s| (0..ROWS - 1).all(|y| s.cell(y, COLS / 2).is_some_and(|c| c.contents() == "│")))
        .await;
    c.wait_for("second prompt", |s| s.contents().matches("keepane>").count() >= 2).await;

    // New window: status shows two windows, second is current.
    c.prefix('c').await;
    c.wait_for("second window", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("1:{SH}*")))
        .await;
    // Back to window 0 (which is still split).
    c.prefix('p').await;
    c.wait_for("window 0 current", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}*")))
        .await;
    c.wait_for("split border again", |s| s.cell(0, COLS / 2).is_some_and(|c| c.contents() == "│")).await;

    // Zoom hides the border.
    c.prefix('z').await;
    c.wait_for("zoomed", |s| {
        !s.cell(0, COLS / 2).is_some_and(|c| c.contents() == "│")
            && s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}*Z"))
    })
    .await;
    c.prefix('z').await;
    c.wait_for("unzoomed", |s| s.cell(0, COLS / 2).is_some_and(|c| c.contents() == "│")).await;

    // Prefix ? shows the key table as an overlay (longer than the window:
    // it scrolls); any key but those dismisses it.
    c.prefix('?').await;
    c.wait_for("overlay", |s| s.contents().contains("-T prefix") && s.contents().contains("any other key closes"))
        .await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("overlay gone", |s| !s.contents().contains("any other key closes")).await;

    // split-window -d keeps the current pane; -b puts the new pane first.
    c.prefix(':').await;
    c.type_str("split-window -v -d -b").await;
    c.enter().await;
    // (Counting prompts on the screen would not do: the left pane already
    // shows two.)
    let out = h.wait_list("w", "three panes", |out| out.lines().count() == 3).await;
    // The new pane is index 0 (before) and the previously active pane stays active.
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(!lines[0].contains("(active)"), "{out}");

    // Prefix , opens a rename prompt pre-filled with the window name; the
    // template is "rename-window -- %%" so `--` must end flag parsing.
    c.prefix(',').await;
    c.wait_for("rename prompt", |s| {
        s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().starts_with(&format!("(rename-window) {SH}"))
    })
    .await;
    for _ in SH.chars() {
        c.key(0x08, '\x08', 0).await; // backspace over the name
    }
    c.type_str("via-comma").await;
    c.enter().await;
    c.wait_for("renamed via ,", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("0:via-comma*")).await;

    // A multi-line error (bad source-file) is shown as an overlay, not flattened.
    // Each message starts with the file's path and long lines are clipped at
    // the window width, so the path must be short on every machine: relative
    // to the package root, which is this process's (and the server's) cwd.
    // (A target directory elsewhere, CARGO_TARGET_DIR, puts it in the
    // package root instead.)
    let name = format!("bad-{}.conf", std::process::id());
    let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let bad = if tmp.starts_with(root) { tmp.join(&name) } else { root.join(&name) };
    std::fs::write(&bad, "set -g mouse maybe\nfrobnicate\n").unwrap();
    let rel = bad.strip_prefix(root).unwrap();
    c.prefix(':').await;
    c.type_str(&format!("source-file {}", rel.display())).await;
    c.enter().await;
    c.wait_for("config errors overlay", |s| {
        let t = s.contents();
        t.contains(":1: bad boolean 'maybe'") && t.contains(":2: unknown command") && t.contains("press any key")
    })
    .await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("overlay gone again", |s| !s.contents().contains("press any key")).await;
    let _ = std::fs::remove_file(&bad);

    // Command prompt: rename the window.
    c.prefix(':').await;
    c.type_str("rename-window shell").await;
    c.enter().await;
    c.wait_for("renamed", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("0:shell*")).await;

    // Detach.
    c.prefix('d').await;
    let reason = c.wait_detached().await;
    assert_eq!(reason, "detached");

    let (_, out, _) = h.cli(&["ls"]).await;
    assert!(out.starts_with("w: 2 windows"), "{out}");
    let (_, out, _) = h.cli(&["list-windows", "-t", "w"]).await;
    assert!(out.contains("0: shell* (3 panes)"), "{out}");

    // -A attaches to an existing session instead of failing on the duplicate.
    let (code, _, err) = h.cli(&["new", "-A", "-d", "-s", "w"]).await;
    assert_eq!(code, 0, "{err}");
    // new-window -d does not change the current window; kill-window -a keeps only the target.
    let (code, _, _) = h.cli(&["new-window", "-d", "-t", "w", "-n", "bg"]).await;
    assert_eq!(code, 0);
    let (_, out, _) = h.cli(&["list-windows", "-t", "w"]).await;
    assert!(out.contains("0: shell*") && out.contains("2: bg ("), "{out}");
    let (code, _, _) = h.cli(&["kill-window", "-a", "-t", "w:0"]).await;
    assert_eq!(code, 0);
    let (_, out, _) = h.cli(&["list-windows", "-t", "w"]).await;
    assert_eq!(out.lines().count(), 1, "{out}");
    // kill-pane -a leaves one pane.
    let (code, _, _) = h.cli(&["kill-pane", "-a", "-t", "w:0.1"]).await;
    assert_eq!(code, 0);
    let (_, out, _) = h.cli(&["list-panes", "-t", "w"]).await;
    assert_eq!(out.lines().count(), 1, "{out}");
    // send-keys -l sends the words literally: "Enter" is text, not a key.
    let (code, _, _) = h.cli(&["send-keys", "-t", "w", "-l", "rem literal-Enter-word"]).await;
    assert_eq!(code, 0);
    let (code, _, _) = h.cli(&["send-keys", "-t", "w", "Enter"]).await;
    assert_eq!(code, 0);
    // capture-pane prints the pane text from the CLI.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (code, out, _) = h.cli(&["capture-pane", "-p", "-t", "w"]).await;
        assert_eq!(code, 0);
        if out.contains("rem literal-Enter-word") && out.ends_with("keepane>") {
            break;
        }
        assert!(Instant::now() < deadline, "capture-pane: {out:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Re-attach: full redraw restores the view; the literal send-keys text is there.
    let mut c2 = h.connect().await;
    c2.attach(&["attach", "-t", "w"]).await;
    c2.wait_for("restored prompt", |s| s.contents().contains("keepane>")).await;
    c2.wait_for("literal text", |s| s.contents().contains("literal-Enter-word")).await;
    // Same-session CLI command from outside while attached shows up as a message.
    let (code, _, _) = h.cli(&["send-keys", "-t", "w", "echo via-send-keys", "Enter"]).await;
    assert_eq!(code, 0);
    c2.wait_for("send-keys echoed", |s| s.contents().matches("via-send-keys").count() >= 2).await;

    let (code, _, _) = h.cli(&["kill-server"]).await;
    assert_eq!(code, 0);
    let reason = c2.wait_detached().await;
    assert_eq!(reason, "server exited");
}

#[tokio::test(flavor = "multi_thread")]
async fn pane_exit_closes_window_and_session() {
    let h = Harness::start("exit").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "x"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix('"').await;
    c.wait_for("horizontal border", |s| {
        (0..COLS).all(|x| {
            s.cell(ROWS / 2 - 1, x).is_some_and(|c| c.contents() == "─")
                || s.cell(ROWS / 2, x).is_some_and(|c| c.contents() == "─")
        })
    })
    .await;
    // Exit the new (active) pane: window collapses back to one pane.
    c.type_str("exit").await;
    c.enter().await;
    c.wait_for("border gone", |s| !s.contents().contains('─')).await;
    // Exit the last pane: session ends and the client is detached.
    c.type_str("exit").await;
    c.enter().await;
    let reason = c.wait_detached().await;
    assert_eq!(reason, "exited");
}

#[tokio::test(flavor = "multi_thread")]
async fn mouse_selects_pane_and_copy_mode_scrolls() {
    let h = Harness::start("mouse").await;
    let mut c = h.connect().await;
    let (_, mouse) = c.attach_full(&["new", "-s", "m"]).await;
    assert!(mouse, "mouse is on by default");
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Toggling the option reaches the attached client's console.
    let (code, _, _) = h.cli(&["set", "-g", "mouse", "off"]).await;
    assert_eq!(code, 0);
    assert!(!c.wait_set_mouse().await);
    let (code, _, _) = h.cli(&["set", "-g", "mouse", "on"]).await;
    assert_eq!(code, 0);
    assert!(c.wait_set_mouse().await);
    c.prefix('%').await;
    c.wait_for("split", |s| s.contents().matches("keepane>").count() >= 2).await;
    // Right pane is active after the split (green border on the right side).
    // Click in the left pane, then type: text must land on the left.
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y: 2, buttons: 1, ctrl: 0, flags: 0 })).await;
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y: 2, buttons: 0, ctrl: 0, flags: 0 })).await;
    c.type_str(&remark("left-side-marker")).await;
    c.wait_for("typed on the left", |s| s.rows(0, COLS / 2).any(|r| r.contains("left-side-marker"))).await;
    assert!(
        !c.text().contains("marker")
            || c.screen.screen().rows(COLS / 2 + 1, COLS / 2 - 1).all(|r| !r.contains("left-side-marker"))
    );

    // Fill scrollback, then wheel up: the [n/m] indicator of copy mode shows.
    c.enter().await;
    c.type_str(&count_to(60, "line")).await;
    c.enter().await;
    c.wait_for("output", |s| s.contents().contains("line60")).await;
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y: 2, buttons: (120u32) << 16, ctrl: 0, flags: 4 })).await;
    c.wait_for("copy mode indicator", |s| s.rows(0, COLS).next().unwrap().contains("[3/")).await;
    // Escape leaves copy mode.
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("copy mode left", |s| !s.rows(0, COLS).next().unwrap().contains("[3/")).await;
    h.cli(&["kill-server"]).await;
}

/// `copy-on-release off`: a drag let go keeps its selection, copied by
/// nothing until Enter, `y` or a right click; Shift+click makes it longer
/// (a selection made in two goes); a right click with nothing selected still
/// pastes.
#[tokio::test(flavor = "multi_thread")]
async fn a_selection_kept_is_copied_by_hand_and_made_longer() {
    let h = Harness::start("dragkeep").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "k"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    assert_eq!(h.cli(&["set", "-g", "copy-on-release", "off"]).await.0, 0);
    c.type_str(&prints("first-part-111")).await;
    c.enter().await;
    c.wait_for("the first line", |s| s.contents().matches("first-part-111").count() >= 2).await;
    c.type_str(&prints("second-part-222")).await;
    c.enter().await;
    c.wait_for("the second line", |s| s.contents().matches("second-part-222").count() >= 2).await;
    h.cli(&["set-buffer", "nothing-yet"]).await;
    // The printed rows (not the typed ones): the last of each.
    let at = |c: &Conn, word: &str| -> (u16, u16) {
        (0..ROWS)
            .rev()
            .find_map(|r| {
                let line: String = c.screen.screen().rows(0, COLS).nth(r as usize).unwrap_or_default();
                if line.trim_start() != line || !line.starts_with(word) {
                    return None;
                }
                Some((r, 0))
            })
            .unwrap_or_else(|| panic!("{word} on screen:\n{}", c.screen.screen().contents()))
    };
    let (r1, _) = at(&c, "first-part-111");
    let (r2, _) = at(&c, "second-part-222");
    let m = |x: u16, y: u16, buttons: u32, flags: u32, shift: bool| MouseRecord {
        x: x as i16,
        y: y as i16,
        buttons,
        ctrl: if shift { SHIFT_PRESSED } else { 0 },
        flags,
    };
    let buffer = async || h.cli(&["show-buffer"]).await.1;
    let lit = |s: &vt100::Screen, row: u16| (0..COLS).any(|x| s.cell(row, x).is_some_and(|cl| cl.inverse()));
    // A drag over "first-part", let go: kept, lit, not copied.
    c.send(ClientMsg::Mouse(m(0, r1, 1, 0, false))).await;
    c.send(ClientMsg::Mouse(m(5, r1, 1, 1, false))).await;
    c.send(ClientMsg::Mouse(m(9, r1, 1, 1, false))).await;
    c.send(ClientMsg::Mouse(m(9, r1, 0, 0, false))).await;
    c.wait_for("told how it is copied", |s| s.contents().contains("right click, Enter or y copies it")).await;
    let settled = Instant::now() + Duration::from_millis(400);
    c.wait_for("a moment", |_| Instant::now() > settled).await;
    assert!(lit(c.screen.screen(), r1), "still lit:\n{}", c.screen.screen().contents());
    assert_eq!(buffer().await.trim(), "nothing-yet", "not copied on release");
    // Shift+click on the second line: it goes on to there; Enter copies both.
    c.send(ClientMsg::Mouse(m(10, r2, 1, 0, true))).await;
    c.send(ClientMsg::Mouse(m(10, r2, 0, 0, true))).await;
    c.wait_for("lit to the second line", |s| lit(s, r2)).await;
    assert_eq!(buffer().await.trim(), "nothing-yet");
    c.enter().await;
    h.wait_for_cli("copied by Enter", &["show-buffer"], |_, out| {
        out.contains("first-part-111") && out.contains("second-part")
    })
    .await;
    c.wait_for("let go", |s| !lit(s, r1)).await;
    // A right click copies what is selected (and pastes nothing).
    c.send(ClientMsg::Mouse(m(0, r2, 1, 0, false))).await;
    c.send(ClientMsg::Mouse(m(6, r2, 1, 1, false))).await;
    c.send(ClientMsg::Mouse(m(6, r2, 0, 0, false))).await;
    c.wait_for("lit", |s| lit(s, r2)).await;
    c.send(ClientMsg::Mouse(m(6, r2, 2, 0, false))).await;
    c.send(ClientMsg::Mouse(m(6, r2, 0, 0, false))).await;
    h.wait_for_cli("copied by a right click", &["show-buffer"], |_, out| out.trim() == "second-").await;
    // y copies too.
    c.send(ClientMsg::Mouse(m(0, r1, 1, 0, false))).await;
    c.send(ClientMsg::Mouse(m(4, r1, 1, 1, false))).await;
    c.send(ClientMsg::Mouse(m(4, r1, 0, 0, false))).await;
    c.wait_for("lit", |s| lit(s, r1)).await;
    c.type_str("y").await;
    h.wait_for_cli("copied by y", &["show-buffer"], |_, out| out.trim() == "first").await;
    // Nothing selected: a right click pastes, as ever.
    c.wait_for("let go", |s| !lit(s, r1)).await;
    c.send(ClientMsg::Mouse(m(6, r2, 2, 0, false))).await;
    c.send(ClientMsg::Mouse(m(6, r2, 0, 0, false))).await;
    c.wait_for("pasted at the prompt", |s| s.contents().lines().any(|l| l.contains("keepane>") && l.contains("first")))
        .await;
    h.cli(&["kill-server"]).await;
}
/// A sound or a video shared plays in its page, in the browser's own player
/// (`<audio>`, `<video>`), its source this link's raw file, sent in the
/// parts a player asks for (a range each) with its media type; a folder's
/// too; a link for once plays nothing (one asking ends it) and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_shared_sound_or_video_plays_in_its_page() {
    let h = Harness::start("sharemedia").await;
    h.cli(&["new", "-d", "-s", "sm"]).await;
    let dir = h.sessions_dir.with_extension("sharemedia");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("clips")).unwrap();
    let mut mp3 = b"ID3\x04\0\0\0\0\0\0".to_vec();
    mp3.extend((0..4000u32).map(|i| (i % 251) as u8));
    std::fs::write(dir.join("song.mp3"), &mp3).unwrap();
    std::fs::write(dir.join("clips/a b.webm"), b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01\x42\xf7\x81\x01").unwrap();
    std::fs::write(dir.join("once.mp3"), &mp3).unwrap();
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let share = async |what: &[&str]| {
        let (code, out, err) = h.cli_at(&dir, &[&["share"][..], what].concat()).await;
        assert_eq!(code, 0, "{err}");
        out.lines().find_map(|l| l.trim().strip_prefix("http://").map(|u| format!("http://{u}"))).expect(&out)
    };
    let browser = "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n";
    let page = async |url: &str| {
        let (status, head, body) = fetch(url, "GET", browser).await;
        (status, head, String::from_utf8_lossy(&body).into_owned())
    };
    // A sound: its player, said what it is; the page lets it play from here.
    let song = share(&["song.mp3"]).await;
    let (status, head, body) = page(&song).await;
    assert_eq!(status, 200, "{head}");
    assert!(body.contains("<audio class=audio controls preload=metadata src=\"?raw=1\"></audio>"), "{body}");
    assert!(body.contains("MP3 sound") && !body.contains("<script"), "{body}");
    let policy = head.lines().find_map(|l| l.strip_prefix("Content-Security-Policy: ")).unwrap_or("");
    assert!(policy.contains("media-src 'self'"), "{policy}");
    // Its bytes as a player asks: a part, then all, as audio/mpeg.
    let (status, head, part) = fetch(&format!("{song}?raw=1"), "GET", "Range: bytes=100-199\r\n").await;
    assert_eq!(status, 206, "{head}");
    assert!(head.contains("Content-Type: audio/mpeg") && head.contains("Content-Range: bytes 100-199/4010"), "{head}");
    assert_eq!(part, mp3[100..200], "the part asked for");
    let (status, _, all) = fetch(&format!("{song}?raw=1"), "GET", "").await;
    assert!(status == 200 && all == mp3, "{status}");
    // A video in a shared folder: its own page plays it.
    let clips = share(&["clips"]).await;
    let (_, _, body) = page(&format!("{clips}?f=a%20b.webm")).await;
    assert!(
        body.contains("<video class=video controls preload=metadata playsinline src=\"?f=a%20b.webm&amp;raw=1\""),
        "{body}"
    );
    assert!(body.contains("WebM video"), "{body}");
    let (status, head, _) = fetch(&format!("{clips}?raw=1&f=a%20b.webm"), "GET", "").await;
    assert!(status == 200 && head.contains("Content-Type: video/webm"), "{head}");
    // For once: no player (it would end the link as it plays); said so.
    let once = share(&["once.mp3", "--once"]).await;
    let (_, _, gate) = page(&once).await;
    assert!(!gate.contains("<audio") && !gate.contains("?view=1\">View</a>"), "nothing to view: {gate}");
    let (_, _, viewed) = page(&format!("{once}?view=1")).await;
    assert!(!viewed.contains("<audio"), "{viewed}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}
/// A drag over a shell's text selects it and copies it on release (the
/// paste buffer gets it); a plain click selects nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_drag_in_a_shell_copies_what_it_covers() {
    let h = Harness::start("dragcopy").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "d"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.type_str(&prints("dragme-1234")).await;
    c.enter().await;
    c.wait_for("the text", |s| s.contents().matches("dragme-1234").count() >= 2).await;
    // The row with the text, and where it starts.
    let (row, col) = (0..24u16)
        .find_map(|r| {
            let line: String = c.screen.screen().rows(0, COLS).nth(r as usize).unwrap_or_default();
            line.find("dragme-1234").map(|i| (r, line[..i].chars().count() as u16))
        })
        .expect("the text on screen");
    let m = |x: u16, buttons: u32, flags: u32| MouseRecord { x: x as i16, y: row as i16, buttons, ctrl: 0, flags };
    c.send(ClientMsg::Mouse(m(col, 1, 0))).await;
    c.send(ClientMsg::Mouse(m(col + 5, 1, 1))).await;
    c.send(ClientMsg::Mouse(m(col + 10, 1, 1))).await;
    c.send(ClientMsg::Mouse(m(col + 10, 0, 0))).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (code, out, _) = h.cli(&["show-buffer"]).await;
        if code == 0 && out.contains("dragme-1234") {
            break;
        }
        assert!(Instant::now() < deadline, "nothing copied: {out:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["kill-server"]).await;
}

/// A drag copies exactly the columns it covers, wide characters (Chinese,
/// two columns each) before, inside and after the selection included.
#[tokio::test(flavor = "multi_thread")]
async fn a_drag_over_wide_characters_copies_what_it_covers() {
    let h = Harness::start("dragwide").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "w"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.type_str(&prints("'中文前面 dragme-宽字-5678 后面'")).await;
    c.enter().await;
    c.wait_for("the text", |s| s.contents().matches("dragme-").count() >= 2).await;
    // The printed row (not the typed one), and the column its word starts at.
    let (row, col) = (0..24u16)
        .rev()
        .find_map(|r| {
            let line: String = c.screen.screen().rows(0, COLS).nth(r as usize).unwrap_or_default();
            let i = line.find("dragme-")?;
            line.starts_with("中文前面").then(|| (r, unicode_width::UnicodeWidthStr::width(&line[..i]) as u16))
        })
        .unwrap_or_else(|| panic!("the text on screen:\n{}", c.screen.screen().contents()));
    // `dragme-宽字-5678` is 17 columns: from its first to its last.
    let m = |x: u16, buttons: u32, flags: u32| MouseRecord { x: x as i16, y: row as i16, buttons, ctrl: 0, flags };
    c.send(ClientMsg::Mouse(m(col, 1, 0))).await;
    c.send(ClientMsg::Mouse(m(col + 8, 1, 1))).await;
    c.send(ClientMsg::Mouse(m(col + 16, 1, 1))).await;
    c.send(ClientMsg::Mouse(m(col + 16, 0, 0))).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (code, out, _) = h.cli(&["show-buffer"]).await;
        if code == 0 && out.contains("dragme") {
            assert_eq!(out.trim_end(), "dragme-宽字-5678", "exactly what the drag covered");
            break;
        }
        assert!(Instant::now() < deadline, "nothing copied: {out:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["kill-server"]).await;
}

/// `status-line`: a session's status line as text, or (`-J`) its parts,
/// each window with its number, whether it is current and its active pane;
/// `on` says whether `status` is on (the phone page then hides it).
#[tokio::test(flavor = "multi_thread")]
async fn the_status_line_is_there_for_a_script_and_the_page() {
    let h = Harness::start("statusline").await;
    h.cli(&["new", "-d", "-s", "st", "-n", "first"]).await;
    h.cli(&["new-window", "-d", "-t", "st", "-n", "second"]).await;
    let (code, text, err) = h.cli(&["status-line", "-t", "st"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(text.contains("[st]") && text.contains("0:first*") && text.contains("1:second"), "{text}");
    let (_, json, _) = h.cli(&["status-line", "-J", "-t", "st"]).await;
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let second = h.cli(&["display-message", "-p", "-t", "st:1", "#{pane_id}"]).await.1;
    assert_eq!((v["session"].as_str(), v["on"].as_bool()), (Some("st"), Some(true)));
    assert_eq!(v["windows"][0]["current"], true);
    assert_eq!((v["windows"][1]["index"].as_u64(), v["windows"][1]["pane"].as_str()), (Some(1), Some(second.trim())));
    let segs = |part: &serde_json::Value| {
        part.as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap().to_string()).collect::<String>()
    };
    assert!(segs(&v["left"]).contains("[st]") && segs(&v["windows"][1]["segments"]).contains("1:second"), "{json}");
    // A pane named (the page showing it, its own view): its window is the
    // current one, drawn so (`*`), the session's current window unchanged.
    let (code, json, err) = h.cli(&["status-line", "-J", "-t", second.trim()]).await;
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        (v["windows"][0]["current"].as_bool(), v["windows"][1]["current"].as_bool()),
        (Some(false), Some(true)),
        "{json}"
    );
    assert!(segs(&v["windows"][1]["segments"]).contains("1:second*"), "{json}");
    assert!(!segs(&v["windows"][0]["segments"]).contains('*'), "{json}");
    assert_eq!(h.cli(&["display-message", "-p", "-t", "st", "#{window_index}"]).await.1.trim(), "0");
    let (_, text, _) = h.cli(&["status-line", "-t", "st"]).await;
    assert!(text.contains("0:first*") && !text.contains("1:second*"), "the session's own line unchanged: {text}");
    let (code, _, err) = h.cli(&["status-line", "-J", "-t", "%999"]).await;
    assert!(code != 0 && !err.is_empty(), "no such pane: an error");
    h.cli(&["set", "-g", "status", "off"]).await;
    let (_, json, _) = h.cli(&["status-line", "-J", "-t", "st"]).await;
    assert_eq!(serde_json::from_str::<serde_json::Value>(&json).unwrap()["on"], false);
    let (code, _, err) = h.cli(&["status-line", "-t", "nosuch"]).await;
    assert!(code != 0 && !err.is_empty());
    h.cli(&["kill-server"]).await;
}

/// With a Chinese input method on, `[` arrives as `【`: after the prefix,
/// in copy mode and at a y/n question keepane reads such a key as its ASCII
/// form; a prompt for text keeps it as typed.
#[tokio::test(flavor = "multi_thread")]
async fn full_width_keys_work_where_keepane_reads_keys() {
    let h = Harness::start("fullwidth").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "f"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // C-b 【 is C-b [: copy mode; ｑ is q: out again.
    c.prefix('【').await;
    h.wait_for_cli("copy mode", &["display-message", "-p", "-t", "f", "#{pane_in_mode}"], |_, o| o.trim() == "1").await;
    c.type_str("ｑ").await;
    h.wait_for_cli("out of copy mode", &["display-message", "-p", "-t", "f", "#{pane_in_mode}"], |_, o| {
        o.trim() == "0"
    })
    .await;
    // A name typed at the rename prompt keeps its full-width brackets.
    c.prefix('，').await;
    c.wait_for("the rename prompt", |s| s.contents().contains("(rename-window)")).await;
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
    c.type_str("【工作】").await;
    c.enter().await;
    h.wait_for_cli("renamed", &["display-message", "-p", "-t", "f", "#{window_name}"], |_, o| o.trim() == "【工作】")
        .await;
    // A y/n question: ｙ is y (C-b ＆ kills the window; a second one keeps
    // the session).
    h.cli(&["new-window", "-d", "-t", "f"]).await;
    c.prefix('＆').await;
    c.wait_for("the question", |s| s.contents().contains("(y/n)")).await;
    c.type_str("ｙ").await;
    h.wait_for_cli("one window left", &["list-windows", "-t", "f"], |_, o| o.lines().count() == 1).await;
    h.cli(&["kill-server"]).await;
}

/// A selection dragged to the pane's top row scrolls on while the pointer
/// stays there, so it takes lines that were above the screen; let go on
/// the status line (outside the pane), it is still copied.
#[tokio::test(flavor = "multi_thread")]
async fn a_drag_at_the_edge_scrolls_and_is_copied_wherever_let_go() {
    let h = Harness::start("dragscroll").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "s"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.type_str(&count_to(80, "row-")).await;
    c.enter().await;
    c.wait_for("output", |s| s.contents().contains("row-80")).await;
    // The first `row-N` on screen: what is above it is only in the scrollback.
    let first = |s: &vt100::Screen| {
        s.rows(0, COLS).find_map(|r| r.trim().strip_prefix("row-").and_then(|n| n.parse::<u32>().ok()))
    };
    let top = first(c.screen.screen()).expect("rows on screen");
    let row_of =
        |s: &vt100::Screen, n: u32| s.rows(0, COLS).position(|r| r.trim() == format!("row-{n}")).unwrap() as i16;
    let from = row_of(c.screen.screen(), top + 5);
    let m = |y: i16, buttons: u32, flags: u32| MouseRecord { x: 2, y, buttons, ctrl: 0, flags };
    c.send(ClientMsg::Mouse(m(from, 1, 0))).await;
    c.send(ClientMsg::Mouse(m(from - 1, 1, 1))).await;
    // Up to the top row, and held there: it scrolls a line every 80 ms.
    // Held until the screen shows it has (a busy machine ticks later than
    // a fixed wait allows).
    c.send(ClientMsg::Mouse(m(0, 1, 1))).await;
    c.wait_for("scrolled 3 lines up", |s| first(s).is_some_and(|n| n + 3 <= top)).await;
    c.send(ClientMsg::Mouse(m(0, 0, 0))).await;
    let copied = |want: String| {
        let h = &h;
        async move {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let (code, out, _) = h.cli(&["show-buffer"]).await;
                if code == 0 && out.contains(&want) {
                    return out;
                }
                assert!(Instant::now() < deadline, "{want} not copied: {out:?}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let out = copied(format!("row-{}", top + 4)).await;
    let earliest = out.lines().find_map(|l| l.trim().strip_prefix("row-")?.parse::<u32>().ok()).unwrap();
    assert!(earliest + 3 <= top, "scrolled past the screen's top (row-{top}): from row-{earliest}\n{out}");
    // Let go on the status line, outside the pane: still copied (the
    // pointer kept to the pane's last row).
    c.key(0x1B, '\x1b', 0).await;
    // Back at the bottom, the whole frame drawn: a frame comes in pieces, and
    // `row-80` alone may show before row 78 has moved to its place.
    c.wait_for("back at the bottom", |s| {
        let rows: Vec<String> = s.rows(0, COLS).map(|r| r.trim().to_string()).collect();
        let at = rows.windows(3).position(|w| w[0] == "row-78" && w[1] == "row-79" && w[2] == "row-80");
        at.is_some_and(|i| rows[i + 3..].iter().any(|r| r.starts_with("keepane>")))
    })
    .await;
    let from = row_of(c.screen.screen(), 78);
    c.send(ClientMsg::Mouse(m(from, 1, 0))).await;
    c.send(ClientMsg::Mouse(m(from + 1, 1, 1))).await;
    c.send(ClientMsg::Mouse(m(ROWS as i16 - 1, 1, 1))).await;
    c.send(ClientMsg::Mouse(m(ROWS as i16 - 1, 0, 0))).await;
    let out = copied("w-79".into()).await;
    assert!(out.starts_with("w-78"), "from where it was pressed: {out:?}");
    h.cli(&["kill-server"]).await;
}

/// Copy mode by keys over wide characters: a search lands on the word, `E`
/// goes to its end and `y` copies exactly it (the cursor counts columns, a
/// Chinese character two).
#[tokio::test(flavor = "multi_thread")]
async fn copy_mode_keys_count_wide_characters_as_two_columns() {
    let h = Harness::start("copywide").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "k"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.type_str(&prints("'中文前面 dragme-宽字-5678 后面'")).await;
    c.enter().await;
    c.wait_for("the text", |s| s.rows(0, COLS).any(|r| r.starts_with("中文前面"))).await;
    c.prefix('[').await;
    c.type_str("?dragme").await;
    c.enter().await;
    c.type_str(" ").await;
    c.type_str("E").await;
    c.type_str("y").await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (code, out, _) = h.cli(&["show-buffer"]).await;
        if code == 0 && out.contains("dragme") {
            assert_eq!(out.trim_end(), "dragme-宽字-5678", "from the search's hit to the word's end");
            break;
        }
        assert!(Instant::now() < deadline, "nothing copied: {out:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // `^` past blanks two columns wide (the ideographic space).
    c.type_str(&prints("'\u{3000}\u{3000}indented-9'")).await;
    c.enter().await;
    c.wait_for("the indented line", |s| s.rows(0, COLS).any(|r| r.starts_with("\u{3000}\u{3000}indented-9"))).await;
    c.prefix('[').await;
    c.type_str("?indented-9").await;
    c.enter().await;
    c.type_str("0^ Ey").await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (code, out, _) = h.cli(&["show-buffer"]).await;
        if code == 0 && out.contains("indented-9") {
            assert_eq!(out.trim_end(), "indented-9", "from the first that is not blank");
            break;
        }
        assert!(Instant::now() < deadline, "nothing copied: {out:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn resize_and_two_clients() {
    let h = Harness::start("resize").await;
    let mut a = h.connect().await;
    a.attach(&["new", "-s", "r"]).await;
    a.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Shrink the client: the status line moves up.
    a.send(ClientMsg::Resize { cols: 60, rows: 12 }).await;
    a.screen = vt100::Parser::new(12, 60, 0);
    a.wait_for("status at row 11", |s| s.rows(0, 60).nth(11).unwrap().starts_with(&format!("[r] 0:{SH}*"))).await;
    let (_, out, _) = h.cli(&["ls"]).await;
    assert!(out.contains("[60x12]"), "{out}");

    // Second client attaches: it sees the same session; -d kicks the first.
    let mut b = h.connect().await;
    b.attach(&["attach", "-d", "-t", "r"]).await;
    let reason = a.wait_detached().await;
    assert_eq!(reason, "detached (attach -d)");
    b.wait_for("prompt on b", |s| s.contents().contains("keepane>")).await;
    let (_, out, _) = h.cli(&["ls"]).await;
    assert!(out.contains("[80x24]") && out.contains("(attached)"), "{out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn plugins_hooks_status_formats_and_run_shell() {
    let h = Harness::start("plugin").await;
    // A plugin directory: <plugin-path>/demo/demo.keepane
    let root = std::env::temp_dir().join(format!("keepane-plugins-{}", std::process::id()));
    let dir = root.join("demo");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("demo.keepane"),
        format!(
            "set -g status-right \"#[fg=red]#({})#[default] %H\"\n\
             set -g status-interval 1\n\
             bind P run-shell \"{}\"\n\
             set-hook -g after-new-window \"rename-window hooked\"\n\
             set -g @demo-option yes\n",
            prints("plugged"),
            prints("hello-from-plugin")
        ),
    )
    .unwrap();
    // Declared the tmux way, from a config file.
    let conf = root.join("keepane.conf");
    std::fs::write(&conf, format!("set -g plugin-path \"{}\"\nset -g @plugin demo\n", root.display())).unwrap();
    let (code, _, err) = h.cli(&["source-file", &conf.to_string_lossy()]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["list-plugins"]).await;
    assert!(out.contains("demo"), "{out}");
    let (_, out, _) = h.cli(&["show-hooks"]).await;
    assert!(out.contains("after-new-window \"rename-window hooked\""), "{out}");
    // show-hooks output is valid command syntax: feeding it back reproduces the hook.
    let line = out.lines().find(|l| l.starts_with("after-new-window")).unwrap();
    let words = keepane::command::tokenize(line).unwrap();
    assert_eq!(words, vec!["after-new-window", "rename-window hooked"]);
    let (code, _, err) = h.cli(&["load-plugin", "nope"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("plugin not found"), "{err}");
    // Loading the same plugin twice is a no-op, so bindings are not duplicated.
    let (code, _, _) = h.cli(&["load-plugin", "demo"]).await;
    assert_eq!(code, 0);
    let (_, out, _) = h.cli(&["list-plugins"]).await;
    assert_eq!(out.lines().count(), 1, "{out}");
    // Plugins read their options the tmux way.
    let (code, out, _) = h.cli(&["show-options", "-gqv", "@demo-option"]).await;
    assert_eq!((code, out.as_str()), (0, "yes"));
    let (code, out, _) = h.cli(&["show-options", "-gqv", "@absent"]).await;
    assert_eq!((code, out.as_str()), (0, ""));
    let (code, _, err) = h.cli(&["show-options", "-g", "@absent"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("unknown option"), "{err}");
    let (_, out, _) = h.cli(&["show-options", "-g"]).await;
    assert!(out.contains("status-interval 1") && out.contains("@demo-option yes"), "{out}");
    let (code, _, err) = h.cli(&["set-hook", "-g", "no-such-hook", "list-keys"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("unknown hook"), "{err}");

    // run-shell from the CLI: output comes back when the command finishes; a
    // non-zero exit is an error.
    let (code, out, _) = h.cli(&["run-shell", &prints("from-cli")]).await;
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "from-cli");
    let exit3 = if cfg!(windows) { "pwsh -NoProfile -Command exit 3" } else { "exit 3" };
    let (code, _, err) = h.cli(&["run-shell", exit3]).await;
    assert_eq!(code, 1);
    assert!(err.contains("exited with 3"), "{err}");
    // KEEPANE is set for the child, so plugin scripts can call back.
    let (_, out, _) = h.cli(&["run-shell", &prints(if cfg!(windows) { "$env:KEEPANE" } else { "$KEEPANE" })]).await;
    assert_eq!(out.trim(), h.socket);

    // Attached: the #(command) piece shows up on the status line (styled),
    // prefix P runs the plugin's command and shows its output, the hook renames
    // new windows.
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "p"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.wait_for("status #() piece", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("plugged")).await;
    let sr = c.screen.screen();
    let row = ROWS - 1;
    let col = (0..COLS).find(|&x| sr.rows(x, COLS - x).nth(row as usize).unwrap().starts_with("plugged")).unwrap();
    assert_eq!(sr.cell(row, col).unwrap().fgcolor(), vt100::Color::Idx(1), "#[fg=red] applied");
    c.prefix('P').await;
    c.wait_for("run-shell output", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("hello-from-plugin"))
        .await;
    c.prefix('c').await;
    c.wait_for("hook renamed the window", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("1:hooked*"))
        .await;
    let (_, out, _) = h.cli(&["list-windows", "-t", "p"]).await;
    assert!(out.contains("1: hooked*"), "{out}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&root);
}

/// A bare `keepane` (`new -A` with no name) goes into what is there rather
/// than adding one more session each time: a new one only when there is
/// nothing; where a person was last when some run; the saved ones back (into
/// the one saved last) when none run. prefix C-s saves every session, each
/// into its own file. Starting again and again does not pile sessions up.
#[tokio::test(flavor = "multi_thread")]
async fn a_bare_keepane_goes_into_what_is_there() {
    let dir = std::env::temp_dir().join(format!("keepane-bare-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // Saved sessions; the id counter (`next-id`) lives beside them.
    let files = || {
        std::fs::read_dir(&dir)
            .map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).count())
            .unwrap_or(0)
    };
    let names = async |h: &Harness| {
        let mut v: Vec<String> =
            h.cli(&["ls"]).await.1.lines().map(|l| l.split(':').next().unwrap().to_string()).collect();
        v.sort();
        v
    };
    let h = Harness::start("bare").await;
    h.cli(&["set", "-g", "sessions-dir", &dir.to_string_lossy()]).await;
    // Nothing at all: a new session.
    let mut c = h.connect().await;
    assert_eq!(c.attach(&["new-session", "-A"]).await, "0");
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Sessions running: back where a person was last (the first client is in
    // 0), not into one a script made since (up to 1.1.0: the one made last),
    // none added.
    h.cli(&["new", "-d", "-s", "work"]).await;
    h.cli(&["new", "-d", "-s", "notes"]).await;
    let mut c2 = h.connect().await;
    assert_eq!(c2.attach(&["new-session", "-A"]).await, "0", "where a person was last, as `attach` picks");
    assert_eq!(names(&h).await, ["0", "notes", "work"]);
    // prefix C-s: every session, each into its own file, said in one line.
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    c.key(b'S' as u16, '\x13', LEFT_CTRL_PRESSED).await;
    c.wait_for("saved, all three", |s| s.contents().contains("saved 3 sessions: ")).await;
    assert_eq!(files(), 3);
    // notes saved last.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    h.cli(&["save-session", "-t", "notes"]).await;
    // One saved and then killed by hand: put aside, not brought back below.
    h.cli(&["new", "-d", "-s", "dropped"]).await;
    h.cli(&["save-session", "-t", "dropped"]).await;
    h.cli(&["kill-session", "-t", "dropped"]).await;
    assert_eq!(files(), 3, "put aside, out of the sessions directory");
    h.cli(&["kill-server"]).await;

    // A new server: nothing runs, three are saved: all back, into notes.
    for round in 0..2 {
        let h = Harness::start(&format!("bare{round}")).await;
        h.cli(&["set", "-g", "sessions-dir", &dir.to_string_lossy()]).await;
        let mut c = h.connect().await;
        let into = c.attach(&["new-session", "-A"]).await;
        assert_eq!(names(&h).await, ["0", "notes", "work"], "round {round}: none added");
        if round == 0 {
            assert_eq!(into, "notes", "the one saved last");
        }
        // And a second start meanwhile: into the one in use, still three.
        let mut c2 = h.connect().await;
        c2.attach(&["new-session", "-A"]).await;
        assert_eq!(names(&h).await, ["0", "notes", "work"]);
        assert_eq!(files(), 3, "round {round}: no more saved sessions");
        h.cli(&["save-session", "-a"]).await;
        h.cli(&["kill-server"]).await;
    }
    // `new` still makes one when asked.
    let h = Harness::start("bare-new").await;
    h.cli(&["set", "-g", "sessions-dir", &dir.to_string_lossy()]).await;
    let mut c = h.connect().await;
    assert_eq!(c.attach(&["new-session", "-s", "fresh"]).await, "fresh");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn save_and_resume_sessions() {
    let h = Harness::start("resume").await;
    let dir = std::env::temp_dir().join(format!("keepane-sessions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (code, _, err) = h.cli(&["set", "-g", "sessions-dir", &dir.to_string_lossy()]).await;
    assert_eq!(code, 0, "{err}");

    // A second session keeps the server alive while "work" is killed below.
    let (code, _, err) = h.cli(&["new", "-d", "-s", "keeper"]).await;
    assert_eq!(code, 0, "{err}");
    // Build a session: two windows, the first split in three, second window renamed.
    let (code, _, err) = h.cli(&args(&["new", "-d", "-s", "work", "-n", "edit"], &shell("A"))).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&args(&["split-window", "-h", "-t", "work:0"], &shell("B"))).await;
    h.cli(&args(&["split-window", "-v", "-t", "work:0"], &shell("C"))).await;
    h.cli(&args(&["new-window", "-t", "work", "-n", "logs"], &shell("D"))).await;
    h.cli(&["select-window", "-t", "work:0"]).await;
    // Autosave happens on the tick; the explicit command is immediate.
    let (code, out, err) = h.cli(&["save-session", "-t", "work"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("saved "), "{out}");
    let (_, out, _) = h.cli(&["list-saved"]).await;
    assert!(out.contains("work: saved") && out.contains("(running)"), "{out}");

    // Kill it: the file survives; resuming by name brings it back with the
    // same shape and commands.
    let (code, _, _) = h.cli(&["kill-session", "-t", "work"]).await;
    assert_eq!(code, 0);
    let (code, _, err) = h.cli(&["has-session", "-t", "work"]).await;
    assert_eq!(code, 1, "{err}");
    let (_, out, _) = h.cli(&["list-saved"]).await;
    let work_line = out.lines().find(|l| l.starts_with("work:")).unwrap_or_default();
    assert!(work_line.contains("saved") && !work_line.contains("(running)"), "{out}");
    let (_, out, _) = h.cli(&["ls"]).await;
    assert!(!out.contains("work") && out.contains("keeper"), "{out}");

    let mut c = h.connect().await;
    let session = c.attach(&["resume", "work"]).await;
    assert_eq!(session, "work");
    let (_, out, _) = h.cli(&["list-windows", "-t", "work"]).await;
    assert!(out.contains("0: edit* (3 panes)") && out.contains("1: logs"), "{out}");
    let (_, out, _) = h.cli(&["list-panes", "-t", "work:0"]).await;
    assert_eq!(out.lines().count(), 3, "{out}");
    // Each pane came back with its own command line: three different prompts.
    c.wait_for("restored prompts", |s| ["A>", "B>", "C>"].iter().all(|p| s.contents().contains(p))).await;
    // The layout (left | (top / bottom)) is the same: a vertical border and a
    // horizontal one in the right half.
    assert!(c.screen.screen().cell(0, COLS / 2).is_some_and(|x| x.contents() == "│"), "{}", c.text());
    assert!(
        (COLS / 2 + 1..COLS).any(|x| c.screen.screen().cell((ROWS - 1) / 2, x).is_some_and(|c| c.contents() == "─")),
        "{}",
        c.text()
    );

    // Resuming a running session is just an attach for a second client.
    let mut c2 = h.connect().await;
    assert_eq!(c2.attach(&["resume", "work"]).await, "work");
    c2.wait_for("attached", |s| s.contents().contains("A>")).await;

    // `resume` with no name restores everything that is not running.
    let (code, _, err) = h.cli(&["new", "-d", "-s", "other"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["save-session", "-t", "other"]).await;
    h.cli(&["kill-session", "-t", "other"]).await;
    let (code, out, _) = h.cli(&["restore-session"]).await;
    assert_eq!(code, 0);
    assert!(out.starts_with("restored 1 session"), "{out}");
    let (code, _, _) = h.cli(&["has-session", "-t", "other"]).await;
    assert_eq!(code, 0);
    // Unknown names and deletion.
    let (code, _, err) = h.cli(&["resume", "nope"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("no saved session"), "{err}");
    // A running session cannot be forgotten (autosave would bring it back).
    let (code, _, err) = h.cli(&["delete-saved", "other"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("is running"), "{err}");
    h.cli(&["kill-session", "-t", "other"]).await;
    let (code, _, _) = h.cli(&["delete-saved", "other"]).await;
    assert_eq!(code, 0);
    let (_, out, _) = h.cli(&["list-saved"]).await;
    assert!(!out.contains("other:"), "{out}");
    // Renaming a session moves its saved file: no ghost under the old name.
    h.cli(&["rename-session", "-t", "work", "work2"]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, out, _) = h.cli(&["list-saved"]).await;
        if out.contains("work2:") && !out.lines().any(|l| l.starts_with("work:")) {
            break;
        }
        assert!(Instant::now() < deadline, "{out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    h.cli(&["rename-session", "-t", "work2", "work"]).await;

    // set-cwd records the directory a pane will be resumed in: explicit, or
    // the calling client's own (the harness sends temp_dir as its cwd).
    let (real, gone, announced) = if cfg!(windows) {
        ("C:\\Windows", "C:\\definitely\\not\\here", "C:\\Users")
    } else {
        ("/usr", "/definitely/not/here", "/var")
    };
    let (code, _, err) = h.cli(&["set-cwd", "-t", "work:0.1", real]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, _) = h.cli(&["set-cwd", "-t", "work:0.2"]).await;
    assert_eq!(code, 0);
    let (code, _, err) = h.cli(&["set-cwd", "-t", "work:0.0", gone]).await;
    assert_eq!(code, 1);
    assert!(err.contains("not a directory"), "{err}");
    // Relative directories resolve against the client's cwd (temp_dir here).
    let sub = std::env::temp_dir().join(format!("keepane-rel-{}", std::process::id()));
    std::fs::create_dir_all(&sub).unwrap();
    let rel = sub.file_name().unwrap().to_string_lossy().into_owned();
    let (code, _, err) = h.cli(&["set-cwd", "-t", "work:0.0", &rel]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["list-panes", "-t", "work:0"]).await;
    assert!(out.lines().next().is_some_and(|l| l.contains(&rel)), "{out}");
    let _ = std::fs::remove_dir_all(&sub);
    let (_, out, _) = h.cli(&["list-panes", "-t", "work:0"]).await;
    let tmp = std::env::temp_dir().to_string_lossy().trim_end_matches(['\\', '/']).to_string();
    assert!(out.contains(&format!("[{real}]")) && out.contains(&format!("[{tmp}")), "{out}");
    // The shell itself can announce its directory (OSC 9;9, OSC 7), as a
    // prompt function would; it travels through the pty like a title does.
    let announce = if cfg!(windows) {
        "pwsh -NoProfile -Command \"Write-Host ([char]27+']9;9;C:\\Users'+[char]7)\"".to_string()
    } else {
        format!("printf '\\033]7;file://here{announced}\\007'")
    };
    h.cli(&["send-keys", "-t", "work:0.0", &announce, "Enter"]).await;
    // pwsh has to start first, which on a busy runner takes seconds.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, out, _) = h.cli(&["list-panes", "-t", "work:0"]).await;
        if out.lines().next().is_some_and(|l| l.contains(&format!("[{announced}]"))) {
            break;
        }
        assert!(Instant::now() < deadline, "OSC cwd not picked up: {out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // ...and all of that lands in the saved file.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let f = keepane::resurrect::SavedFile::load(&keepane::resurrect::find(&dir, "work").unwrap()).unwrap();
        let cwds: Vec<Option<String>> = f.session.windows[0].layout.panes().iter().map(|p| p.cwd.clone()).collect();
        if cwds[0].as_deref() == Some(announced) && cwds[1].as_deref() == Some(real) {
            break;
        }
        assert!(Instant::now() < deadline, "saved cwds: {cwds:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // Autosave: a structural change is on disk within a couple of ticks.
    h.cli(&["rename-window", "-t", "work:1", "renamed-by-autosave"]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let path = keepane::resurrect::find(&dir, "work").unwrap();
        let f = keepane::resurrect::SavedFile::load(&path).unwrap();
        if f.session.windows.iter().any(|w| w.name == "renamed-by-autosave") {
            break;
        }
        assert!(Instant::now() < deadline, "autosave did not pick up the rename");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn vim_keys_and_synchronize_panes() {
    let h = Harness::start("vim").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "v"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix('%').await; // left | right, right active
    c.wait_for("split", |s| s.contents().matches("keepane>").count() >= 2).await;
    // prefix h -> left pane active, prefix l -> right again. (The keys and
    // list-panes come over different connections: wait for the change.)
    c.prefix('h').await;
    h.wait_list("v", "left active", |out| out.lines().next().is_some_and(|l| l.contains("(active)"))).await;
    c.prefix('l').await;
    h.wait_list("v", "right active", |out| out.lines().nth(1).is_some_and(|l| l.contains("(active)"))).await;
    // prefix H shrinks the right pane's left edge... i.e. resizes; widths change.
    c.prefix('H').await;
    // 80 columns: 35 + border + 44.
    h.wait_list("v", "resized", |out| out.contains("[44x") && out.contains("[35x")).await;
    // prefix Tab is last-window now that l is taken.
    c.prefix('c').await;
    c.wait_for("window 1", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("1:{SH}*"))).await;
    c.prefix('\t').await;
    c.wait_for("back to 0", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}*"))).await;

    // synchronize-panes: typing lands in both panes; the S flag shows.
    c.prefix('S').await;
    c.wait_for("S flag", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}*S"))).await;
    c.type_str("echo both-panes").await;
    c.enter().await;
    c.wait_for("echoed twice", |s| s.contents().matches("both-panes").count() >= 4).await;
    let (_, a, _) = h.cli(&["capture-pane", "-p", "-t", "v:0.0"]).await;
    let (_, b, _) = h.cli(&["capture-pane", "-p", "-t", "v:0.1"]).await;
    assert!(a.contains("both-panes") && b.contains("both-panes"), "{a}\n---\n{b}");
    // send-keys follows the flag too; then off again.
    h.cli(&["send-keys", "-t", "v:0.0", "echo via-send", "Enter"]).await;
    c.wait_for("send-keys to both", |s| s.contents().matches("via-send").count() >= 4).await;
    let (code, _, _) = h.cli(&["set", "-w", "synchronize-panes", "off"]).await;
    assert_eq!(code, 0);
    c.wait_for("S flag gone", |s| !s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}*S")))
        .await;
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn choose_tree_picker() {
    let h = Harness::start("choose").await;
    // The plain list, tmux's look (the tree of blocks has its own test).
    h.cli(&["set", "-g", "choose-tree-style", "list"]).await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "a"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix('c').await;
    c.wait_for("window 1", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("1:{SH}*"))).await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "b"]).await;
    assert_eq!(code, 0, "{err}");
    // The shell in the detached session must be up before its keystrokes matter.
    h.wait_capture("b:0", "shell prompt", |t| t.contains("keepane>")).await;

    // prefix w: every session expanded down to its panes, the cursor on the
    // current pane (item 5 of 8).
    c.prefix('w').await;
    // The pane title arrives over OSC, so wait for the fully drawn tree.
    c.wait_for("picker", |s| {
        let t = s.contents();
        // The title is cmd's own path, with "Administrator: " (localized)
        // in front of it when the test runs elevated; sh sets none.
        t.contains("[5/8] j/k move")
            && t.contains(&format!("(1)   - 0: {SH}- (1 panes) \""))
            && (cfg!(unix) || t.contains("cmd.exe\""))
    })
    .await;
    let text = c.text();
    assert!(text.contains("(0) - a: 2 windows (attached)"), "{text}");
    assert!(text.contains(&format!("(3)   - 1: {SH}* (1 panes)")), "{text}");
    assert!(text.contains("(5) - b: 1 windows"), "{text}");
    // Every session's current window carries the *, as in tmux.
    assert!(text.contains(&format!("(6)   - 0: {SH}* (1 panes)")), "{text}");
    // Under each window its panes: index, program, the active one *, mode.
    let pane_line = |n: usize| text.lines().find(|l| l.starts_with(&format!("({n})       - 0: "))).map(str::trim_end);
    for n in [2, 4, 7] {
        assert!(pane_line(n).is_some_and(|l| l.ends_with("* · normal")), "pane line {n}: {text}");
    }
    // vim motions: k up, g top, G bottom, j clamps at the end, digits jump.
    c.type_str("k").await;
    c.wait_for("k", |s| s.contents().contains("[4/8]")).await;
    c.type_str("g").await;
    c.wait_for("g", |s| s.contents().contains("[1/8]")).await;
    c.key(b'G' as u16, 'G', SHIFT_PRESSED).await;
    c.wait_for("G", |s| s.contents().contains("[8/8]")).await;
    c.type_str("j").await;
    c.key(b'Z' as u16, 'z', 0).await; // unbound key: ignored, picker stays
    c.wait_for("clamped", |s| s.contents().contains("[8/8]")).await;
    c.key(b'1' as u16, '1', 0).await;
    c.wait_for("digit", |s| s.contents().contains("[2/8]")).await;
    // Enter on "a:0" selects window 0 and closes the picker.
    c.enter().await;
    c.wait_for("window 0", |s| {
        let t = s.contents();
        !t.contains("j/k move") && s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}*"))
    })
    .await;

    // prefix s: sessions only; Enter switches the client to "b".
    c.prefix('s').await;
    c.wait_for("sessions", |s| s.contents().contains("[1/2] j/k move")).await;
    let text = c.text();
    assert!(text.contains("(0) + a: 2 windows (attached)") && text.contains("(1) + b: 1 windows"), "{text}");
    assert!(!text.contains(&format!("0: {SH}")), "collapsed: {text}");
    c.type_str("j").await;
    c.enter().await;
    c.wait_for("switched to b", |s| {
        s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().starts_with(&format!("[b] 0:{SH}*"))
    })
    .await;

    // The picker is a mode, not a keyboard trap: the prefix still works, so
    // `prefix ?` (list-keys) overlays it and the next key dismisses the
    // overlay and leaves the picker standing.
    c.prefix('w').await;
    c.wait_for("picker", |s| s.contents().contains("j/k move")).await;
    c.prefix('?').await;
    c.wait_for("keys overlay", |s| s.contents().contains("-T prefix")).await;
    c.type_str("q").await; // dismisses the overlay only
    c.wait_for("picker back", |s| {
        let t = s.contents();
        t.contains("j/k move") && !t.contains("-T prefix")
    })
    .await;

    // q and Escape cancel without touching anything; keys never reach the pane.
    c.type_str("q").await;
    c.wait_for("closed", |s| !s.contents().contains("j/k move")).await;
    c.prefix('w').await;
    c.wait_for("picker again", |s| s.contents().contains("[8/8] j/k move")).await;
    // The tree is live: a window created meanwhile shows up, the cursor stays
    // on the same item (b:0's pane, still 8, of 10 now).
    let (code, _, err) = h.cli(&["new-window", "-d", "-t", "b"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("live", |s| {
        s.contents().contains("[8/10] j/k move") && s.contents().contains(&format!("(8)   - 1: {SH}"))
    })
    .await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("closed", |s| !s.contents().contains("j/k move")).await;
    // Nothing the picker consumed reached the shell: one untouched prompt.
    let out = h.cli(&["capture-pane", "-p", "-t", "b:0"]).await.1;
    assert_eq!(out.trim(), "keepane>", "picker keys leaked into the pane: {out:?}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn choose_tree_scrolls_and_follows_the_live_tree() {
    let h = Harness::start("choose-scroll").await;
    // base-index 1 must show through, and with the status line off the picker
    // gets the whole screen.
    h.cli(&["set", "-g", "base-index", "1"]).await;
    h.cli(&["set", "-g", "status", "off"]).await;
    h.cli(&["set", "-g", "choose-tree-style", "list"]).await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "many"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    for _ in 0..29 {
        let (code, _, err) = h.cli(&["new-window", "-d", "-t", "many"]).await;
        assert_eq!(code, 0, "{err}");
    }

    // 1 session + 30 windows + their 30 panes = 61 items (window k is item
    // 2k-1, its pane 2k), 23 body rows (24 rows, no status line); the
    // cursor starts on the current pane.
    c.prefix('w').await;
    c.wait_for("picker", |s| s.contents().contains("[3/61] j/k move")).await;
    // Every line has its number, past nine too, padded so the text lines up.
    assert!(c.row(0).starts_with("(0)  - many: 30 windows (attached)"), "{:?}", c.row(0));
    assert!(c.row(1).starts_with(&format!("(1)    - 1: {SH}*")), "base-index 1: {:?}", c.row(1));
    assert!(c.row(2).starts_with("(2)        - 0: "), "the pane: {:?}", c.row(2));
    // Nothing scrolled yet; the last body row is item 22, window 11's pane.
    assert!(c.row(22).starts_with("(22)       - 0: "), "{:?}", c.row(22));
    assert!(c.row(21).starts_with("(21)   - 11:"), "{:?}", c.row(21));
    // G: the last item is visible on the last body row, the list scrolled.
    c.key(b'G' as u16, 'G', SHIFT_PRESSED).await;
    c.wait_for("bottom", |s| s.contents().contains("[61/61]")).await;
    // Item 38 is now the top line; its "(38)" jump tag travels with it.
    assert!(c.row(0).starts_with("(38)       - 0: "), "scrolled: {:?}", c.row(0));
    assert!(c.row(21).starts_with("(59)   - 30:"), "{:?}", c.row(21));
    // g: back to the top, scrolled back.
    c.type_str("g").await;
    c.wait_for("top", |s| s.contents().contains("[1/61]")).await;
    assert!(c.row(0).starts_with("(0)  - many: 30 windows"), "{:?}", c.row(0));
    // Two digits are one number: 1 2 is line 12.
    c.type_str("12").await;
    c.wait_for("line 12", |s| s.contents().contains("[13/61]")).await;
    // Another key ends the number: 1, j, 2 is line 2, not 12.
    c.type_str("1j2").await;
    c.wait_for("line 2", |s| s.contents().contains("[3/61]")).await;
    // So does a pause: 1, a pause, 3 is line 3, not 13.
    c.type_str("g1").await;
    c.wait_for("line 1", |s| s.contents().contains("[2/61]")).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    c.type_str("3").await;
    c.wait_for("line 3", |s| s.contents().contains("[4/61]")).await;
    // A number past the end starts over at its last digit: 6 9 is line 9.
    c.type_str("69").await;
    c.wait_for("line 9", |s| s.contents().contains("[10/61]")).await;
    c.type_str("g").await;
    c.wait_for("top again", |s| s.contents().contains("[1/61]")).await;

    // The tree is live under the cursor: kill a window and the count drops
    // while the selection stays on the session line.
    c.key(0x22, '\0', 0).await; // PageDown (VK_NEXT): one body page down
    c.wait_for("paged", |s| s.contents().contains("[24/61]")).await;
    let (code, _, err) = h.cli(&["kill-window", "-t", "many:30"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("59 items", |s| s.contents().contains("[24/59]")).await;
    // Enter on window 12 (item 23 = 2 * 12 - 1) selects it.
    c.enter().await;
    c.wait_for("selected", |s| !s.contents().contains("j/k move")).await;
    let (_, out, _) = h.cli(&["list-windows", "-t", "many"]).await;
    assert!(out.lines().nth(11).unwrap().starts_with(&format!("12: {SH}*")), "{out}");
    // prefix 0-9 is one key, as in tmux; past 9, prefix ' asks for the index.
    // The status line is off here: the prompt shows over the bottom row.
    c.prefix('\'').await;
    c.wait_for("index prompt", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().starts_with("(index)")).await;
    c.type_str("15").await;
    c.enter().await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, out, _) = h.cli(&["list-windows", "-t", "many"]).await;
        if out.lines().nth(14).is_some_and(|l| l.starts_with(&format!("15: {SH}*"))) {
            break;
        }
        assert!(Instant::now() < deadline, "window 15 not current: {out}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // A message shows there too: no window 99 says so.
    c.prefix('\'').await;
    c.wait_for("index prompt", |s| s.contents().contains("(index)")).await;
    c.type_str("99").await;
    c.enter().await;
    c.wait_for("error message", |s| {
        let last = s.rows(0, COLS).nth(ROWS as usize - 1).unwrap();
        !last.starts_with("(index)") && last.contains("99")
    })
    .await;
    // find-window's list of hits is numbered past nine the same way.
    c.prefix('f').await;
    c.wait_for("find prompt", |s| s.contents().contains("(find-window)")).await;
    c.type_str(SH).await;
    c.enter().await;
    c.wait_for("hits", |s| s.contents().contains("[1/29] j/k move")).await;
    assert!(c.row(0).starts_with(&format!("(0)  many:{SH}")), "{:?}", c.row(0));
    assert!(c.text().contains(&format!("(12) many:{SH}")), "{}", c.text());
    c.type_str("12").await;
    c.wait_for("hit 12", |s| s.contents().contains("[13/29]")).await;
    c.enter().await;
    c.wait_for("picked", |s| !s.contents().contains("j/k move")).await;
    let (_, out, _) = h.cli(&["list-windows", "-t", "many"]).await;
    assert!(out.lines().nth(12).is_some_and(|l| l.starts_with(&format!("13: {SH}*"))), "{out}");
    h.cli(&["kill-server"]).await;
}

/// The tree view (`choose-tree-style tree`): blocks under a keepane root;
/// Up and Down go to the parent and the first child, Left and Right along
/// the level; `-` folds, Down opens; `v` gives the plain list, then the
/// chart, then the tree again; `choose-tree-style` picks the view it opens in.
#[tokio::test(flavor = "multi_thread")]
async fn choose_tree_as_a_tree_of_blocks() {
    let h = Harness::start("treeview").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "s"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["split-window", "-h", "-t", "s"]).await;
    h.cli(&["new-window", "-d", "-t", "s"]).await;
    h.cli(&["new", "-d", "-s", "t"]).await;
    assert_eq!(h.cli(&["show", "-gv", "choose-tree-style"]).await.1.trim(), "chart");
    h.cli(&["set", "-g", "choose-tree-style", "tree"]).await;
    // root, s, s:0, its 2 panes, s:1, its pane, t, t:0, its pane: 10 lines;
    // the cursor on the current pane, s:0's second (line 5).
    c.prefix('w').await;
    let at = |n: usize, of: usize| move |s: &vt100::Screen| s.contents().contains(&format!("[{n}/{of}] ↑↓"));
    c.wait_for("tree", at(5, 10)).await;
    let text = c.text();
    let row = |i: usize| text.lines().nth(i).unwrap_or_default().trim_end().to_string();
    assert_eq!(row(0), " keepane");
    assert!(row(1).starts_with("├─  1  s · 2 windows · attached"), "{text}");
    assert!(row(2).starts_with("│  ├─  2  0:") && row(2).ends_with("· 2 panes"), "{text}");
    assert!(row(3).starts_with("│  │  ├─  3  0:") && row(4).starts_with("│  │  └─  4  1:"), "{text}");
    assert!(row(5).starts_with("│  └─  5  1:") && row(6).starts_with("│     └─  6  0:"), "{text}");
    assert!(
        row(7).starts_with("└─  7  t · 1 window")
            && !row(7).contains("windows")
            && row(9).starts_with("      └─  9  0:"),
        "{text}"
    );
    // The blocks' colours: a session blue, the selected one yellow.
    let bg = |s: &vt100::Screen, r: u16| s.cell(r, 4).map(|c| c.bgcolor());
    assert_eq!(bg(c.screen.screen(), 1), Some(vt100::Color::Idx(4)), "session block");
    assert_eq!(c.screen.screen().cell(4, 10).map(|c| c.bgcolor()), Some(vt100::Color::Idx(3)), "selected block");
    let key = |vk: u16| (vk, '\0');
    let (up, down, left, right) = (key(0x26), key(0x28), key(0x25), key(0x27));
    // Up: the window, the session; never the root.
    for (k, want) in [(up, 3), (up, 2), (up, 2)] {
        c.key(k.0, k.1, 0).await;
        c.wait_for("up", at(want, 10)).await;
    }
    // Down: the first child, and its first child.
    for (k, want) in [(down, 3), (down, 4)] {
        c.key(k.0, k.1, 0).await;
        c.wait_for("down", at(want, 10)).await;
    }
    // Right along the panes, across windows and sessions; stops at the end.
    for (k, want) in [(right, 5), (right, 7), (right, 10), (right, 10), (left, 7)] {
        c.key(k.0, k.1, 0).await;
        c.wait_for("along", at(want, 10)).await;
    }
    // Up to s:1, fold it (its pane goes), Down opens it again.
    c.key(up.0, up.1, 0).await;
    c.wait_for("s:1", at(6, 10)).await;
    c.type_str("-").await;
    c.wait_for("folded", |s| s.contents().contains("[6/9] ↑↓") && s.contents().contains("· 1 pane + ")).await;
    c.key(down.0, down.1, 0).await;
    c.wait_for("opened", at(6, 10)).await;
    // v: the plain list (no root, so s:1 is line 5 of 9), the chart, the
    // tree again.
    c.type_str("v").await;
    c.wait_for("list", |s| s.contents().contains("[5/9] j/k move") && s.contents().contains("(0) - s: 2 windows"))
        .await;
    c.type_str("v").await;
    c.wait_for("chart", |s| s.contents().contains("[6/10] hjkl move") && s.contents().contains("a all  v tree")).await;
    c.type_str("v").await;
    c.wait_for("tree again", |s| s.contents().contains("[6/10] ↑↓") && s.contents().contains("v list")).await;
    // Enter on a pane goes to it: s:0's first.
    c.key(left.0, left.1, 0).await;
    c.wait_for("s:0", at(3, 10)).await;
    c.key(down.0, down.1, 0).await;
    c.wait_for("its first pane", at(4, 10)).await;
    c.enter().await;
    c.wait_for("gone", |s| !s.contents().contains("[4/10]")).await;
    assert_eq!(h.cli(&["display-message", "-p", "-t", "s", "#{window_index}.#{pane_index}"]).await.1.trim(), "0.0");
    // A tagged block says so in front of its number; T clears it.
    c.prefix('w').await;
    c.wait_for("tree on s:0.0", at(4, 10)).await;
    c.type_str("t").await;
    c.wait_for("tagged", |s| s.contents().contains("[1 tagged]") && s.contents().contains("├─  * 3  0:")).await;
    c.key(b'T' as u16, 'T', SHIFT_PRESSED).await;
    c.wait_for("untagged", |s| !s.contents().contains("tagged]") && s.contents().contains("├─  3  0:")).await;
    c.type_str("q").await;
    // The view it opens in is an option: the plain list.
    h.cli(&["set", "-g", "choose-tree-style", "list"]).await;
    c.prefix('w').await;
    c.wait_for("opens as a list", |s| s.contents().contains("[3/9] j/k move")).await;
    c.type_str("q").await;
    h.cli(&["kill-server"]).await;
}

/// The chart (the default for prefix w): the keepane root centred, the
/// sessions on the next row, the windows of the session on the branch, its
/// window's panes; Left and Right move along a row and the rows under it
/// follow; Down goes to the current window and the active pane, not the
/// first; `-` folds nothing here; Enter goes to the pane.
#[tokio::test(flavor = "multi_thread")]
async fn choose_tree_as_a_chart() {
    // The link directory the link tests use: a machine that never paired
    // must not get a key pair from opening the chart.
    let _dir = link_test_dir();
    let h = Harness::start("chartview").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "s"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["split-window", "-h", "-t", "s"]).await;
    h.cli(&["new-window", "-d", "-t", "s"]).await;
    h.cli(&["new", "-d", "-s", "t"]).await;
    assert_eq!(h.cli(&["show", "-gv", "choose-tree-style"]).await.1.trim(), "chart");
    // Items as in the tree: root, s, s:0, its 2 panes, s:1, its pane, t,
    // t:0, its pane; the cursor on s:0's second pane (5 of 10).
    c.prefix('w').await;
    let at = |n: usize, of: usize| move |s: &vt100::Screen| s.contents().contains(&format!("[{n}/{of}] hjkl move"));
    c.wait_for("chart", at(5, 10)).await;
    assert!(!keepane::link::dir(&h.socket).join("key").exists(), "never paired, so no key pair made");
    let text = c.text();
    let rows: Vec<&str> = text.lines().collect();
    let find = |s: &str| rows.iter().position(|r| r.contains(s));
    // The root in a box on top, about the middle of 80 columns.
    let root = rows[1].find("keepane").unwrap_or(0);
    assert!(rows[0].contains('╭') && rows[1].contains("│ keepane │"), "{text}");
    assert!((30..=42).contains(&root), "{text}");
    // Then the sessions, the windows of s, the panes of s:0, row under row.
    let (sessions, windows, panes) = (find("1  s").unwrap(), find("2  0:").unwrap(), find("3  0:").unwrap());
    assert!(rows[sessions].contains("7  t"), "{text}");
    assert!(rows[windows].contains("5  1:") && !text.contains("8  0:"), "{text}");
    assert!(rows[panes].contains("4  1:") && !text.contains("6  0:"), "{text}");
    assert!(sessions < windows && windows < panes, "{text}");
    assert!(rows[sessions + 1].contains("2 windows · attached"), "{text}");
    // The keys fit in 80 columns, down to `q quit`.
    assert!(text.contains("hjkl move  x kill  D delete  t tag  f filter  a all  v tree  q quit"), "{text}");
    // a: every node, then the branch again.
    c.type_str("a").await;
    c.wait_for("all of it", |s| {
        let t = s.contents();
        at(5, 10)(s) && t.contains("a branch") && t.contains("6  0:") && t.contains("8  0:") && t.contains("9  0:")
    })
    .await;
    c.type_str("a").await;
    c.wait_for("the branch", |s| at(5, 10)(s) && s.contents().contains("a all") && !s.contents().contains("8  0:"))
        .await;
    let key = |vk: u16| (vk, '\0');
    let (up, down, left, right) = (key(0x26), key(0x28), key(0x25), key(0x27));
    // Right along the panes, across windows and sessions: the rows above
    // the selection follow it.
    c.key(right.0, right.1, 0).await;
    c.wait_for("s:1's pane", |s| at(7, 10)(s) && s.contents().contains("6  0:") && !s.contents().contains("3  0:"))
        .await;
    c.key(right.0, right.1, 0).await;
    c.wait_for("t's pane", |s| at(10, 10)(s) && s.contents().contains("8  0:") && !s.contents().contains("5  1:"))
        .await;
    // Up to the window, the session; never the root.
    for want in [9, 8, 8] {
        c.key(up.0, up.1, 0).await;
        c.wait_for("up", at(want, 10)).await;
    }
    // Left to s; Down to its current window (s:0) and that window's active
    // pane (its second, 4, not its first, 3).
    c.key(left.0, left.1, 0).await;
    c.wait_for("s", at(2, 10)).await;
    for want in [3, 5] {
        c.key(down.0, down.1, 0).await;
        c.wait_for("down", at(want, 10)).await;
    }
    // Nothing folds in the chart: `-` leaves all 10. h and l go along a
    // row, k and j up to the parent and down to the current child, as the
    // arrows do (not line by line, as in the tree).
    c.type_str("-").await;
    c.type_str("h").await;
    c.wait_for("not folded; h: the pane before", at(4, 10)).await;
    c.type_str("l").await;
    c.wait_for("l: back", at(5, 10)).await;
    for (key, want) in [("k", 3), ("k", 2), ("k", 2), ("j", 3), ("j", 5)] {
        c.type_str(key).await;
        c.wait_for(key, at(want, 10)).await;
    }
    // A fold made in the tree hides nothing in the chart.
    c.type_str("v").await;
    c.wait_for("tree", |s| s.contents().contains("v list")).await;
    c.type_str("-").await;
    c.wait_for("folded in the tree", |s| s.contents().contains("[3/8] ↑↓")).await;
    c.type_str("v").await;
    c.type_str("v").await;
    c.wait_for("chart, all there", |s| {
        at(3, 10)(s) && s.contents().contains("3  0:") && s.contents().contains("v tree  q quit")
    })
    .await;
    c.key(down.0, down.1, 0).await;
    c.wait_for("its active pane", at(5, 10)).await;
    // Enter on s:0's first pane goes there.
    c.key(left.0, left.1, 0).await;
    c.wait_for("first pane", at(4, 10)).await;
    c.enter().await;
    c.wait_for("gone", |s| !s.contents().contains("[4/10]")).await;
    assert_eq!(h.cli(&["display-message", "-p", "-t", "s", "#{window_index}.#{pane_index}"]).await.1.trim(), "0.0");
    // Sessions only (choose-tree -s): the root and the sessions.
    c.prefix('s').await;
    c.wait_for("sessions", |s| s.contents().contains("[2/3] hjkl move") && s.contents().contains("2  t")).await;
    c.type_str("q").await;
    // Thirty windows in t on a small screen: the row of windows scrolls to
    // keep the selected one in view, `›` saying there is more.
    for _ in 0..29 {
        h.cli(&["new-window", "-d", "-t", "t"]).await;
    }
    c.send(ClientMsg::Resize { cols: 40, rows: 14 }).await;
    c.screen = vt100::Parser::new(14, 40, 0);
    c.prefix('w').await;
    c.wait_for("small chart", |s| s.contents().contains("/68] hjkl move")).await;
    for _ in 0..3 {
        c.key(right.0, right.1, 0).await;
    }
    c.wait_for("along the panes to t:0's", |s| s.contents().contains("[10/68] hjkl move")).await;
    c.key(up.0, up.1, 0).await;
    c.wait_for("its window", |s| s.contents().contains("[9/68] hjkl move")).await;
    for _ in 0..20 {
        c.key(right.0, right.1, 0).await;
    }
    c.wait_for("t's 21st window, in view, more both sides", |s| {
        let rows: Vec<String> = s.rows(0, 40).collect();
        let at = rows.iter().find(|r| r.contains("20:"));
        s.contents().contains("[49/68] hjkl move")
            && at.is_some_and(|r| r.starts_with('‹') && r.trim_end().ends_with('›'))
    })
    .await;
    // Degenerate sizes: nothing panics, and it comes back.
    for (cols, rows) in [(1u16, 1u16), (20, 3), (3, 20)] {
        c.send(ClientMsg::Resize { cols, rows }).await;
        c.screen = vt100::Parser::new(rows, cols, 0);
    }
    c.send(ClientMsg::Resize { cols: COLS, rows: ROWS }).await;
    c.screen = vt100::Parser::new(ROWS, COLS, 0);
    c.wait_for("back", |s| s.contents().contains("[49/68] hjkl move")).await;
    c.type_str("q").await;
    // Seconds of an open chart later (the tick asks every second): still none.
    assert!(!keepane::link::dir(&h.socket).join("key").exists(), "never paired, so no key pair made");
    h.cli(&["kill-server"]).await;
}

/// In `C-b w`, `x` kills and `D` (or Delete) kills and forgets: a session
/// asks first, `n` leaves it; one killed with `x` can be resumed, one with
/// `D` cannot; a window goes without a question. A session whose last
/// program exits forgets its save a moment later; `kill-server` keeps them.
#[tokio::test(flavor = "multi_thread")]
async fn choose_tree_kills_or_forgets_a_session() {
    let h = Harness::start("forget").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "here"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    for s in ["keepme", "gone"] {
        let (code, _, err) = h.cli(&["new", "-d", "-s", s]).await;
        assert_eq!(code, 0, "{err}");
    }
    h.cli(&["new-window", "-d", "-t", "keepme"]).await;
    h.cli(&["save-session", "-a"]).await;
    let saved = async || h.cli(&["list-saved"]).await.1;
    let names = |out: &str| out.lines().filter_map(|l| l.split(':').next()).map(str::to_string).collect::<Vec<_>>();
    assert_eq!(names(&saved().await).len(), 3, "{}", saved().await);
    h.cli(&["set", "-g", "choose-tree-style", "list"]).await;
    // The picker on one session (filtered to it), then a key.
    let pick = async |c: &mut Conn, name: &str| {
        c.prefix('w').await;
        c.wait_for("picker", |s| s.contents().contains("q quit")).await;
        c.type_str("f").await;
        c.type_str(name).await;
        c.enter().await;
        c.wait_for("filtered", |s| s.contents().contains(&format!("[filter: {name}]"))).await;
        // The session: the first line.
        c.type_str("g").await;
        c.wait_for("on the session", |s| s.contents().contains("[1/")).await;
    };
    // x on a session: asked; n leaves it.
    pick(&mut c, "keepme").await;
    c.type_str("x").await;
    c.wait_for("asked", |s| s.contents().contains("kill session keepme? (y/n)")).await;
    c.type_str("n").await;
    c.wait_for("not asked any more", |s| !s.contents().contains("(y/n)")).await;
    assert_eq!(h.cli(&["has-session", "-t", "keepme"]).await.0, 0, "n kept it");
    // y: gone, its save kept (resume brings it back).
    c.type_str("x").await;
    c.wait_for("asked again", |s| s.contents().contains("kill session keepme? (y/n)")).await;
    c.type_str("y").await;
    h.wait_for_cli("keepme killed", &["has-session", "-t", "keepme"], |code, _| code == 1).await;
    assert!(names(&saved().await).contains(&"keepme".to_string()), "{}", saved().await);
    c.type_str("q").await;
    // D on a session: asked, then gone with its save.
    pick(&mut c, "gone").await;
    c.type_str("D").await;
    c.wait_for("asked", |s| {
        s.contents().contains("kill and forget session gone (resume will not bring it back)? (y/n)")
    })
    .await;
    c.type_str("y").await;
    h.wait_for_cli("gone killed", &["has-session", "-t", "gone"], |code, _| code == 1).await;
    assert!(!names(&saved().await).contains(&"gone".to_string()), "{}", saved().await);
    c.type_str("q").await;
    // D (here the Delete key) on a window: no question, gone at once.
    h.cli(&["new-window", "-d", "-t", "here", "-n", "spare"]).await;
    c.prefix('w').await;
    c.wait_for("picker", |s| s.contents().contains("q quit")).await;
    c.type_str("f").await;
    c.type_str("spare").await;
    c.enter().await;
    c.wait_for("filtered", |s| s.contents().contains("[filter: spare]")).await;
    c.key(0x28, '\0', 0).await; // Down, from the session to its window
    c.key(0x2E, '\0', 0).await; // Delete
    h.wait_for_cli("window gone", &["list-windows", "-t", "here"], |_, out| !out.contains("spare")).await;
    assert!(!c.text().contains("(y/n)"), "{}", c.text());
    c.type_str("q").await;
    // A session whose last program exits forgets its save, a moment later.
    // (On Windows a test here that announces a shutdown reaches every
    // server in this process, and a shutdown keeps the saves: an attempt
    // with one in it does not count.)
    #[cfg(windows)]
    let shutdowns = keepane::shutdown::fired;
    #[cfg(not(windows))]
    let shutdowns = || 0usize;
    let mut forgotten = false;
    for attempt in 0..3 {
        let name = format!("ends{attempt}");
        h.cli(&["new", "-d", "-s", &name]).await;
        h.cli(&["save-session", "-t", &name]).await;
        let before = shutdowns();
        let sent = Instant::now();
        h.cli(&["send-keys", "-t", &name, "exit", "Enter"]).await;
        h.wait_for_cli("it ended", &["has-session", "-t", &name], |code, _| code == 1).await;
        // On a machine so busy that seeing it end took a good part of the
        // 10 s, the save may be forgotten by now, as it should: such an
        // attempt does not count (2026-11-23: the end seen late, the check
        // below failed once in a full run, never alone).
        if sent.elapsed() > Duration::from_secs(5) {
            continue;
        }
        // Not at once (a shutdown may be what ended it): still there 3 s later.
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(names(&saved().await).contains(&name), "not at once: a shutdown may be what ended it");
        // 10 s; a shutdown announced in the last minute holds it a minute.
        let wait = if shutdowns() > 0 { 80 } else { 25 };
        let deadline = Instant::now() + Duration::from_secs(wait);
        while names(&saved().await).contains(&name) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if !names(&saved().await).contains(&name) {
            forgotten = true;
            break;
        }
        assert_ne!(shutdowns(), before, "the save of a session that ended stayed: {}", saved().await);
    }
    assert!(forgotten, "a shutdown came, or the end was seen late, in every attempt");
    // kill-server keeps every save: here comes back at the next start;
    // keepme, killed by hand, is put aside (resume brings it back); gone is
    // nowhere.
    h.cli(&["kill-server"]).await;
    let files = |d: &std::path::Path| {
        std::fs::read_dir(d)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let (out, aside) = (files(&h.sessions_dir), files(&h.sessions_dir.join("killed")));
    // keepme's save is aside; an earlier save of it (`.json.prev`, kept when
    // an autosave of one window came before the save of two) stays here, as
    // `resume --prev` reads it.
    let saves = |fs: &[String], name: &str| fs.iter().any(|f| f.starts_with(name) && f.ends_with(".json"));
    assert!(saves(&out, "here") && !saves(&out, "keepme"), "{out:?}");
    assert!(aside.iter().any(|f| f.starts_with("keepme")), "{aside:?}");
    assert!(!out.iter().chain(&aside).any(|f| f.starts_with("gone")), "{out:?} {aside:?}");
}
#[tokio::test(flavor = "multi_thread")]
async fn choose_tree_degenerate_sizes_and_wide_names() {
    let h = Harness::start("choose-edge").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "会话", "-n", "编辑器"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "gone"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["set", "-g", "choose-tree-style", "tree"]).await;

    c.prefix('w').await;
    // The tree: the keepane root, 2 sessions, their
    // windows and panes = 7 items; the cursor starts on 会话's pane.
    c.wait_for("picker", |s| s.contents().contains("[4/7]")).await;
    // Double-width names survive the layout, each block under its tree lines.
    assert_eq!(c.row(0).trim_end(), " keepane", "{:?}", c.row(0));
    assert!(c.row(1).starts_with("├─  1  会话 · 1 window · attached "), "{:?}", c.row(1));
    assert!(c.row(2).starts_with("│  └─  2  0:编辑器* · 1 pane "), "{:?}", c.row(2));
    assert!(c.row(3).starts_with("│     └─  3  0:") && c.row(3).contains("* · normal"), "{:?}", c.row(3));
    assert!(c.row(4).starts_with("└─  4  gone · 1 window "), "{:?}", c.row(4));

    // A terminal with room for a single body row still renders hint and all.
    c.send(ClientMsg::Resize { cols: 20, rows: 3 }).await;
    c.screen = vt100::Parser::new(3, 20, 0);
    c.wait_for("tiny", |s| s.rows(0, 20).nth(1).unwrap().starts_with("[4/7]")).await;
    assert!(c.row(0).starts_with("│     └─  3  0:"), "the selection stays visible: {:?}", c.row(0));
    // One column wide is degenerate but must not panic or wedge the server.
    c.send(ClientMsg::Resize { cols: 1, rows: 1 }).await;
    c.screen = vt100::Parser::new(1, 1, 0);
    c.send(ClientMsg::Resize { cols: 80, rows: 24 }).await;
    c.screen = vt100::Parser::new(ROWS, COLS, 0);
    c.wait_for("back", |s| s.contents().contains("[4/7]")).await;

    // The item under the cursor vanishing clamps the selection instead of
    // pointing past the end.
    c.key(0x23, '\0', 0).await; // End: the last item, the pane of "gone"
    c.wait_for("last", |s| s.contents().contains("[7/7]")).await;
    let (code, _, err) = h.cli(&["kill-session", "-t", "gone"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("clamped", |s| s.contents().contains("[4/4]")).await;
    c.enter().await;
    c.wait_for("still alive", |s| {
        !s.contents().contains("q quit") && s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("0:编辑器*")
    })
    .await;
    let (_, out, _) = h.cli(&["ls"]).await;
    assert!(out.starts_with("会话: 1 windows") && !out.contains("gone"), "{out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn copy_mode_vi_motions_and_modes() {
    let h = Harness::start("motions").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "v"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.type_str("echo alpha beta gamma delta").await;
    c.enter().await;
    c.wait_for("output", |s| s.contents().contains("alpha beta gamma delta")).await;

    // Search puts the cursor on a known word; w and e then walk from there.
    c.prefix('[').await;
    c.type_str("?alpha beta").await;
    c.enter().await;
    c.type_str("v").await; // start a selection at the match
    c.type_str("e").await; // to the end of "alpha"
    c.enter().await; // copy
    c.wait_for("copied", |s| s.contents().contains("copied")).await;
    let (_, out, _) = h.cli(&["show-buffer"]).await;
    assert_eq!(out.trim_end(), "alpha", "e stops at the end of the word: {out:?}");

    c.prefix('[').await;
    c.type_str("?alpha beta").await;
    c.enter().await;
    c.type_str("ww").await; // over "alpha" and "beta" to "gamma"
    c.type_str("v").await;
    c.type_str("e").await;
    c.enter().await;
    // The copy and the show-buffer travel different pipes: wait for the
    // buffer to change rather than assuming the Enter landed first.
    let deadline = Instant::now() + Duration::from_secs(20);
    let out = loop {
        let (_, out, _) = h.cli(&["show-buffer"]).await;
        if out.trim_end() != "alpha" {
            break out;
        }
        assert!(Instant::now() < deadline, "the second copy never replaced the buffer: {out:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(out.trim_end(), "gamma", "w moves a word at a time: {out:?}");
    c.prefix('[').await;
    c.type_str("?gamma").await;
    c.enter().await;
    c.type_str("b").await; // back one word, to "beta"
    c.type_str("v").await;
    c.type_str("e").await;
    c.enter().await;
    h.wait_buffer("b goes back a word", |out| out.trim_end() == "beta").await;

    // A count repeats a motion: 3j moves three lines.
    c.prefix('[').await;
    c.type_str("gv").await; // top of the scrollback, start selecting
    c.type_str("3j").await;
    c.enter().await;
    let three = h.wait_buffer("3j selected three lines", |out| out.lines().count() >= 3).await;

    // C-v makes the selection a rectangle: same columns on every line.
    c.prefix('[').await;
    c.key(b'V' as u16, '\x16', LEFT_CTRL_PRESSED).await; // C-v
    c.type_str("jjll").await;
    c.enter().await;
    let out = h.wait_buffer("the rectangle copied", |out| out != three).await;
    assert!(out.lines().all(|l| l.chars().count() <= 3), "a rectangle is narrow: {out:?}");
    h.cli(&["kill-server"]).await;
}

/// Under the clock's date, other places' time (`clock-mode-zones`); under
/// the lines, the month with today marked, when it fits; a zone not known
/// is refused and the one set kept.
#[tokio::test(flavor = "multi_thread")]
async fn the_clock_shows_other_places_and_the_month() {
    let h = Harness::start("clockzones").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "z"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["set", "-g", "clock-mode-animation", "off"]).await;
    let (code, _, err) = h.cli(&["set", "-g", "clock-mode-zones", "Asia/Tokyo, los angeles"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["set", "-g", "clock-mode-zones", "Atlantis/Nowhere"]).await;
    assert!(code != 0 && err.contains("no time zone 'Atlantis/Nowhere'"), "{err}");
    assert_eq!(h.cli(&["show", "-gv", "clock-mode-zones"]).await.1.trim(), "Asia/Tokyo,America/Los_Angeles");
    c.prefix('t').await;
    let month = chrono::Local::now().format("%B %Y").to_string();
    c.wait_for("the zones and the month", |s| {
        let t = s.contents();
        t.contains("Tokyo ")
            && t.contains(" · Los Angeles ")
            && t.contains(&month)
            && t.contains("Mo Tu We Th Fr Sa Su")
    })
    .await;
    // Today reversed: one day's two cells (in the pane: not the status
    // line's current window, its last row).
    let today = format!("{:>2}", chrono::Local::now().format("%-d"));
    let screen = c.screen.screen();
    let (rows, cols) = screen.size();
    let marked: Vec<String> = (0..rows - 1)
        .flat_map(|r| (0..cols).map(move |col| (r, col)))
        .filter(|&(r, col)| screen.cell(r, col).is_some_and(|cell| cell.inverse()))
        .map(|(r, col)| screen.cell(r, col).unwrap().contents().to_string())
        .collect();
    assert_eq!(marked.concat(), today, "{marked:?}");
    c.type_str("q").await;
    h.cli(&["kill-server"]).await;
}

/// Under the clock's date, what waits for you: a window with output or a
/// message nobody has looked at (`z:1 activity`, `z:1 message`). `p` puts
/// the phone page's QR code over the clock (white on black), or says the
/// page is off; another key or `p` again takes it off; the last line names
/// `p` only while the page is served.
#[tokio::test(flavor = "multi_thread")]
async fn the_clock_says_what_waits_for_you_and_shows_the_phone_pages_code() {
    let h = Harness::start("clockneeds").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "z"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["set", "-g", "clock-mode-animation", "off"]).await;
    h.cli(&["set", "-g", "monitor-activity", "on"]).await;
    let (code, _, err) = h.cli(&["new-window", "-d", "-t", "z"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_for_cli("z:1 at its prompt", &["capture-pane", "-p", "-t", "z:1"], |_, out| out.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "z:1", "echo kpBusy", "Enter"]).await;
    h.wait_for_cli("activity in z:1", &["display", "-p", "-t", "z:1", "#{window_flags}"], |_, out| out.contains('#'))
        .await;
    let (code, _, err) = h.cli(&["send-message", "-t", "z:1.0", "echo kpMail"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_for_cli("a message in z:1", &["display", "-p", "-t", "z:1", "#{window_flags}"], |_, out| out.contains('@'))
        .await;
    c.prefix('t').await;
    c.wait_for("what waits, under the date", |s| {
        let t = s.contents();
        t.contains("needs you: z:1 message · z:1 activity") && t.contains("keepane: 1 session")
    })
    .await;
    assert!(!c.screen.screen().contents().contains("p: phone page"), "no page served, no key named");
    // No page served: `p` says so; another key takes it off, the clock stays.
    c.type_str("p").await;
    c.wait_for("the page is off", |s| s.contents().contains("the phone page is off: keepane web starts it")).await;
    c.type_str("x").await;
    c.wait_for("taken off", |s| {
        let t = s.contents();
        !t.contains("the phone page is off") && t.contains("needs you: ")
    })
    .await;
    // Served: the key is named, `p` shows the code.
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("p named", |s| s.contents().contains(" · p: phone page")).await;
    c.type_str("p").await;
    c.wait_for("the code", |s| s.contents().contains("phone page · a key hides it")).await;
    let screen = c.screen.screen();
    let (rows, cols) = screen.size();
    let blocks: Vec<(u16, u16)> = (0..rows)
        .flat_map(|r| (0..cols).map(move |col| (r, col)))
        .filter(|&(r, col)| screen.cell(r, col).is_some_and(|x| matches!(x.contents(), "▀" | "▄" | "█")))
        .collect();
    assert!(blocks.len() > 100, "a QR code's blocks: {}", blocks.len());
    // Nothing of the clock beside the code: the pane (all but the status
    // line) is blank outside the code's box (its columns, its rows and the
    // line under it).
    let (left, right) = blocks.iter().fold((cols, 0), |(l, r), &(_, c)| (l.min(c), r.max(c)));
    let (top, bottom) = blocks.iter().fold((rows, 0), |(t, b), &(r, _)| (t.min(r), b.max(r)));
    let stray: Vec<(u16, u16, String)> = (0..rows - 1)
        .flat_map(|r| (0..cols).map(move |c| (r, c)))
        .filter(|&(r, c)| !((left..=right).contains(&c) && (top..=bottom + 1).contains(&r)))
        .filter_map(|(r, c)| {
            let t = screen.cell(r, c)?.contents().to_string();
            (!t.trim().is_empty()).then_some((r, c, t))
        })
        .collect();
    assert!(stray.is_empty(), "the clock beside the code: {:?}", &stray[..stray.len().min(8)]);
    let (r, col) = blocks[0];
    let cell = screen.cell(r, col).unwrap();
    assert_eq!(
        (cell.fgcolor(), cell.bgcolor()),
        (vt100::Color::Rgb(255, 255, 255), vt100::Color::Rgb(0, 0, 0)),
        "white on black whatever the theme"
    );
    // The prefix takes it off too (`prefix d` must not leave it on screen);
    // `prefix t` under a clock changes nothing else.
    c.prefix('t').await;
    c.wait_for("the prefix takes it off", |s| {
        let t = s.contents();
        !t.contains("a key hides it") && t.contains("needs you: ")
    })
    .await;
    c.type_str("p").await;
    c.wait_for("the code again", |s| s.contents().contains("phone page · a key hides it")).await;
    c.type_str("p").await;
    c.wait_for("p again takes it off", |s| !s.contents().contains("a key hides it")).await;
    // The page stopped: the key is no longer named.
    let (code, _, err) = h.cli(&["web-stop"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("p no longer named", |s| {
        let t = s.contents();
        !t.contains("p: phone page") && t.contains("keepane: 1 session")
    })
    .await;
    c.type_str("q").await;
    h.cli(&["kill-server"]).await;
}

/// Under the clock something moves with the machine: `random` (the
/// default) one kind or another each time the clock is put on; `cycle`
/// takes them in turn, pulse, matrix and bars first; frames come while it
/// is up and stop when it goes; each kind set by its name draws its own;
/// `off`, or `animation off`, leaves the clock as it was.
#[tokio::test(flavor = "multi_thread")]
async fn under_the_clock_something_moves_with_the_machine() {
    let h = Harness::start("clockanim").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "a"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let (_, out, _) = h.cli(&["show-options", "-gv", "clock-mode-animation"]).await;
    assert_eq!(out.trim(), "random");
    // In turn from the pane's first clock: pulse, matrix, bars.
    h.cli(&["set", "-g", "clock-mode-animation", "cycle"]).await;
    let braille = |s: &vt100::Screen| s.contents().chars().any(|c| ('\u{2801}'..='\u{28ff}').contains(&c));
    let katakana = |s: &vt100::Screen| s.contents().chars().any(|c| ('\u{ff66}'..='\u{ff9d}').contains(&c));
    let bars = |s: &vt100::Screen| s.contents().contains("OUT ") && s.contents().contains("MEM ");
    for (kind, seen) in [("pulse", &braille as &dyn Fn(&vt100::Screen) -> bool), ("matrix", &katakana), ("bars", &bars)]
    {
        c.prefix('t').await;
        c.wait_for(kind, |s| s.contents().contains("███") && seen(s)).await;
        if kind == "pulse" {
            c.wait_for("the heart and the CPU", |s| s.contents().contains("♥") && s.contents().contains("CPU ")).await;
            // The lines over it still change while it moves (worked out
            // once a second, not once).
            let up = |s: &vt100::Screen| {
                let t = s.contents();
                t.split(" · up ").nth(1).map(|r| r.split(' ').next().unwrap_or("").to_string())
            };
            let first = up(c.screen.screen()).expect("the pane line");
            c.wait_for("the pane line, a second on", |s| up(s).is_some_and(|u| u != first)).await;
        }
        // At 5 or more a second, 4 in 0.8 s; 3 is enough to tell it from
        // still (at most 2, below) on a machine busy with other suites.
        let moving = c.frames_for(800).await;
        assert!(moving >= 3, "{kind}: {moving} frames in 0.8 s");
        c.type_str("q").await;
        c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
        // Nothing moves on in the pane, and no animation's frames come (at
        // 5 or more a second they would be 4 in 0.8 s; the status line and
        // a new minute may each make one).
        let pane = |s: &vt100::Screen| s.rows(0, COLS).take(usize::from(ROWS) - 1).collect::<Vec<_>>();
        let before = pane(c.screen.screen());
        let still = c.frames_for(800).await;
        assert_eq!(pane(c.screen.screen()), before, "{kind}: the pane changed after the clock went");
        assert!(still <= 2, "{kind}: {still} frames after the clock went");
    }
    // What the window's other panes print moves `OUT` too: a short burst
    // in a small pane under the clock's. Short, and it ends by itself: the
    // tests running beside this one keep their timing.
    h.cli(&["set", "-g", "clock-mode-animation", "bars"]).await;
    let (code, _, err) = h.cli(&["split-window", "-d", "-v", "-t", "a"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["resize-pane", "-t", "a:0.1", "-y", "3"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("a:0.1", "the small pane's prompt", |t| t.contains("keepane>")).await;
    c.prefix('t').await;
    c.wait_for("bars", |s| s.contents().contains("OUT 0")).await;
    let burst = if cfg!(windows) { "for /L %i in (1,1,2000) do @echo %i" } else { "seq 1 20000" };
    h.cli(&["send-keys", "-t", "a:0.1", burst, "Enter"]).await;
    c.wait_for("OUT with the other pane's output", |s| {
        s.contents().split("OUT ").nth(1).is_some_and(|r| r.starts_with(|ch: char| ch.is_ascii_digit() && ch != '0'))
    })
    .await;
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    h.wait_capture("a:0.1", "the burst over", |t| t.trim_end().ends_with("keepane>")).await;
    h.cli(&["kill-pane", "-t", "a:0.1"]).await;
    // A message delivered (to a pane of another session) counts on the
    // keepane line, and by the heart while the clock is on screen (the
    // messages' bar is there only where the bars leave room for it: not in
    // 82 columns beside many cores); the system's wave is there where the
    // system gives it.
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "m"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    let p = pane_id(&h, "m:0.0").await;
    let t = format!("%{p}");
    h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (code, _, err) = h.cli(&["send-message", "-t", &t, "echo kpClockMsg"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("m:0.0", "the first message delivered", |s| s.contains("kpClockMsg")).await;
    // The heart counts those that come while it is on screen.
    h.cli(&["set", "-g", "clock-mode-animation", "pulse"]).await;
    c.prefix('t').await;
    c.wait_for("the keepane line", |s| s.contents().contains("keepane: 2 sessions · 2 panes · 1 message delivered"))
        .await;
    assert!(!c.text().contains('✉'), "{}", c.text());
    let (code, _, err) = h.cli(&["send-message", "-t", &t, "echo kpClockMsg2"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("the count by the heart", |s| {
        s.contents().contains("✉ 1") && s.contents().contains("2 messages delivered")
    })
    .await;
    if cfg!(not(target_os = "macos")) {
        c.wait_for("the system's wave", |s| s.contents().contains("SYS ") && s.contents().contains(" proc")).await;
    }
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    // A kind set: that one, every time.
    h.cli(&["set", "-g", "clock-mode-animation", "matrix"]).await;
    c.prefix('t').await;
    c.wait_for("matrix again", |s| s.contents().contains("███") && katakana(s)).await;
    // `/` and `?` turn it to the next kind and back, its name shown for a
    // second; the keys are not typed into the pane, the option stays, and
    // the next clock is the option's again.
    c.type_str("/").await;
    c.wait_for("bars, by /", |s| bars(s) && s.contents().contains(" bars ")).await;
    c.wait_for("the name gone", |s| bars(s) && !s.contents().contains(" bars ")).await;
    c.type_str("??").await;
    c.wait_for("pulse, by ? twice", |s| braille(s) && s.contents().contains(" pulse ")).await;
    let (_, out, _) = h.cli(&["show-options", "-gv", "clock-mode-animation"]).await;
    assert_eq!(out.trim(), "matrix");
    let (_, under, _) = h.cli(&["capture-pane", "-p", "-t", "a:0.0"]).await;
    assert_eq!(under.lines().rev().find(|l| !l.trim().is_empty()).map(str::trim), Some("keepane>"), "{under}");
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    c.prefix('t').await;
    c.wait_for("matrix, as set", |s| s.contents().contains("███") && katakana(s) && !braille(s)).await;
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    // Each of the others by its name: its own marks in the pane's last
    // rows (under the clock's lines), and it moves.
    let last_rows =
        |s: &vt100::Screen| s.rows(0, COLS).skip(usize::from(ROWS) - 4).take(3).collect::<Vec<_>>().join("\n");
    // Nothing of an animation there: blank, or a six-week month's last
    // dates (the calendar reaches these rows then).
    let calendar_only = |s: &vt100::Screen| last_rows(s).chars().all(|ch| ch.is_ascii_digit() || ch.is_whitespace());
    for (kind, marks) in [
        ("fire", &["#", "%"][..]),
        ("starfield", &["*", "+"]),
        ("sharks", &["<", ">", "^", "v", "@", "#", "*", ";"]),
        ("bonsai", &["[", "_"]),
        ("sea", &["~", "-", "^"]),
        ("cat", &["(\")"]),
        ("dino", &["─", "▌", "▘"]),
        ("penguins", &["(o>", "<o)", "=(o>", "<o)="]),
        ("synthwave", &["━", "│", "╱", "╲"]),
        ("fireworks", &["█"]),
    ] {
        h.cli(&["set", "-g", "clock-mode-animation", kind]).await;
        c.prefix('t').await;
        c.wait_for(kind, |s| {
            let (all, low) = (s.contents(), last_rows(s));
            all.contains("███") && marks.iter().any(|m| low.contains(m))
        })
        .await;
        let moving = c.frames_for(1000).await;
        assert!(moving >= 3, "{kind}: {moving} frames in 1 s");
        c.type_str("q").await;
        c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    }
    // A look, set while the clock is up: the bars (memory's at least has
    // some height) drawn in 0s and 1s from the next frame, their figures
    // as they were; their own characters again after.
    h.cli(&["set", "-g", "clock-mode-animation", "bars"]).await;
    c.prefix('t').await;
    let eighths = |s: &str| s.chars().any(|ch| ('\u{2581}'..='\u{2588}').contains(&ch));
    c.wait_for("bars in blocks", |s| s.contents().contains("███") && eighths(&last_rows(s))).await;
    h.cli(&["set", "-g", "clock-mode-look", "binary"]).await;
    c.wait_for("bars in binary", |s| {
        let low = last_rows(s);
        low.contains("MEM ") && low.contains("OUT ") && !eighths(&low)
    })
    .await;
    h.cli(&["set", "-g", "clock-mode-look", "plain"]).await;
    c.wait_for("bars in blocks again", |s| eighths(&last_rows(s))).await;
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await; // At random: something moves each time (which kind: the server's unit
    // test `each_clock_takes_its_kind`).
    h.cli(&["set", "-g", "clock-mode-animation", "random"]).await;
    for turn in 0..3 {
        c.prefix('t').await;
        c.wait_for("the clock", |s| s.contents().contains("███")).await;
        let moving = c.frames_for(1000).await;
        assert!(moving >= 3, "random, turn {turn}: {moving} frames in 1 s");
        c.type_str("q").await;
        c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    }
    // off, and animation off: the clock alone, still.
    for (option, value) in [("clock-mode-animation", "off"), ("animation", "off")] {
        if option == "animation" {
            h.cli(&["set", "-g", "clock-mode-animation", "pulse"]).await;
        }
        h.cli(&["set", "-g", option, value]).await;
        c.prefix('t').await;
        c.wait_for("the clock", |s| s.contents().contains("███") && s.contents().contains(" · UTC ")).await;
        // Nothing drawn under the clock's lines, and no animation's frames
        // (4 or more in 0.8 s; the lines' second and the status line may
        // each make one).
        let still = c.frames_for(800).await;
        let s = c.screen.screen();
        assert!(!braille(s) && !katakana(s) && !s.contents().contains("OUT "), "{option} {value}: {}", c.text());
        assert!(calendar_only(s), "{option} {value}: {}", c.text());
        assert!(still <= 2, "{option} {value}: {still} frames");
        // `/` asks for one: it moves under `clock-mode-animation off`, not
        // under `animation off`.
        c.type_str("/").await;
        if option == "clock-mode-animation" {
            c.wait_for("pulse, by /", |s| braille(s) && s.contents().contains(" pulse ")).await;
            let moving = c.frames_for(800).await;
            assert!(moving >= 3, "off, then /: {moving} frames");
        } else {
            // Nothing drawn under the clock's lines, and no name. (Not a
            // count of frames: the lines' second and the key may each
            // make one.)
            c.frames_for(800).await;
            let s = c.screen.screen();
            assert!(
                calendar_only(s) && !braille(s) && !s.contents().contains(" pulse "),
                "animation off, then /: {}",
                c.text()
            );
        }
        c.type_str("q").await;
        c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    }
    let (code, _, err) = h.cli(&["set", "-g", "clock-mode-animation", "unicorns"]).await;
    assert!(code != 0 && err.contains("one of bars, bonsai, cat, cycle, dino, fire, fireworks, matrix, off, penguins, pulse, random, sea, sharks, starfield, synthwave"), "{err}");
    // One gone since 0.45 (read as random until 0.76): refused as any other.
    let (code, _, err) = h.cli(&["set", "-g", "clock-mode-animation", "donut"]).await;
    assert!(code != 0 && err.contains("bad clock-mode-animation 'donut'"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn clock_conditionals_and_client_commands() {
    let h = Harness::start("clock").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "c1"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;

    // prefix t draws a clock, with what is worth a glance under it: the
    // date and UTC, the pane (its program, how long it ran and has been
    // quiet), the machine; q puts it away.
    let weekday = chrono::Local::now().format("%A").to_string();
    c.prefix('t').await;
    c.wait_for("clock", |s| s.contents().contains("███")).await;
    c.wait_for("the lines under it", |s| {
        let t = s.contents();
        t.contains(" · UTC ") && t.contains(" · up ") && t.contains(" · quiet ")
    })
    .await;
    assert!(c.text().contains(&weekday) || !chrono::Local::now().format("%A").to_string().eq(&weekday), "{}", c.text());
    // Only q puts it away: another key is swallowed (not typed into the
    // pane under it); the prefix still works (a window more, and back).
    c.type_str("x").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(c.text().contains("███"), "x left the clock: {}", c.text());
    c.prefix('c').await;
    h.wait_for_cli("a new window", &["list-windows", "-t", "c1"], |_, out| out.lines().count() == 2).await;
    c.wait_for("the new window, no clock", |s| !s.contents().contains("███")).await;
    c.prefix('p').await;
    c.wait_for("the clock still there", |s| s.contents().contains("███")).await;
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    // A `bind -r` key in its repeat time goes on past a clock: o, o, o from
    // the clock's pane over two ends on the other one.
    h.cli(&["bind", "-r", "o", "select-pane", "-t", ":.+"]).await;
    let (code, _, err) = h.cli(&["split-window", "-d", "-h", "-t", "c1:0"]).await;
    assert_eq!(code, 0, "{err}");
    c.prefix('t').await;
    c.wait_for("the clock again", |s| s.contents().contains("███")).await;
    c.prefix('o').await;
    c.type_str("o").await;
    c.type_str("o").await;
    h.wait_for_cli("on the other pane", &["display-message", "-p", "-t", "c1:0", "#{pane_index}"], |_, out| {
        out.trim() == "1"
    })
    .await;
    h.cli(&["select-pane", "-t", "c1:0.0"]).await;
    c.wait_for("back on the clock", |s| s.contents().contains("███")).await;
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    h.cli(&["kill-pane", "-t", "c1:0.1"]).await;
    h.cli(&["unbind", "o"]).await;
    let (_, typed, _) = h.cli(&["capture-pane", "-p", "-t", "c1:0"]).await;
    assert!(
        !typed.lines().any(|l| l.contains("keepane>") && l.trim_end().ends_with('x')),
        "x reached the pane: {typed}"
    );
    h.cli(&["kill-window", "-t", "c1:1"]).await;
    // A folder too long for the pane: its start gives way (`…`), so how
    // long the pane has run and been quiet still shows.
    let deep = std::env::temp_dir().join(format!(
        "keepane-{}-{}",
        "a-folder-with-a-very-long-name".repeat(3),
        std::process::id()
    ));
    std::fs::create_dir_all(&deep).unwrap();
    h.cli(&["new-window", "-t", "c1:", "-c", &deep.to_string_lossy()]).await;
    h.wait_capture("c1:1", "a shell in the long folder", |t| t.contains("keepane>")).await;
    c.prefix('t').await;
    c.wait_for("the pane line shortened", |s| {
        s.contents().lines().any(|l| l.contains(" in …") && l.contains(" · quiet "))
    })
    .await;
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    h.cli(&["kill-window", "-t", "c1:1"]).await;
    let _ = std::fs::remove_dir_all(&deep);
    // clock-mode-info off: the time alone, as tmux draws it; style 12: AM / PM.
    h.cli(&["set", "-g", "clock-mode-info", "off"]).await;
    h.cli(&["set", "-g", "clock-mode-style", "12"]).await;
    c.prefix('t').await;
    c.wait_for("the bare clock", |s| {
        s.contents().contains("███") && (s.contents().contains("AM") || s.contents().contains("PM"))
    })
    .await;
    assert!(!c.text().contains(" · UTC "), "{}", c.text());
    c.type_str("q").await;
    c.wait_for("clock gone", |s| !s.contents().contains("███")).await;
    let (code, _, err) = h.cli(&["set", "-g", "clock-mode-style", "13"]).await;
    assert!(code != 0 && err.contains("12 or 24"), "{err}");
    // clock-mode-colour: the digits in it.
    h.cli(&["set", "-g", "clock-mode-colour", "red"]).await;
    c.prefix('t').await;
    c.wait_for("a red clock", |s| {
        (0..ROWS).any(|y| {
            (0..COLS).any(|x| {
                s.cell(y, x).is_some_and(|cell| cell.contents() == "█" && cell.fgcolor() == vt100::Color::Idx(1))
            })
        })
    })
    .await;
    c.type_str("q").await;

    // if-shell -F takes the branch the format says.
    h.cli(&["if-shell", "-F", "#{?session_name,yes,}", "set -g @cond true", "set -g @cond false"]).await;
    let (_, out, _) = h.cli(&["show-options", "-gv", "@cond"]).await;
    assert_eq!(out.trim(), "true");
    h.cli(&["if-shell", "-F", "", "set -g @cond then", "set -g @cond else"]).await;
    let (_, out, _) = h.cli(&["show-options", "-gv", "@cond"]).await;
    assert_eq!(out.trim(), "else");
    // Without -F the shell's exit status decides.
    let exit = |code: u32| if cfg!(windows) { format!("cmd /c exit {code}") } else { format!("exit {code}") };
    h.cli(&["if-shell", &exit(0), "set -g @sh ok", "set -g @sh bad"]).await;
    let (_, out, _) = h.cli(&["show-options", "-gv", "@sh"]).await;
    assert_eq!(out.trim(), "ok");
    h.cli(&["if-shell", &exit(1), "set -g @sh ok", "set -g @sh bad"]).await;
    let (_, out, _) = h.cli(&["show-options", "-gv", "@sh"]).await;
    assert_eq!(out.trim(), "bad");

    // The attached client shows up, and messages are remembered.
    let (_, out, _) = h.cli(&["list-clients"]).await;
    assert!(out.contains("c1") && out.contains("[80x24]"), "{out}");
    let (_, out, _) = h.cli(&["show-messages"]).await;
    assert!(out.contains("copied") || out.lines().count() >= 1, "{out}");

    // switch-client acts on the client that runs it, so this goes through the
    // session's own keyboard: prefix ) to the next session, then -l back.
    h.cli(&["new", "-d", "-s", "c2"]).await;
    c.prefix(')').await;
    c.wait_for("on c2", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().starts_with("[c2]")).await;
    c.prefix(':').await;
    c.type_str("switch-client -l").await;
    c.enter().await;
    c.wait_for("back on c1", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().starts_with("[c1]")).await;

    // detach-client -a sends everyone home.
    let (code, _, err) = h.cli(&["detach-client", "-a"]).await;
    assert_eq!(code, 0, "{err}");
    let reason = c.wait_detached().await;
    assert_eq!(reason, "detached");
    let (_, out, _) = h.cli(&["list-clients"]).await;
    assert_eq!(out.trim(), "no clients attached");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_small_tmux_commands() {
    let h = Harness::start("small").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "a"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["split-window", "-h", "-t", "a"]).await;
    h.cli(&["split-window", "-v", "-t", "a"]).await;

    // rotate-window moves the panes around the layout, keeping its shape:
    // the geometry stays, the pane ids in those places move.
    async fn ids(h: &Harness) -> Vec<String> {
        let (_, out, _) = h.cli(&["list-panes", "-t", "a"]).await;
        out.lines().map(|l| l.split_whitespace().nth(2).unwrap().to_string()).collect()
    }
    async fn geometry(h: &Harness) -> Vec<String> {
        let (_, out, _) = h.cli(&["list-panes", "-t", "a"]).await;
        out.lines().map(|l| l.split_whitespace().nth(1).unwrap().to_string()).collect()
    }
    let before = ids(&h).await;
    let shape = geometry(&h).await;
    let (code, _, err) = h.cli(&["rotate-window", "-t", "a"]).await;
    assert_eq!(code, 0, "{err}");
    let after = ids(&h).await;
    assert_eq!(after.len(), before.len());
    assert_ne!(after, before, "the panes moved: {before:?} -> {after:?}");
    assert_eq!(geometry(&h).await, shape, "the layout itself did not change");
    h.cli(&["rotate-window", "-D", "-t", "a"]).await;
    assert_eq!(ids(&h).await, before, "-D undoes -U");

    // next-layout and previous-layout are the names for select-layout -n/-p.
    let (code, _, err) = h.cli(&["next-layout", "-t", "a"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["previous-layout", "-t", "a"]).await;
    assert_eq!(code, 0, "{err}");

    // Listing commands and clients.
    let (_, out, _) = h.cli(&["list-commands"]).await;
    assert!(out.lines().count() > 50, "every command name: {}", out.lines().count());
    assert!(out.contains("rotate-window") && out.contains("attach-session"), "{out}");
    let (_, out, _) = h.cli(&["list-clients"]).await;
    assert_eq!(out.trim(), "no clients attached", "{out}");

    // The environment new panes get.
    h.cli(&["set-environment", "KEEPANE_TEST_VAR", "hello"]).await;
    let (_, out, _) = h.cli(&["show-environment"]).await;
    assert!(out.contains("KEEPANE_TEST_VAR=hello"), "{out}");
    let (code, _, err) = h.cli(&["new-window", "-d", "-t", "a"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["send-keys", "-t", "a:1", &format!("echo {}", var("KEEPANE_TEST_VAR")), "Enter"]).await;
    let pane = h.wait_capture("a:1", "the variable", |t| t.contains("hello")).await;
    assert!(pane.contains("hello"), "{pane}");
    h.cli(&["set-environment", "-r", "KEEPANE_TEST_VAR"]).await;
    let (_, out, _) = h.cli(&["show-environment"]).await;
    assert!(!out.contains("KEEPANE_TEST_VAR"), "{out}");

    // respawn-pane restarts a live pane only with -k.
    let (code, _, err) = h.cli(&["respawn-pane", "-t", "a:1"]).await;
    assert_eq!(code, 1, "a live pane needs -k");
    assert!(err.contains("still running"), "{err}");
    h.cli(&["send-keys", "-t", "a:1", "echo before-respawn", "Enter"]).await;
    h.wait_capture("a:1", "the marker", |t| t.contains("before-respawn")).await;
    // It is the same pane afterwards: its name and what waits in its inbox stay.
    h.cli(&["rename-pane", "-t", "a:1", "stays"]).await;
    let (code, _, err) = h.cli(&["send-message", "-t", "%stays", "for later"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["respawn-pane", "-k", "-t", "a:1"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, name, _) = h.cli(&["display-message", "-p", "-t", "a:1", "#{pane_name} #{pane_inbox}"]).await;
    assert_eq!(name.trim(), "stays 1", "name and inbox kept");
    let pane =
        h.wait_capture("a:1", "a fresh shell", |t| !t.contains("before-respawn") && t.contains("keepane>")).await;
    assert!(!pane.contains("before-respawn"), "the pane started over: {pane}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn paste_buffers() {
    let h = Harness::start("buffers").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "b"]).await;
    assert_eq!(code, 0, "{err}");

    let (_, out, _) = h.cli(&["list-buffers"]).await;
    assert_eq!(out.trim(), "no buffers");
    h.cli(&["set-buffer", "hello from keepane"]).await;
    h.cli(&["set-buffer", "-b", "named", "second buffer"]).await;
    let (_, out, _) = h.cli(&["list-buffers"]).await;
    assert!(out.contains("named: 13 bytes: second buffer"), "{out}");
    assert!(out.contains("buffer0: 18 bytes: hello from keepane"), "{out}");
    let (_, out, _) = h.cli(&["show-buffer", "-b", "named"]).await;
    assert_eq!(out.trim(), "second buffer");
    // No -b: the newest buffer.
    let (_, out, _) = h.cli(&["show-buffer"]).await;
    assert_eq!(out.trim(), "second buffer");

    // -a appends to a named buffer.
    h.cli(&["set-buffer", "-a", "-b", "named", " and more"]).await;
    let (_, out, _) = h.cli(&["show-buffer", "-b", "named"]).await;
    assert_eq!(out.trim(), "second buffer and more");

    // Buffers go to and come from files.
    let file = std::env::temp_dir().join(format!("keepane-buffer-{}.txt", std::process::id()));
    let (code, _, err) = h.cli(&["save-buffer", "-b", "named", &file.to_string_lossy()]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "second buffer and more");
    std::fs::write(&file, "from a file").unwrap();
    let (code, _, err) = h.cli(&["load-buffer", "-b", "loaded", &file.to_string_lossy()]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["show-buffer", "-b", "loaded"]).await;
    assert_eq!(out.trim(), "from a file");

    // Pasting a named buffer reaches the pane.
    let (code, _, err) = h.cli(&["paste-buffer", "-b", "loaded", "-t", "b"]).await;
    assert_eq!(code, 0, "{err}");
    let pane = h.wait_capture("b", "the pasted text", |t| t.contains("from a file")).await;
    assert!(pane.contains("from a file"), "{pane}");

    // delete-buffer drops the newest, then the named one.
    h.cli(&["delete-buffer"]).await;
    h.cli(&["delete-buffer", "-b", "named"]).await;
    let (_, out, _) = h.cli(&["list-buffers"]).await;
    assert!(!out.contains("named:"), "{out}");
    let (code, _, err) = h.cli(&["paste-buffer", "-b", "nosuch", "-t", "b"]).await;
    assert_eq!(code, 1);
    assert_eq!(err, "no buffer nosuch");
    let _ = std::fs::remove_file(&file);
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn join_pane_marks_and_exact_sizes() {
    let h = Harness::start("join").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "j"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["new-window", "-d", "-t", "j"]).await;
    async fn panes(h: &Harness, w: &str) -> usize {
        let (_, out, _) = h.cli(&["list-panes", "-t", w]).await;
        out.lines().count()
    }
    assert_eq!(panes(&h, "j:0").await, 1);
    assert_eq!(panes(&h, "j:1").await, 1);

    // Move the pane of window 1 next to the pane of window 0.
    let (code, _, err) = h.cli(&["join-pane", "-h", "-s", "j:1", "-t", "j:0"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(panes(&h, "j:0").await, 2, "the pane moved across");
    let (_, out, _) = h.cli(&["list-windows", "-t", "j"]).await;
    assert_eq!(out.lines().count(), 1, "the empty window went away: {out}");

    // A marked pane is what join-pane takes when there is no -s.
    h.cli(&["new-window", "-d", "-t", "j"]).await;
    let (code, _, err) = h.cli(&["select-pane", "-m", "-t", "j:1"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["join-pane", "-v", "-t", "j:0"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(panes(&h, "j:0").await, 3);

    // The other way: a window's only pane into a window after it. Its own
    // window goes, the one after moves down, and the pane lands there.
    h.cli(&["new-window", "-d", "-t", "j"]).await;
    h.cli(&["new-window", "-d", "-t", "j"]).await;
    let (code, _, err) = h.cli(&["join-pane", "-d", "-s", "j:1", "-t", "j:2"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["list-windows", "-t", "j"]).await;
    assert_eq!(out.lines().count(), 2, "{out}");
    assert_eq!(panes(&h, "j:1").await, 2, "the pane moved across");

    // Exact sizes.
    async fn width(h: &Harness) -> u16 {
        let (_, out, _) = h.cli(&["list-panes", "-t", "j:0"]).await;
        out.lines().next().unwrap().split(['[', 'x']).nth(1).unwrap().parse::<u16>().unwrap()
    }
    let (code, _, err) = h.cli(&["resize-pane", "-t", "j:0.0", "-x", "30"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(width(&h).await, 30);
    h.cli(&["resize-pane", "-t", "j:0.0", "-x", "50%"]).await;
    assert_eq!(width(&h).await, 40, "half of 80 columns");
    let (code, _, err) = h.cli(&["resize-pane", "-t", "j:0.0", "-x", "nonsense"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("bad size"), "{err}");

    // A pane can be given a title, which the format strings pick up. The
    // program's own title comes first: one that arrives after -T replaces
    // it, as in tmux (on a slow CI runner cmd's startup title came late and
    // did exactly that, so wait for it; sh sets none).
    let deadline = Instant::now() + Duration::from_secs(10);
    while cfg!(windows) {
        let (_, out, _) = h.cli(&["list-panes", "-t", "j:0"]).await;
        if out.lines().next().is_some_and(|l| l.to_lowercase().contains("cmd.exe")) {
            break;
        }
        assert!(Instant::now() < deadline, "cmd never set its title: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["select-pane", "-t", "j:0.0", "-T", "logs"]).await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "j:0"]).await;
    assert!(out.lines().next().unwrap().contains("logs"), "{out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn window_order_formats_and_short_names() {
    let h = Harness::start("order").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "w", "-n", "one"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["new-window", "-d", "-t", "w", "-n", "two"]).await;
    h.cli(&["new-window", "-d", "-t", "w", "-n", "three"]).await;
    let names = || async {
        let (_, out, _) = h.cli(&["list-windows", "-t", "w"]).await;
        // "0: one* (1 panes) [80x24]" -> "one"
        out.lines()
            .map(|l| {
                let after = l.split_once(": ").unwrap().1;
                let word = after.split_whitespace().next().unwrap_or("");
                word.trim_end_matches(['*', '-']).to_string()
            })
            .collect::<Vec<String>>()
    };
    assert_eq!(names().await, ["one", "two", "three"]);

    // swap exchanges two windows, move takes one out and re-inserts it.
    let (code, _, err) = h.cli(&["swap-window", "-s", "w:0", "-t", "w:2"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(names().await, ["three", "two", "one"]);
    let (code, _, err) = h.cli(&["move-window", "-s", "w:2", "-t", "w:0"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(names().await, ["one", "three", "two"]);
    // Short forms of the command names work as in tmux.
    let (code, out, _) = h.cli(&["lsw", "-t", "w"]).await;
    assert_eq!(code, 0);
    assert_eq!(out.lines().count(), 3);
    let (code, _, err) = h.cli(&["kill"]).await;
    assert_eq!(code, 1);
    assert!(err.starts_with("ambiguous command: kill"), "{err}");

    // `set -a` appends, and formats understand conditionals everywhere.
    h.cli(&["set", "-g", "status-right", "A"]).await;
    h.cli(&["set", "-ag", "status-right", "B"]).await;
    let (_, out, _) = h.cli(&["show-options", "-gv", "status-right"]).await;
    assert_eq!(out.trim(), "AB");
    let (_, out, _) = h.cli(&["display-message", "-p", "#{?window_flags,busy,idle}|#{?session_name==w,yes,no}"]).await;
    assert_eq!(out.trim(), "busy|yes");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn layouts_and_pane_numbers() {
    let h = Harness::start("layout").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "g"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    for _ in 0..3 {
        h.cli(&["split-window", "-h", "-t", "g"]).await;
    }
    let widths = || async {
        let (_, out, _) = h.cli(&["list-panes", "-t", "g"]).await;
        out.lines().map(|l| l.split(['[', 'x']).nth(1).unwrap().parse::<u16>().unwrap()).collect::<Vec<u16>>()
    };

    // prefix Space cycles: the first layout is even-horizontal, four columns.
    c.prefix(' ').await;
    c.wait_for("even-horizontal", |s| s.contents().contains("even-horizontal")).await;
    let w = widths().await;
    assert_eq!(w.len(), 4);
    assert!(w.iter().all(|x| (19..=20).contains(x)), "four equal columns: {w:?}");
    // Again: even-vertical, so every pane is full width.
    c.prefix(' ').await;
    c.wait_for("even-vertical", |s| s.contents().contains("even-vertical")).await;
    assert!(widths().await.iter().all(|x| *x == COLS), "full width rows");
    // By name, with a prefix of the name and a target.
    let (code, _, err) = h.cli(&["select-layout", "-t", "g", "til"]).await;
    assert_eq!(code, 0, "{err}");
    let w = widths().await;
    assert!(w.iter().all(|x| (39..=40).contains(x)), "a 2x2 grid: {w:?}");
    let (code, _, err) = h.cli(&["select-layout", "-t", "g", "nope"]).await;
    assert_eq!(code, 1);
    assert!(err.starts_with("unknown layout: nope"), "{err}");

    // prefix q shows the numbers; a digit then picks that pane.
    c.prefix('q').await;
    c.wait_for("numbers", |s| s.contents().contains("███")).await;
    c.key(b'2' as u16, '2', 0).await;
    h.wait_list("g", "pane 2 active", |out| out.lines().nth(2).is_some_and(|l| l.contains("(active)"))).await;
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn display_panes_takes_numbers_past_nine() {
    let h = Harness::start("panes12").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "g"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    for _ in 0..11 {
        let (code, _, err) = h.cli(&["split-window", "-t", "g"]).await;
        assert_eq!(code, 0, "{err}");
        h.cli(&["select-layout", "-t", "g", "tiled"]).await;
    }
    assert_eq!(h.cli(&["list-panes", "-t", "g"]).await.1.lines().count(), 12);
    let active = |n: usize| move |out: &str| out.lines().nth(n).is_some_and(|l| l.contains("(active)"));
    // Each case: show the numbers, type, then the pane that should be active.
    for (keys, pane) in [("10", 10), ("11", 11), ("2", 2)] {
        c.prefix('q').await;
        c.wait_for("numbers", |s| s.contents().contains("███")).await;
        c.type_str(keys).await;
        h.wait_list("g", &format!("{keys}: pane {pane}"), active(pane)).await;
        c.wait_for("numbers gone", |s| !s.contents().contains("███")).await;
    }
    // A digit goes there at once, even when 10 and 11 are still possible;
    // the numbers stay up a moment for a second digit, then go by themselves.
    c.prefix('q').await;
    c.wait_for("numbers", |s| s.contents().contains("███")).await;
    c.type_str("1").await;
    let t = Instant::now();
    h.wait_list("g", "pane 1 at once", active(1)).await;
    let took = t.elapsed();
    assert!(took < Duration::from_millis(700), "waited before going: {took:?}");
    assert!(c.text().contains("███"), "the numbers went before a second digit could come");
    c.wait_for("numbers gone", |s| !s.contents().contains("███")).await;
    // A first digit late in the numbers' time still leaves time for the
    // second: they stay up a second from the digit, not only display-time
    // (1.5s) from prefix q. The margins are a few hundred ms either side, so
    // a loaded machine may miss them: up to three tries (without the second
    // from the digit, every try misses).
    let mut late = String::new();
    for _ in 0..3 {
        c.prefix('q').await;
        c.wait_for("numbers", |s| s.contents().contains("███")).await;
        tokio::time::sleep(Duration::from_millis(1200)).await;
        c.type_str("1").await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        c.type_str("0").await;
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            late = h.cli(&["list-panes", "-t", "g"]).await.1;
            if active(10)(&late) || Instant::now() > end {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        c.wait_for("numbers gone", |s| !s.contents().contains("███")).await;
        if active(10)(&late) {
            break;
        }
    }
    assert!(active(10)(&late), "late 1 0 did not reach pane 10 in three tries:\n{late}");
    // From pane 2, 1 1 passes pane 1 on its way to 11: `last-pane` goes
    // back to 2, where it began.
    c.prefix('q').await;
    c.wait_for("numbers", |s| s.contents().contains("███")).await;
    c.type_str("2").await;
    h.wait_list("g", "pane 2", active(2)).await;
    c.wait_for("numbers gone", |s| !s.contents().contains("███")).await;
    c.prefix('q').await;
    c.wait_for("numbers", |s| s.contents().contains("███")).await;
    c.type_str("11").await;
    h.wait_list("g", "pane 11", active(11)).await;
    c.wait_for("numbers gone", |s| !s.contents().contains("███")).await;
    c.prefix(';').await;
    h.wait_list("g", "back to pane 2", active(2)).await;
    // pane-base-index 5: the panes are 5..16, so 1 is no pane, yet 1 3 is 13;
    // 1 alone goes nowhere.
    h.cli(&["set", "-g", "pane-base-index", "5"]).await;
    c.prefix('q').await;
    c.wait_for("numbers", |s| s.contents().contains("███")).await;
    c.type_str("13").await;
    h.wait_list("g", "pane 13 (base 5)", active(13 - 5)).await;
    c.wait_for("numbers gone", |s| !s.contents().contains("███")).await;
    c.prefix('q').await;
    c.wait_for("numbers", |s| s.contents().contains("███")).await;
    c.type_str("1").await;
    c.wait_for("numbers gone", |s| !s.contents().contains("███")).await;
    assert!(active(13 - 5)(&h.cli(&["list-panes", "-t", "g"]).await.1), "1 went somewhere");
    h.cli(&["kill-server"]).await;
}

/// `trace-message -J` and `show-task -J` (the dashboard's form): the record
/// as JSON, the text and what the shell printed whole and apart, the steps'
/// times and how it ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_and_its_task_as_json() {
    let h = Harness::start("tracej").await;
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "j"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    let p = pane_id(&h, "j:0.0").await;
    let t = format!("%{p}");
    h.cli(&["rename-pane", "-t", &t, "runner"]).await;
    h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let cmd = if cfg!(windows) { "Write-Output kpJ1 kpJ2" } else { "printf '%s\\n' kpJ1 kpJ2" };
    let (code, said, err) = h.cli(&["send-message", "-t", &t, cmd]).await;
    assert_eq!(code, 0, "{err}");
    let id: u64 = said.trim_start_matches('#').split(|c: char| !c.is_ascii_digit()).next().unwrap().parse().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let v = loop {
        let (code, out, err) = h.cli(&["trace-message", &id.to_string(), "-J"]).await;
        assert_eq!(code, 0, "{err}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
        if v["stage"] == "done" {
            break v;
        }
        assert!(Instant::now() < deadline, "never done: {v}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!((v["id"].as_u64(), v["task"].as_u64(), v["hop"].as_u64()), (Some(id), Some(id), Some(0)), "{v}");
    assert_eq!((v["from"].as_str(), v["via"].as_str(), v["text"].as_str()), (Some("user"), Some("shell"), Some(cmd)));
    assert!(v["to"].as_str().is_some_and(|to| to.ends_with(&t)), "{v}");
    assert_eq!(
        v["output"].as_str().map(|o| o.lines().map(str::trim).collect::<Vec<_>>()),
        Some(vec!["kpJ1", "kpJ2"]),
        "{v}"
    );
    assert_eq!((v["ok"].as_bool(), v["cut"].as_bool(), v["read"].as_bool()), (Some(true), Some(false), Some(false)));
    for k in ["sent", "delivered", "ended", "queued", "took"] {
        assert!(v[k].as_str().is_some_and(|s| !s.is_empty()), "{k}: {v}");
    }
    assert!(v["why"].is_null() && v["re"].is_null(), "{v}");
    // The task: its one step, the same record.
    let (code, out, err) = h.cli(&["show-task", &id.to_string(), "-J"]).await;
    assert_eq!(code, 0, "{err}");
    let steps: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(steps.as_array().map(Vec::len), Some(1), "{steps}");
    assert_eq!(steps[0], v);
    // Unknown: an error, as without -J.
    assert_ne!(h.cli(&["trace-message", "999", "-J"]).await.0, 0);
    assert_ne!(h.cli(&["show-task", "999", "-J"]).await.0, 0);
    h.cli(&["kill-server"]).await;
}

/// `copy-output` (prefix y) takes what the last command printed, and copy
/// mode's `[` / `]` step from one command to the next.
#[tokio::test(flavor = "multi_thread")]
async fn a_commands_output_is_copied_and_copy_mode_steps_between_commands() {
    let h = Harness::start("copyout").await;
    let mut c = h.connect().await;
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    c.attach(&[&["new", "-s", "o", "-c", root], HOOKED_SHELL].concat()).await;
    let p = pane_id(&h, "o:0.0").await;
    let t = format!("%{p}");
    // Idle means at its prompt for a pane in shell mode: ready for keys.
    h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    // Nothing has run yet.
    let (code, _, err) = h.cli(&["copy-output", "-p", "-t", &t]).await;
    assert_eq!(code, 1);
    assert!(err.contains("no finished command"), "{err}");
    let (first, second) = if cfg!(windows) {
        ("Write-Output first-1 first-2 first-3", "Write-Output second-1 second-2")
    } else {
        ("printf '%s\\n' first-1 first-2 first-3", "printf '%s\\n' second-1 second-2")
    };
    for (cmd, want) in [(first, "first-1\nfirst-2\nfirst-3"), (second, "second-1\nsecond-2")] {
        h.cli(&["send-keys", "-t", &t, cmd, "Enter"]).await;
        // The command is done once its shell says so: its mark is finished.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let (code, out, _) = h.cli(&["copy-output", "-p", "-t", &t]).await;
            if code == 0 && out.trim_end() == want {
                break;
            }
            assert!(Instant::now() < deadline, "{cmd}: {out:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    // Each step below changes the buffer, so waiting for the new text is
    // waiting for the step (a status-line "copied" may be the last one's).
    let buffer_is = async |want: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let out = h.cli(&["show-buffer"]).await.1;
            if out.trim_end() == want {
                return;
            }
            assert!(Instant::now() < deadline, "buffer {out:?}, waiting for {want:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    // prefix y: the same into a paste buffer, said on the status line.
    c.prefix('y').await;
    c.wait_for("copied", |s| s.contents().contains("copied 2 lines")).await;
    buffer_is("second-1\nsecond-2").await;
    // Copy mode: [ goes to the last command where it was typed; selecting
    // to the end of that line copies the command.
    let copy_line = async |c: &mut Conn, keys: &str| {
        c.prefix('[').await;
        c.type_str(keys).await;
        c.type_str("v$").await;
        c.enter().await;
    };
    copy_line(&mut c, "[").await;
    buffer_is(second).await;
    // [ [ is the one before; [ [ ] the last again.
    copy_line(&mut c, "[[").await;
    buffer_is(first).await;
    copy_line(&mut c, "[[]").await;
    buffer_is(second).await;
    // tmux's names for them, from a script.
    c.prefix('[').await;
    for name in ["previous-prompt", "previous-prompt", "begin-selection", "end-of-line", "copy-selection"] {
        let (code, _, err) = h.cli(&["send-keys", "-X", "-t", &t, name]).await;
        assert_eq!(code, 0, "{name}: {err}");
    }
    buffer_is(first).await;
    // Past the last there is nothing: it says so and stays.
    c.prefix('[').await;
    c.type_str("]").await;
    c.wait_for("no later", |s| s.contents().contains("no later command")).await;
    c.type_str("q").await;
    h.cli(&["kill-server"]).await;
}

/// `:` keeps the lines run there: Up (C-p) brings back the newest, then
/// older ones, stopping at the oldest; Down (C-n) goes back to newer and,
/// past the newest, to what was being typed. A line run again from there
/// runs; the same line twice in a row is kept once. Another prompt (a
/// name to type) has no such history.
#[tokio::test(flavor = "multi_thread")]
async fn the_command_prompt_brings_back_earlier_lines() {
    const UP: u16 = 0x26;
    const DOWN: u16 = 0x28;
    let h = Harness::start("prompthist").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "p"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let last_row = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap_or_default();
    // Nothing run yet: Up and Down leave what is typed.
    c.prefix(':').await;
    c.type_str("x").await;
    c.key(UP, '\0', 0).await;
    c.key(DOWN, '\0', 0).await;
    c.type_str("y").await;
    c.wait_for(":xy", |s| last_row(s).trim_end() == ":xy").await;
    c.key(0x1b, '\x1b', 0).await;
    for line in ["set -g @a one", "set -g @b two", "set -g @b two"] {
        c.prefix(':').await;
        c.type_str(line).await;
        c.enter().await;
    }
    // The keys reach the server on the client's line, the CLI on its own.
    h.wait_for_cli("the lines run", &["show", "-gv", "@b"], |_, out| out.trim() == "two").await;
    h.cli(&["set", "-g", "@a", "zero"]).await;
    c.prefix(':').await;
    c.type_str("half typed").await;
    for (key, want) in [
        (UP, ":set -g @b two"),
        (UP, ":set -g @a one"),
        (UP, ":set -g @a one"), // the oldest: it stays
        (DOWN, ":set -g @b two"),
        (DOWN, ":half typed"),
        (DOWN, ":half typed"),
    ] {
        c.key(key, '\0', 0).await;
        c.wait_for(want, |s| last_row(s).trim_end() == want).await;
    }
    // C-p twice: the line before the newest (`@b two` was kept once), run again.
    c.key(b'P' as u16, '\x10', LEFT_CTRL_PRESSED).await;
    c.key(b'P' as u16, '\x10', LEFT_CTRL_PRESSED).await;
    c.wait_for("set -g @a one", |s| last_row(s).trim_end() == ":set -g @a one").await;
    c.key(b'N' as u16, '\x0e', LEFT_CTRL_PRESSED).await;
    c.wait_for("C-n: newer", |s| last_row(s).trim_end() == ":set -g @b two").await;
    c.key(UP, '\0', 0).await;
    c.wait_for("back to it", |s| last_row(s).trim_end() == ":set -g @a one").await;
    c.enter().await;
    h.wait_for_cli("the line brought back ran", &["show", "-gv", "@a"], |_, out| out.trim() == "one").await;
    // Renaming a window: no history there; Up leaves the name as it is.
    c.prefix(',').await;
    c.wait_for("the rename prompt", |s| last_row(s).contains("(rename-window)")).await;
    let before = last_row(c.screen.screen());
    c.key(UP, '\0', 0).await;
    c.key(b'P' as u16, '\x10', LEFT_CTRL_PRESSED).await;
    c.frames_for(400).await;
    assert_eq!(last_row(c.screen.screen()), before, "no history in another prompt");
    h.cli(&["kill-server"]).await;
}

/// `show-prompt-history` prints the `:` prompt's lines as tmux prints its
/// types, `-T` one of them; `clear-prompt-history` empties them, `-T` of
/// another type leaves them. A client browsing them while another clears
/// them and runs one line goes on from that line, not past the end.
#[tokio::test(flavor = "multi_thread")]
async fn the_prompt_history_is_shown_and_cleared() {
    const UP: u16 = 0x26;
    let h = Harness::start("phist").await;
    let mut a = h.connect().await;
    a.attach(&["new", "-s", "p"]).await;
    a.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let last_row = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap_or_default();
    let empty = "History for command:\n\n\nHistory for search:\n\n";
    let (code, out, _) = h.cli(&["show-prompt-history"]).await;
    assert_eq!((code, out.trim_end()), (0, empty.trim_end()));
    for line in ["set -g @a one", "set -g @b two", "set -g @c three"] {
        a.prefix(':').await;
        a.type_str(line).await;
        a.enter().await;
    }
    h.wait_for_cli("the lines run", &["show", "-gv", "@c"], |_, out| out.trim() == "three").await;
    let (_, out, _) = h.cli(&["showphist", "-T", "command"]).await;
    assert_eq!(out.trim_end(), "History for command:\n\n1: set -g @a one\n2: set -g @b two\n3: set -g @c three");
    let (_, out, _) = h.cli(&["show-prompt-history"]).await;
    assert!(out.starts_with("History for command:\n\n1: set -g @a one\n"), "{out}");
    assert!(out.trim_end().ends_with("3: set -g @c three\n\nHistory for search:"), "{out}");
    let (_, out, _) = h.cli(&["show-prompt-history", "-T", "search"]).await;
    assert_eq!(out.trim_end(), "History for search:");
    let (code, _, err) = h.cli(&["show-prompt-history", "-T", "bogus"]).await;
    assert!(code != 0 && err.contains("invalid type: bogus"), "{code} {err}");
    // Another type cleared: the command lines stay.
    h.cli(&["clear-prompt-history", "-T", "search"]).await;
    let (_, out, _) = h.cli(&["show-prompt-history", "-T", "command"]).await;
    assert!(out.contains("3: set -g @c three"), "{out}");
    // `a` browses to the newest; `b` clears and runs one line; `a`'s Up
    // then shows that line (the only one), and the server lives on.
    a.prefix(':').await;
    a.key(UP, '\0', 0).await;
    a.wait_for("the newest", |s| last_row(s).trim_end() == ":set -g @c three").await;
    let mut b = h.connect().await;
    b.attach(&["attach", "-t", "p"]).await;
    b.wait_for("b attached", |s| s.contents().contains("keepane>")).await;
    b.prefix(':').await;
    b.type_str("clearphist").await;
    b.enter().await;
    h.wait_for_cli("cleared", &["show-prompt-history", "-T", "command"], |_, out| !out.contains("1:")).await;
    b.prefix(':').await;
    b.type_str("set -g @d four").await;
    b.enter().await;
    h.wait_for_cli("one line again", &["showphist", "-T", "command"], |_, out| out.contains("1: set -g @d four")).await;
    a.key(UP, '\0', 0).await;
    a.wait_for("the one line", |s| last_row(s).trim_end() == ":set -g @d four").await;
    let (code, _, _) = h.cli(&["show", "-gv", "@d"]).await;
    assert_eq!(code, 0, "the server is still up");
    h.cli(&["kill-server"]).await;
}

/// Output longer than the window (`:list-commands`) opens at its end, as
/// tmux's view mode does; Up, `g`, End and the wheel move through it, the
/// hint saying which lines show; `q` puts it away.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_overlay_scrolls() {
    let h = Harness::start("overscroll").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "o"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let (_, all, _) = h.cli(&["list-commands"]).await;
    let all: Vec<&str> = all.lines().collect();
    let n = all.len();
    let body = ROWS as usize - 2; // less the status line and the hint
    assert!(n > body, "{n} commands fit in {body} rows");
    // Which lines the hint says show, and the first row.
    let shown = |s: &vt100::Screen| {
        let hint = s.rows(0, COLS).nth(ROWS as usize - 2).unwrap_or_default();
        let first = s.rows(0, COLS).next().unwrap_or_default().trim_end().to_string();
        (hint.split(" of ").next().unwrap_or_default().trim_start_matches('[').to_string(), first)
    };
    let at = |top: usize| (format!("{}-{}", top + 1, top + body), all[top].to_string());
    c.prefix(':').await;
    c.type_str("list-commands").await;
    c.enter().await;
    let end = n - body;
    c.wait_for("at the end", |s| shown(s) == at(end)).await;
    c.key(0x26, '\0', 0).await; // Up
    c.wait_for("a line up", |s| shown(s) == at(end - 1)).await;
    c.type_str("g").await;
    c.wait_for("the start", |s| shown(s) == at(0)).await;
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y: 2, buttons: (-120i16 as u16 as u32) << 16, ctrl: 0, flags: 4 }))
        .await;
    c.wait_for("the wheel down: three lines", |s| shown(s) == at(3)).await;
    c.key(0x23, '\0', 0).await; // End
    c.wait_for("the end again", |s| shown(s) == at(end)).await;
    c.type_str("q").await;
    c.wait_for("put away", |s| s.contents().contains("keepane>") && !s.contents().contains(" of ")).await;
    h.cli(&["kill-server"]).await;
}

/// `?` and `/` in a long overlay look for a pattern, the hit in inverse;
/// `n` goes on, `N` back; no match says so; Escape leaves the prompt and
/// keeps the overlay. What was looked for, there and in copy mode, is the
/// `search` history: Up at the next search brings it back, and
/// `show-prompt-history -T search` lists it.
#[tokio::test(flavor = "multi_thread")]
async fn searches_find_in_an_overlay_and_are_kept() {
    const UP: u16 = 0x26;
    let h = Harness::start("ovsearch").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "o"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let last_row = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap_or_default();
    // The row a command is on, and whether its `kill-` is lit.
    let lit = |s: &vt100::Screen, name: &str| {
        let row = s.rows(0, COLS).position(|r| r.trim_end() == name)?;
        Some((0..5).all(|x| s.cell(row as u16, x).is_some_and(|c| c.inverse())))
    };
    // Copy mode first: a search there is kept.
    c.prefix('[').await;
    c.type_str("/").await;
    c.type_str("keepane").await;
    c.enter().await;
    c.key(0x1B, '\x1b', 0).await;
    h.wait_for_cli("kept", &["showphist", "-T", "search"], |_, out| out.contains("1: keepane")).await;
    c.prefix(':').await;
    c.type_str("list-commands").await;
    c.enter().await;
    c.wait_for("the overlay", |s| s.contents().contains("/ ? n N")).await;
    c.type_str("n").await;
    c.wait_for("nothing to repeat", |s| last_row(s).contains("no previous search")).await;
    // Back from the end: the nearest above is kill-window.
    c.type_str("?").await;
    c.wait_for("the search prompt", |s| last_row(s).trim_end() == "?").await;
    c.type_str("kill-").await;
    c.enter().await;
    c.wait_for("kill-window lit", |s| lit(s, "kill-window") == Some(true)).await;
    c.type_str("n").await;
    c.wait_for("n: kill-session", |s| lit(s, "kill-session") == Some(true) && lit(s, "kill-window") == Some(false))
        .await;
    c.type_str("N").await;
    c.wait_for("N: kill-window again", |s| lit(s, "kill-window") == Some(true)).await;
    // N turned that one look only: n still goes back.
    c.type_str("n").await;
    c.wait_for("n: back again", |s| lit(s, "kill-session") == Some(true)).await;
    // The overlay hides the cursor; its search prompt shows it.
    assert!(c.screen.screen().hide_cursor(), "no cursor over the overlay");
    c.type_str("/").await;
    c.type_str("zzz").await;
    c.enter().await;
    c.wait_for("no match", |s| last_row(s).contains("no match: zzz")).await;
    // Up at the next search: the newest first, then the ones before. With
    // no status line the prompt still shows, over the overlay's hint.
    h.cli(&["set", "-g", "status", "off"]).await;
    c.type_str("/").await;
    c.wait_for("the prompt's cursor", |s| last_row(s).trim_end() == "/" && !s.hide_cursor()).await;
    for want in ["/zzz", "/kill-", "/keepane"] {
        c.key(UP, '\0', 0).await;
        c.wait_for(want, |s| last_row(s).trim_end() == want).await;
    }
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("the prompt gone, the overlay kept", |s| {
        !last_row(s).starts_with('/') && s.contents().contains("/ ? n N")
    })
    .await;
    let (_, out, _) = h.cli(&["show-prompt-history", "-T", "search"]).await;
    assert_eq!(out.trim_end(), "History for search:\n\n1: keepane\n2: kill-\n3: zzz");
    h.cli(&["clear-prompt-history", "-T", "search"]).await;
    let (_, out, _) = h.cli(&["show-prompt-history", "-T", "search"]).await;
    assert_eq!(out.trim_end(), "History for search:");
    c.type_str("q").await;
    c.wait_for("put away", |s| !s.contents().contains("/ ? n N")).await;
    h.cli(&["kill-server"]).await;
}

/// Paper, under a program that took the terminal for a dark one (an agent's
/// input box): its black box with default text shows the text in the
/// paper's colour, not the paper's ink, which would vanish. On Unix the
/// program can ask (OSC 11) and hears the paper; Windows' console does not
/// pass the question on.
#[tokio::test(flavor = "multi_thread")]
async fn a_programs_dark_box_keeps_its_text_on_light_paper() {
    let h = Harness::start("darkbox").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "d"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let (code, _, err) = h.cli(&["set", "-g", "theme", "paper"]).await;
    assert_eq!(code, 0, "{err}");
    #[cfg(windows)]
    let boxed: &[&str] =
        &["pwsh", "-NoProfile", "-Command", "[Console]::Write(\"`e[48;2;0;0;0mtyped here`e[0m\"); Start-Sleep 60"];
    #[cfg(unix)]
    let boxed: &[&str] = &["/bin/sh", "-c", "printf '\\033[48;2;0;0;0mtyped here\\033[0m'; sleep 60"];
    let boxed: Vec<String> = boxed.iter().map(|s| s.to_string()).collect();
    let (code, _, err) = h.cli(&args(&["new-window", "-n", "box"], &boxed)).await;
    assert_eq!(code, 0, "{err}");
    let cell = |s: &vt100::Screen| {
        (0..ROWS).find_map(|r| {
            let col = s.rows(0, COLS).nth(r as usize)?.find("typed here")?;
            let c = s.cell(r, col as u16)?;
            Some((c.fgcolor(), c.bgcolor()))
        })
    };
    let paper = vt100::Color::Rgb(0xf0, 0xe7, 0xd2);
    c.wait_for("the text in the paper's colour on the box", |s| cell(s) == Some((paper, vt100::Color::Rgb(0, 0, 0))))
        .await;
    #[cfg(unix)]
    {
        let ask: Vec<String> = ["/bin/sh", "-c", "stty raw -echo; printf '\\033]11;?\\007'; r=$(head -c 23 | od -An -c | tr -d ' \\n'); stty sane; echo \"got:$r\"; sleep 60"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (code, _, err) = h.cli(&args(&["new-window", "-n", "ask"], &ask)).await;
        assert_eq!(code, 0, "{err}");
        let got = h.wait_capture("d:ask", "the answer", |t| t.contains("got:")).await;
        assert!(got.contains("rgb:f0f0/e7e7/d2d2"), "{got}");
    }
    h.cli(&["kill-server"]).await;
}

/// `pane-dim`: under a theme, the pane the keys are not in on a background
/// a shade darker than the theme's, the one in use on the theme's own; off,
/// both on the theme's; one pane alone is never dimmed; left to the
/// terminal (plain.conf), nothing is.
#[tokio::test(flavor = "multi_thread")]
async fn the_panes_the_keys_are_not_in_are_a_shade_darker() {
    use vt100::Color;
    let h = Harness::start("dim").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "t"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let bg = |s: &vt100::Screen, col: u16| s.cell(1, col).map(|c| c.bgcolor());
    assert_eq!(h.cli(&["set", "-g", "theme", "paper-dark"]).await.0, 0);
    let paper = Color::Rgb(0x17, 0x17, 0x16);
    c.wait_for("one pane: the paper", |s| bg(s, 2) == Some(paper)).await;
    // Split: the new pane (right) has the keys; the left one is dimmed.
    assert_eq!(h.cli(&["split-window", "-h", "-t", "t"]).await.0, 0);
    let dim = Color::Rgb(0x0f, 0x0f, 0x0e);
    c.wait_for("the left one dimmed", |s| bg(s, 2) == Some(dim) && bg(s, COLS - 2) == Some(paper)).await;
    assert_eq!(h.cli(&["select-pane", "-t", "t:0.0"]).await.0, 0);
    c.wait_for("the right one dimmed", |s| bg(s, 2) == Some(paper) && bg(s, COLS - 2) == Some(dim)).await;
    // Squeezed to 2x2 and back: still drawn, still dimmed.
    c.send(ClientMsg::Resize { cols: 2, rows: 2 }).await;
    c.screen = vt100::Parser::new(2, 2, 0);
    assert_eq!(h.cli(&["display-message", "-p", "-t", "t", "#{client_width}"]).await.0, 0);
    c.send(ClientMsg::Resize { cols: COLS, rows: ROWS }).await;
    c.screen = vt100::Parser::new(ROWS, COLS, 0);
    c.wait_for("dimmed again at full size", |s| bg(s, 2) == Some(paper) && bg(s, COLS - 2) == Some(dim)).await;
    assert_eq!(h.cli(&["set", "-g", "pane-dim", "off"]).await.0, 0);
    c.wait_for("off: both on the paper", |s| bg(s, 2) == Some(paper) && bg(s, COLS - 2) == Some(paper)).await;
    // Left to the terminal: nothing to shade.
    assert_eq!(h.cli(&["set", "-g", "pane-dim", "on"]).await.0, 0);
    assert_eq!(h.cli(&["source-file", concat!(env!("CARGO_MANIFEST_DIR"), "/themes/plain.conf")]).await.0, 0);
    assert_eq!(h.cli(&["set", "-g", "window-style", "default"]).await.0, 0);
    assert_eq!(h.cli(&["set", "-g", "pane-colours", ""]).await.0, 0);
    c.wait_for("the terminal's own", |s| bg(s, 2) == Some(Color::Default) && bg(s, COLS - 2) == Some(Color::Default))
        .await;
    h.cli(&["kill-server"]).await;
}

/// `show-format` (settings step 3): a format expanded for the pane as the
/// status line draws it, `-J` its runs with their styles; a `#(command)` in
/// it is not run (the board asks this at every key, a command half typed
/// included): `display-message`'s, asked after it, is, and once it has run
/// the first one has still not.
#[tokio::test(flavor = "multi_thread")]
async fn a_format_is_shown_as_it_comes_out_and_runs_nothing() {
    let h = Harness::start("showformat").await;
    h.cli(&["new", "-d", "-s", "fmt"]).await;
    h.wait_capture("fmt:0", "shell prompt", |t| t.contains("keepane>")).await;
    let (code, out, err) = h.cli(&["show-format", "-t", "fmt", "[#{session_name}]"]).await;
    assert_eq!((code, out.trim()), (0, "[fmt]"), "{err}");
    // The pane named: another session's, not the one a command goes to by
    // itself; one that is not there is an error.
    h.cli(&["new", "-d", "-s", "zzz"]).await;
    for name in ["fmt", "zzz"] {
        let (_, out, _) = h.cli(&["show-format", "-t", name, "[#{session_name}]"]).await;
        assert_eq!(out.trim(), format!("[{name}]"));
    }
    let (code, _, err) = h.cli(&["show-format", "-t", "nothere", "x"]).await;
    assert!(code != 0 && err.contains("nothere"), "{err}");
    let (_, json, _) = h.cli(&["show-format", "-J", "-t", "fmt", "#[fg=#dd625e,bold]#{session_name}#[default]!"]).await;
    let runs: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
    assert_eq!(runs[0]["text"], "fmt");
    assert_eq!((runs[0]["fg"].as_str(), runs[0]["bold"].as_bool()), (Some("#dd625e"), Some(true)));
    assert_eq!((runs[1]["text"].as_str(), runs[1]["fg"].is_null()), (Some("!"), true));
    let dir = std::env::temp_dir().join(format!("keepane-test-showformat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let touch = |name: &str| {
        let p = dir.join(name).to_string_lossy().replace('\\', "/");
        if cfg!(windows) { format!("cmd /c type nul > \"{p}\"") } else { format!("touch '{p}'") }
    };
    let (code, out, _) = h.cli(&["show-format", "-t", "fmt", &format!("a#({})b", touch("never"))]).await;
    assert_eq!((code, out.trim()), (0, "ab"), "the command's place empty");
    h.cli(&["display-message", "-p", "-t", "fmt", &format!("#({})", touch("ran"))]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while !dir.join("ran").exists() {
        assert!(Instant::now() < deadline, "display-message's command never ran");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!dir.join("never").exists(), "show-format ran its command");
    let _ = std::fs::remove_dir_all(&dir);
    h.cli(&["kill-server"]).await;
}

/// `theme-path` and `pick-theme` (P4): a `NAME.conf` of the user's is a
/// theme `list-themes` names; the picker shows the theme the cursor is on,
/// Esc puts back the look it opened on (here tmux's plain one, `custom`),
/// Enter keeps the one on the highlighted line.
#[tokio::test(flavor = "multi_thread")]
async fn a_theme_of_your_own_is_listed_and_the_picker_shows_each() {
    use vt100::Color;
    let h = Harness::start("picktheme").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "t"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let dir = std::env::temp_dir().join(format!("keepane-test-picktheme-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("zz-mine.conf"), "set -g window-style \"fg=#e0e0e0,bg=#202428\"\n").unwrap();
    assert_eq!(h.cli(&["set", "-g", "theme-path", &dir.to_string_lossy()]).await.0, 0);
    let (code, out, _) = h.cli(&["list-themes"]).await;
    assert_eq!((code, out.lines().next(), out.lines().last()), (0, Some("paper-dark"), Some("zz-mine")), "{out}");
    let show = async |o: &str| h.cli(&["show-options", "-gv", o]).await.1.trim().to_string();
    assert_eq!(show("theme").await, "custom", "tmux's plain look, which no theme is");
    let bg = |s: &vt100::Screen| s.cell(1, 5).map(|c| c.bgcolor());
    let mine = Color::Rgb(0x20, 0x24, 0x28);
    // Open it, go to the last line (the user's): it is the look at once.
    let pick = async |c: &mut Conn| {
        c.prefix(':').await;
        c.type_str("pick-theme").await;
        c.enter().await;
        c.wait_for("the picker", |s| s.contents().contains("zz-mine  (theme-path)")).await;
        c.type_str("G").await;
    };
    let source = async || {
        let (_, out, _) = h.cli(&["show-settings"]).await;
        out.lines().find(|l| l.starts_with("theme ")).unwrap_or_default().to_string()
    };
    let source_before = source().await;
    pick(&mut c).await;
    c.wait_for("zz-mine shown", |s| bg(s) == Some(mine)).await;
    // Esc: the look it opened on, still no theme's, and who set it as before.
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("put back", |s| bg(s) == Some(Color::Default) && !s.contents().contains("zz-mine")).await;
    assert_eq!(show("theme").await, "custom");
    // The mouse shows the theme it clicks on, as the keys do.
    assert_eq!(h.cli(&["set", "-g", "mouse", "on"]).await.0, 0);
    c.prefix(':').await;
    c.type_str("pick-theme").await;
    c.enter().await;
    c.wait_for("the picker", |s| s.contents().contains("zz-mine  (theme-path)")).await;
    let y =
        (0..ROWS).find(|&y| c.screen.screen().rows(0, COLS).nth(usize::from(y)).is_some_and(|r| r.contains("zz-mine")));
    let y = y.expect("the user's line") as i16;
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y, buttons: 1, ctrl: 0, flags: 0 })).await;
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y, buttons: 0, ctrl: 0, flags: 0 })).await;
    c.wait_for("zz-mine shown from a click", |s| bg(s) == Some(mine)).await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("put back again", |s| bg(s) == Some(Color::Default) && !s.contents().contains("zz-mine")).await;
    assert_eq!(source().await, source_before, "as if never touched");
    // Tab offers the user's theme; the board is told of it.
    c.prefix(':').await;
    c.type_str("set -g theme zz").await;
    c.type_str("\t").await;
    c.wait_for("completed", |s| s.contents().contains("set -g theme zz-mine")).await;
    c.key(0x1B, '\x1b', 0).await;
    let (_, json, _) = h.cli(&["show-settings", "-J"]).await;
    assert!(json.contains("\"themes\":[") && json.contains("\"zz-mine\""), "{json}");
    // Opened on a theme of its own name, Esc gives back that name, not `custom`.
    assert_eq!(h.cli(&["set", "-g", "theme", "nord"]).await.0, 0);
    let nord = Color::Rgb(0x2e, 0x34, 0x40);
    c.wait_for("nord", |s| bg(s) == Some(nord)).await;
    pick(&mut c).await;
    c.wait_for("zz-mine shown over nord", |s| bg(s) == Some(mine)).await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("nord again", |s| bg(s) == Some(nord) && !s.contents().contains("zz-mine")).await;
    assert_eq!(show("theme").await, "nord");
    // Enter: kept.
    pick(&mut c).await;
    c.wait_for("zz-mine shown again", |s| bg(s) == Some(mine)).await;
    c.enter().await;
    c.wait_for("the picker gone", |s| !s.contents().contains("(theme-path)")).await;
    assert_eq!(show("theme").await, "zz-mine");
    assert_eq!(bg(c.screen.screen()), Some(mine));
    let _ = std::fs::remove_dir_all(&dir);
    h.cli(&["kill-server"]).await;
}

/// `message-style`, `mode-style`, `popup-border-style` (P2): the prompt
/// in the message's colours, a menu's frame in the border style and its
/// picked line marked in the highlight.
#[tokio::test(flavor = "multi_thread")]
async fn keepanes_own_colours_are_options_of_their_own() {
    use vt100::Color;
    let h = Harness::start("uistyle").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "t"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    for (name, value) in [
        ("message-style", "fg=#010203,bg=#0a0b0c"),
        ("mode-style", "fg=#0d0e0f,bg=#101112,bold"),
        ("popup-border-style", "fg=#050607"),
    ] {
        assert_eq!(h.cli(&["set", "-g", name, value]).await.0, 0, "{name}");
    }
    let (code, _, err) = h.cli(&["set", "-g", "mode-style", "fg=nocolour"]).await;
    assert!(code != 0 && err.contains("nocolour"), "{err}");
    // The prompt, across the bottom row.
    c.prefix(':').await;
    c.wait_for("the prompt in message-style", |s| {
        s.cell(ROWS - 1, COLS - 1).is_some_and(|c| c.bgcolor() == Color::Rgb(0x0a, 0x0b, 0x0c))
    })
    .await;
    // A menu from it: its frame and its picked line.
    c.type_str("display-menu -T Pick Alpha a list-keys Beta b list-keys").await;
    c.enter().await;
    let find = |s: &vt100::Screen, ch: &str| {
        (0..ROWS).flat_map(|y| (0..COLS).map(move |x| (y, x))).find_map(|(y, x)| {
            let cell = s.cell(y, x)?;
            (cell.contents() == ch).then_some((cell.fgcolor(), cell.bgcolor()))
        })
    };
    c.wait_for("the menu's frame and picked line", |s| {
        find(s, "╭") == Some((Color::Rgb(5, 6, 7), Color::Default))
            && find(s, "▌") == Some((Color::Rgb(0x0d, 0x0e, 0x0f), Color::Rgb(0x10, 0x11, 0x12)))
    })
    .await;
    h.cli(&["kill-server"]).await;
}

/// A built-in theme's status line on a narrow client leaves out the
/// machine's load (under 120 columns); a wider one shows it; narrowed
/// again, it is gone. The work mode shows only when it is not normal.
#[tokio::test(flavor = "multi_thread")]
async fn a_narrow_client_leaves_the_least_off_the_status_line() {
    let h = Harness::start("narrow").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "t"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    assert_eq!(h.cli(&["set", "-g", "theme", "nord"]).await.0, 0);
    let last = |s: &vt100::Screen| {
        let (rows, cols) = s.size();
        s.rows(0, cols).nth(usize::from(rows) - 1).unwrap_or_default()
    };
    let resize = async |c: &mut Conn, cols: u16| {
        c.send(ClientMsg::Resize { cols, rows: ROWS }).await;
        c.screen = vt100::Parser::new(ROWS, cols, 0);
    };
    c.wait_for("80 columns: the clock, no CPU", |s| last(s).contains(':') && !last(s).contains("CPU ")).await;
    assert!(!last(c.screen.screen()).contains("normal"), "{:?}", last(c.screen.screen()));
    resize(&mut c, 130).await;
    c.wait_for("130 columns: CPU and MEM", |s| last(s).contains("CPU ") && last(s).contains("MEM ")).await;
    resize(&mut c, 110).await;
    c.wait_for("110 columns: no CPU again", |s| last(s).contains(':') && !last(s).contains("CPU ")).await;
    // A pane in ai mode says so.
    assert_eq!(h.cli(&["set-work-mode", "-t", "t", "ai"]).await.0, 0);
    c.wait_for("the work mode", |s| last(s).contains(" ai ")).await;
    h.cli(&["kill-server"]).await;
}

/// `theme`: every built-in theme draws the panes (their default colours
/// and the palette's first 16) whatever the terminal's are, tokyo-night too
/// since 0.97. The phone's page reads it and sets it at `/api/theme`.
#[tokio::test(flavor = "multi_thread")]
async fn a_theme_draws_the_panes_and_the_page_can_set_it() {
    let h = Harness::start("theme").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "t"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // In red: palette colour 1, which a theme may redraw.
    c.type_str(&red_prompt("red")).await;
    c.enter().await;
    c.wait_for("red prompt", |s| s.contents().contains("red>")).await;
    let red_cell = |s: &vt100::Screen| {
        (0..ROWS).find_map(|r| {
            let row = s.rows(0, COLS).nth(r as usize)?;
            let col = row.rfind("red>")?;
            Some(s.cell(r, col as u16)?.fgcolor())
        })
    };
    let bg_at = |s: &vt100::Screen| s.cell(0, COLS - 1).map(|c| c.bgcolor());
    use vt100::Color;
    // The harness's plain.conf leaves them to the terminal.
    assert_eq!(bg_at(c.screen.screen()), Some(Color::Default));
    assert_eq!(red_cell(c.screen.screen()), Some(Color::Idx(1)));
    let (code, _, err) = h.cli(&["set", "-g", "theme", "paper-dark"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("the dark paper", |s| bg_at(s) == Some(Color::Rgb(0x17, 0x17, 0x16))).await;
    c.wait_for("Paper Dark's red", |s| red_cell(s) == Some(Color::Rgb(0xdc, 0x69, 0x6c))).await;
    let (code, _, err) = h.cli(&["set", "-g", "theme", "tokyo-day"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("light panes", |s| bg_at(s) == Some(Color::Rgb(0xe1, 0xe2, 0xe7))).await;
    c.wait_for("the day's red", |s| red_cell(s) == Some(Color::Rgb(0xb2, 0x1e, 0x49))).await;
    // `terminal`: every colour the terminal's own again, as with plain.conf:
    // a translucent window shows through the panes.
    let (code, _, err) = h.cli(&["set", "-g", "theme", "terminal"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("the terminal's own background", |s| bg_at(s) == Some(Color::Default)).await;
    c.wait_for("the terminal's own red", |s| red_cell(s) == Some(Color::Idx(1))).await;
    let (code, _, err) = h.cli(&["set", "-g", "theme", "tokyo-day"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("light panes again", |s| bg_at(s) == Some(Color::Rgb(0xe1, 0xe2, 0xe7))).await;
    assert_eq!(h.cli(&["show", "-gv", "theme"]).await.1.trim(), "tokyo-day");
    // The page: what it is, set from there, refused when read-only.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, "k", false))));
    let (code, body) = http(addr, "GET", "/api/theme", "k", "").await;
    assert_eq!(code, 200, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (v["name"].as_str(), v["bg"].as_str(), v["fg"].as_str()),
        (Some("tokyo-day"), Some("#e1e2e7"), Some("#3358b0"))
    );
    assert_eq!(v["palette"][1].as_str(), Some("#b21e49"));
    // No second accent: none given, the page keeps the blue of the panes.
    assert_eq!((&v["accent"], &v["accent2"]), (&serde_json::Value::Null, &serde_json::Value::Null));
    assert_eq!(
        v["names"],
        serde_json::json!([
            "paper-dark",
            "paper",
            "terminal",
            "tokyo-night",
            "tokyo-day",
            "prism",
            "citrus",
            "aurora",
            "synth-day",
            "nord",
            "gruvbox-dark",
            "catppuccin-mocha",
            "dracula",
            "y2k-sky",
            "y2k-candy",
            "y2k-goth",
            "y2k-netcafe"
        ])
    );
    let (code, body) = http(addr, "POST", "/api/theme?name=solarized", "k", "").await;
    assert_eq!(code, 400, "{body}");
    let (code, body) = http(addr, "POST", "/api/theme?name=tokyo-night", "k", "").await;
    assert_eq!(code, 200, "{body}");
    // Tokyo Night draws the panes too (since 0.97): its own background and red.
    c.wait_for("Tokyo Night's own", |s| {
        bg_at(s) == Some(Color::Rgb(0x1a, 0x1b, 0x26)) && red_cell(s) == Some(Color::Rgb(0xf7, 0x76, 0x8e))
    })
    .await;
    let (_, body) = http(addr, "GET", "/api/theme", "k", "").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    // The page draws in the same.
    assert_eq!(
        (v["name"].as_str(), v["bg"].as_str(), v["palette"][1].as_str()),
        (Some("tokyo-night"), Some("#1a1b26"), Some("#f7768e"))
    );
    // A light theme with two accents: both given, for the page's sweep;
    // and back to one without, none again (its empty second accent set).
    let (code, body) = http(addr, "POST", "/api/theme?name=prism", "k", "").await;
    assert_eq!(code, 200, "{body}");
    c.wait_for("Prism's cool white", |s| bg_at(s) == Some(Color::Rgb(0xf7, 0xf8, 0xfc))).await;
    let (_, body) = http(addr, "GET", "/api/theme", "k", "").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!((v["accent"].as_str(), v["accent2"].as_str()), (Some("#5b2ee0"), Some("#0b6f91")));
    let (code, body) = http(addr, "POST", "/api/theme?name=tokyo-night", "k", "").await;
    assert_eq!(code, 200, "{body}");
    let (_, body) = http(addr, "GET", "/api/theme", "k", "").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!((v["name"].as_str(), &v["accent2"]), (Some("tokyo-night"), &serde_json::Value::Null));
    let ro = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ro_addr = ro.local_addr().unwrap();
    tokio::spawn(keepane::web::serve(ro, std::sync::Arc::new(keepane::web::State::new(&h.socket, "k", true))));
    let (code, _) = http(ro_addr, "POST", "/api/theme?name=tokyo-day", "k", "").await;
    assert_eq!(code, 403);
    assert_eq!(h.cli(&["show", "-gv", "theme"]).await.1.trim(), "tokyo-night");
    h.cli(&["kill-server"]).await;
}

/// `shell-history` reads a pane's own history back: commands and the
/// messages delivered as commands (marked), only the commands (`-c`), or
/// every message sent to the pane, from the event log (`-m`).
#[tokio::test(flavor = "multi_thread")]
async fn shell_history_shows_commands_messages_or_both() {
    let h = Harness::start("shellhist").await;
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "s", "-c", root], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    let p = pane_id(&h, "s:0.0").await;
    let t = format!("%{p}");
    at_hooked_prompt(&h, &t).await;
    let say = if cfg!(windows) { "Write-Output" } else { "echo" };
    let typed = format!("{say} typed-{}", std::process::id());
    let sent = format!("{say} sent-{}", std::process::id());
    h.cli(&["send-keys", "-t", &t, &typed, "Enter"]).await;
    // Typed first, so it is first in the history: wait for it to be there.
    let history = async |flags: &[&str]| h.cli(&[&["shell-history", "-t", &t], flags].concat()).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while !history(&[]).await.1.contains(&typed) {
        assert!(Instant::now() < deadline, "the typed command never reached the history");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (code, out, err) = h.cli(&["send-message", "--to", &t, &sent]).await;
    assert_eq!(code, 0, "{err}");
    let id: u32 =
        out.split_whitespace().find_map(|w| w.strip_prefix('#')?.parse().ok()).unwrap_or_else(|| panic!("{out}"));
    let marked = format!("✉ #{id} user  {sent}");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, out, _) = history(&[]).await;
        if out.contains(&marked) {
            break;
        }
        assert!(Instant::now() < deadline, "the message never reached the history: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // A command after the message, to see the numbers stay with -c.
    let after = format!("{say} after-{}", std::process::id());
    h.cli(&["send-keys", "-t", &t, &after, "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let both = loop {
        let (_, out, _) = history(&[]).await;
        if out.contains(&after) {
            break out;
        }
        assert!(Instant::now() < deadline, "{out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    // Both, in order, numbered by their place in the history.
    let lines: Vec<&str> = both.lines().collect();
    let at = |s: &str| lines.iter().position(|l| l.ends_with(s)).unwrap_or_else(|| panic!("{s} in {both}"));
    assert!(at(&typed) < at(&marked) && at(&marked) < at(&after), "{both}");
    let number = |l: &str| l.split_whitespace().next().unwrap().parse::<usize>().unwrap();
    assert_eq!(number(lines[at(&marked)]), number(lines[at(&typed)]) + 1, "{both}");
    assert_eq!(number(lines[at(&after)]), number(lines[at(&marked)]) + 1, "{both}");
    // Only the commands: the message's line is not there, and the command
    // after it keeps its number.
    let (_, only, _) = history(&["-c"]).await;
    assert!(!only.contains('✉'), "{only}");
    assert!(only.lines().any(|l| l == lines[at(&typed)]) && only.lines().any(|l| l == lines[at(&after)]), "{only}");
    // -n: the last so many.
    let (_, last, _) = history(&["-n", "1"]).await;
    assert_eq!(last.trim_end(), lines.last().unwrap().trim_end());
    // Only the messages to this pane: one to another pane is not among them.
    h.cli(&["new-window", "-d", "-t", "s"]).await;
    h.cli(&["set-work-mode", "-t", "s:1", "ai"]).await;
    let (code, _, err) = h.cli(&["send-message", "--to", "s:1", "for-the-other-pane"]).await;
    assert_eq!(code, 0, "{err}");
    // From the event log, with how each went.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, msgs, _) = history(&["-m"]).await;
        let line = msgs.lines().find(|l| l.contains(&format!("#{id} ")));
        if line.is_some_and(|l| l.contains("user → shell") && l.contains(" done ") && l.ends_with(&sent)) {
            assert_eq!(msgs.lines().count(), 1, "{msgs}");
            break;
        }
        assert!(Instant::now() < deadline, "{msgs}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Not both at once; a pane with no shell history says what to use.
    let (code, _, err) = history(&["-c", "-m"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("not both"), "{err}");
    let (code, _, err) = h.cli(&["shell-history", "-t", "s:1"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("keeps no shell history") && err.contains("-m"), "{err}");
    // That pane's own messages are its own.
    let (code, out, _) = h.cli(&["shell-history", "-m", "-t", "s:1"]).await;
    assert_eq!(code, 0);
    assert!(out.lines().count() == 1 && out.trim_end().ends_with("for-the-other-pane"), "{out}");
    h.cli(&["kill-server"]).await;
}

/// `hints` (prefix F) labels paths, addresses and hashes; a label copies,
/// in capitals it opens (`hint-open` here, to see what it was given).
#[tokio::test(flavor = "multi_thread")]
async fn hints_copy_or_open_what_is_on_screen() {
    let h = Harness::start("hints").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "h"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let line = "src/server/mod.rs:6454:13 https://example.com/a af9af7e";
    c.type_str(&format!("echo {line}")).await;
    c.enter().await;
    c.wait_for("printed", |s| s.rows(0, COLS).any(|r| r.trim_end() == line)).await;
    // Labelled from the bottom up, one label per text: the hash a, the
    // address s, the path d, each over the start of its thing.
    let labelled = |s: &vt100::Screen| {
        s.rows(0, COLS).any(|r| r.trim_end() == "drc/server/mod.rs:6454:13 sttps://example.com/a af9af7e")
    };
    // Escape puts them away.
    c.prefix('F').await;
    c.wait_for("labels", labelled).await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("labels gone", |s| s.rows(0, COLS).any(|r| r.trim_end() == line)).await;
    // A label copies its thing (the path without its line and column); a
    // letter no label has before it is ignored, the labels staying up.
    c.prefix('F').await;
    c.wait_for("labels", labelled).await;
    c.type_str("zd").await;
    c.wait_for("copied", |s| s.contents().contains("copied src/server/mod.rs")).await;
    assert_eq!(h.cli(&["show-buffer"]).await.1.trim_end(), "src/server/mod.rs");
    // In capitals it opens: the path from the pane's directory, its line
    // and column, handed to hint-open.
    let (code, _, err) = h.cli(&["set", "-g", "hint-open", "set-buffer -b opened '{file}|{line}|{col}'"]).await;
    assert_eq!(code, 0, "{err}");
    c.prefix('F').await;
    c.wait_for("labels", labelled).await;
    c.key(b'D' as u16, 'D', SHIFT_PRESSED).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    let opened = loop {
        let (code, out, _) = h.cli(&["show-buffer", "-b", "opened"]).await;
        if code == 0 {
            break out.trim_end().to_string();
        }
        assert!(Instant::now() < deadline, "hint-open never ran");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let (file, rest) = opened.split_once('|').unwrap();
    assert_eq!(rest, "6454|13");
    assert!(
        std::path::Path::new(file).is_absolute() && file.replace('\\', "/").ends_with("src/server/mod.rs"),
        "{file}"
    );
    // A hash has nothing to open: in capitals it is copied all the same.
    c.prefix('F').await;
    c.wait_for("labels", labelled).await;
    c.key(b'A' as u16, 'A', SHIFT_PRESSED).await;
    c.wait_for("copied", |s| s.contents().contains("copied af9af7e")).await;
    assert_eq!(h.cli(&["show-buffer"]).await.1.trim_end(), "af9af7e");
    // Not over a list, where the labels could not be seen.
    c.prefix('w').await;
    c.wait_for("list", |s| s.contents().contains("q quit")).await;
    c.prefix('F').await;
    c.wait_for("refused", |s| s.contents().contains("close the list")).await;
    c.type_str("q").await;
    // From a script there is no screen to label.
    let (code, _, err) = h.cli(&["hints"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("not attached"), "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn copy_mode_search_finds_scrolled_off_lines() {
    let h = Harness::start("search").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "f"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // More output than fits, so the early lines are only in the scrollback.
    c.type_str(&count_to(60, "marker-")).await;
    c.enter().await;
    c.wait_for("output", |s| s.contents().contains("marker-60")).await;
    assert!(!c.text().contains("marker-3 "), "line 3 has scrolled away: {}", c.text());

    // prefix [ enters copy mode; ? searches back through the scrollback, as
    // tmux does (/ looks the other way, towards the newest line).
    c.prefix('[').await;
    c.type_str("?marker-3 ").await;
    c.enter().await;
    c.wait_for("found", |s| s.contents().contains("marker-3 ")).await;

    // n repeats the search further back; N turns around.
    c.type_str("n").await;
    c.wait_for("earlier hit", |s| s.contents().contains("marker-3 ")).await;
    c.type_str("?nothing-like-this").await;
    c.enter().await;
    c.wait_for("miss reported", |s| s.contents().contains("no match: nothing-like-this")).await;
    // Escape leaves copy mode; the pane is still usable.
    c.key(0x1B, '\x1b', 0).await;
    c.key(0x1B, '\x1b', 0).await;
    c.type_str("echo after-search").await;
    c.enter().await;
    let pane = h.wait_capture("f", "the echo after copy mode", |t| t.contains("after-search")).await;
    assert!(pane.contains("after-search"), "{pane}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pane_base_index_shifts_every_pane_number() {
    let h = Harness::start("panebase").await;
    h.cli(&["set", "-g", "pane-base-index", "1"]).await;
    h.cli(&["set", "-g", "base-index", "1"]).await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "b"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["split-window", "-h", "-t", "b"]).await;
    h.cli(&["split-window", "-v", "-t", "b"]).await;

    // Listed, targeted and formatted with the same numbers.
    let (_, out, _) = h.cli(&["list-panes", "-t", "b"]).await;
    let nums: Vec<&str> = out.lines().map(|l| l.split(':').next().unwrap()).collect();
    assert_eq!(nums, ["1", "2", "3"], "{out}");
    let (code, _, err) = h.cli(&["send-keys", "-t", "b:1.1", "echo first-pane", "Enter"]).await;
    assert_eq!(code, 0, "{err}");
    let text = h.wait_capture("b:1.1", "the echo", |t| t.contains("first-pane")).await;
    assert!(text.contains("first-pane"), "{text}");
    // Pane 0 no longer exists when the base is 1.
    let (code, _, err) = h.cli(&["send-keys", "-t", "b:1.0", "x"]).await;
    assert_eq!(code, 1, "pane 0 should be gone");
    assert_eq!(err, "no pane 0");
    let (_, out, _) = h.cli(&["display-message", "-p", "#P"]).await;
    assert_eq!(out.trim(), "3", "#P follows the base too: {out}");
    h.cli(&["kill-server"]).await;
}

/// `prefix-hint`: when the key after the prefix is late, a panel says what
/// each key does; the key then does it as ever and the panel goes. A key in
/// time never shows it, and `prefix-hint off` never does.
#[tokio::test(flavor = "multi_thread")]
async fn a_late_key_after_the_prefix_gets_a_panel() {
    let h = Harness::start("keyhint").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "k"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let panel = |s: &vt100::Screen| s.contents().contains("split side by side");
    // The prefix alone: after half a second, the panel, with the prefix on it.
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    c.wait_for("the panel", |s| panel(s) && s.contents().contains("C-b") && s.contents().contains("? every key")).await;
    // Its key does what it always did, and the panel goes.
    c.type_str("c").await;
    c.wait_for("the panel gone", |s| !panel(s)).await;
    h.wait_for_cli("a second window", &["list-windows", "-t", "k"], |_, out| out.lines().count() == 2).await;

    // On time: never before the delay, and two of three soon after it. The
    // server's second-long tick would draw it too, but only next to a tick:
    // three tries a third of a second apart cannot have two there, and one
    // slow frame under load is not a late panel.
    h.cli(&["set", "-g", "prefix-hint-delay", "200"]).await;
    let mut took = Vec::new();
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(333)).await;
        let t = Instant::now();
        c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
        c.wait_for("the panel", panel).await;
        took.push(t.elapsed());
        c.type_str("r").await;
        c.wait_for("the panel gone", |s| !panel(s)).await;
    }
    assert!(took.iter().all(|t| *t >= Duration::from_millis(180)), "a panel before the delay: {took:?}");
    let on_time = took.iter().filter(|t| **t < Duration::from_millis(360)).count();
    assert!(on_time >= 2, "the panel late: {took:?}");

    // A key in time: no panel, not even later. What the screen shows once a
    // change made after the delay arrived has every frame before it (the
    // current window's name: the status line always shows that one).
    let seen = |c: &Conn| panel(c.screen.screen());
    h.cli(&["set", "-g", "prefix-hint-delay", "300"]).await;
    c.prefix('p').await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    h.cli(&["rename-window", "-t", "k:0", "after-in-time"]).await;
    c.wait_for("the new name", |s| s.contents().contains("after-in-time")).await;
    assert!(!seen(&c), "a key in time showed the panel:\n{}", c.text());

    // Off: the prefix waits, and no panel comes.
    h.cli(&["set", "-g", "prefix-hint", "off"]).await;
    h.cli(&["set", "-g", "prefix-hint-delay", "0"]).await;
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    h.cli(&["rename-window", "-t", "k:0", "after-off"]).await;
    c.wait_for("the new name", |s| s.contents().contains("after-off")).await;
    assert!(!seen(&c), "off showed the panel:\n{}", c.text());
    // The prefix still waited: its key works.
    c.type_str("n").await;
    h.wait_for_cli("the next window after the prefix", &["list-windows", "-t", "k"], |_, out| {
        out.lines().any(|l| l.starts_with("1:") && l.contains("*"))
    })
    .await;
    h.cli(&["kill-server"]).await;
}

/// Many windows on an 80-column client: the right side (the machine, the
/// clock) stays whole; the windows around the current one fill the rest,
/// `<` and `>` where some are left out; a right side too long for the
/// current window gives way to it.
#[tokio::test(flavor = "multi_thread")]
async fn many_windows_leave_the_status_lines_right_side_whole() {
    let h = Harness::start("manywin").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "m", "-n", "window-00"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["set", "-g", "status-right", "RIGHT-END 12:34"]).await;
    for i in 1..12 {
        h.cli(&["new-window", "-d", "-t", "m:", "-n", &format!("window-{i:02}")]).await;
    }
    let status = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap();
    let shown = |row: &str| (0..12).filter(|i| row.contains(&format!("{i}:window-{i:02}"))).collect::<Vec<_>>();
    // The first window current: those after it, then `>`.
    h.wait_for_cli("twelve windows", &["list-windows", "-t", "m"], |_, out| out.lines().count() == 12).await;
    c.wait_for("the right side and the cut", |s| status(s).ends_with("RIGHT-END 12:34") && status(s).contains('>'))
        .await;
    let row = status(c.screen.screen());
    assert!(row.ends_with("RIGHT-END 12:34"), "{row:?}");
    assert!(row.contains("0:window-00*") && row.contains('>') && !row.contains('<'), "{row:?}");
    assert!(shown(&row).len() < 12, "{row:?}");
    // The last: `<`, those before it.
    h.cli(&["select-window", "-t", "m:11"]).await;
    c.wait_for("the last window current", |s| status(s).contains("11:window-11*")).await;
    let row = status(c.screen.screen());
    assert!(row.ends_with("RIGHT-END 12:34") && row.contains('<') && !row.contains('>'), "{row:?}");
    // One in the middle: both ends cut, the windows next to it shown.
    h.cli(&["select-window", "-t", "m:6"]).await;
    c.wait_for("a middle window current", |s| status(s).contains("6:window-06*")).await;
    let row = status(c.screen.screen());
    assert!(row.ends_with("RIGHT-END 12:34") && row.contains('<') && row.contains('>'), "{row:?}");
    assert!(shown(&row).contains(&5), "the one before it: {row:?}");
    // A right side too long for the current window gives way to it and
    // its marks, cut at its start.
    h.cli(&["set", "-g", "status-right", &format!("{}END", "x".repeat(90))]).await;
    c.wait_for("the long right side", |s| status(s).contains("xxxxxxxxxx")).await;
    let row = status(c.screen.screen());
    assert!(row.contains("<6:window-06*>") && row.contains(" …x") && row.ends_with("xEND"), "{row:?}");
    // A window left out that prints something: its side's mark reversed.
    // Every shell at its prompt first: one still starting (twelve start at
    // once, slowly on a busy machine) would print after activity is
    // watched, and mark its side too.
    h.cli(&["set", "-g", "status-right", "RIGHT-END 12:34"]).await;
    for i in 0..12 {
        h.wait_capture(&format!("m:{i}"), "every window's shell", |t| t.contains("keepane>")).await;
    }
    h.cli(&["set", "-g", "monitor-activity", "on"]).await;
    h.cli(&["send-keys", "-t", "m:11", "echo far-away", "Enter"]).await;
    let reversed = |s: &vt100::Screen, mark: char| {
        let row = status(s);
        row.char_indices().find(|(_, c)| *c == mark).is_some_and(|(i, _)| {
            let col = row[..i].chars().count() as u16;
            s.cell(ROWS - 1, col).is_some_and(|c| c.inverse())
        })
    };
    c.wait_for("> reversed for the window with activity", |s| reversed(s, '>')).await;
    assert!(!reversed(c.screen.screen(), '<'), "nothing waits before: {:?}", status(c.screen.screen()));
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn repeatable_keys_chain_without_the_prefix() {
    let h = Harness::start("repeat").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "r"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Three panes side by side: 0 | 1 | 2, with 2 active.
    c.prefix('%').await;
    c.wait_for("split", |s| s.contents().matches("keepane>").count() >= 2).await;
    c.prefix('%').await;
    c.wait_for("split again", |s| s.contents().matches("keepane>").count() >= 3).await;
    let active = |out: &str| out.lines().position(|l| l.contains("(active)")).unwrap();
    let (_, out, _) = h.cli(&["list-panes", "-t", "r"]).await;
    assert_eq!(active(&out), 2, "{out}");

    // prefix h, then a bare h: two panes left in one go.
    c.prefix('h').await;
    c.type_str("h").await;
    h.wait_list("r", "bare h repeated the binding", |out| active(out) == 0).await;

    // The window closes: after repeat-time a bare h is just text again.
    let (code, _, err) = h.cli(&["set", "-g", "repeat-time", "150"]).await;
    assert_eq!(code, 0, "{err}");
    c.prefix('l').await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    c.type_str("hhh").await;
    c.enter().await;
    // Typed text in the pane: the keys were all handled by then.
    let pane = h.wait_capture("r:0.1", "the typed text", |t| t.contains("hhh")).await;
    assert!(pane.contains("hhh"), "{pane}");
    let (_, out, _) = h.cli(&["list-panes", "-t", "r"]).await;
    assert_eq!(active(&out), 1, "the late h's must not move the pane: {out}");

    // repeat-time 0 turns it off entirely.
    h.cli(&["set", "-g", "repeat-time", "0"]).await;
    c.prefix('h').await;
    c.type_str("h").await;
    h.wait_list("r", "the prefixed h still moves", |out| active(out) == 0).await;
    let pane = h.wait_capture("r:0.0", "the second h as text", |t| t.contains("h")).await;
    assert!(pane.contains("h"), "{pane}");
    h.cli(&["kill-server"]).await;
}

/// `animation`: a frame flies to the pane the keys now go to (selecting a
/// pane, zooming, switching windows), then leaves the screen as it was; off,
/// there is none.
#[tokio::test(flavor = "multi_thread")]
async fn a_focus_frame_flies_to_where_the_keys_go() {
    let h = Harness::start("anim").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "a"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Slow enough to be caught between two looks at the screen, also on a
    // machine running the whole suite twice (Windows and Linux at once:
    // 1.5 seconds once went by unseen).
    h.cli(&["set", "-g", "animation-time", "4000"]).await;
    let corners = |s: &vt100::Screen| s.contents().matches(['╭', '╮', '╰', '╯']).count();
    c.prefix('%').await;
    c.wait_for("split", |s| s.contents().matches("keepane>").count() >= 2).await;
    // It moves: frame after frame while it lasts, not one now and then.
    c.prefix('h').await;
    // Counted over 3 of its 4 seconds: a machine running two whole suites
    // once drew fewer than 4 frames in the first second.
    let (t0, mut frames) = (Instant::now(), 0);
    while t0.elapsed() < Duration::from_millis(3000) {
        if let Ok(Ok(Some(ServerMsg::Output(b)))) =
            tokio::time::timeout(Duration::from_millis(100), read_frame::<_, ServerMsg>(&mut c.rd)).await
        {
            c.screen.process(&b);
            frames += 1;
        }
    }
    // Several frames, not one jump: how many a busy machine (the whole
    // suite at once) draws is not what this is about.
    assert!(frames >= 4, "a moving frame, {frames} frames in 3 seconds");
    c.wait_for("gone again", |s| corners(s) == 0).await;
    c.prefix('l').await;
    c.wait_for("back right", |s| corners(s) == 0).await;
    c.prefix('h').await;
    c.wait_for("select-pane", |s| corners(s) == 4).await;
    c.wait_for("gone again", |s| corners(s) == 0).await;
    // Zooming the left pane: the pane itself grows, its corners heading for
    // the window's, the left edge (on the window's edge) staying put, over
    // the right pane, which shows until it is covered.
    h.cli(&["send-keys", "-t", "a:0.1", "echo right-side-mark", "Enter"]).await;
    c.wait_for("the mark", |s| s.contents().contains("right-side-mark")).await;
    c.prefix('z').await;
    c.wait_for("growing over the right pane", |s| {
        corners(s) == 4 && s.contents().contains("right-side-mark") && s.cell(0, 0).is_some_and(|c| c.contents() == "╭")
    })
    .await;
    c.wait_for("grown", |s| corners(s) == 0 && !s.contents().contains("right-side-mark")).await;
    c.prefix('z').await;
    c.wait_for("unzoom", |s| corners(s) == 4).await;
    c.wait_for("gone again", |s| corners(s) == 0 && s.contents().contains("right-side-mark")).await;
    // Another window: the frame closes in on it.
    c.prefix('c').await;
    c.wait_for("new window", |s| corners(s) == 4).await;
    c.wait_for("gone again", |s| corners(s) == 0).await;
    // Off: nothing drawn, however long one looks.
    h.cli(&["set", "-g", "animation", "off"]).await;
    c.prefix('p').await;
    let t0 = Instant::now();
    let mut frames = 0;
    // Long enough for the new window to be drawn on a busy machine, shorter
    // than the 4-second animation it would be if `off` were not heeded.
    while t0.elapsed() < Duration::from_millis(2500) {
        if let Ok(Ok(Some(ServerMsg::Output(b)))) =
            tokio::time::timeout(Duration::from_millis(50), read_frame::<_, ServerMsg>(&mut c.rd)).await
        {
            c.screen.process(&b);
            frames += 1;
        }
        assert_eq!(corners(c.screen.screen()), 0, "no frame with animation off");
    }
    assert!(frames > 0, "the window did change");
    assert!(c.screen.screen().contents().matches("keepane>").count() >= 2, "back on the split window");
    h.cli(&["kill-server"]).await;
}

/// A zoom in motion when the ground moves under it: border rows above the
/// panes, the terminal resized half way, another pane closed half way, down
/// to a terminal too small for anything. The server goes on answering and
/// ends where it should.
#[tokio::test(flavor = "multi_thread")]
async fn a_zoom_in_motion_survives_what_happens_meanwhile() {
    let h = Harness::start("anim-edge").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "e"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Long enough to be caught in motion on a busy machine (see above).
    h.cli(&["set", "-g", "animation-time", "4000"]).await;
    h.cli(&["set", "-g", "pane-border-status", "top"]).await;
    h.cli(&["split-window", "-h", "-t", "e"]).await;
    h.cli(&["split-window", "-v", "-t", "e"]).await;
    let corners = |s: &vt100::Screen| s.contents().matches(['╭', '╮', '╰', '╯']).count();
    let zoomed =
        async || h.cli(&["display-message", "-p", "-t", "e", "#{window_zoomed_flag}"]).await.1.trim().to_string();
    // Border rows: the zoom starts and grows as usual.
    c.prefix('z').await;
    c.wait_for("zooming under border rows", |s| corners(s) == 4).await;
    // Resized half way: drawn at the new size, then settled there.
    c.send(ClientMsg::Resize { cols: 60, rows: 16 }).await;
    c.wait_for("settled after the resize", |s| corners(s) == 0).await;
    assert_eq!(zoomed().await, "1");
    // Unzooming, and the pane it grows out of closes half way.
    c.prefix('z').await;
    c.wait_for("unzooming", |s| corners(s) == 4).await;
    let (_, ids, _) = h.cli(&["list-panes", "-t", "e", "-F", "#{pane_id} #{pane_active}"]).await;
    let other = ids.lines().find(|l| l.ends_with(" 0")).unwrap().split(' ').next().unwrap().to_string();
    h.cli(&["set", "-g", "undo-kill-time", "0"]).await;
    assert_eq!(h.cli(&["kill-pane", "-t", &other]).await.0, 0);
    c.wait_for("settled with two panes", |s| corners(s) == 0).await;
    assert_eq!(h.cli(&["list-panes", "-t", "e"]).await.1.lines().count(), 2);
    // A terminal too small for anything, a zoom in motion in it.
    c.send(ClientMsg::Resize { cols: 3, rows: 2 }).await;
    c.prefix('z').await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.send(ClientMsg::Resize { cols: 80, rows: 24 }).await;
    c.wait_for("settled at 80x24", |s| corners(s) == 0 && s.contents().contains("keepane>")).await;
    assert_eq!(h.cli(&["display-message", "-p", "ok"]).await.1.trim(), "ok", "the server still answers");
    h.cli(&["kill-server"]).await;
}

/// `resize-pane -Z -t pane` zooms that pane, which becomes the window's
/// pane (as in tmux); without `-t` it zooms the window's pane, as before;
/// zoomed, it unzooms whatever it names; a window of one pane never zooms.
#[tokio::test(flavor = "multi_thread")]
async fn zooming_a_named_pane_makes_it_the_windows_pane() {
    let h = Harness::start("zoom-t").await;
    h.cli(&["new", "-d", "-s", "z"]).await;
    h.cli(&["split-window", "-h", "-d", "-t", "z:0"]).await;
    let (p0, p1) = (pane_id(&h, "z:0.0").await, pane_id(&h, "z:0.1").await);
    let state = async || h.cli(&["display-message", "-p", "-t", "z", "#{window_zoomed_flag} #{pane_id}"]).await.1;
    assert_eq!(state().await.trim(), format!("0 %{p0}"));
    h.cli(&["resize-pane", "-Z"]).await;
    assert_eq!(state().await.trim(), format!("1 %{p0}"), "no -t: the window's pane");
    h.cli(&["resize-pane", "-Z"]).await;
    assert_eq!(state().await.trim(), format!("0 %{p0}"));
    assert_eq!(h.cli(&["resize-pane", "-Z", "-t", &format!("%{p1}")]).await.0, 0);
    assert_eq!(state().await.trim(), format!("1 %{p1}"), "-t: that pane, zoomed and the window's");
    h.cli(&["resize-pane", "-Z", "-t", &format!("%{p0}")]).await;
    assert_eq!(state().await.trim(), format!("0 %{p1}"), "zoomed: unzoomed, the pane kept");
    h.cli(&["select-pane", "-l"]).await;
    assert_eq!(state().await.trim(), format!("0 %{p0}"), "the pane before is the last one");
    h.cli(&["new-window", "-d", "-t", "z"]).await;
    let alone = pane_id(&h, "z:1.0").await;
    assert_eq!(h.cli(&["resize-pane", "-Z", "-t", &format!("%{alone}")]).await.0, 0);
    assert_eq!(ask_pane(&h, alone, "#{window_zoomed_flag}").await, "0", "one pane: nothing to zoom");
    assert_eq!(state().await.trim(), format!("0 %{p0}"));
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn zoomed_pane_still_navigates_by_direction() {
    let h = Harness::start("zoom-nav").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "z"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix('%').await; // left | right, the right one active
    c.wait_for("split", |s| s.contents().matches("keepane>").count() >= 2).await;
    c.prefix('z').await; // zoom the right pane
    c.wait_for("Z flag", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}*Z"))).await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "z"]).await;
    assert!(out.lines().nth(1).unwrap().contains("[80x23]"), "zoomed pane fills the window: {out}");
    // The hidden pane keeps running at its own size; it is not 0x0.
    assert!(out.lines().next().unwrap().contains("[40x23]"), "hidden pane keeps its size: {out}");
    h.cli(&["send-keys", "-t", "z:0.0", "echo hidden-alive", "Enter"]).await;
    let hidden = h.wait_capture("z:0.0", "the hidden pane's echo", |t| t.contains("hidden-alive")).await;
    assert!(hidden.contains("hidden-alive"), "{hidden}");

    // The whole point: h moves to the left pane instead of "no such pane",
    // and the zoom goes with it (`keep-zoom`, the default): the left pane
    // now fills the window.
    let status = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap();
    c.prefix('h').await;
    c.wait_for("the left pane, zoomed", |s| {
        status(s).contains(&format!("0:{SH}*Z")) && s.contents().contains("hidden-alive")
    })
    .await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "z"]).await;
    let first = out.lines().next().unwrap();
    assert!(first.contains("(active)") && first.contains("[80x23]"), "left pane active, filling the window: {out}");
    assert!(!c.text().contains("no such pane"), "{}", c.text());

    // display-panes and a number: the same, the zoom follows.
    // Zoomed, every pane still shows its number, where it would be; under
    // it a named pane's name and mode, a pane with no name its mode.
    let right = h.cli(&["list-panes", "-t", "z", "-F", "#{pane_id}"]).await.1.lines().nth(1).unwrap().to_string();
    assert_eq!(h.cli(&["rename-pane", "-t", &right, "tests"]).await.0, 0);
    c.prefix('q').await;
    let blocks = |s: &vt100::Screen, from: u16, to: u16| {
        (0..ROWS - 1)
            .flat_map(|y| (from..to).map(move |x| (y, x)))
            .filter(|&(y, x)| s.cell(y, x).is_some_and(|c| c.contents() == "█"))
            .count()
    };
    c.wait_for("both numbers, the name under the right one", |s| {
        blocks(s, 0, 40) > 0
            && blocks(s, 41, 80) > 0
            && s.rows(41, 39).any(|r| r.trim() == "%tests · normal")
            && s.rows(0, 40).any(|r| r.trim() == "normal")
    })
    .await;
    c.key(b'1' as u16, '1', 0).await;
    c.wait_for("the right pane, zoomed", |s| {
        status(s).contains(&format!("0:{SH}*Z")) && !s.contents().contains("hidden-alive")
    })
    .await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "z"]).await;
    assert!(out.lines().nth(1).unwrap().contains("(active)"), "right pane is active: {out}");
    // Going to a pane from outside (a notification's button, the task
    // board's Enter) does the same, and shows the pane gone to, not the
    // one left.
    let (_, ids, _) = h.cli(&["list-panes", "-t", "z", "-F", "#{pane_id}"]).await;
    let left = ids.lines().next().unwrap().trim_start_matches('%').to_string();
    assert_eq!(h.cli(&["focus-pane", &format!("%{left}")]).await.0, 0);
    c.wait_for("the left pane, zoomed, on screen", |s| {
        status(s).contains(&format!("0:{SH}*Z")) && s.contents().contains("hidden-alive")
    })
    .await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "z"]).await;
    assert!(out.lines().next().unwrap().contains("[80x23]"), "{out}");
    c.prefix('l').await;
    c.wait_for("back right", |s| status(s).contains(&format!("0:{SH}*Z")) && !s.contents().contains("hidden-alive"))
        .await;
    // Only z itself undoes the zoom.
    c.prefix('z').await;
    c.wait_for("unzoomed", |s| status(s).contains(&format!("0:{SH}*")) && !status(s).contains("*Z")).await;

    // keep-zoom off: selecting unzooms, as tmux does.
    h.cli(&["set", "-g", "keep-zoom", "off"]).await;
    c.prefix('z').await;
    c.wait_for("Z flag again", |s| status(s).contains(&format!("0:{SH}*Z"))).await;
    c.prefix('h').await;
    c.wait_for("unzoomed by moving", |s| status(s).contains(&format!("0:{SH}*")) && !status(s).contains("*Z")).await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "z"]).await;
    assert!(out.lines().next().unwrap().contains("(active)"), "left pane is active: {out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn list_keys_is_reproducible_across_servers() {
    // Two independent servers (different HashMap seeds) must print the key
    // table byte-for-byte identically.
    let a = Harness::start("repro-a").await;
    let b = Harness::start("repro-b").await;
    let (_, ka, _) = a.cli(&["list-keys"]).await;
    let (_, kb, _) = b.cli(&["list-keys"]).await;
    assert_eq!(ka, kb);
    assert!(ka.lines().count() >= 40, "{}", ka.lines().count());
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_protocol_version_is_rejected() {
    let h = Harness::start("proto").await;
    let mut c = h.connect().await;
    c.send(ClientMsg::Command {
        version: 999,
        argv: vec!["ls".into()],
        cwd: String::new(),
        cols: 80,
        rows: 24,
        interactive: false,
        pane_env: None,
    })
    .await;
    match c.next().await {
        ServerMsg::Error(e) => assert!(e.contains("protocol mismatch"), "{e}"),
        other => panic!("{other:?}"),
    }
    // Server without sessions keeps running; kill it explicitly.
    let (code, _, _) = h.cli(&["kill-server"]).await;
    assert_eq!(code, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn send_keys_dash_x_drives_copy_mode() {
    let h = Harness::start("sendx").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "x"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("x:0", "shell prompt", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "x:0", "echo alpha beta gamma", "Enter"]).await;
    h.wait_capture("x:0", "echo output", |t| t.matches("alpha beta gamma").count() >= 2).await;

    // The copy-mode commands work on the pane named by -t, with no client
    // attached anywhere: search back to the word, select it, copy it.
    for argv in [
        vec!["send-keys", "-t", "x:0", "-X", "search-backward", "alpha"],
        vec!["send-keys", "-t", "x:0", "-X", "begin-selection"],
        vec!["send-keys", "-t", "x:0", "-X", "next-word-end"],
        vec!["send-keys", "-t", "x:0", "-X", "copy-selection"],
    ] {
        let (code, _, err) = h.cli(&argv).await;
        assert_eq!(code, 0, "{argv:?}: {err}");
    }
    let (_, out, _) = h.cli(&["show-buffer"]).await;
    assert_eq!(out.trim_end(), "alpha", "send-keys -X copied the searched word: {out:?}");

    // An unknown copy command is refused instead of being ignored.
    let (code, _, err) = h.cli(&["send-keys", "-t", "x:0", "-X", "fly-to-the-moon"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("unknown command 'fly-to-the-moon'"), "{err}");
    h.cli(&["kill-server"]).await;
}

/// vi's keys in copy mode, typed as a keyboard sends them (Shift held for
/// `V`, `F`, `$`): `f` and `;` jump along the row, `$` stops on the last
/// character, `V` copies the whole line, `t` and `F` stop next to and on
/// a character; and tmux's names for the jumps, from a script.
#[tokio::test(flavor = "multi_thread")]
async fn vi_keys_jump_and_select_lines_in_copy_mode() {
    const VK_4: u16 = 0x34;
    const VK_OEM_1: u16 = 0xBA;
    const VK_OEM_PERIOD: u16 = 0xBE;
    let h = Harness::start("vikeys").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "v"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "v:0", "echo alpha.beta.gamma", "Enter"]).await;
    h.wait_capture("v:0", "echo output", |t| t.matches("alpha.beta.gamma").count() >= 2).await;
    let buffer_is = async |want: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let out = h.cli(&["show-buffer"]).await.1;
            if out.trim_end() == want {
                return;
            }
            assert!(Instant::now() < deadline, "buffer {out:?}, waiting for {want:?}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    // Copy mode on the output line's first column: back to the nearest
    // `gamma` (the output, under the command that printed it), then `0`.
    let to_output = async |c: &mut Conn| {
        c.prefix('[').await;
        c.type_str("?gamma").await;
        c.enter().await;
        c.type_str("0").await;
    };
    // alpha.beta.gamma: the dots are columns 5 and 10, g is 11.
    to_output(&mut c).await;
    c.type_str("f").await;
    c.key(VK_OEM_PERIOD, '.', 0).await;
    c.key(VK_OEM_1, ';', 0).await;
    c.type_str("v").await;
    c.key(VK_4, '$', SHIFT_PRESSED).await;
    c.enter().await;
    buffer_is(".gamma").await;
    // V: the whole line, wherever the cursor is on it.
    to_output(&mut c).await;
    c.type_str("ll").await;
    c.key(b'V' as u16, 'V', SHIFT_PRESSED).await;
    c.enter().await;
    buffer_is("alpha.beta.gamma").await;
    // t stops short of the g (the dot), F goes back onto the a before it.
    to_output(&mut c).await;
    c.type_str("tgv").await;
    c.key(b'F' as u16, 'F', SHIFT_PRESSED).await;
    c.type_str("a").await;
    c.enter().await;
    buffer_is("a.").await;
    // From a script, by tmux's names: every step through the command line,
    // in order (keys from the client would race them).
    for argv in [
        vec!["copy-mode", "-t", "v:0"],
        vec!["send-keys", "-t", "v:0", "-X", "search-backward", "gamma"],
        vec!["send-keys", "-t", "v:0", "-X", "start-of-line"],
        vec!["send-keys", "-t", "v:0", "-X", "jump-forward", "b"],
        vec!["send-keys", "-t", "v:0", "-X", "begin-selection"],
        vec!["send-keys", "-t", "v:0", "-X", "jump-to-forward", "g"],
        vec!["send-keys", "-t", "v:0", "-X", "copy-selection"],
    ] {
        let (code, _, err) = h.cli(&argv).await;
        assert_eq!(code, 0, "{argv:?}: {err}");
    }
    buffer_is("beta.").await;
    let (code, _, err) = h.cli(&["send-keys", "-t", "v:0", "-X", "jump-forward"]).await;
    assert!(code != 0 && err.contains("which character"), "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn remain_on_exit_keeps_the_pane_and_history_survives_resume() {
    let h = Harness::start("remain").await;
    let (code, _, err) = h.cli(&["set", "-g", "remain-on-exit", "on"]).await;
    assert_eq!(code, 0, "{err}");
    // A second session keeps the server alive while "r" is killed below.
    h.cli(&["new", "-d", "-s", "keeper"]).await;
    h.cli(&["new", "-d", "-s", "r"]).await;
    h.wait_capture("r:0", "shell prompt", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "r:0", "echo keepme-42", "Enter"]).await;
    // The output line itself, not the typed command that also says it.
    h.wait_capture("r:0", "output", |t| t.lines().any(|l| l.trim() == "keepme-42")).await;

    // save-history: the pane's text goes into the saved file...
    let (code, _, err) = h.cli(&["save-session", "-t", "r"]).await;
    assert_eq!(code, 0, "{err}");
    let file = std::fs::read_dir(&h.sessions_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .find(|t| t.contains("\"name\": \"r\""))
        .expect("a saved file for r");
    assert!(file.contains("keepme-42"), "the pane output is saved: {file}");

    // ...and comes back on the screen when the session is resumed.
    h.cli(&["kill-session", "-t", "r"]).await;
    let (code, _, err) = h.cli(&["resume", "r"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("r:0", "the restored output", |t| t.contains("keepme-42")).await;
    // The replayed history holds the prompts that were saved; the shell is
    // up when one more appears. Typing before that can be lost while the
    // shell starts.
    let saved_prompts = file.matches("keepane>").count();
    h.wait_capture("r:0", "the restored shell", |t| t.matches("keepane>").count() > saved_prompts).await;

    // The shell exits; with remain-on-exit the pane, the window and the
    // session all stay, and the pane says what happened.
    h.cli(&["send-keys", "-t", "r:0", "exit", "Enter"]).await;
    let pane = h.wait_capture("r:0", "the exit note", |t| t.contains("exited with")).await;
    assert!(pane.contains("keepme-42"), "the output is still there: {pane}");
    let (code, out, _) = h.cli(&["ls"]).await;
    assert_eq!(code, 0);
    assert!(out.lines().any(|l| l.starts_with("r: 1 windows")), "the session outlives its shell: {out}");
    let (_, msgs, _) = h.cli(&["show-messages"]).await;
    assert!(msgs.contains("exited with"), "the exit is logged: {msgs}");

    // respawn-pane starts the shell again in the same pane.
    let (code, _, err) = h.cli(&["respawn-pane", "-t", "r:0"]).await;
    assert_eq!(code, 0, "{err}");
    // The old text (prompts included) may still be on the screen: the new
    // shell is up when the last line is a prompt again, not the exit note.
    h.wait_capture("r:0", "a fresh prompt", |t| {
        t.lines().rev().find(|l| !l.trim().is_empty()).is_some_and(|l| l.trim() == "keepane>")
    })
    .await;
    // ...with the pane environment a new pane gets, so `keepane` inside it
    // still talks to this server (respawn used to pass set-environment only).
    let line = format!("echo KEEPANE={} PANE={}", var("KEEPANE"), var("KEEPANE_PANE"));
    h.cli(&["send-keys", "-t", "r:0", &line, "Enter"]).await;
    // The typed line still names the variables; the output line has the real values.
    let want = format!("KEEPANE={} PANE=", h.socket);
    h.wait_capture("r:0", "the socket name and pane id from inside", |t| {
        t.lines().any(|l| l.strip_prefix(&want).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit())))
    })
    .await;
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn move_window_between_sessions() {
    let h = Harness::start("movew").await;
    h.cli(&["new", "-d", "-s", "a"]).await;
    h.cli(&["new", "-d", "-s", "b"]).await;
    h.cli(&["new-window", "-d", "-t", "a", "-n", "travels"]).await;
    let (_, out, _) = h.cli(&["list-windows", "-t", "a"]).await;
    assert_eq!(out.lines().count(), 2, "{out}");

    // b is looking at its only window; the arrival must not steal that.
    h.cli(&["new-window", "-t", "b", "-n", "watched"]).await;
    let (_, before, _) = h.cli(&["list-windows", "-t", "b"]).await;
    assert!(before.lines().any(|l| l.contains("watched*")), "{before}");

    let (code, _, err) = h.cli(&["move-window", "-s", "a:1", "-t", "b:0"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, a, _) = h.cli(&["list-windows", "-t", "a"]).await;
    assert_eq!(a.lines().count(), 1, "the window left a: {a}");
    let (_, b, _) = h.cli(&["list-windows", "-t", "b"]).await;
    assert_eq!(b.lines().count(), 3, "and arrived in b: {b}");
    assert!(b.lines().next().unwrap().contains("travels"), "at the index asked for: {b}");
    assert!(b.lines().any(|l| l.contains("watched*")), "b still looks at the same window: {b}");
    assert!(!b.lines().next().unwrap().contains('*'), "the newcomer is not made current: {b}");
    h.cli(&["kill-window", "-t", "b:2"]).await;

    // Moving the last window of a session takes the session with it.
    let (code, _, err) = h.cli(&["move-window", "-s", "a:0", "-t", "b:2"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["ls"]).await;
    assert_eq!(out.lines().count(), 1, "only b is left: {out}");
    assert!(out.starts_with("b: 3 windows"), "{out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn choose_client_detaches_the_one_picked() {
    let h = Harness::start("chooseclient").await;
    let mut a = h.connect().await;
    a.attach(&["new", "-s", "c"]).await;
    a.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let mut b = h.connect().await;
    b.attach(&["attach", "-t", "c"]).await;
    b.wait_for("prompt", |s| s.contents().contains("keepane>")).await;

    a.prefix('D').await;
    a.wait_for("client list", |s| {
        let t = s.contents();
        t.contains("[1/2] j/k move") && t.matches("client-").count() == 2
    })
    .await;
    // The first line is this client; j moves to the other one and Enter
    // detaches it, leaving us attached.
    a.type_str("j").await;
    a.wait_for("second client", |s| s.contents().contains("[2/2]")).await;
    a.enter().await;
    assert_eq!(b.wait_detached().await, "detached");
    a.wait_for("picker gone", |s| !s.contents().contains("j/k move")).await;
    let (_, out, _) = h.cli(&["list-clients"]).await;
    assert_eq!(out.lines().count(), 1, "one client left: {out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pipe_pane_copies_pane_output_into_a_command() {
    let h = Harness::start("pipe").await;
    h.cli(&["new", "-d", "-s", "p"]).await;
    h.wait_capture("p:0", "shell prompt", |t| t.contains("keepane>")).await;
    let out_file = std::env::temp_dir().join(format!("keepane-pipe-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&out_file);
    let cmd = if cfg!(windows) {
        format!("$input | Set-Content -Path '{}'", out_file.display())
    } else {
        format!("cat > '{}'", out_file.display())
    };
    let (code, _, err) = h.cli(&["pipe-pane", "-t", "p:0", &cmd]).await;
    assert_eq!(code, 0, "{err}");

    h.cli(&["send-keys", "-t", "p:0", "echo piped-hello", "Enter"]).await;
    h.wait_capture("p:0", "output", |t| t.contains("piped-hello")).await;
    // No command stops the pipe, which closes the command's input and makes
    // it write the file.
    let (code, _, err) = h.cli(&["pipe-pane", "-t", "p:0"]).await;
    assert_eq!(code, 0, "{err}");

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if std::fs::read_to_string(&out_file).is_ok_and(|t| t.contains("piped-hello")) {
            break;
        }
        assert!(Instant::now() < deadline, "pipe-pane never wrote {}", out_file.display());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let _ = std::fs::remove_file(&out_file);
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn wait_for_channels_signal_and_lock() {
    let h = Harness::start("waitfor").await;
    // A client waiting on a channel gets its answer when another signals it.
    let mut w = h.connect().await;
    w.command(&["wait-for", "chan"], false).await;
    let (code, _, err) = h.cli(&["wait-for", "-S", "chan"]).await;
    assert_eq!(code, 0, "{err}");
    match w.next().await {
        ServerMsg::Done { code } => assert_eq!(code, 0),
        other => panic!("waiting client: {other:?}"),
    }

    // A signal with nobody waiting is remembered for the next waiter.
    h.cli(&["wait-for", "-S", "later"]).await;
    let (code, _, err) = h.cli(&["wait-for", "later"]).await;
    assert_eq!(code, 0, "a remembered signal returns at once: {err}");

    // Lock, queue behind it, hand it over.
    let (code, _, err) = h.cli(&["wait-for", "-L", "mutex"]).await;
    assert_eq!(code, 0, "{err}");
    let mut l = h.connect().await;
    l.command(&["wait-for", "-L", "mutex"], false).await;
    let (code, _, err) = h.cli(&["wait-for", "-U", "mutex"]).await;
    assert_eq!(code, 0, "{err}");
    match l.next().await {
        ServerMsg::Done { code } => assert_eq!(code, 0),
        other => panic!("locker: {other:?}"),
    }
    // Unlocking a channel nobody holds says so.
    let (code, _, err) = h.cli(&["wait-for", "-U", "free"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("not locked"), "{err}");
    let (code, _, err) = h.cli(&["wait-for", "-L", "-S", "x"]).await;
    assert_eq!(code, 1, "exclusive flags are refused: {err}");
    h.cli(&["kill-server"]).await;
}

/// `wait-output` holds a client until the pane prints one of its texts and
/// answers with that line. What the pane held before does not count (-a
/// takes it); -w gives up; the pane ending, or going, ends the wait.
#[tokio::test(flavor = "multi_thread")]
async fn wait_output_holds_a_client_until_a_pane_prints() {
    let h = Harness::start("waitout").await;
    h.cli(&["set", "-g", "undo-kill-time", "0"]).await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "w"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("w:0", "prompt", |s| s.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "w:0", "echo old-marker", "Enter"]).await;
    h.wait_capture("w:0", "the echo", |s| s.matches("old-marker").count() >= 2).await;

    let (code, out, err) = h.cli(&["wait-output", "-a", "-t", "w:0", "old-marker"]).await;
    assert_eq!((code, out.contains("old-marker")), (0, true), "-a: what is there counts: {out} {err}");
    let (code, _, err) = h.cli(&["wait-output", "-w", "1", "-t", "w:0", "old-marker"]).await;
    assert_eq!(code, 1, "without -a it is old");
    assert!(err.contains("timed out: 'old-marker' not seen in %"), "{err}");

    // The sum is printed, not typed: only the output holds it.
    let mut w = h.connect().await;
    w.command(&["wait-output", "-t", "w:0", "never-printed", "4123"], false).await;
    assert!(tokio::time::timeout(Duration::from_millis(500), w.next()).await.is_err(), "answered before any output");
    let sum = if cfg!(windows) { "set /a 4100+23" } else { "echo $((4100+23))" };
    h.cli(&["send-keys", "-t", "w:0", sum, "Enter"]).await;
    match w.next().await {
        ServerMsg::Text(t) => assert_eq!(t.trim(), "4123"),
        other => panic!("waiting client: {other:?}"),
    }
    assert!(matches!(w.next().await, ServerMsg::Done { code: 0 }));

    // -i: any case.
    let mut w = h.connect().await;
    w.command(&["wait-output", "-i", "-t", "w:0", "shout"], false).await;
    assert!(tokio::time::timeout(Duration::from_millis(300), w.next()).await.is_err(), "answered at once");
    let shout = if cfg!(windows) { "echo SH^OUT" } else { "echo SH''OUT" };
    h.cli(&["send-keys", "-t", "w:0", shout, "Enter"]).await;
    match w.next().await {
        ServerMsg::Text(t) => assert_eq!(t.trim(), "SHOUT"),
        other => panic!("-i: {other:?}"),
    }

    // The pane's program ends: so does the wait.
    h.cli(&["new-window", "-d", "-t", "w"]).await;
    h.wait_capture("w:1", "prompt", |s| s.contains("keepane>")).await;
    let mut w = h.connect().await;
    w.command(&["wait-output", "-t", "w:1", "never-printed"], false).await;
    // Waiting (its connection is not the one that ends the pane).
    assert!(tokio::time::timeout(Duration::from_millis(300), w.next()).await.is_err(), "answered at once");
    h.cli(&["send-keys", "-t", "w:1", "exit", "Enter"]).await;
    match w.next().await {
        ServerMsg::Error(e) => assert!(e.contains("exited with 0; 'never-printed' not seen"), "{e}"),
        other => panic!("ended pane: {other:?}"),
    }
    // The pane is killed: the wait ends within the second.
    h.cli(&["new-window", "-d", "-t", "w"]).await;
    let mut w = h.connect().await;
    w.command(&["wait-output", "-t", "w:1", "never-printed"], false).await;
    assert!(tokio::time::timeout(Duration::from_millis(300), w.next()).await.is_err(), "answered at once");
    h.cli(&["kill-pane", "-t", "w:1"]).await;
    match tokio::time::timeout(Duration::from_secs(5), w.next()).await {
        Ok(ServerMsg::Error(e)) => assert!(e.contains("is gone"), "{e}"),
        other => panic!("killed pane: {other:?}"),
    }
    // A pane whose program has already ended (kept by remain-on-exit) says
    // so at once.
    h.cli(&["set", "-g", "remain-on-exit", "on"]).await;
    h.cli(&["new-window", "-d", "-t", "w"]).await;
    h.wait_capture("w:1", "prompt", |s| s.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "w:1", "exit", "Enter"]).await;
    h.wait_capture("w:1", "the end", |s| s.contains("exited with")).await;
    let (code, _, err) = h.cli(&["wait-output", "-t", "w:1", "never-printed"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("exited with 0; 'never-printed' not seen"), "{err}");
    let (code, _, err) = h.cli(&["wait-output", "-t", "nowhere", "x"]).await;
    assert_eq!(code, 1, "{err}");

    // The server exiting answers every client still waiting: on a pane's
    // output, on a channel, on an inbox.
    let mut out = h.connect().await;
    out.command(&["wait-output", "-t", "w:0", "never-printed"], false).await;
    let mut chan = h.connect().await;
    chan.command(&["wait-for", "never-signalled"], false).await;
    let mut inbox = h.connect().await;
    inbox.command(&["read-message", "-t", "w:0", "-w", "60"], false).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.cli(&["kill-server"]).await;
    for (what, c, says) in [
        ("wait-output", &mut out, "is gone"),
        ("wait-for", &mut chan, "exiting"),
        ("read-message", &mut inbox, "exiting"),
    ] {
        match tokio::time::timeout(Duration::from_secs(5), c.next()).await {
            Ok(ServerMsg::Error(e)) => assert!(e.contains(says), "{what}: {e}"),
            other => panic!("{what}: {other:?}"),
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn display_menu_runs_an_entry_by_key_and_by_enter() {
    let h = Harness::start("menu").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "m"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;

    // prefix > is the pane menu; `h` splits the window horizontally.
    c.prefix('>').await;
    c.wait_for("menu", |s| s.contents().contains("Split horizontally")).await;
    let text = c.text();
    assert!(text.contains("╭─ pane 0 ─"), "the title on the box: {text}");
    assert!(text.contains(" Split horizontally") && text.contains(" Kill "), "{text}");
    let row = text.lines().find(|l| l.contains("Split horizontally")).unwrap();
    assert!(row.trim_end().ends_with("h  │"), "the key at the right: {row:?}");
    c.type_str("h").await;
    c.wait_for("two panes", |s| s.contents().matches("keepane>").count() >= 2).await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "m:0"]).await;
    assert_eq!(out.lines().count(), 2, "{out}");

    // G lands on the last entry that can be picked (the separators are
    // skipped), and Enter runs it: kill-pane leaves one pane.
    c.prefix('>').await;
    c.wait_for("menu again", |s| s.contents().contains("Split horizontally")).await;
    c.key(b'G' as u16, 'G', SHIFT_PRESSED).await;
    c.enter().await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, out, _) = h.cli(&["list-panes", "-t", "m:0"]).await;
        if out.lines().count() == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "Enter on the last entry did not kill a pane: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Escape closes a menu without running anything.
    c.prefix('>').await;
    c.wait_for("menu", |s| s.contents().contains("Split horizontally")).await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("menu gone", |s| !s.contents().contains("Split horizontally")).await;
    let (_, out, _) = h.cli(&["list-panes", "-t", "m:0"]).await;
    assert_eq!(out.lines().count(), 1, "{out}");

    // A click on an item in the box picks it; Enter runs it.
    c.prefix('>').await;
    c.wait_for("menu", |s| s.contents().contains("Split vertically")).await;
    let text = c.text();
    let (y, row) = text.lines().enumerate().find(|(_, l)| l.contains("Split vertically")).unwrap();
    let x = row.chars().take_while(|c| *c != 'S').count() as i16;
    c.send(ClientMsg::Mouse(MouseRecord { x, y: y as i16, buttons: 1, ctrl: 0, flags: 0 })).await;
    c.send(ClientMsg::Mouse(MouseRecord { x, y: y as i16, buttons: 0, ctrl: 0, flags: 0 })).await;
    c.wait_for("the clicked item picked", |s| s.rows(0, COLS).any(|l| l.contains("▌ Split vertically"))).await;
    c.enter().await;
    c.wait_for("split", |s| s.contents().matches("keepane>").count() >= 2).await;
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn display_popup_takes_the_keys_and_closes_with_its_command() {
    let h = Harness::start("popup").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "pop"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;

    c.prefix(':').await;
    c.type_str(&format!("display-popup -E {}", shell_line("pip"))).await;
    c.enter().await;
    c.wait_for("popup", |s| s.contents().contains("pip>")).await;
    assert!(c.text().contains('╭'), "the popup has a border: {}", c.text());

    // Keys go to the popup's program, not to the pane behind it.
    c.type_str("echo inside-popup").await;
    c.enter().await;
    c.wait_for("popup output", |s| s.contents().contains("inside-popup")).await;
    let pane = h.cli(&["capture-pane", "-p", "-t", "pop:0"]).await.1;
    assert!(!pane.contains("inside-popup"), "the pane behind is untouched: {pane}");

    // -E: the box goes away when the command does.
    c.type_str("exit").await;
    c.enter().await;
    c.wait_for("popup closed", |s| !s.contents().contains("pip>")).await;
    // The pane behind still takes keys afterwards.
    c.type_str("echo after-popup").await;
    c.enter().await;
    h.wait_capture("pop:0", "the echo after the popup", |t| t.contains("after-popup")).await;
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn alerts_flag_background_windows() {
    let h = Harness::start("alerts").await;
    let (code, _, err) = h.cli(&["set", "-g", "monitor-activity", "on"]).await;
    assert_eq!(code, 0, "{err}");
    // A short right side: both windows on the line, whatever the length of
    // the folder the machine runs the tests in (macOS: /private/var/…).
    h.cli(&["set", "-g", "status-right", "R"]).await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "al"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix('c').await;
    c.wait_for("window 1", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("1:{SH}*"))).await;
    h.wait_capture("al:1", "second shell", |t| t.contains("keepane>")).await;

    // Output in the window nobody is looking at raises the activity flag.
    h.cli(&["send-keys", "-t", "al:0", "echo background-noise", "Enter"]).await;
    // The flag shows up in the status line and in list-windows, after the
    // "last window" mark, as tmux orders them.
    c.wait_for("activity flag", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("0:{SH}-#")))
        .await;
    let (_, out, _) = h.cli(&["list-windows", "-t", "al"]).await;
    assert!(out.lines().next().is_some_and(|l| l.contains(&format!("{SH}-#"))), "{out}");

    // prefix M-n goes to the window with the alert; looking at it clears it.
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    c.key(b'N' as u16, 'n', LEFT_ALT_PRESSED).await;
    c.wait_for("switched and cleared", |s| {
        let status = s.rows(0, COLS).nth(ROWS as usize - 1).unwrap();
        status.contains(&format!("0:{SH}*")) && !status.contains(&format!("0:{SH}#"))
    })
    .await;
    // With no alert left, the key says so instead of moving.
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    c.key(b'N' as u16, 'n', LEFT_ALT_PRESSED).await;
    c.wait_for("no alert message", |s| s.contents().contains("no window with an alert")).await;

    // The same in a session nobody is attached to: the flag goes up on the
    // background window and comes down when that window becomes current,
    // with no client to do the looking.
    h.cli(&["new", "-d", "-s", "far"]).await;
    h.cli(&["new-window", "-t", "far"]).await;
    h.wait_capture("far:1", "second shell", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "far:0", "echo quiet-noise", "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, out, _) = h.cli(&["list-windows", "-t", "far"]).await;
        if out.lines().next().is_some_and(|l| l.contains('#')) {
            break;
        }
        assert!(Instant::now() < deadline, "no flag in a detached session: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["select-window", "-t", "far:0"]).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, out, _) = h.cli(&["list-windows", "-t", "far"]).await;
        if out.lines().next().is_some_and(|l| !l.contains('#')) {
            assert!(out.lines().next().unwrap().contains(&format!("{SH}*")), "{out}");
            break;
        }
        assert!(Instant::now() < deadline, "the current window kept a stale flag: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn spread_layout_and_capture_with_colours() {
    let h = Harness::start("spread").await;
    h.cli(&["new", "-d", "-s", "sp"]).await;
    h.wait_capture("sp:0", "shell prompt", |t| t.contains("keepane>")).await;
    h.cli(&["split-window", "-h", "-d", "-t", "sp:0"]).await;
    let (code, _, err) = h.cli(&["resize-pane", "-t", "sp:0.0", "-x", "60"]).await;
    assert_eq!(code, 0, "{err}");
    let widths = |out: &str| -> Vec<u16> {
        out.lines()
            .filter_map(|l| l.split('[').nth(1).and_then(|s| s.split('x').next()).and_then(|w| w.parse().ok()))
            .collect()
    };
    let (_, out, _) = h.cli(&["list-panes", "-t", "sp:0"]).await;
    let before = widths(&out);
    assert_eq!(before.len(), 2, "{out}");
    assert!(before[0] > before[1] + 5, "the panes are lopsided to start with: {out}");

    let (code, _, err) = h.cli(&["select-layout", "-E", "-t", "sp:0.0"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["list-panes", "-t", "sp:0"]).await;
    let after = widths(&out);
    assert!(after[0].abs_diff(after[1]) <= 1, "-E evened them out: {out} (was {before:?})");

    // capture-pane -e keeps the colours; without it the text is plain.
    h.cli(&["send-keys", "-t", "sp:0.0", &red_prompt("RED"), "Enter"]).await;
    h.wait_capture("sp:0.0", "the coloured prompt", |t| t.contains("RED>")).await;
    let (_, plain, _) = h.cli(&["capture-pane", "-p", "-t", "sp:0.0"]).await;
    assert!(!plain.contains('\u{1b}'), "plain capture has no escapes: {plain:?}");
    let (_, coloured, _) = h.cli(&["capture-pane", "-p", "-e", "-t", "sp:0.0"]).await;
    assert!(coloured.contains("RED"), "{coloured:?}");
    assert!(coloured.contains("\u{1b}[31m"), "-e keeps the colour: {coloured:?}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn menus_and_popups_survive_degenerate_sizes() {
    let h = Harness::start("degenerate").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "d"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;

    // A menu with nothing that can be picked: Enter does nothing, Escape
    // closes it, and the pane behind is untouched.
    c.prefix(':').await;
    c.type_str("display-menu \"\"").await;
    c.enter().await;
    c.wait_for("separator-only menu", |s| s.contents().contains("Enter · q")).await;
    c.enter().await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("menu gone", |s| !s.contents().contains("Enter · q")).await;

    // A terminal with no room for a popup says so instead of drawing a
    // broken box.
    c.send(ClientMsg::Resize { cols: 8, rows: 3 }).await;
    c.prefix(':').await;
    c.type_str(&format!("display-popup -E {PROMPT_SHELL}")).await;
    c.enter().await;
    // Eight columns cannot show the message, so read it out of the log.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, msgs, _) = h.cli(&["show-messages"]).await;
        if msgs.contains("no room") {
            break;
        }
        assert!(Instant::now() < deadline, "no complaint about the size: {msgs}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // A menu at that size draws what fits and still closes.
    c.prefix('>').await;
    // Eight columns clip the labels; the picker still works.
    c.wait_for("tiny menu", |s| s.contents().contains("(h) Spli")).await;
    c.key(0x1B, '\x1b', 0).await;
    c.wait_for("tiny menu gone", |s| !s.contents().contains("(h) Spli")).await;

    // Back to a usable size: a popup opens, survives a resize down to
    // nothing, and closing one that is not there is not an error.
    c.send(ClientMsg::Resize { cols: 80, rows: 24 }).await;
    c.prefix(':').await;
    c.type_str(&format!("display-popup -E {}", shell_line("tiny"))).await;
    c.enter().await;
    c.wait_for("popup", |s| s.contents().contains("tiny>")).await;
    c.send(ClientMsg::Resize { cols: 6, rows: 4 }).await;
    c.send(ClientMsg::Resize { cols: 80, rows: 24 }).await;
    c.type_str("echo still-alive").await;
    c.enter().await;
    // Either the popup survived the squeeze (and took the keys) or it was
    // dropped (and the pane took them); both are fine, a panic is not. (A
    // prompt cut by the squeeze stays cut where the pty does not reflow.)
    h.wait_capture("d:0", "the session still works", |t| t.lines().any(|l| l.starts_with("keepan"))).await;

    // -C from a script closes the popup the user is looking at, and doing it
    // again with none open is not an error.
    let (code, _, err) = h.cli(&["display-popup", "-C"]).await;
    assert_eq!(code, 0, "{err}");
    c.wait_for("popup closed from outside", |s| !s.contents().contains("tiny>")).await;
    let (code, _, err) = h.cli(&["display-popup", "-C"]).await;
    assert_eq!(code, 0, "closing nothing is fine: {err}");
    let (code, out, _) = h.cli(&["ls"]).await;
    assert_eq!(code, 0, "the server is still healthy: {out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn degenerate_targets_for_the_new_commands() {
    let h = Harness::start("degen2").await;
    h.cli(&["new", "-d", "-s", "one"]).await;
    h.wait_capture("one:0", "shell prompt", |t| t.contains("keepane>")).await;

    // select-layout -E needs something beside the pane.
    let (code, _, err) = h.cli(&["select-layout", "-E", "-t", "one:0"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("no panes beside it"), "{err}");

    // Commands that need a client say so instead of doing half the work.
    for argv in
        [vec!["display-menu", "x", "k", "kill-pane"], vec!["choose-client"], vec!["display-popup", PROMPT_SHELL]]
    {
        let (code, _, err) = h.cli(&argv).await;
        assert_eq!(code, 1, "{argv:?}");
        assert!(err.contains("not attached"), "{argv:?}: {err}");
    }

    // A pipe whose command is gone ends quietly, and output keeps flowing.
    let (code, _, err) = h.cli(&["pipe-pane", "-t", "one:0", "exit"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["send-keys", "-t", "one:0", "echo after-dead-pipe", "Enter"]).await;
    h.wait_capture("one:0", "output after the pipe died", |t| t.contains("after-dead-pipe")).await;
    // Stopping a pipe that is not running is not an error either.
    let (code, _, err) = h.cli(&["pipe-pane", "-t", "one:0"]).await;
    assert_eq!(code, 0, "{err}");
    // -o with nothing running starts one; -o again stops it.
    let drain = if cfg!(windows) { "$input | Out-Null" } else { "cat > /dev/null" };
    h.cli(&["pipe-pane", "-o", "-t", "one:0", drain]).await;
    let (code, _, err) = h.cli(&["pipe-pane", "-o", "-t", "one:0", drain]).await;
    assert_eq!(code, 0, "{err}");

    // capture-pane -e on a pane that has printed nothing is empty, not junk.
    let blank: &[&str] =
        if cfg!(windows) { &["cmd.exe", "/q", "/k", "prompt $h$h$h"] } else { &["/bin/sh", "-c", "PS1= exec /bin/sh"] };
    h.cli(&[&["new-window", "-d", "-t", "one"], blank].concat()).await;
    let (code, out, _) = h.cli(&["capture-pane", "-p", "-e", "-t", "one:1"]).await;
    assert_eq!(code, 0);
    assert!(out.trim().is_empty() || !out.contains("\u{1b}[0m\u{1b}[0m"), "{out:?}");

    // move-window onto itself and to a free index.
    let (code, _, err) = h.cli(&["move-window", "-s", "one:0", "-t", "one:0"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["move-window", "-s", "one:1", "-t", "one:7"]).await;
    assert_eq!(code, 0, "a free index is where it goes: {err}");
    let (_, out, _) = h.cli(&["list-windows", "-t", "one"]).await;
    assert_eq!(out.lines().count(), 2, "{out}");

    // wait-for on a client that goes away leaves nothing behind: the lock
    // can still be taken afterwards.
    {
        let mut gone = h.connect().await;
        gone.command(&["wait-for", "-L", "held"], false).await;
        // Take the lock away from under it, then drop the connection.
        let _ = gone;
    }
    let (code, _, err) = h.cli(&["wait-for", "-L", "held2"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["wait-for", "-U", "held2"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn option_names_take_abbreviations_and_flip() {
    let h = Harness::start("optnames").await;
    h.cli(&["new", "-d", "-s", "o"]).await;
    h.wait_capture("o:0", "shell prompt", |t| t.contains("keepane>")).await;

    // `set sync` is `set synchronize-panes`, and no value flips it.
    assert_eq!(h.cli(&["show", "-gv", "sync"]).await.1.trim(), "off");
    let (code, _, err) = h.cli(&["set", "sync"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(h.cli(&["show", "-gv", "sync"]).await.1.trim(), "on");
    let (_, out, _) = h.cli(&["list-windows", "-t", "o"]).await;
    assert!(out.contains("*S"), "the status flag follows: {out}");
    h.cli(&["set", "sync", "off"]).await;
    assert_eq!(h.cli(&["show", "-gv", "sync"]).await.1.trim(), "off");

    // Each dash-separated word may be shortened too.
    let (code, _, err) = h.cli(&["set", "mon-act", "on"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(h.cli(&["show", "-gv", "monitor-activity"]).await.1.trim(), "on");
    assert_eq!(h.cli(&["show", "-gv", "mon-act"]).await.1.trim(), "on", "show takes them as well");

    // Flipping works for any on/off option, and a number still needs a value.
    let before = h.cli(&["show", "-gv", "mouse"]).await.1.trim().to_string();
    h.cli(&["set", "mouse"]).await;
    assert_ne!(h.cli(&["show", "-gv", "mouse"]).await.1.trim(), before);
    h.cli(&["set", "mou"]).await;
    assert_eq!(h.cli(&["show", "-gv", "mouse"]).await.1.trim(), before);
    let (code, _, err) = h.cli(&["set", "history-limit"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("bad number"), "{err}");

    // An abbreviation that could mean several things says which.
    let (code, _, err) = h.cli(&["set", "mon", "on"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("ambiguous option: mon") && err.contains("monitor-bell"), "{err}");
    // And one that means nothing is still an unknown option.
    let (code, _, err) = h.cli(&["set", "frobnicate", "on"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("unknown option"), "{err}");

    // Inside a session the `:` prompt takes the same short names.
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "o"]).await;
    c.wait_for("attached", |s| s.contents().contains("keepane>")).await;
    c.prefix(':').await;
    c.type_str("set sync").await;
    c.enter().await;
    c.wait_for("sync on from the prompt", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("*S")).await;
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn find_text_looks_through_every_pane() {
    let h = Harness::start("findtext").await;
    h.cli(&["new", "-d", "-s", "ft"]).await;
    h.wait_capture("ft:0", "shell prompt", |t| t.contains("keepane>")).await;
    h.cli(&["split-window", "-d", "-t", "ft:0"]).await;
    h.wait_capture("ft:0.1", "second shell", |t| t.contains("keepane>")).await;
    h.cli(&["new-window", "-d", "-t", "ft", "-n", "build"]).await;
    h.wait_capture("ft:1", "third shell", |t| t.contains("keepane>")).await;

    h.cli(&["send-keys", "-t", "ft:0.0", "echo REDIS-TIMEOUT-here", "Enter"]).await;
    h.cli(&["send-keys", "-t", "ft:0.1", "echo nothing-to-see", "Enter"]).await;
    h.cli(&["send-keys", "-t", "ft:1", "echo compile-failed-badly", "Enter"]).await;
    // Each pane on its own: one being done says nothing of the others.
    h.wait_capture("ft:0.0", "the first pane's output", |t| t.matches("REDIS-TIMEOUT-here").count() >= 2).await;
    h.wait_capture("ft:0.1", "the second pane's output", |t| t.matches("nothing-to-see").count() >= 2).await;
    h.wait_capture("ft:1", "the third pane's output", |t| t.matches("compile-failed-badly").count() >= 2).await;

    // A pattern is looked for in what every pane printed, and the hit says
    // which pane and how far back it was.
    let (code, out, err) = h.cli(&["find-text", "redis-timeout"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.lines().all(|l| l.starts_with("ft:0.0")), "only the first pane has it: {out}");
    assert!(out.contains("REDIS-TIMEOUT-here"), "{out}");
    assert!(out.contains("  -"), "each hit says how many lines back: {out}");

    let (_, out, _) = h.cli(&["find-text", "compile-failed"]).await;
    assert!(out.lines().all(|l| l.starts_with("ft:1.0")), "{out}");

    // -C makes it match case; -t narrows to one window; -n caps the hits.
    let (code, _, err) = h.cli(&["find-text", "-C", "redis-timeout"]).await;
    assert_eq!(code, 1, "the text is upper case, so this must miss");
    assert!(err.contains("no pane has"), "{err}");
    let (_, out, _) = h.cli(&["find-text", "-C", "REDIS-TIMEOUT"]).await;
    assert!(out.contains("REDIS-TIMEOUT-here"), "{out}");

    let (_, out, _) = h.cli(&["find-text", "-t", "ft:1", "echo"]).await;
    assert!(out.lines().all(|l| l.starts_with("ft:1.0")), "-t limits the search: {out}");
    // -t down to a single pane, and a target that is not there says so
    // instead of reporting an empty search.
    let (_, out, _) = h.cli(&["find-text", "-t", "ft:0.1", "echo"]).await;
    assert!(out.lines().all(|l| l.starts_with("ft:0.1")), "-t takes a pane too: {out}");
    let (code, _, err) = h.cli(&["find-text", "-t", "ft:99", "echo"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("no window 99"), "{err}");
    let (code, _, err) = h.cli(&["find-text", "-t", "ft:0.9", "echo"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("no pane 9"), "{err}");
    // Whitespace is not a search.
    let (code, _, err) = h.cli(&["find-text", " "]).await;
    assert_eq!(code, 1);
    assert!(err.contains("pattern required"), "{err}");
    let (_, out, _) = h.cli(&["find-text", "-n", "1", "echo"]).await;
    assert_eq!(out.lines().count(), 3, "one hit from each of the three panes: {out}");

    // A pattern nobody printed is an error, not an empty success.
    let (code, _, err) = h.cli(&["find-text", "zzz-nobody-printed-this"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("no pane has"), "{err}");
    // And the short name works.
    let (code, _, _) = h.cli(&["findt", "redis"]).await;
    assert_eq!(code, 0);
    h.cli(&["kill-server"]).await;
}

/// `import-config` writes what keepane takes from a tmux config into
/// keepane's own, the rest commented out; once per file; `-n` writes
/// nothing; and what it wrote loads with no errors at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_tmux_conf_is_imported_when_asked() {
    let dir = std::env::temp_dir().join(format!("keepane-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let tmux = dir.join("tmux.conf");
    let out = dir.join("keepane.conf");
    let _ = std::fs::remove_file(&out);
    std::fs::write(
        &tmux,
        "set -g prefix C-a\n\
         set -g base-index 1\n\
         set -g escape-time 0\n\
         set -g @plugin 'tmux-plugins/tpm'\n\
         bind r source-file ~/.tmux.conf\n\
         run '~/.tmux/plugins/tpm/tpm'\n",
    )
    .unwrap();
    let import = |args: &[&str]| {
        let o =
            std::process::Command::new(env!("CARGO_BIN_EXE_keepane")).arg("import-config").args(args).output().unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    let (t, o) = (tmux.to_string_lossy().into_owned(), out.to_string_lossy().into_owned());

    let (code, shown, err) = import(&["-n", "-o", &o, &t]);
    assert_eq!(code, Some(0), "{err}");
    assert!(!out.exists(), "-n writes nothing");
    assert!(shown.contains("set -g prefix C-a") && shown.contains("# set -g escape-time 0"), "{shown}");

    let (code, said, err) = import(&["-o", &o, &t]);
    assert_eq!(code, Some(0), "{err}");
    assert!(said.contains("3 imported, 3 skipped"), "{said}");
    assert!(said.contains("4: set -g @plugin 'tmux-plugins/tpm'  (a tmux plugin (TPM)"), "{said}");
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(written.starts_with(&format!("# keepane import-config: from {t}\nset -g prefix C-a\n")), "{written}");
    assert!(written.contains("\n# run '~/.tmux/plugins/tpm/tpm'\n"), "{written}");
    assert_eq!(written, shown, "what -n shows is what is written");

    let (code, _, err) = import(&["-o", &o, &t]);
    assert_eq!(code, Some(1), "a second import of the same file is refused");
    assert!(err.contains("was imported into") && err.contains("already"), "{err}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), written, "and changes nothing");
    let (code, _, err) = import(&["-o", &o, &o]);
    assert_eq!(code, Some(1));
    assert!(err.contains("is the config keepane reads already"), "{err}");

    // Read the way a server reads its config: nothing to report.
    let h = Harness::start("import").await;
    let (code, _, err) = h.cli(&["source-file", &o]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(h.cli(&["show", "-gv", "prefix"]).await.1.trim(), "C-a");
    let (_, keys, _) = h.cli(&["list-keys"]).await;
    assert!(keys.lines().any(|l| l.contains("-T prefix r ") && l.contains("source-file")), "{keys}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_tmux_conf_loads_with_the_rest_skipped() {
    // A config as people actually have them: TPM, copy-mode-vi bindings, a
    // %if block, continuation lines, options tmux has and keepane does not.
    let dir = std::env::temp_dir().join(format!("keepane-tmuxconf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let conf = dir.join("tmux.conf");
    std::fs::write(
        &conf,
        "# my tmux.conf\n\
         set -g prefix C-a\n\
         unbind C-b\n\
         set -g mouse on\n\
         set -g base-index 1\n\
         setw -g mode-keys vi\n\
         set -g default-terminal \"screen-256color\"\n\
         set -ga terminal-overrides \",xterm-256color:Tc\"\n\
         bind -T copy-mode-vi v send-keys -X begin-selection\n\
         bind -T copy-mode-vi y send-keys -X copy-selection-and-cancel\n\
         bind | split-window -h \\\n  -c \"#{pane_current_path}\"\n\
         %if #{==:#{host},nowhere}\n\
         set -g status off\n\
         %elif #{==:#{host},#{host}}\n\
         set -g display-time 4321\n\
         %else\n\
         set -g display-time 1\n\
         %endif\n\
         set -g @plugin 'tmux-plugins/tpm'\n\
         set -g @plugin 'tmux-plugins/tmux-sensible'\n\
         set -g status-right '#{pane_current_path}'\n",
    )
    .unwrap();
    // Started by hand with the config given directly: the other tests run
    // in this same process, so nothing may go through the environment; what
    // every test server must see (a temporary sessions directory above all:
    // started first, this one wrote to the real one), as the others.
    test_process_env();
    let socket = format!("test-tmuxconf-{}", std::process::id());
    let s = socket.clone();
    let options = keepane::server::RunOptions { force_restore: false, config: Some(conf.clone()) };
    let server = tokio::spawn(async move {
        if let Err(e) = keepane::server::run_with(s, options).await {
            panic!("server: {e:#}");
        }
    });
    let pipe = pipe_name(&socket);
    let deadline = Instant::now() + Duration::from_secs(20);
    while open_pipe(&pipe).is_err() {
        assert!(Instant::now() < deadline, "server did not come up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let h = Harness { socket, _server: server, sessions_dir: dir.clone() };
    h.cli(&["set", "-g", "default-command", PROMPT_SHELL]).await;
    // Autosave must never touch the real sessions directory from a test.
    h.cli(&["set", "-g", "sessions-dir", &dir.to_string_lossy()]).await;
    h.cli(&["new", "-d", "-s", "t"]).await;

    // What keepane understands is applied...
    assert_eq!(h.cli(&["show", "-gv", "prefix"]).await.1.trim(), "C-a");
    assert_eq!(h.cli(&["show", "-gv", "mouse"]).await.1.trim(), "on");
    assert_eq!(h.cli(&["show", "-gv", "base-index"]).await.1.trim(), "1");
    let (_, keys, _) = h.cli(&["list-keys"]).await;
    assert!(
        keys.contains("-T prefix | split-window -h -c \"#{pane_current_path}\""),
        "the continued line was joined: {keys}"
    );
    // ...the copy-mode-vi lines are in the copy-mode table, not the prefix one...
    // (prefix v is keepane's own dashboard; what matters is that the
    // copy-mode commands did not land there.)
    assert!(!keys.lines().any(|l| l.contains("-T prefix v ") && l.contains("selection")), "{keys}");
    // (prefix y is keepane's own copy-output, as v is the dashboard.)
    assert!(!keys.lines().any(|l| l.contains("-T prefix y ") && l.contains("selection")), "{keys}");
    assert!(
        keys.lines().any(|l| l.starts_with("bind-key -T copy-mode-vi v") && l.contains("begin-selection")),
        "{keys}"
    );
    assert!(
        keys.lines().any(|l| l.starts_with("bind-key -T copy-mode-vi y") && l.contains("copy-selection")),
        "{keys}"
    );
    // ...the %if chain is evaluated: the host is not "nowhere" (status
    // stays on), it is itself (display-time 4321), the %else is not taken...
    assert_eq!(h.cli(&["show", "-gv", "status"]).await.1.trim(), "on");
    assert_eq!(h.cli(&["show", "-gv", "display-time"]).await.1.trim(), "4321");
    // ...and what was skipped is listed, not thrown at every attach.
    let (_, msgs, _) = h.cli(&["show-messages"]).await;
    assert!(!msgs.contains("copy-mode-vi"), "copy-mode-vi lines are applied now, not skipped: {msgs}");
    assert!(msgs.contains("@plugin tmux-plugins/tpm"), "the missing plugin is named: {msgs}");
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "t"]).await;
    c.wait_for("the one-line summary", |s| {
        let t = s.contents();
        t.contains("tmux.conf:") && t.contains("skipped ") && t.contains("lines keepane could not use")
    })
    .await;
    assert!(!c.text().contains("@plugin"), "the details stay in show-messages: {}", c.text());

    // A file that sources itself is refused, not recursed into, and one
    // with an unclosed %if says so instead of quietly dropping the rest.
    let looping = dir.join("loop.conf");
    std::fs::write(
        &looping,
        format!("set -g mouse off\nsource-file \"{}\"\n", looping.display().to_string().replace('\\', "/")),
    )
    .unwrap();
    let (code, _, err) = h.cli(&["source-file", &looping.to_string_lossy()]).await;
    assert_eq!(code, 1);
    assert!(err.contains("source-file loop"), "{err}");
    assert_eq!(h.cli(&["show", "-gv", "mouse"]).await.1.trim(), "off", "the lines before the loop still applied");
    // (`x` is a format that expands to "x", which is true, so the branch is
    // read up to where the file ends; the missing %endif is still said.)
    let open = dir.join("open.conf");
    std::fs::write(&open, "set -g mouse on\n%if x\nset -g mouse off\n").unwrap();
    let (code, _, err) = h.cli(&["source-file", &open.to_string_lossy()]).await;
    assert_eq!(code, 1);
    assert!(err.contains("%if without %endif"), "{err}");
    assert_eq!(h.cli(&["show", "-gv", "mouse"]).await.1.trim(), "off");
    // A false condition with no %endif: nothing after it is read.
    std::fs::write(&open, "set -g mouse on\n%if #{==:1,2}\nset -g mouse off\n").unwrap();
    let (code, _, _) = h.cli(&["source-file", &open.to_string_lossy()]).await;
    assert_eq!(code, 1);
    assert_eq!(h.cli(&["show", "-gv", "mouse"]).await.1.trim(), "on");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn record_writes_an_asciinema_file() {
    let h = Harness::start("record").await;
    h.cli(&["new", "-d", "-s", "r"]).await;
    h.wait_capture("r:0", "shell prompt", |t| t.contains("keepane>")).await;
    let cast = std::env::temp_dir().join(format!("keepane-record-{}.cast", std::process::id()));
    let _ = std::fs::remove_file(&cast);

    let (code, _, err) = h.cli(&["record", "-t", "r:0"]).await;
    assert_eq!(code, 1, "nothing to stop yet");
    assert!(err.contains("not recording"), "{err}");
    let (code, out, err) = h.cli(&["record", "-t", "r:0", &cast.to_string_lossy()]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("recording %"), "{out}");
    h.cli(&["send-keys", "-t", "r:0", "echo captured-in-the-cast", "Enter"]).await;
    h.wait_capture("r:0", "the echo", |t| t.matches("captured-in-the-cast").count() >= 2).await;
    // A split resizes the pane, which the recording notes as an "r" event.
    h.cli(&["split-window", "-d", "-t", "r:0"]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (code, out, err) = h.cli(&["record", "-t", "r:0.0"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("recording stopped"), "{out}");
    // The writer thread flushes on close: wait for the resize event to be
    // in the file rather than for a fixed time (slow runners).
    let deadline = Instant::now() + Duration::from_secs(20);
    let text = loop {
        let text = std::fs::read_to_string(&cast).unwrap_or_default();
        if text.lines().skip(1).any(|l| l.contains("\"r\"")) && text.ends_with('\n') {
            break text;
        }
        assert!(Instant::now() < deadline, "the cast never got its resize event:\n{text}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let mut lines = text.lines();
    let header: serde_json::Value = serde_json::from_str(lines.next().expect("header")).expect("header is JSON");
    assert_eq!(header["version"], 2, "{header}");
    assert!(header["width"].as_u64().unwrap() > 0 && header["height"].as_u64().unwrap() > 0, "{header}");
    let events: Vec<serde_json::Value> = lines.map(|l| serde_json::from_str(l).expect("event is JSON")).collect();
    assert!(!events.is_empty());
    let mut last_t = 0.0;
    for e in &events {
        let t = e[0].as_f64().expect("time");
        assert!(t >= last_t, "times never go backwards: {e}");
        last_t = t;
        assert!(matches!(e[1].as_str(), Some("o") | Some("r")), "{e}");
    }
    assert!(events.iter().any(|e| e[1] == "o" && e[2].as_str().is_some_and(|d| d.contains("captured-in-the-cast"))));
    assert!(events.iter().any(|e| e[1] == "r" && e[2].as_str().is_some_and(|d| d.contains('x'))), "a resize event");
    let _ = std::fs::remove_file(&cast);
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pane_border_status_reserves_a_row_for_its_text() {
    let h = Harness::start("borderstatus").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "b"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // cmd.exe starts with a blank line, so the prompt is on row 1; with a
    // top border line it moves to row 2 and row 0 becomes the label.
    let prompt_row = c.screen.screen().rows(0, COLS).position(|r| r.contains("keepane>")).unwrap();

    // top: the first row becomes the border text, the pane moves down one.
    h.cli(&["set", "-g", "pane-border-status", "top"]).await;
    c.wait_for("border text on top", |s| {
        let r0 = s.rows(0, COLS).next().unwrap();
        r0.contains("0:") && s.rows(0, COLS).nth(prompt_row + 1).unwrap().contains("keepane>")
    })
    .await;
    // The format is a format: pane variables and modifiers work in it.
    h.cli(&["set", "-g", "pane-border-format", " [#{pane_index}] #{pane_width}x#{pane_height} "]).await;
    // 24 rows less the status line and the border row: 22.
    c.wait_for("custom format", |s| s.rows(0, COLS).next().unwrap().contains(&format!("[0] {}x{}", COLS, ROWS - 2)))
        .await;
    // Two panes side by side: each gets its own text on its own columns.
    c.prefix('%').await;
    c.wait_for("two border texts", |s| s.rows(0, COLS).next().unwrap().matches("] ").count() == 2).await;
    // Splitting while the border row is on divides the layout cell, not the
    // drawn rect: the 23-row cell -> 11 + 1 + 11. The upper pane gives up
    // its top row for its text (10); the lower one's text goes on the line
    // between them, as in tmux (11), not on a second border row.
    h.cli(&["split-window", "-v", "-d", "-t", "b:0.1"]).await;
    let (_, a, _) = h.cli(&["display-message", "-p", "-t", "b:0.1", "#{pane_height}"]).await;
    let (_, b, _) = h.cli(&["display-message", "-p", "-t", "b:0.2", "#{pane_height}"]).await;
    assert_eq!((a.trim(), b.trim()), ("10", "11"), "the lower pane's text on the parting line");
    c.wait_for("the lower pane's text on the line between", |s| {
        s.rows(0, COLS).nth(11).is_some_and(|r| r.contains("[2] ")) && !s.contents().contains("┬┬")
    })
    .await;

    // bottom: the row just above the status line.
    h.cli(&["set", "-g", "pane-border-status", "bottom"]).await;
    c.wait_for("border text at the bottom", |s| {
        s.rows(0, COLS).nth(prompt_row).unwrap().contains("keepane>")
            && s.rows(0, COLS).nth(ROWS as usize - 2).unwrap().matches("] ").count() == 2
    })
    .await;
    // off: everything back.
    h.cli(&["set", "-g", "pane-border-status", "off"]).await;
    c.wait_for("back to normal", |s| !s.rows(0, COLS).nth(ROWS as usize - 2).unwrap().contains("] ")).await;
    let (code, _, err) = h.cli(&["set", "-g", "pane-border-status", "sideways"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("off, top or bottom"), "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn format_variables_answer_from_the_live_tree() {
    let h = Harness::start("formats").await;
    h.cli(&["new", "-d", "-s", "fmt"]).await;
    h.wait_capture("fmt:0", "shell prompt", |t| t.contains("keepane>")).await;
    h.cli(&["split-window", "-d", "-t", "fmt:0"]).await;
    // A pane's path is what the shell announced or set-cwd recorded.
    let dir = std::env::temp_dir();
    h.cli(&["set-cwd", "-t", "fmt:0.0", &dir.to_string_lossy()]).await;
    let (code, out, err) = h
        .cli(&[
            "display-message",
            "-p",
            "#{session_windows}|#{window_panes}|#{pane_pid}|#{client_width}x#{client_height}|#{=2:session_name}|#{session_id}|#{window_id}|#{pane_id}|#{pane_active}|#{pane_dead}|#{b:pane_current_path}|#{version}",
        ])
        .await;
    assert_eq!(code, 0, "{err}");
    let parts: Vec<&str> = out.trim().split('|').collect();
    assert_eq!(parts.len(), 12, "{out}");
    assert_eq!(parts[0], "1");
    assert_eq!(parts[1], "2");
    assert!(parts[2].parse::<u32>().is_ok_and(|p| p > 0), "pane_pid: {out}");
    assert_eq!(parts[3], "80x24");
    assert_eq!(parts[4], "fm");
    assert!(parts[5].starts_with('$') && parts[6].starts_with('@') && parts[7].starts_with('%'), "{out}");
    assert_eq!(parts[8], "1");
    assert_eq!(parts[9], "0");
    let base = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(parts[10], base, "basename only: {out}");
    assert_eq!(parts[11], env!("CARGO_PKG_VERSION"));
    // Conditionals on the new variables.
    let (_, out, _) = h.cli(&["display-message", "-p", "#{?window_zoomed_flag,Z,-}#{?pane_synchronized,S,-}"]).await;
    assert_eq!(out.trim(), "--");
    h.cli(&["set", "sync"]).await;
    let (_, out, _) = h.cli(&["display-message", "-p", "#{?pane_synchronized,S,-}"]).await;
    assert_eq!(out.trim(), "S");
    h.cli(&["kill-server"]).await;
}

// Keep the unused-import lint quiet for helper traits used through split().
#[allow(dead_code)]
fn _assert_traits<T: AsyncRead + AsyncWrite>() {}

#[tokio::test(flavor = "multi_thread")]
async fn save_history_all_keeps_the_whole_scrollback_with_colours() {
    let h = Harness::start("savehist").await;
    h.cli(&["new", "-d", "-s", "h"]).await;
    h.wait_capture("h:0", "shell prompt", |t| t.contains("keepane>")).await;
    // A coloured prompt, then more lines than the screen holds.
    h.cli(&["send-keys", "-t", "h:0", &red_prompt("red"), "Enter"]).await;
    // The new prompt first: typed ahead, the loop's first line would follow
    // it on its row where the terminal echoes typing (a pty), not the shell.
    h.wait_capture("h:0", "the red prompt", |t| t.lines().any(|l| l.trim_end() == "red>")).await;
    h.cli(&["send-keys", "-t", "h:0", &count_to(60, "scroll-line-"), "Enter"]).await;
    h.wait_capture("h:0", "the last line", |t| t.contains("scroll-line-60")).await;
    let saved = |h: &Harness| {
        std::fs::read_dir(&h.sessions_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
            .find(|t| t.contains("\"name\": \"h\""))
            .expect("a saved file for h")
    };

    // A number keeps that many lines from the bottom...
    h.cli(&["set", "-g", "save-history", "5"]).await;
    let (code, _, err) = h.cli(&["save-session", "-t", "h"]).await;
    assert_eq!(code, 0, "{err}");
    let file = saved(&h);
    assert!(file.contains("\"scroll-line-60\""), "{file}");
    assert!(!file.contains("\"scroll-line-1\""), "only the last 5 lines: {file}");
    // ...and `all` keeps everything, colours as escape sequences.
    let (code, _, err) = h.cli(&["set", "-g", "save-history", "all"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(h.cli(&["show", "-gv", "save-history"]).await.1.trim(), "all");
    h.cli(&["save-session", "-t", "h"]).await;
    let file = saved(&h);
    assert!(file.contains("\"scroll-line-1\""), "the first line, long scrolled off: {file}");
    assert!(file.contains("\\u001b[31mred"), "the red prompt: {file}");
    let (code, _, err) = h.cli(&["set", "-g", "save-history", "lots"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("or all"), "{err}");

    // Resumed, the whole scrollback is back and the prompt is still red.
    h.cli(&["new", "-d", "-s", "keeper"]).await;
    h.cli(&["kill-session", "-t", "h"]).await;
    let (code, _, err) = h.cli(&["resume", "h"]).await;
    assert_eq!(code, 0, "{err}");
    // The saved output is printed back first and the shell starts after
    // it, so the new shell's prompt (plain "keepane>", the saved one is red)
    // is the last line once everything is in.
    let deadline = Instant::now() + Duration::from_secs(15);
    let out = loop {
        let (_, out, _) = h.cli(&["capture-pane", "-p", "-e", "-S", "-", "-t", "h:0"]).await;
        let last = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
        if last.trim_end() == "keepane>" && out.lines().any(|l| l.trim_end() == "scroll-line-1") {
            break out;
        }
        assert!(Instant::now() < deadline, "restored scrollback then a fresh prompt: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(out.contains("\x1b[31mred"), "{out}");

    // A detached session takes its size from -x/-y (there is no terminal
    // to take it from); one row goes to the status line.
    let (code, _, err) = h.cli(&["new", "-d", "-s", "small", "-x", "30", "-y", "5"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["display-message", "-p", "-t", "small:0", "#{pane_width}x#{pane_height}"]).await;
    assert_eq!(out.trim(), "30x4");
    let (code, _, err) = h.cli(&["new", "-d", "-s", "tooSmall", "-x", "3"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("at least 10"), "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn jobs_lists_every_pane_with_its_state() {
    let h = Harness::start("jobs").await;
    h.cli(&["set", "-g", "remain-on-exit", "on"]).await;
    h.cli(&["new", "-d", "-s", "build"]).await;
    h.cli(&["new", "-d", "-s", "web"]).await;
    h.cli(&["split-window", "-d", "-t", "web:0"]).await;
    let (code, _, err) = h.cli(&args(&["new-window", "-d", "-t", "build", "-n", "dies"], &exits(4))).await;
    assert_eq!(code, 0, "{err}");
    // The board notices the exit (remain-on-exit keeps the pane to show it).
    let deadline = Instant::now() + Duration::from_secs(10);
    let out = loop {
        let (code, out, err) = h.cli(&["jobs"]).await;
        assert_eq!(code, 0, "{err}");
        if out.contains("exit 4") {
            break out;
        }
        assert!(Instant::now() < deadline, "the exited pane never showed: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "a header and four panes: {out}");
    assert!(lines[0].starts_with("PANE") && lines[0].contains("STATE") && lines[0].contains("IDLE"), "{out}");
    for want in ["build:0.0", "build:1.0", "web:0.0", "web:0.1"] {
        assert!(lines.iter().any(|l| l.starts_with(want)), "{want} listed: {out}");
    }
    let dead = lines.iter().find(|l| l.starts_with("build:1.0")).unwrap();
    assert!(dead.contains("exit 4"), "{dead}");
    let live = lines.iter().find(|l| l.starts_with("web:0.1")).unwrap();
    assert!(live.contains("running"), "{live}");
    // pid, then the command: a number in the PID column.
    assert!(live.split_whitespace().nth(4).is_some_and(|p| p.parse::<u32>().is_ok()), "{live}");

    // A dead pane's UP stops at its death; pane_dead_time says when, and is
    // empty for a live one.
    let up = |out: &str| {
        out.lines().find(|l| l.starts_with("build:1.0")).unwrap().split_whitespace().nth(3).unwrap().to_string()
    };
    let first = up(&out);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (_, later, _) = h.cli(&["jobs"]).await;
    assert_eq!(up(&later), first, "the clock of an exited pane does not run on: {later}");
    // Not even by rounding: its start and its end are seconds that stay
    // what they are, however often and whenever they are asked for (the
    // pane below starts and ends wherever in a second the clock happens to be).
    let (code, _, err) =
        h.cli(&args(&["new-window", "-d", "-t", "build", "-n", "brief"], &exits_after_a_second(3))).await;
    assert_eq!(code, 0, "{err}");
    let ran = async || {
        let (_, t, _) = h.cli(&["jobs", "-t", "build:2.0", "-F", "#{pane_dead_time} #{pane_start_time}"]).await;
        let v: Vec<i64> = t.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        (v.len() == 2 && v[0] > 0).then(|| v[0] - v[1])
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let once = loop {
        if let Some(d) = ran().await {
            break d;
        }
        if Instant::now() >= deadline {
            let (_, all, _) = h.cli(&["jobs", "-t", "build"]).await;
            panic!("the brief pane never ended: {all}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    for _ in 0..30 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(ran().await, Some(once), "the same two seconds every time");
    }
    let (_, dead, _) = h.cli(&["jobs", "-t", "build:1.0", "-F", "#{pane_dead_time}"]).await;
    assert!(dead.trim().parse::<i64>().is_ok_and(|t| t > 1_600_000_000), "{dead:?}");
    let (_, live, _) = h.cli(&["jobs", "-t", "build:0.0", "-F", "[#{pane_dead_time}]"]).await;
    assert_eq!(live.trim(), "[]");

    // -t narrows to a session, a window or one pane; -F says what to print.
    let (_, out, _) = h.cli(&["jobs", "-t", "web"]).await;
    assert_eq!(out.lines().count(), 3, "{out}");
    assert!(out.lines().skip(1).all(|l| l.starts_with("web:")), "{out}");
    let (_, out, _) = h.cli(&["jobs", "-t", "web:0.1", "-F", "#{pane_index}"]).await;
    assert_eq!(out.trim(), "1", "one pane asked for, one answered: {out:?}");
    // Columns line up on screen even with a double-width session name.
    h.cli(&["new", "-d", "-s", "中文"]).await;
    let (_, out, _) = h.cli(&["jobs"]).await;
    let offsets: std::collections::HashSet<usize> = out
        .lines()
        .map(|l| {
            let at = l.find("running").or_else(|| l.find("STATE")).or_else(|| l.find("exit")).unwrap();
            unicode_width::UnicodeWidthStr::width(&l[..at])
        })
        .collect();
    assert_eq!(offsets.len(), 1, "the STATE column starts at one screen column on every row: {out}");
    let (_, out, _) =
        h.cli(&["jobs", "-t", "build:1", "-F", "#{session_name}/#{window_name} #{pane_dead_status}"]).await;
    assert_eq!(out.trim(), "build/dies 4");
    let (_, out, _) = h.cli(&["jobs", "-t", "web:0.0", "-F", "#{pane_start_time} #{pane_activity}"]).await;
    let mut it = out.split_whitespace().map(|n| n.parse::<i64>().expect("unix seconds"));
    let (start, activity) = (it.next().unwrap(), it.next().unwrap());
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    assert!((now - start).abs() < 60 && activity >= start && activity <= now, "{out} vs now {now}");

    let (code, _, err) = h.cli(&["jobs", "-t", "nosuch"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("nosuch"), "{err}");
    let (code, _, err) = h.cli(&["jobs", "extra"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("unexpected argument"), "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn status_justify_and_separator_move_the_window_list() {
    let h = Harness::start("justify").await;
    // A right side that starts with the quoted pane title, whatever the
    // default is these days: the assertions below look for the quote.
    h.cli(&["set", "-g", "status-right", "\"#T\" %H:%M"]).await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "j", "-n", "aa"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["new-window", "-d", "-t", "j", "-n", "bb"]).await;
    let status = |s: &vt100::Screen| s.rows(0, COLS).last().unwrap();
    // The separator goes between the labels, the list starts after "[j] ".
    h.cli(&["set", "-g", "window-status-separator", " | "]).await;
    c.wait_for("separator", |s| status(s).contains("0:aa") && status(s).contains(" | 1:bb")).await;
    assert_eq!(status(c.screen.screen()).find("0:aa"), Some(4), "{}", status(c.screen.screen()));
    // right: the list ends one gap before the right side, which starts
    // with the quoted pane title.
    h.cli(&["set", "-g", "status-justify", "right"]).await;
    c.wait_for("right-justified", |s| status(s).contains("1:bb \"")).await;
    // centre: away from both sides, and `center` spells it too.
    h.cli(&["set", "-g", "status-justify", "center"]).await;
    assert_eq!(h.cli(&["show", "-gv", "status-justify"]).await.1.trim(), "centre");
    c.wait_for("centred", |s| {
        let row = status(s);
        row.find("0:aa").is_some_and(|at| at > 6) && !row.contains("1:bb \"") && row.contains("1:bb  ")
    })
    .await;
    let (code, _, err) = h.cli(&["set", "-g", "status-justify", "sideways"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("left, centre, right or absolute-centre"), "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn one_shot_formats_run_their_shell_pieces() {
    let h = Harness::start("oneshot").await;
    h.cli(&["new", "-d", "-s", "os"]).await;
    // display-message -p is answered now: a #(command) nobody has run yet
    // runs here, not "next status-interval".
    // A command has 3 seconds (`ONE_SHOT_SHELL_TIMEOUT`): pwsh starting on a
    // machine running two whole suites once took longer. A command that ran
    // out answers empty and stays so until the status line runs it again,
    // so each try asks for another.
    let mut got = Vec::new();
    for i in 1..=3 {
        let (code, out, err) =
            h.cli(&["display-message", "-p", &format!("#(echo one-shot-ok-{i})|#{{session_name}}")]).await;
        assert_eq!(code, 0, "{err}");
        got.push(out.trim().to_string());
        if out.trim() == format!("one-shot-ok-{i}|os") {
            break;
        }
    }
    assert!(got.last().is_some_and(|l| l.starts_with("one-shot-ok-") && l.ends_with("|os")), "{got:?}");
    // ...with a leash: a command that hangs is given up on, and the
    // server answers anyway.
    let started = Instant::now();
    // The leash bounds the run, not the start: on a machine running the whole
    // suite a process can take seconds to start (seen: answers in 12.5 s,
    // twice in ten runs). A leash not kept waits for the whole minute.
    let hang = if cfg!(windows) { "[#(Start-Sleep 60; echo late)]" } else { "[#(sleep 60; echo late)]" };
    let (code, out, _) = h.cli(&["display-message", "-p", hang]).await;
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "[]");
    assert!(started.elapsed() < Duration::from_secs(30), "took {:?}", started.elapsed());
    // The server is fine after that, and jobs -F runs its pieces the same way.
    let (_, out, _) = h.cli(&["display-message", "-p", "#{session_name}"]).await;
    assert_eq!(out.trim(), "os");
    let mut got = Vec::new();
    for i in 1..=3 {
        let (_, out, _) = h.cli(&["jobs", "-t", "os:0.0", "-F", &format!("#(echo in-jobs-{i}) #{{pane_index}}")]).await;
        got.push(out.trim().to_string());
        if out.trim() == format!("in-jobs-{i} 0") {
            break;
        }
    }
    assert!(got.last().is_some_and(|l| l.starts_with("in-jobs-") && l.ends_with(" 0")), "{got:?}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_session_keeps_its_saved_size() {
    let h = Harness::start("savesize").await;
    h.cli(&["new", "-d", "-s", "keeper"]).await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "sz", "-x", "100", "-y", "30"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["save-session", "-t", "sz"]).await;
    let file = std::fs::read_dir(&h.sessions_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .find(|t| t.contains("\"name\": \"sz\""))
        .expect("a saved file for sz");
    assert!(file.contains("\"size\""), "the size is in the file: {file}");
    h.cli(&["kill-session", "-t", "sz"]).await;
    // Resumed from a script (nothing attaching), it is the size it was.
    let (code, _, err) = h.cli(&["resume", "sz"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["display-message", "-p", "-t", "sz:0", "#{window_width}x#{window_height}"]).await;
    assert_eq!(out.trim(), "100x30");
    h.cli(&["kill-server"]).await;
}

/// Whether process `pid` runs, asked of Windows itself (no `tasklist`).
#[cfg(windows)]
fn windows_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        return false;
    }
    let mut code = 0u32;
    let ok = unsafe { GetExitCodeProcess(h, &mut code) };
    unsafe { CloseHandle(h) };
    ok != 0 && code == STILL_ACTIVE as u32
}

#[cfg(not(windows))]
fn windows_alive(_: u32) -> bool {
    unreachable!("Windows only")
}
/// `split-window -N count` makes that many panes at once and tiles them;
/// `-d` keeps the focus; a window too small for all of them says how many
/// it made and keeps them.
/// `undo-kill`: a pane or window killed by a command is kept, its program
/// running, for `undo-kill-time` seconds, and comes back where it was;
/// after that, or when its program ends meanwhile, it is gone for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_killed_pane_or_window_comes_back_with_undo_kill() {
    let h = Harness::start("undokill").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "u", "-x", "120", "-y", "40"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["split-window", "-h", "-d", "-t", "u"]).await;
    h.cli(&["split-window", "-v", "-d", "-t", "u:0.1"]).await;
    let panes = async || {
        h.cli(&["list-panes", "-t", "u:0", "-F", "#{pane_id} #{pane_pid} #{pane_width}x#{pane_height}"]).await.1
    };
    let before = panes().await;
    assert_eq!(before.lines().count(), 3, "{before}");
    let middle = before.lines().nth(1).unwrap().to_string();
    let id = middle.split(' ').next().unwrap().to_string();

    // Killed, then back: same pane (id and process), same layout.
    assert_eq!(h.cli(&["kill-pane", "-t", &id]).await.0, 0);
    assert_eq!(panes().await.lines().count(), 2);
    let (code, _, err) = h.cli(&["undo-kill"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(panes().await, before, "back as it was");
    assert_eq!(h.cli(&["display-message", "-p", "-t", "u", "#{pane_id}"]).await.1.trim(), id, "and active");
    let (code, _, err) = h.cli(&["undo-kill"]).await;
    assert!(code != 0 && err.contains("nothing to undo"), "{err}");

    // A window: back at its place, with its name.
    h.cli(&["new-window", "-d", "-t", "u", "-n", "second"]).await;
    h.cli(&["new-window", "-d", "-t", "u", "-n", "third"]).await;
    let windows = async || h.cli(&["list-windows", "-t", "u"]).await.1;
    assert_eq!(h.cli(&["kill-window", "-t", "u:1"]).await.0, 0);
    assert!(!windows().await.contains("second"));
    assert_eq!(h.cli(&["undo-kill"]).await.0, 0);
    let list = windows().await;
    assert!(list.lines().nth(1).is_some_and(|l| l.starts_with("1: second")), "{list}");
    assert!(list.lines().nth(2).is_some_and(|l| l.starts_with("2: third")), "{list}");

    // A kept pane whose program ends is gone.
    let ids =
        async || -> Vec<String> { panes().await.lines().map(|l| l.split(' ').next().unwrap().to_string()).collect() };
    let old = ids().await;
    let brief: &[&str] =
        if cfg!(windows) { &["cmd.exe", "/c", "ping -n 2 127.0.0.1 >nul"] } else { &["/bin/sh", "-c", "sleep 1"] };
    let (code, _, err) = h.cli(&[&["split-window", "-d", "-t", "u:0"], brief].concat()).await;
    assert_eq!(code, 0, "{err}");
    let short = ids().await.into_iter().find(|i| !old.contains(i)).unwrap();
    // Asked in this process: `tasklist` takes seconds on a loaded machine
    // (4.5 and 9.5 seen), longer than a pane is kept.
    let running = |pid: &str| {
        if cfg!(windows) {
            windows_alive(pid.parse().unwrap())
        } else {
            std::process::Command::new("kill")
                .args(["-0", pid])
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        }
    };
    // Waited for rather than slept on: a loaded machine is slow to start
    // and to end processes.
    let gone = async |pid: &str, what: &str| {
        let deadline = Instant::now() + Duration::from_secs(15);
        while running(pid) {
            assert!(Instant::now() < deadline, "{what}: process {pid} still running");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let pid_of = async |id: &str| {
        let out = h.cli(&["display-message", "-p", "-t", id, "#{pane_pid}"]).await.1;
        out.trim().to_string()
    };
    let short_pid = pid_of(&short).await;
    assert_eq!(h.cli(&["kill-pane", "-t", &short]).await.0, 0);
    gone(&short_pid, "the short job").await;
    // Its exit reaches the server a moment after the process is gone.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (code, _, err) = h.cli(&["undo-kill"]).await;
    assert!(code != 0 && err.contains("nothing to undo"), "{err}");

    // Past the time: gone. And 0 keeps nothing. (3 seconds: the check
    // below must see the program still kept, on a loaded machine too.)
    h.cli(&["set", "-g", "undo-kill-time", "3"]).await;
    let line = panes().await.lines().nth(1).unwrap().to_string();
    let (id, pid) =
        line.split_once(' ').map(|(i, rest)| (i.to_string(), rest.split(' ').next().unwrap().to_string())).unwrap();
    let killed = Instant::now();
    h.cli(&["kill-pane", "-t", &id]).await;
    let kill_took = killed.elapsed();
    let kept = running(&pid);
    let check_took = killed.elapsed() - kill_took;
    assert!(kept, "kept, the program still runs: pid {pid}; kill-pane took {kill_took:?}, the check {check_took:?}");
    gone(&pid, "past the time, its program is ended").await;
    assert_ne!(h.cli(&["undo-kill"]).await.0, 0);
    h.cli(&["set", "-g", "undo-kill-time", "0"]).await;
    let id = panes().await.lines().nth(1).unwrap().split(' ').next().unwrap().to_string();
    h.cli(&["kill-pane", "-t", &id]).await;
    assert_ne!(h.cli(&["undo-kill"]).await.0, 0);
    // The last pane of a session takes the session with it: not kept.
    h.cli(&["set", "-g", "undo-kill-time", "10"]).await;
    h.cli(&["new", "-d", "-s", "solo"]).await;
    h.cli(&["kill-pane", "-t", "solo"]).await;
    assert_ne!(h.cli(&["has-session", "-t", "solo"]).await.0, 0);
    assert_ne!(h.cli(&["undo-kill"]).await.0, 0);
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn split_window_makes_many_panes_at_once() {
    let h = Harness::start("splitmany").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "g", "-x", "160", "-y", "48"]).await;
    assert_eq!(code, 0, "{err}");
    let panes = async || h.cli(&["list-panes", "-t", "g"]).await.1;
    let (code, _, err) = h.cli(&["split-window", "-d", "-N", "5", "-t", "g"]).await;
    assert_eq!(code, 0, "{err}");
    let list = panes().await;
    assert_eq!(list.lines().count(), 6, "{list}");
    // Tiled: 3 columns of 2 rows, all within a cell of each other.
    let sizes: Vec<(u16, u16)> = list
        .lines()
        .filter_map(|l| l.split_once('[')?.1.split_once(']')?.0.split_once('x'))
        .map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap()))
        .collect();
    let (wmin, wmax) = (sizes.iter().map(|s| s.0).min().unwrap(), sizes.iter().map(|s| s.0).max().unwrap());
    let (hmin, hmax) = (sizes.iter().map(|s| s.1).min().unwrap(), sizes.iter().map(|s| s.1).max().unwrap());
    assert!(wmax - wmin <= 1 && hmax - hmin <= 1, "even: {sizes:?}");
    assert_eq!(h.cli(&["display-message", "-p", "-t", "g", "#{window_layout}"]).await.0, 0);
    // -d: the first pane is still the active one.
    assert!(list.lines().next().unwrap().contains("(active)"), "{list}");
    // Without -d the newest pane takes the focus.
    let (code, _, err) = h.cli(&["split-window", "-N", "2", "-t", "g"]).await;
    assert_eq!(code, 0, "{err}");
    let list = panes().await;
    assert_eq!(list.lines().count(), 8, "{list}");
    assert!(!list.lines().next().unwrap().contains("(active)"), "focus moved: {list}");
    // Too many for a small window: an error naming how many were made,
    // which stay.
    let (code, _, err) = h.cli(&["new", "-d", "-s", "tiny", "-x", "40", "-y", "12"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli(&["split-window", "-d", "-N", "64", "-t", "tiny"]).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("of 64 panes"), "{err}");
    let made: usize = err.split("made ").nth(1).and_then(|s| s.split(' ').next()).unwrap().parse().unwrap();
    assert!(made > 0 && made < 64, "{err}");
    assert_eq!(h.cli(&["list-panes", "-t", "tiny"]).await.1.lines().count(), 1 + made);
    h.cli(&["kill-server"]).await;
}

/// A window squeezed to a few rows and grown back gets its pane split back,
/// and `show-options` prints the styles a theme sets.
#[tokio::test(flavor = "multi_thread")]
async fn a_squeezed_window_gets_its_split_back() {
    let h = Harness::start("squeeze").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "q", "-x", "80", "-y", "41"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["split-window", "-v", "-t", "q"]).await;
    // Top pane 30 rows, bottom 9 (40 rows of panes, one border).
    let heights = async || -> Vec<u16> {
        h.cli(&["list-panes", "-t", "q"])
            .await
            .1
            .lines()
            .filter_map(|l| l.split_once('x')?.1.split_once(']')?.0.parse().ok())
            .collect()
    };
    let now = heights().await;
    let (code, _, err) = h.cli(&["resize-pane", "-t", "q", "-y", "9"]).await;
    assert_eq!(code, 0, "{err} from {now:?}");
    assert_eq!(heights().await, [30, 9]);
    for y in ["4", "41"] {
        let (code, _, err) = h.cli(&["resize-window", "-t", "q", "-y", y]).await;
        assert_eq!(code, 0, "{err}");
    }
    assert_eq!(heights().await, [30, 9], "the split survives the squeeze");
    // Styles read back in the form `set` takes.
    h.cli(&["set", "-g", "status-style", "fg=#c0caf5,bg=#16161e"]).await;
    assert_eq!(h.cli(&["show-options", "-gv", "status-style"]).await.1.trim(), "fg=#c0caf5,bg=#16161e");
    assert!(h.cli(&["show-options", "-g"]).await.1.contains("pane-active-border-style"));
    h.cli(&["kill-server"]).await;
}

/// `resize-pane -x/-y` reaches the size asked for whichever pane of a split
/// it is given: the first, a middle one, or the last (whose edge is its
/// leading one, which once sent it the wrong way to the far end).
#[tokio::test(flavor = "multi_thread")]
async fn resize_pane_reaches_the_size_from_any_position() {
    let h = Harness::start("resizeany").await;
    for (session, split, flag, dim) in [("tall", "-v", "-y", 1usize), ("wide", "-h", "-x", 0usize)] {
        let (code, _, err) = h.cli(&["new", "-d", "-s", session, "-x", "40", "-y", "41"]).await;
        assert_eq!(code, 0, "{err}");
        h.cli(&["split-window", split, "-t", session]).await;
        h.cli(&["split-window", split, "-t", session]).await;
        // 40 cells of panes along the split, two borders: 38 to share, and
        // the other two keep at least one each.
        let total = 38;
        let sizes = async || -> Vec<u16> {
            h.cli(&["list-panes", "-t", session])
                .await
                .1
                .lines()
                .filter_map(|l| {
                    let wh = l.split_once('[')?.1.split_once(']')?.0;
                    let (w, h) = wh.split_once('x')?;
                    [w, h][dim].parse().ok()
                })
                .collect()
        };
        for pane in 0..3 {
            for want in [1u16, 5, 12, 20, total - 2] {
                let target = format!("{session}:0.{pane}");
                let (code, _, err) = h.cli(&["resize-pane", "-t", &target, flag, &want.to_string()]).await;
                assert_eq!(code, 0, "{err}");
                let got = sizes().await;
                assert_eq!(got[pane], want, "{session} pane {pane} {flag} {want}: {got:?}");
                assert_eq!(got.iter().sum::<u16>(), total, "{got:?}");
            }
        }
    }
    h.cli(&["kill-server"]).await;
}

/// One HTTP request, the way the phone's page makes it: (status, body).
async fn http(addr: std::net::SocketAddr, method: &str, path: &str, key: &str, body: &str) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: phone\r\nX-Keepane-Key: {key}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default())
}

/// A request for a shared link: status, head (as text), body (as bytes).
async fn fetch(url: &str, method: &str, extra: &str) -> (u16, String, Vec<u8>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url.strip_prefix("http://").unwrap();
    let (host, path) = rest.split_once('/').unwrap();
    let mut s = tokio::net::TcpStream::connect(host).await.unwrap();
    s.write_all(format!("{method} /{path} HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n").as_bytes()).await.unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).await.unwrap();
    let end = out.windows(4).position(|w| w == b"\r\n\r\n").expect("a head");
    let head = String::from_utf8_lossy(&out[..end]).into_owned();
    let status = head.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, head, out[end + 4..].to_vec())
}

/// What a server had comes back when the next one starts
/// (`restore-on-start`, on unless turned off): its sessions, and its
/// shares on the same links; a share ended before is still listed, ended.
#[tokio::test(flavor = "multi_thread")]
async fn sessions_and_shares_come_back_when_a_server_starts() {
    let a = Harness::start("keep").await;
    let kept = a.sessions_dir.clone();
    let files = kept.with_extension("files");
    let _ = std::fs::remove_dir_all(&files);
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("notes.txt"), "kept").unwrap();
    a.cli(&["new", "-d", "-s", "kept"]).await;
    a.cli(&["new", "-d", "-s", "gone"]).await;
    assert_eq!(a.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await.0, 0);
    let (code, out, err) = a.cli_at(&files, &["share", "notes.txt"]).await;
    assert_eq!(code, 0, "{err}");
    let token = out.split("/s/").nth(1).map(|t| t[..22].to_string()).expect(&out);
    let (code, _, err) = a.cli_at(&files, &["share", "notes.txt", "--for", "1h"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(a.cli(&["share", "stop", "2"]).await.0, 0);
    a.wait_for_cli("saved", &["list-saved"], |_, out| out.contains("kept: saved") && out.contains("gone: saved")).await;
    // Killed by hand: its save put aside, listed so.
    assert_eq!(a.cli(&["kill-session", "-t", "gone"]).await.0, 0);
    let (_, saved, _) = a.cli(&["list-saved"]).await;
    assert!(saved.contains("gone: saved") && saved.contains("(killed: resume brings it back)"), "{saved}");
    a.cli(&["kill-server"]).await;

    // The next server, reading that sessions directory at start.
    let dir = kept.to_string_lossy().replace('\\', "/");
    let config = format!("set -g sessions-dir \"{dir}\"\nset -g restore-on-start on\nweb-start -p 0 -b 127.0.0.1\n");
    let b = Harness::start_with("keep2", &config).await;
    // (The harness points each server at a folder of its own after it starts.)
    b.cli(&["set", "-g", "sessions-dir", &kept.to_string_lossy()]).await;
    let (_, sessions, _) = b.cli(&["list-sessions"]).await;
    assert!(sessions.contains("kept:"), "the session back: {sessions}");
    assert!(!sessions.contains("gone:"), "the one killed stays down: {sessions}");
    // `resume` asked by hand brings back every saved one, killed too, and
    // its save is back where a start finds it.
    let (code, out, err) = b.cli(&["restore-session"]).await;
    assert!(code == 0 && out.starts_with("restored 1 session"), "{out} {err}");
    assert!(b.cli(&["list-sessions"]).await.1.contains("gone:"), "resumed");
    assert!(
        keepane::resurrect::find(&kept.join("killed"), "gone").is_none()
            && keepane::resurrect::find(&kept, "gone").is_some(),
        "its save moved back"
    );
    let (_, saved, _) = b.cli(&["list-saved"]).await;
    assert!(saved.contains("gone: saved") && !saved.contains("(killed"), "{saved}");
    // Killed again, back by name. A resume that fails (a damaged save)
    // leaves it aside, not where the next start would bring it back.
    assert_eq!(b.cli(&["kill-session", "-t", "gone"]).await.0, 0);
    let aside = keepane::resurrect::find(&kept.join("killed"), "gone").expect("put aside");
    let good = std::fs::read_to_string(&aside).unwrap();
    let mut bad: serde_json::Value = serde_json::from_str(&good).unwrap();
    bad["session"]["windows"] = serde_json::json!([]);
    std::fs::write(&aside, bad.to_string()).unwrap();
    for resume in [&["resume", "gone"][..], &["restore-session"]] {
        let (_, out, err) = b.cli(resume).await;
        assert!(format!("{out}{err}").contains("has no windows"), "{resume:?}: {out} {err}");
        assert!(aside.exists() && keepane::resurrect::find(&kept, "gone").is_none(), "{resume:?}: still aside");
    }
    std::fs::write(&aside, good).unwrap();
    let (code, _, err) = b.cli(&["resume", "gone"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(b.cli(&["list-sessions"]).await.1.contains("gone:"), "resumed by name");
    // Killed again, its name is free for a new one; listed once, the new.
    assert_eq!(b.cli(&["kill-session", "-t", "gone"]).await.0, 0);
    let (code, _, err) = b.cli(&["new", "-d", "-s", "gone"]).await;
    assert_eq!(code, 0, "{err}");
    let fresh = keepane::resurrect::file_for(&kept, "gone");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !fresh.exists() {
        assert!(Instant::now() < deadline, "the new one saved");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(keepane::resurrect::find(&kept.join("killed"), "gone").is_some(), "the old one still put aside");
    let (_, saved, _) = b.cli(&["list-saved"]).await;
    assert_eq!(saved.lines().filter(|l| l.starts_with("gone:")).count(), 1, "{saved}");
    // Forgotten: both saves go, the older one put aside too.
    b.cli(&["set", "-g", "autosave", "off"]).await;
    let (code, _, err) = b.cli(&["delete-saved", "gone"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, saved, _) = b.cli(&["list-saved"]).await;
    assert!(!saved.contains("gone:"), "{saved}");
    assert!(keepane::resurrect::find(&kept.join("killed"), "gone").is_none(), "the one put aside forgotten too");
    let (_, list, _) = b.cli(&["share", "-l"]).await;
    assert!(list.starts_with("1  file  until ") && list.contains(&format!("/s/{token}")), "on the same link: {list}");
    let (_, j, _) = b.cli(&["share", "-l", "-J"]).await;
    let v: serde_json::Value = serde_json::from_str(&j).unwrap();
    let states: Vec<_> =
        v["shares"].as_array().unwrap().iter().map(|s| (s["id"].clone(), s["state"].clone())).collect();
    assert_eq!(states, [(1.into(), "active".into()), (2.into(), "stopped".into())], "{j}");
    let (_, said, _) = b.cli(&["show-messages"]).await;
    assert!(said.contains("share: 1 share(s) back on their links"), "{said}");
    b.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&files);
}

/// With `restore-on-start off`, a saved session not running keeps its
/// name: a new session or a rename may not take it (its autosave would
/// write over the save); `new -A` brings that one back instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_saved_session_not_running_keeps_its_name() {
    let a = Harness::start("named").await;
    let kept = a.sessions_dir.clone();
    a.cli(&["new", "-d", "-s", "work"]).await;
    a.wait_for_cli("saved", &["list-saved"], |_, out| out.contains("work: saved")).await;
    a.cli(&["kill-server"]).await;
    let dir = kept.to_string_lossy().replace('\\', "/");
    let b = Harness::start_with("named2", &format!("set -g sessions-dir \"{dir}\"\n")).await;
    b.cli(&["set", "-g", "sessions-dir", &kept.to_string_lossy()]).await;
    assert!(!b.cli(&["list-sessions"]).await.1.contains("work:"), "not restored: the option is off");
    let (code, _, err) = b.cli(&["new", "-d", "-s", "work"]).await;
    assert!(code != 0 && err.contains("work is saved") && err.contains("resume work"), "{err}");
    b.cli(&["new", "-d", "-s", "other"]).await;
    let (code, _, err) = b.cli(&["rename-session", "-t", "other", "work"]).await;
    assert!(code != 0 && err.contains("work is saved"), "{err}");
    let (code, _, err) = b.cli(&["new", "-A", "-d", "-s", "work"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(b.cli(&["list-sessions"]).await.1.contains("work:"), "-A brought the saved one back");
    b.cli(&["kill-server"]).await;
}
/// A file and a folder shared (`share`) and fetched over HTTP as a browser
/// would: the file byte for byte, a range of it, a range past its end, its
/// head alone; the folder as a zip this machine's own tool unpacks to the
/// same files; once means once; stopped means gone; a wrong token is 404;
/// every answer a download that cannot run as a page.
#[tokio::test(flavor = "multi_thread")]
async fn files_and_folders_are_shared_by_a_link() {
    let h = Harness::start("share").await;
    h.cli(&["new", "-d", "-s", "sh"]).await;
    let dir = h.sessions_dir.with_extension("share");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("proj/sub")).unwrap();
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 13 % 251) as u8).collect();
    std::fs::write(dir.join("data.bin"), &data).unwrap();
    std::fs::write(dir.join("proj/a.txt"), "hello").unwrap();
    std::fs::write(dir.join("proj/中文.txt"), "你好").unwrap();
    std::fs::write(dir.join("proj/sub/b.bin"), &data[..70_000]).unwrap();
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let link = |out: &str| out.lines().find_map(|l| l.trim().strip_prefix("http://").map(|u| format!("http://{u}")));

    // A file, named where the command ran.
    let (code, out, err) = h.cli_at(&dir, &["share", "data.bin"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("share 1: ") && out.contains("data.bin (file, 292 KB), until "), "{out}");
    let url = link(&out).expect(&out);
    let (status, head, body) = fetch(&url, "GET", "").await;
    assert_eq!(status, 200, "{head}");
    assert!(body == data, "the file, byte for byte ({} bytes came)", body.len());
    for want in [
        "Content-Type: application/octet-stream",
        "Content-Disposition: attachment; filename=\"data.bin\"",
        "Content-Security-Policy: sandbox",
        "Content-Length: 300000",
        "Accept-Ranges: bytes",
    ] {
        assert!(head.contains(want), "{want}: {head}");
    }
    let (status, head, body) = fetch(&url, "GET", "Range: bytes=100-199\r\n").await;
    assert_eq!((status, body.as_slice()), (206, &data[100..200]), "{head}");
    assert!(head.contains("Content-Range: bytes 100-199/300000"), "{head}");
    let (status, head, _) = fetch(&url, "GET", "Range: bytes=300000-\r\n").await;
    assert_eq!(status, 416, "{head}");
    assert!(head.contains("Content-Range: bytes */300000"), "{head}");
    let (status, head, body) = fetch(&url, "HEAD", "").await;
    assert_eq!((status, body.len()), (200, 0), "{head}");
    let wrong = format!("{}AAAAAAAAAAAAAAAAAAAAAA", &url[..url.len() - 22]);
    assert_eq!(fetch(&wrong, "GET", "").await.0, 404);

    // A folder, once: a zip that unpacks to the same files.
    let (code, out, err) = h.cli_at(&dir, &["share", "proj", "--once", "--for", "2h"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("share 2: ") && out.contains("(folder), until ") && out.contains("(2h), once"), "{out}");
    let zip_url = link(&out).expect(&out);
    let (status, head, zip) = fetch(&zip_url, "GET", "").await;
    assert_eq!(status, 200, "{head}");
    assert!(head.contains("filename=\"proj.zip\"") && !head.contains("Content-Length"), "{head}");
    let zip_file = dir.join("got.zip");
    std::fs::write(&zip_file, &zip).unwrap();
    let unpacked = dir.join("unpacked");
    std::fs::create_dir_all(&unpacked).unwrap();
    // Not Windows' tar: it turns each name into the ANSI code page and skips
    // one that does not fit there (中文 under 1252, CI's runners).
    let tool = if cfg!(windows) {
        let script = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}'",
            zip_file.display().to_string().replace('\'', "''"),
            unpacked.display().to_string().replace('\'', "''")
        );
        // Started from PowerShell 7, the module path is 7's: Windows
        // PowerShell then loads 7's Expand-Archive, which fails there (it
        // prints an error and exits 0). Its own path, as from Explorer.
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env_remove("PSModulePath")
            .output()
    } else {
        std::process::Command::new("python3").args(["-m", "zipfile", "-e"]).arg(&zip_file).arg(&unpacked).output()
    };
    match tool {
        Ok(o) if o.status.success() => {
            for f in ["a.txt", "中文.txt", "sub/b.bin"] {
                assert_eq!(
                    std::fs::read(unpacked.join("proj").join(f)).ok(),
                    std::fs::read(dir.join("proj").join(f)).ok(),
                    "{f}"
                );
            }
        }
        Ok(o) => panic!("the zip did not unpack: {}", String::from_utf8_lossy(&o.stderr)),
        Err(e) => eprintln!("no tool to unpack a zip here ({e}): its structure is the unit tests'"),
    }
    // Sent once: ended (the server is told once the answer is out).
    // (Its number, not the word: macOS's temp directory is under /var/folders.)
    h.wait_for_cli("the folder's share ended", &["share", "-l"], |_, out| !out.lines().any(|l| l.starts_with("2  ")))
        .await;
    assert_eq!(fetch(&zip_url, "GET", "").await.0, 404);

    // Counted once: a range that does not reach the end, a HEAD, a 416
    // are not the whole file.
    let (_, list, _) = h.cli(&["share", "-l"]).await;
    assert!(list.lines().next().unwrap_or("").contains(", sent 1  "), "{list}");
    // Stopped: gone. What went on was said on the status line.
    let (_, out, _) = h.cli(&["share", "stop", "1"]).await;
    assert_eq!(out.trim(), "share 1 stopped: its link no longer works");
    assert_eq!(fetch(&url, "GET", "").await.0, 404);
    let (_, said, _) = h.cli(&["show-messages"]).await;
    for want in [
        "share 1: 127.0.0.1 is downloading data.bin",
        "share 1: data.bin sent to 127.0.0.1",
        "share 2: proj sent to 127.0.0.1 (3 file(s)); it was for once: ended",
    ] {
        assert!(said.contains(want), "{want}: {said}");
    }
    // The ways it is asked wrongly.
    for (argv, want) in [
        (vec!["share", "nothing-here.txt"], "nothing-here.txt"),
        (vec!["share", "data.bin", "--for", "2x"], "is not a time"),
        (vec!["share", "stop"], "a share's number, or --all"),
        (vec!["share", "stop", "x"], "is not a share's number"),
        (vec!["share", "a", "b"], "usage: share"),
    ] {
        let (code, _, err) = h.cli_at(&dir, &argv).await;
        assert!(code != 0 && err.contains(want), "{argv:?}: {err}");
    }
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A browser opening a share's link sees what it shares and chooses to
/// download it (docs/design/share-preview.md): Markdown rendered (its HTML
/// as text) or as source; an HTML page in a frame whose sandbox is not this
/// site; a picture, a PDF as they are; a program not shown; a folder's
/// files each on its own page, nothing outside it; a link for once asks
/// first and ends on its one view. The page runs nothing; `?dl=1`, or any
/// client that does not ask for a page, still downloads.
#[tokio::test(flavor = "multi_thread")]
async fn a_browser_sees_what_is_shared_and_chooses_to_download() {
    let h = Harness::start("sharepage").await;
    h.cli(&["new", "-d", "-s", "sp"]).await;
    let dir = h.sessions_dir.with_extension("sharepage");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("proj/sub")).unwrap();
    std::fs::write(dir.join("notes.md"), "# Notes\n\n**bold** <script>alert(1)</script>\n").unwrap();
    std::fs::write(dir.join("page.html"), "<h1>Hi</h1><script>document.title='ran'</script>").unwrap();
    std::fs::write(dir.join("pic.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
    std::fs::write(dir.join("doc.pdf"), b"%PDF-1.4\n%\xe2\xe3\n1 0 obj\n").unwrap();
    std::fs::write(dir.join("tool.bin"), [0u8, 1, 2, 0, 255]).unwrap();
    std::fs::write(dir.join("proj/a.txt"), "hello").unwrap();
    std::fs::write(dir.join("proj/sub/b.txt"), "inner <b>text</b>").unwrap();
    std::fs::write(dir.join("secret.txt"), "the once text").unwrap();
    std::fs::write(dir.join("notes2.md"), "# away soon").unwrap();
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let share = async |what: &[&str]| {
        let (code, out, err) = h.cli_at(&dir, &[&["share"][..], what].concat()).await;
        assert_eq!(code, 0, "{err}");
        out.lines().find_map(|l| l.trim().strip_prefix("http://").map(|u| format!("http://{u}"))).expect(&out)
    };
    let browser = "Accept: text/html,application/xhtml+xml,*/*;q=0.8\r\n";
    let page = async |url: &str| {
        let (status, head, body) = fetch(url, "GET", browser).await;
        (status, head, String::from_utf8_lossy(&body).into_owned())
    };
    let policy =
        |head: &str| head.lines().find_map(|l| l.strip_prefix("Content-Security-Policy: ")).unwrap_or("").to_string();

    // Markdown: rendered, its HTML shown as text; its source; a download.
    let md = share(&["notes.md"]).await;
    let (status, head, body) = page(&md).await;
    assert_eq!(status, 200, "{head}");
    assert!(head.contains("Content-Type: text/html; charset=utf-8"), "{head}");
    let p = policy(&head);
    assert!(p.contains("default-src 'none'") && !p.contains("script-src"), "the page runs nothing: {p}");
    assert!(body.contains("<strong>bold</strong>") && body.contains("&lt;script&gt;"), "{body}");
    assert!(!body.contains("<script"), "{body}");
    assert!(body.contains("href=\"?dl=1\" download") && body.contains(">Source</a>"), "{body}");
    let (_, _, source) = page(&format!("{md}?view=source")).await;
    assert!(source.contains("<pre class=text>") && source.contains("**bold**"), "{source}");
    let (status, head, file) = fetch(&format!("{md}?dl=1"), "GET", browser).await;
    assert!(status == 200 && head.contains("attachment; filename=\"notes.md\""), "{head}");
    assert_eq!(file, std::fs::read(dir.join("notes.md")).unwrap(), "downloaded as it is");

    // HTML: in a frame; the file itself under a sandbox that is not this site.
    let html = share(&["page.html"]).await;
    let (_, _, body) = page(&html).await;
    assert!(body.contains("<iframe class=html sandbox=allow-scripts src=\"?raw=1\""), "{body}");
    assert!(body.contains("Shown in a sandbox"), "{body}");
    let (status, head, raw) = fetch(&format!("{html}?raw=1"), "GET", "").await;
    assert_eq!(status, 200, "{head}");
    let p = policy(&head);
    assert!(head.contains("Content-Type: text/html") && p.starts_with("sandbox allow-scripts"), "{head}");
    assert!(!p.contains("allow-same-origin"), "never this site: {p}");
    assert!(head.contains("Content-Disposition: inline;"), "{head}");
    assert_eq!(raw, std::fs::read(dir.join("page.html")).unwrap());

    // A picture and a PDF as they are; a program not shown.
    let pic = share(&["pic.png"]).await;
    assert!(page(&pic).await.2.contains("<img src=\"?raw=1\""));
    let (_, head, _) = fetch(&format!("{pic}?raw=1"), "GET", "").await;
    assert!(head.contains("Content-Type: image/png") && policy(&head).starts_with("sandbox"), "{head}");
    let pdf = share(&["doc.pdf"]).await;
    assert!(page(&pdf).await.2.contains("<iframe class=pdf src=\"?raw=1\""));
    let (_, head, _) = fetch(&format!("{pdf}?raw=1"), "GET", "").await;
    assert!(head.contains("Content-Type: application/pdf"), "{head}");
    assert!(!policy(&head).contains("sandbox"), "the browser's PDF viewer: {head}");
    let bin = share(&["tool.bin"]).await;
    assert!(page(&bin).await.2.contains("No preview for this kind of file"));
    assert_eq!(fetch(&format!("{bin}?raw=1"), "GET", "").await.0, 415);

    // A folder: its files, each on its own page; nothing outside it.
    let proj = share(&["proj"]).await;
    let (_, _, body) = page(&proj).await;
    assert!(body.contains("href=\"?f=sub\"") && body.contains("href=\"?f=a.txt\""), "{body}");
    assert!(body.find("?f=sub").unwrap() < body.find("?f=a.txt").unwrap(), "folders first");
    let (_, _, inner) = page(&format!("{proj}?f=sub/b.txt")).await;
    assert!(
        inner.contains("inner &lt;b&gt;text&lt;/b&gt;") && inner.contains("href=\"?f=sub/b.txt&amp;dl=1\""),
        "{inner}"
    );
    let (_, _, sub) = page(&format!("{proj}?f=sub")).await;
    assert!(sub.contains("href=\"?f=sub/b.txt\""), "{sub}");
    for bad in ["../notes.md", "sub/../../notes.md", "/etc/passwd", "sub\\..\\a.txt", ""] {
        let (status, _, body) = page(&format!("{proj}?f={bad}")).await;
        assert!(status == 404 && body.contains("No such file here"), "{bad}: {status} {body}");
        assert!(!body.contains("This link has ended"), "the link lives on: {body}");
    }
    let (status, head, a) = fetch(&format!("{proj}?f=a.txt&dl=1"), "GET", browser).await;
    assert!(status == 200 && a == b"hello" && head.contains("filename=\"a.txt\""), "{head}");

    // Once: asks first; its one view shows it and ends it.
    let once = share(&["secret.txt", "--once"]).await;
    let (_, _, gate) = page(&once).await;
    assert!(gate.contains("works once") && gate.contains("href=\"?view=1\">View</a>"), "{gate}");
    assert!(!gate.contains("the once text"), "nothing of it before the view: {gate}");
    assert_eq!(page(&once).await.0, 200, "asking is not using it");
    assert_eq!(fetch(&format!("{once}?raw=1"), "GET", "").await.0, 404, "no picture or frame of its own");
    let (_, _, seen) = page(&format!("{once}?view=1")).await;
    assert!(seen.contains("the once text"), "{seen}");
    let (status, _, after) = page(&once).await;
    assert!(status == 404 && after.contains("This link has ended"), "{status} {after}");

    // An empty file says so; a file away from its place is not an ended
    // link (it comes back with the file).
    std::fs::write(dir.join("empty.txt"), "").unwrap();
    let empty = share(&["empty.txt"]).await;
    assert!(page(&empty).await.2.contains("This file is empty."));
    let away = share(&["notes2.md"]).await;
    std::fs::remove_file(dir.join("notes2.md")).unwrap();
    let (status, _, body) = page(&away).await;
    assert!(status == 404 && body.contains("Not here right now") && !body.contains("has ended"), "{status} {body}");

    // Said on the status line: views apart from downloads.
    let msgs = h.cli(&["show-messages"]).await.1;
    assert!(msgs.contains("127.0.0.1 is viewing notes.md"), "{msgs}");
    assert!(msgs.contains("secret.txt viewed by 127.0.0.1; it was for once: ended"), "{msgs}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A request over TLS, trusting `ca` only: status and body; or why the
/// handshake failed.
async fn https(addr: std::net::SocketAddr, ca: &[u8], path: &str, key: &str) -> Result<(u16, String), String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut roots = rustls::RootCertStore::empty();
    roots.add(rustls::pki_types::CertificateDer::from(ca.to_vec())).map_err(|e| e.to_string())?;
    let config =
        rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let name = rustls::pki_types::ServerName::IpAddress(addr.ip().into());
    let mut s = tokio_rustls::TlsConnector::from(std::sync::Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(|e| e.to_string())?;
    let req = format!("GET {path} HTTP/1.1\r\nHost: phone\r\nX-Keepane-Key: {key}\r\n\r\n");
    s.write_all(req.as_bytes()).await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    // A stream (`/api/watch`) ends at its first event: enough to show it flows.
    let mut buf = [0u8; 8192];
    loop {
        match tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => out.extend_from_slice(&buf[..n]),
            Ok(Err(e)) => return Err(e.to_string()),
            Err(_) => return Err(format!("no more in 5 s after {:?}", String::from_utf8_lossy(&out))),
        }
        if path.starts_with("/api/watch") && out.windows(6).any(|w| w == b"data: ") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    let status = text.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
    Ok((status, text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default()))
}

/// HTTPS on the page's own port (`web-tls`, on by default): the same
/// answers as HTTP, verified by keepane's local CA (served at /ca.crt with
/// no key, its fingerprint in /api/info), a pane's screen streamed over it;
/// HTTP on the same port as it always was. With web-tls off: no TLS, no CA.
#[tokio::test(flavor = "multi_thread")]
async fn the_page_answers_https_on_the_same_port() {
    let h = Harness::start("web-tls").await;
    h.cli(&["new", "-d", "-s", "t"]).await;
    let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let url = keepane::web::status_url(&status).expect(&status).to_string();
    let port: u16 = url["http://127.0.0.1:".len()..].split('/').next().unwrap().parse().unwrap();
    let key = url.split("#k=").nth(1).unwrap().to_string();
    let addr = std::net::SocketAddr::new("127.0.0.1".parse().unwrap(), port);
    let (code, info) = http(addr, "GET", "/api/info", &key, "").await;
    assert_eq!(code, 200, "{info}");
    // The CA, as a phone downloads it: no key.
    let (code, head, ca) = fetch(&format!("http://127.0.0.1:{port}/ca.crt"), "GET", "").await;
    assert_eq!(code, 200, "{head}");
    assert!(head.contains("application/x-x509-ca-cert"), "{head}");
    use sha2::Digest;
    let fp = sha2::Sha256::digest(&ca).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
    assert!(info.contains(&format!("\"ca\":\"{fp}\"")), "{info} vs {fp}");
    // The same answer over TLS, trusting that CA alone.
    let (code, over_tls) = https(addr, &ca, "/api/info", &key).await.unwrap();
    assert_eq!((code, over_tls.as_str()), (200, info.as_str()));
    let (code, _) = https(addr, &ca, "/api/info", "wrong").await.unwrap();
    assert_eq!(code, 401, "the key, as over HTTP");
    let pane = h.cli(&["display-message", "-p", "-t", "t", "#{pane_id}"]).await.1.trim().replace('%', "%25");
    let (code, events) = https(addr, &ca, &format!("/api/watch?pane={pane}"), &key).await.unwrap();
    assert!(code == 200 && events.contains("data: {"), "{code} {events}");
    // Another CA's trust: refused.
    let mut p = rcgen::CertificateParams::default();
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let other = p.self_signed(&rcgen::KeyPair::generate().unwrap()).unwrap();
    assert!(https(addr, other.der(), "/api/info", &key).await.is_err(), "a CA that is not this one");
    // HTTP alongside, as before.
    assert_eq!(http(addr, "GET", "/api/info", &key, "").await.0, 200);

    // Off: TLS is not spoken, and there is no CA to download.
    h.cli(&["set", "-g", "web-tls", "off"]).await;
    h.cli(&["web-stop"]).await;
    let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let url = keepane::web::status_url(&status).expect(&status).to_string();
    let port: u16 = url["http://127.0.0.1:".len()..].split('/').next().unwrap().parse().unwrap();
    let key = url.split("#k=").nth(1).unwrap().to_string();
    let addr = std::net::SocketAddr::new("127.0.0.1".parse().unwrap(), port);
    assert!(https(addr, &ca, "/api/info", &key).await.is_err());
    assert_eq!(fetch(&format!("http://127.0.0.1:{port}/ca.crt"), "GET", "").await.0, 404);
    let (code, info) = http(addr, "GET", "/api/info", &key, "").await;
    assert!(code == 200 && info.contains("\"ca\":null"), "{info}");
    h.cli(&["kill-server"]).await;
}

/// More than one network card: `-b` with each address serves on every
/// one, the same key and port; an address this machine does not have is
/// an error, not left out quietly.
#[tokio::test(flavor = "multi_thread")]
async fn web_serves_on_every_address_it_is_given() {
    let h = Harness::start("web-many").await;
    h.cli(&["new", "-d", "-s", "m"]).await;
    // 192.0.2.1 is a documentation address: no machine has it.
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1,192.0.2.1"]).await;
    assert!(code != 0 && err.contains("192.0.2.1") && err.contains("an address of this machine"), "{err}");
    // First or not, the same word: the address, not the port.
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "192.0.2.1"]).await;
    assert!(code != 0 && err.contains("an address of this machine") && !err.contains("--port"), "{err}");
    let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1", "-b", "::1"]).await;
    assert_eq!(code, 0, "{err}");
    let url = keepane::web::status_url(&status).expect(&status).to_string();
    let port: u16 = url["http://127.0.0.1:".len()..].split('/').next().unwrap().parse().unwrap();
    let key = url.split("#k=").nth(1).unwrap();
    assert!(status.contains(&format!("also http://[::1]:{port}/#k={key}")), "{status}");
    for ip in ["127.0.0.1", "::1"] {
        let addr = std::net::SocketAddr::new(ip.parse().unwrap(), port);
        let (code, body) = http(addr, "GET", "/api/info", key, "").await;
        assert_eq!(code, 200, "{ip}: {body}");
    }
    h.cli(&["kill-server"]).await;
}

/// The page served when the server ended comes back with the sessions
/// (`__server --restore`, what the logon entry runs) as it was served, and
/// `web-resume` (what `restart-server` asks) says so; after `web-stop`, it
/// does not.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_page_comes_back_with_the_sessions() {
    let h = Harness::start("web-again").await;
    h.cli(&["new", "-d", "-s", "w"]).await;
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1", "-r"]).await;
    assert_eq!(code, 0, "{err}");
    let kept = keepane::link::dir(&h.socket).join("web");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "-p 0 -b 127.0.0.1 -r\n");
    // A server after this one, restoring: its own sessions directory, never
    // the real one (it would bring back the developer's sessions).
    let config = h.sessions_dir.with_extension("conf");
    std::fs::write(&config, format!("set -g sessions-dir '{}'\n", h.sessions_dir.display())).unwrap();
    let again = async |h: &Harness| {
        h.cli(&["kill-server"]).await;
        let pipe = pipe_name(&h.socket);
        let deadline = Instant::now() + Duration::from_secs(10);
        while open_pipe(&pipe).is_ok() {
            assert!(Instant::now() < deadline, "the server did not end");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let (s, config) = (h.socket.clone(), config.clone());
        tokio::spawn(async move {
            // The old server's pipe may outlast it a moment (a busy machine).
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let options = keepane::server::RunOptions { force_restore: true, config: Some(config.clone()) };
                match keepane::server::run_with(s.clone(), options).await {
                    Err(e) if format!("{e:#}").contains("already running") && Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(100)).await
                    }
                    r => break r.unwrap(),
                }
            }
        });
        let deadline = Instant::now() + Duration::from_secs(10);
        while open_pipe(&pipe).is_err() {
            assert!(Instant::now() < deadline, "the server did not come up");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Something to keep it up (one with no session ends itself).
        h.cli(&["new", "-d", "-s", "w2"]).await;
        h.cli(&["web-status"]).await.1
    };
    let status = again(&h).await;
    let url = keepane::web::status_url(&status).expect(&status).to_string();
    assert!(url.starts_with("http://127.0.0.1:") && status.contains(" · read-only · "), "{status}");
    let addr: std::net::SocketAddr = url["http://".len()..].split('/').next().unwrap().parse().unwrap();
    let key = url.split("#k=").nth(1).unwrap();
    assert_eq!(http(addr, "GET", "/api/info", key, "").await.0, 200);
    let (code, said, _) = h.cli(&["web-resume"]).await;
    assert_eq!((code, keepane::web::status_url(&said)), (0, Some(url.as_str())), "served already: how");

    // Stopped: the next server does not serve it.
    assert_eq!(h.cli(&["web-stop"]).await.0, 0);
    assert!(!kept.exists());
    let status = again(&h).await;
    assert_eq!(status.trim(), "off: `keepane web` starts it");
    let (code, said, _) = h.cli(&["web-resume"]).await;
    assert_eq!((code, said.trim()), (0, "off: it was not served when the server ended"));
    h.cli(&["kill-server"]).await;
    std::fs::remove_file(&config).ok();
}

/// The phone's inbox: each waiting message whole, in order; to the top,
/// deleted and brought back; what the pane works on and what it finished.
/// Only POST changes anything, and not on a read-only page.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_page_shows_and_orders_an_inbox() {
    let h = Harness::start("web-inbox").await;
    h.cli(&["new", "-d", "-s", "ib"]).await;
    let p = pane_id(&h, "ib:0.0").await;
    let t = format!("%{p}");
    h.cli(&["rename-pane", "-t", &t, "agent"]).await;
    h.cli(&["set-work-mode", "-t", &t, "ai"]).await;
    for text in ["one", "two\nsecond line", "three"] {
        h.cli(&["send-message", "-t", &t, text]).await;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = std::sync::Arc::new(keepane::web::State::new(&h.socket, "k3y", false));
    tokio::spawn(keepane::web::serve(listener, state));
    let q = format!("/api/inbox?pane=%25{p}");
    let inbox = async || -> serde_json::Value {
        let (code, body) = http(addr, "GET", &q, "k3y", "").await;
        assert_eq!(code, 200, "{body}");
        serde_json::from_str(&body).unwrap()
    };
    let ids = |v: &serde_json::Value| -> Vec<u64> {
        v["queued"].as_array().unwrap().iter().map(|m| m["id"].as_u64().unwrap()).collect()
    };
    let v = inbox().await;
    assert_eq!(ids(&v), [1, 2, 3]);
    assert_eq!(v["queued"][1]["text"], "two\nsecond line", "whole, not its first line");
    assert_eq!((v["name"].as_str(), v["current"].is_null()), (Some("agent"), true));
    // To the top; deleted; brought back.
    let act = |q: &str| format!("/api/message?{q}&pane=%25{p}");
    assert_eq!(http(addr, "POST", &act("do=top&id=3"), "k3y", "").await.0, 200);
    assert_eq!(ids(&inbox().await), [3, 1, 2]);
    assert_eq!(http(addr, "POST", &act("do=drop&id=1"), "k3y", "").await.0, 200);
    assert_eq!(ids(&inbox().await), [3, 2]);
    assert_eq!(http(addr, "POST", &act("do=undo"), "k3y", "").await.0, 200);
    assert_eq!(ids(&inbox().await), [3, 1, 2]);
    // What is not an action, or not by POST, or no such message.
    assert_eq!(http(addr, "POST", &act("do=kill&id=1"), "k3y", "").await.0, 400);
    assert_eq!(http(addr, "POST", &act("do=top"), "k3y", "").await.0, 400, "no id");
    assert_eq!(http(addr, "GET", &act("do=drop&id=1"), "k3y", "").await.0, 405);
    assert_eq!(http(addr, "POST", &act("do=drop&id=99"), "k3y", "").await.0, 404);
    // The pane whose inbox, always (a number is its machine's: another
    // machine's pane is done there): none, or one that is not, refused.
    assert_eq!(http(addr, "POST", "/api/message?do=top&id=2", "k3y", "").await.0, 400, "no pane");
    assert_eq!(http(addr, "POST", &act("do=top&id=2"), "k3y", "").await.0, 200);
    assert_eq!(ids(&inbox().await), [2, 3, 1]);
    assert_eq!(http(addr, "POST", "/api/message?do=top&id=3&pane=%25999", "k3y", "").await.0, 404);
    assert_eq!(http(addr, "POST", "/api/message?do=top&id=3&pane=x", "k3y", "").await.0, 400);
    assert_eq!(http(addr, "POST", &format!("/api/message?do=top&id=3&pane=%25{p}"), "k3y", "").await.0, 200);
    assert_eq!(ids(&inbox().await), [3, 2, 1]);
    assert_eq!(http(addr, "POST", &format!("/api/message?do=up&id=1&pane=%25{p}"), "k3y", "").await.0, 200);
    assert_eq!(ids(&inbox().await), [3, 1, 2]);
    // Its agent takes the first: working on it; then done, and finished.
    h.cli_in(Some(p), &["pane-ready"]).await;
    let v = inbox().await;
    assert_eq!((v["current"]["id"].as_u64(), ids(&v)), (Some(3), vec![1, 2]));
    let (_, list) = http(addr, "GET", "/api/panes", "k3y", "").await;
    assert!(list.contains("\"working\":3"), "{list}");
    h.cli(&["send-keys", "-t", &t, "x"]).await;
    h.cli_in(Some(p), &["pane-ready"]).await;
    let v = inbox().await;
    assert_eq!((v["recent"][0]["id"].as_u64(), v["recent"][0]["stage"].as_str()), (Some(3), Some("done")), "{v}");
    // Read-only: looking, yes; ordering, no.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ro = listener.local_addr().unwrap();
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, "k3y", true))));
    assert_eq!(http(ro, "GET", &q, "k3y", "").await.0, 200);
    assert_eq!(http(ro, "POST", "/api/message?do=top&id=2", "k3y", "").await.0, 403);
    h.cli(&["kill-server"]).await;
}

/// `keepane web` end to end over real HTTP: the key is asked for, the list
/// names the panes, text typed on the phone runs in the pane (`-` first
/// included), the screen comes back with it, and the ⋯ menu splits.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_page_lists_shows_types_and_splits() {
    let h = Harness::start("web").await;
    h.cli(&["new", "-d", "-s", "w"]).await;
    h.wait_capture("w:0", "shell prompt", |t| t.contains("keepane>")).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = std::sync::Arc::new(keepane::web::State::new(&h.socket, "k3y-for-the-test", false));
    tokio::spawn(keepane::web::serve(listener, state));
    let key = "k3y-for-the-test";

    assert_eq!(http(addr, "GET", "/api/panes", "wrong", "").await.0, 401);
    let (code, page) = http(addr, "GET", "/", "", "").await;
    assert_eq!(code, 200);
    assert!(page.contains("<title>keepane</title>"));
    let (code, list) = http(addr, "GET", "/api/panes", key, "").await;
    assert_eq!(code, 200, "{list}");
    assert!(list.contains("\"session\":\"w\""), "{list}");
    let id = list.split("\"id\":\"%").nth(1).and_then(|s| s.split('"').next()).unwrap().to_string();
    let pane = format!("%25{id}"); // %N, as a query writes it

    // Typed on the phone, run here. A leading `-` is text, not a flag.
    let (code, err) = http(addr, "POST", &format!("/api/send?pane={pane}"), key, "echo -from-the-phone-7").await;
    assert_eq!(code, 200, "{err}");
    assert_eq!(http(addr, "POST", &format!("/api/send?pane={pane}&key=Enter"), key, "").await.0, 200);
    h.wait_capture("w:0", "the command's output", |t| t.lines().any(|l| l.trim() == "-from-the-phone-7")).await;
    let (code, screen) = http(addr, "GET", &format!("/api/screen?pane={pane}&history=20"), key, "").await;
    assert_eq!(code, 200);
    assert!(screen.contains("-from-the-phone-7"), "{screen}");

    // The grid's list (`tail=N`): each pane's last lines, what it printed
    // last at the end (not the prompt waiting); only when asked, and only
    // 1 to 8 lines.
    http(addr, "POST", &format!("/api/send?pane={pane}"), key, "echo -and-then-8").await;
    http(addr, "POST", &format!("/api/send?pane={pane}&key=Enter"), key, "").await;
    h.wait_capture("w:0", "the second output", |t| t.lines().any(|l| l.trim() == "-and-then-8")).await;
    let (code, list) = http(addr, "GET", "/api/panes?tail=4", key, "").await;
    assert_eq!(code, 200, "{list}");
    let v: serde_json::Value = serde_json::from_str(&list).unwrap();
    let tail: Vec<&str> = v[0]["tail"].as_array().expect(&list).iter().filter_map(|l| l.as_str()).collect();
    assert!((2..=4).contains(&tail.len()) && tail.last() == Some(&"-and-then-8"), "{tail:?}");
    assert!(tail.contains(&"-from-the-phone-7"), "{tail:?}");
    let (_, one) = http(addr, "GET", "/api/panes?tail=1", key, "").await;
    let v: serde_json::Value = serde_json::from_str(&one).unwrap();
    assert_eq!(v[0]["tail"], serde_json::json!(["-and-then-8"]), "{one}");
    for n in ["0", "9", "x"] {
        let (code, list) = http(addr, "GET", &format!("/api/panes?tail={n}"), key, "").await;
        assert!(code == 200 && !list.contains("\"tail\""), "{n}: {list}");
    }
    for (argv, why) in [
        (vec!["web-tails"], "how many lines, 1 to 8"),
        (vec!["web-tails", "9"], "how many lines, 1 to 8"),
        (vec!["web-tails", "2", "3"], "web-tails"),
    ] {
        let (code, _, err) = h.cli(&argv).await;
        assert!(code != 0 && err.contains(why), "{argv:?}: {err}");
    }

    // A line wider than the pane: as the pane shows it, broken at its edge;
    // joined (`join=1`, for a phone that wraps at its own width), whole.
    let long = format!("L{}", "z".repeat(COLS as usize + 20));
    http(addr, "POST", &format!("/api/send?pane={pane}"), key, &format!("echo {long}")).await;
    http(addr, "POST", &format!("/api/send?pane={pane}&key=Enter"), key, "").await;
    h.wait_capture("w:0", "the long line", |t| {
        t.contains("zzz\n") || t.lines().filter(|l| l.contains("zzz")).count() >= 3
    })
    .await;
    let (_, split) = http(addr, "GET", &format!("/api/screen?pane={pane}&history=20"), key, "").await;
    assert!(!split.contains(&long), "the pane breaks it: {split}");
    let (code, joined) = http(addr, "GET", &format!("/api/screen?pane={pane}&history=20&join=1"), key, "").await;
    assert_eq!(code, 200);
    assert!(joined.contains(&long), "{joined}");

    // The ⋯ menu; the new pane starts in the directory of the pane it came
    // from, not where the web client runs.
    let (cd, there) = if cfg!(windows) { ("cd /d C:\\Windows", "[c:\\windows]") } else { ("cd /usr", "[/usr]") };
    h.cli(&["send-keys", "-t", "w:0", cd, "Enter"]).await;
    h.wait_capture("w:0", "the cd", |t| t.contains("C:\\Windows>") || t.lines().any(|l| l.trim() == "keepane>")).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !h.cli(&["list-panes", "-t", "w"]).await.1.to_ascii_lowercase().contains(there) {
        assert!(Instant::now() < deadline, "the pane never reported its new directory");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (code, err) = http(addr, "POST", &format!("/api/action?pane={pane}&do=split-h"), key, "").await;
    assert_eq!(code, 200, "{err}");
    let list = h.cli(&["list-panes", "-t", "w"]).await.1;
    assert_eq!(list.lines().count(), 2, "{list}");
    assert!(list.lines().nth(1).unwrap().to_ascii_lowercase().contains(there), "{list}");
    // The computer keeps looking where it was: the phone opens the new pane
    // (or window) itself.
    let looked_at = async || h.cli(&["display-message", "-p", "-t", "w", "#{window_index}.#{pane_index}"]).await.1;
    assert_eq!(looked_at().await.trim(), "0.0");
    let (code, err) = http(addr, "POST", &format!("/api/action?pane={pane}&do=new-window"), key, "").await;
    assert_eq!(code, 200, "{err}");
    assert_eq!(h.cli(&["list-windows", "-t", "w"]).await.1.lines().count(), 2);
    assert_eq!(looked_at().await.trim(), "0.0");
    assert_eq!(http(addr, "POST", &format!("/api/action?pane={pane}&do=kill-server"), key, "").await.0, 400);
    assert_eq!(h.cli(&["ls"]).await.0, 0, "the server is still there");
    h.cli(&["kill-server"]).await;
}

/// The phone renames the session and window a pane is in: the name is
/// the body (one starting with `-` included), keepane's rules apply, and a
/// name it does not take comes back as the phone's mistake (400).
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_renames_sessions_windows_and_panes() {
    let h = Harness::start("webrename").await;
    h.cli(&["new", "-d", "-s", "r"]).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let key = "rename-key";
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, key, false))));
    let p = pane_id(&h, "r:0.0").await;
    let at = |what: &str| format!("/api/action?pane=%25{p}&do=rename-{what}");

    let (code, err) = http(addr, "POST", &at("window"), key, "logs on phone").await;
    assert_eq!(code, 200, "{err}");
    let (code, err) = http(addr, "POST", &at("session"), key, "-phone").await;
    assert_eq!(code, 200, "{err}");
    let (_, list) = http(addr, "GET", "/api/panes", key, "").await;
    for want in ["\"windowName\":\"logs on phone\"", "\"session\":\"-phone\""] {
        assert!(list.contains(want), "{want}: {list}");
    }
    assert!(h.cli(&["ls"]).await.1.contains("-phone:"));

    // keepane's rules, and the page's: 400 with the reason.
    let (code, err) = http(addr, "POST", &at("session"), key, "").await;
    assert_eq!(code, 400);
    assert!(err.contains("bad session name"), "{err}");
    assert_eq!(http(addr, "POST", &at("window"), key, &"x".repeat(65)).await.0, 400);
    assert_eq!(http(addr, "POST", &at("window"), key, "two\nlines").await.0, 400);
    // The pane: its name in the list and for messages; keepane's rules (a
    // name another pane has); empty takes it away.
    let (code, err) = http(addr, "POST", &at("pane"), key, "from_phone").await;
    assert_eq!(code, 200, "{err}");
    let (_, list) = http(addr, "GET", "/api/panes", key, "").await;
    assert!(list.contains("\"name\":\"from_phone\""), "{list}");
    let (code, _, err) = h.cli(&["display-message", "-p", "-t", "%from_phone", "#{pane_id}"]).await;
    assert_eq!(code, 0, "{err}");
    // (The session is `-phone` now: the new pane by the old one's id.)
    let (code, _, err) = h.cli(&["split-window", "-d", "-t", &format!("%{p}")]).await;
    assert_eq!(code, 0, "{err}");
    let (_, ids, _) = h.cli(&["list-panes", "-t", &format!("%{p}"), "-F", "#{pane_id}"]).await;
    let other =
        ids.lines().map(|l| l.trim().trim_start_matches('%')).find(|i| *i != p.to_string()).expect("the new pane");
    let (code, err) =
        http(addr, "POST", &format!("/api/action?pane=%25{other}&do=rename-pane"), key, "from_phone").await;
    assert_eq!(code, 400);
    assert!(err.contains("is taken by"), "{err}");
    let (code, err) = http(addr, "POST", &at("pane"), key, "").await;
    assert_eq!(code, 200, "{err}");
    let (_, list) = http(addr, "GET", "/api/panes", key, "").await;
    assert!(!list.contains("from_phone"), "{list}");
    // A read-only page renames nothing.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ro = listener.local_addr().unwrap();
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, key, true))));
    let (code, _) = http(ro, "POST", &at("pane"), key, "looker").await;
    assert_eq!(code, 403);
    h.cli(&["kill-server"]).await;
}

/// A full-screen program (the alternate screen) keeps no history: the
/// wheel, from `send-keys WheelUp` or the phone, reaches it instead, as a
/// terminal sends it (arrow keys to one that did not ask for the mouse);
/// `#{alternate_on}` and the page's list say it is full screen.
#[tokio::test(flavor = "multi_thread")]
async fn the_wheel_reaches_a_full_screen_program() {
    let h = Harness::start("wheel").await;
    h.cli(&["new", "-d", "-s", "wh"]).await;
    // A program that goes full screen and says the three keys it reads.
    let reader: &[&str] = if cfg!(windows) {
        &[
            "powershell.exe",
            "-NoProfile",
            "-Command",
            "[Console]::Write([char]27 + '[?1049h'); $k = 1..3 | % { [Console]::ReadKey($true).Key }; 'got ' + ($k -join ','); Start-Sleep 30",
        ]
    } else {
        &[
            "sh",
            "-c",
            "printf '\\033[?1049h'; stty raw -echo; k=$(dd bs=1 count=9 2>/dev/null | od -An -c | tr -s ' '); stty sane; echo got $k; sleep 30",
        ]
    };
    let (code, _, err) = h.cli(&[&["new-window", "-d", "-t", "wh", "-n", "full"], reader].concat()).await;
    assert_eq!(code, 0, "{err}");
    let alt = async |t: &str| h.cli(&["display", "-p", "-t", t, "#{alternate_on}"]).await.1.trim().to_string();
    let deadline = Instant::now() + Duration::from_secs(15);
    while alt("wh:full").await != "1" {
        assert!(Instant::now() < deadline, "never went full screen");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(alt("wh:0").await, "0", "a shell at its prompt");
    tokio::time::sleep(Duration::from_millis(1500)).await; // the reader's start-up
    // The page's list says which is which.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, "wk", false))));
    let (_, list) = http(addr, "GET", "/api/panes", "wk", "").await;
    let v: serde_json::Value = serde_json::from_str(&list).unwrap();
    let full = pane_id(&h, "wh:full.0").await;
    let by = |id: u32| v.as_array().unwrap().iter().find(|e| e["id"] == format!("%{id}")).cloned().unwrap();
    assert_eq!(by(full)["alt"], true, "{list}");
    assert_eq!(by(pane_id(&h, "wh:0.0").await)["alt"], false, "{list}");
    // One wheel step up, from the page: three Up keys reach the program.
    let (code, err) = http(addr, "POST", &format!("/api/send?pane=%25{full}&key=WheelUp"), "wk", "").await;
    assert_eq!(code, 200, "{err}");
    let want = if cfg!(windows) { "got UpArrow,UpArrow,UpArrow" } else { "got 033 [ A 033 [ A 033 [ A" };
    h.wait_capture("wh:full", "the program got the wheel as Up keys", |t| t.contains(want)).await;
    // The same word from the command line; on a normal screen it is nothing
    // (keepane's history is what scrolls there).
    assert_eq!(h.cli(&["send-keys", "-t", "wh:0", "WheelUp"]).await.0, 0);
    h.cli(&["kill-server"]).await;
}

/// The phone sends a message into a pane's inbox (from the user, queued as
/// any other), sets what a pane does with its messages, starts a session in
/// the home directory, and runs again a pane whose program ended (the list
/// says how it ended). Read-only, none of it.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_sends_messages_sets_modes_starts_sessions_and_runs_again() {
    let h = Harness::start("webmore").await;
    h.cli(&["new", "-d", "-s", "m"]).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let key = "more-key";
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, key, false))));
    let p = pane_id(&h, "m:0.0").await;
    let t = format!("%{p}");
    let mode = async || h.cli(&["display", "-p", "-t", &t, "#{pane_work_mode}"]).await.1.trim().to_string();

    // Modes.
    let (code, err) = http(addr, "POST", &format!("/api/action?pane=%25{p}&do=mode&mode=ai"), key, "").await;
    assert_eq!(code, 200, "{err}");
    assert_eq!(mode().await, "ai");
    assert_eq!(http(addr, "POST", &format!("/api/action?pane=%25{p}&do=mode&mode=root"), key, "").await.0, 400);
    assert_eq!(http(addr, "POST", &format!("/api/action?pane=%25{p}&do=mode"), key, "").await.0, 400);
    assert_eq!(mode().await, "ai", "unchanged by the bad ones");

    // A message: queued in its inbox, from the user.
    let (code, said) = http(addr, "POST", &format!("/api/tell?pane=%25{p}"), key, "look at the logs").await;
    assert_eq!(code, 200, "{said}");
    let id = said.trim_start_matches('#').split(|c: char| !c.is_ascii_digit()).next().unwrap().to_string();
    assert!(!id.is_empty(), "the answer names the message: {said}");
    let trace = h.cli(&["trace-message", &id]).await.1;
    assert!(trace.contains("from=user") && trace.contains("look at the logs"), "{trace}");
    assert_eq!(http(addr, "POST", &format!("/api/tell?pane=%25{p}"), key, "  ").await.0, 400, "nothing to send");
    assert_eq!(http(addr, "POST", "/api/tell?pane=%25999", key, "x").await.0, 400, "no such pane");

    // A session of its own, named or not, in the home directory.
    let (code, err) = http(addr, "POST", "/api/new-session", key, "fromphone").await;
    assert_eq!(code, 200, "{err}");
    assert!(h.cli(&["ls"]).await.1.contains("fromphone:"));
    let home = dirs::home_dir().unwrap().to_string_lossy().to_lowercase();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let dir = h.cli(&["display", "-p", "-t", "fromphone:0.0", "#{pane_current_path}"]).await.1;
        if dir.trim().to_lowercase().trim_end_matches(['/', '\\']) == home.trim_end_matches(['/', '\\']) {
            break;
        }
        assert!(Instant::now() < deadline, "started in {dir:?}, not {home:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let before = h.cli(&["ls"]).await.1.lines().count();
    assert_eq!(http(addr, "POST", "/api/new-session", key, "").await.0, 200, "keepane names it");
    assert_eq!(h.cli(&["ls"]).await.1.lines().count(), before + 1);
    assert_eq!(http(addr, "POST", "/api/new-session", key, "two\nlines").await.0, 400);
    assert_eq!(http(addr, "POST", "/api/new-session", key, "fromphone").await.0, 400, "taken");

    // A program that ended: the list says how; run again.
    h.cli(&["set", "-g", "remain-on-exit", "on"]).await;
    let ends: &[&str] = if cfg!(windows) { &["cmd", "/c", "exit 3"] } else { &["sh", "-c", "exit 3"] };
    let (code, _, err) = h.cli(&[&["new-window", "-d", "-t", "m", "-n", "ends"], ends].concat()).await;
    assert_eq!(code, 0, "{err}");
    let dead = pane_id(&h, "m:ends.0").await;
    let deadline = Instant::now() + Duration::from_secs(10);
    let entry = loop {
        let (_, list) = http(addr, "GET", "/api/panes", key, "").await;
        let v: serde_json::Value = serde_json::from_str(&list).unwrap();
        let e = v.as_array().unwrap().iter().find(|e| e["id"] == format!("%{dead}")).cloned().unwrap();
        if e["dead"] == true {
            break e;
        }
        assert!(Instant::now() < deadline, "never ended: {e}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(entry["exit"], 3, "{entry}");
    let alive = |e: &serde_json::Value| e["exit"].is_null() && e["dead"] == false;
    let (_, list) = http(addr, "GET", "/api/panes", key, "").await;
    let v: serde_json::Value = serde_json::from_str(&list).unwrap();
    assert!(v.as_array().unwrap().iter().any(|e| e["id"] == t && alive(e)), "a live pane: exit null: {list}");
    let pid = async || h.cli(&["display", "-p", "-t", &format!("%{dead}"), "#{pane_pid}"]).await.1.trim().to_string();
    let first = pid().await;
    let (code, err) = http(addr, "POST", &format!("/api/action?pane=%25{dead}&do=respawn"), key, "").await;
    assert_eq!(code, 200, "{err}");
    assert_ne!(pid().await, first, "a new program");
    let (code, err) = http(addr, "POST", &format!("/api/action?pane=%25{p}&do=respawn"), key, "").await;
    assert_eq!(code, 400, "a pane still running is not run again: {err}");

    // Read-only: none of it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ro = listener.local_addr().unwrap();
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, key, true))));
    assert_eq!(http(ro, "POST", &format!("/api/tell?pane=%25{p}"), key, "x").await.0, 403);
    assert_eq!(http(ro, "POST", "/api/new-session", key, "ro").await.0, 403);
    assert_eq!(http(ro, "POST", &format!("/api/action?pane=%25{p}&do=mode&mode=shell"), key, "").await.0, 403);
    assert_eq!(http(ro, "POST", &format!("/api/action?pane=%25{dead}&do=respawn"), key, "").await.0, 403);
    assert_eq!(mode().await, "ai");
    h.cli(&["kill-server"]).await;
}

/// Ctrl+C stops what a pane runs. On Windows the server's own process group
/// ignores Ctrl+C and its children inherited that, so a `ping` in a pane ran
/// on through every Ctrl+C (from a key, `send-keys C-c` or the phone).
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_stops_what_a_pane_runs() {
    // As `keepane` starts the server (`spawn_self`, a process group of its
    // own): Ctrl+C ignored, which the panes would inherit. The server must
    // turn it back on (this test's servers run in this process).
    unsafe { windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 1) };
    let h = Harness::start("ctrlc").await;
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "c"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    let p = pane_id(&h, "c:0.0").await;
    let t = format!("%{p}");
    h.wait_capture("c:0", "the prompt", |s| s.contains('>')).await;
    let running = async |yes: bool| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let (_, prog, _) = h.cli(&["display", "-p", "-t", &t, "#{pane_pid_command}"]).await;
            if prog.to_ascii_lowercase().contains("ping") == yes {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "ping {} (the pane runs {prog:?})",
                if yes { "never ran" } else { "ran on" }
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    h.cli(&["send-keys", "-t", &t, "ping -n 120 127.0.0.1", "Enter"]).await;
    running(true).await;
    h.cli(&["send-keys", "-t", &t, "C-c"]).await;
    running(false).await;
    h.cli(&["kill-server"]).await;
}

/// A phone that wraps lines at its own width asks for them joined; a
/// command's time then goes on the joined line that holds the whole
/// command, not on a piece of it.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_gets_joined_lines_with_their_command_times() {
    let h = Harness::start("webjoin").await;
    // A short prompt (`PS C:\> `), as on any machine: the command, not a
    // long path, is what wraps.
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    let (code, _, err) =
        h.cli(&[&["new", "-d", "-s", "j", "-x", "30", "-y", "20", "-c", root], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    let p = pane_id(&h, "j:0.0").await;
    let say = if cfg!(windows) { "Write-Output" } else { "echo" };
    let command = format!("{say} joined-{}-end", "w".repeat(40));
    h.cli(&["set-work-mode", "-t", &format!("%{p}"), "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    h.cli(&["send-keys", "-t", &format!("%{p}"), &command, "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    // Marked as done: a mark with its end time (`row start end exit said`;
    // `said` is the command's first row, which may hold little of it).
    let done = |marks: &str| marks.lines().any(|l| l.split(' ').nth(2).is_some_and(|e| e != "-"));
    let output = format!("joined-{}-end", "w".repeat(40));
    let printed = async || {
        let (_, screen, _) = h.cli(&["capture-pane", "-p", "-J", "-t", &format!("%{p}")]).await;
        screen.lines().any(|l| l.trim_end() == output)
    };
    // Every shell's command is timed: bash before 4.4 (macOS's own) from
    // Enter at its prompt.
    let timed = true;
    while !(printed().await && (!timed || done(&h.cli(&["list-marks", "-t", &format!("%{p}")]).await.1))) {
        assert!(Instant::now() < deadline, "the command was never marked");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, "k", false))));
    let (code, body) = http(addr, "GET", &format!("/api/screen?pane=%25{p}&history=50&join=1"), "k", "").await;
    assert_eq!(code, 200, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    let lines: Vec<&str> = v["text"].as_str().unwrap().split('\n').collect();
    let marks = v["marks"].as_array().unwrap();
    // The line as read: its colours taken out.
    let plain = |s: &str| {
        let mut out = String::new();
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c == '\x1b' {
                it.by_ref().take_while(|c| !c.is_ascii_alphabetic()).for_each(drop);
            } else {
                out.push(c);
            }
        }
        out
    };
    let on = |m: &serde_json::Value| plain(lines.get(m[0].as_u64().unwrap() as usize).copied().unwrap_or(""));
    assert!(lines.iter().any(|l| plain(l).contains(&command)), "the command is not one line:\n{lines:#?}");
    if timed {
        assert!(marks.iter().any(|m| on(m).contains(&command)), "no mark on the whole command:\n{lines:#?}\n{marks:?}");
    }
    h.cli(&["kill-server"]).await;
}

/// `keepane web` pushes a watched pane's screen when it changes, says when the
/// pane is gone, and the list carries each window's alert marks.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_page_is_pushed_changes_and_sees_alerts() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let h = Harness::start("webpush").await;
    h.cli(&["set", "-g", "monitor-activity", "on"]).await;
    h.cli(&["new", "-d", "-s", "p"]).await;
    h.cli(&["new-window", "-d", "-t", "p"]).await;
    h.wait_capture("p:0", "shell prompt", |t| t.contains("keepane>")).await;
    h.wait_capture("p:1", "shell prompt", |t| t.contains("keepane>")).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let key = "push-test-key";
    tokio::spawn(keepane::web::serve(listener, std::sync::Arc::new(keepane::web::State::new(&h.socket, key, false))));
    let (_, list) = http(addr, "GET", "/api/panes", key, "").await;
    let ids: Vec<String> = list.split("\"id\":\"%").skip(1).map(|s| s.split('"').next().unwrap().to_string()).collect();
    assert_eq!(ids.len(), 2, "{list}");
    let (front, back) = (format!("%25{}", ids[0]), format!("%25{}", ids[1]));

    // Watching needs the key too.
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET /api/watch?pane={front} HTTP/1.1\r\nX-Keepane-Key: nope\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut refused = String::new();
    s.read_to_string(&mut refused).await.unwrap();
    assert!(refused.starts_with("HTTP/1.1 401"), "{refused}");

    // The stream opens with the screen as it is.
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET /api/watch?pane={front} HTTP/1.1\r\nX-Keepane-Key: {key}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut got = String::new();
    let mut buf = [0u8; 8192];
    let mut read_until =
        async |s: &mut tokio::net::TcpStream, got: &mut String, what: &str, pred: &dyn Fn(&str) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while !pred(got) {
                let left = deadline.saturating_duration_since(Instant::now());
                assert!(!left.is_zero(), "timeout waiting for {what}: {got}");
                match tokio::time::timeout(left, s.read(&mut buf)).await {
                    Ok(Ok(0)) | Err(_) => panic!("stream ended waiting for {what}: {got}"),
                    Ok(Ok(n)) => got.push_str(&String::from_utf8_lossy(&buf[..n])),
                    Ok(Err(e)) => panic!("{e}"),
                }
            }
        };
    read_until(&mut s, &mut got, "the first screen", &|g| g.contains("text/event-stream") && g.contains("data: "))
        .await;
    assert!(got.contains("keepane>"), "{got}");

    // Something typed shows up without asking again, and soon.
    let sent = Instant::now();
    http(addr, "POST", &format!("/api/send?pane={front}"), key, "echo pushed-9").await;
    http(addr, "POST", &format!("/api/send?pane={front}&key=Enter"), key, "").await;
    read_until(&mut s, &mut got, "the pushed output", &|g| g.contains("pushed-9\\n")).await;
    let latency = sent.elapsed();
    assert!(latency < Duration::from_secs(3), "pushed after {latency:?}");

    // A background window that prints is marked in the list.
    h.cli(&["send-keys", "-t", "p:1", "echo busy", "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, list) = http(addr, "GET", "/api/panes", key, "").await;
        if list.contains("\"activity\":true") {
            break;
        }
        assert!(Instant::now() < deadline, "no activity mark: {list}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Closing the watched pane ends the stream with `gone`.
    h.cli(&["kill-pane", "-t", &front.replace("%25", "%")]).await;
    read_until(&mut s, &mut got, "gone", &|g| g.contains("event: gone")).await;
    let _ = back;
    h.cli(&["kill-server"]).await;
}

/// The server serves the page in the background (`web-start`), says who
/// is on it (`web-status`, `#{web_clients}`, the dashboard's line), and
/// `web-stop` closes the port and cuts off a phone that was watching.
#[tokio::test(flavor = "multi_thread")]
async fn the_phone_page_runs_in_the_server_and_says_who_is_on_it() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let h = Harness::start("webhost").await;
    h.cli(&["new", "-d", "-s", "b"]).await;
    h.wait_capture("b:0", "shell prompt", |t| t.contains("keepane>")).await;
    assert_eq!(h.cli(&["web-status"]).await.1.trim(), "off: `keepane web` starts it");
    let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let url = keepane::web::status_url(&status).expect(&status).to_string();
    let addr: std::net::SocketAddr = url["http://".len()..].split('/').next().unwrap().parse().unwrap();
    let key = url.split("#k=").nth(1).unwrap().to_string();
    assert_eq!(h.cli(&["display", "-p", "#{web_clients} #{web_url}"]).await.1.trim(), format!("0 {url}"));

    // The pane list alone makes a phone connected; a wrong key is listed.
    let (code, list) = http(addr, "GET", "/api/panes", &key, "").await;
    assert_eq!(code, 200, "{list}");
    assert_eq!(http(addr, "GET", "/api/panes", "wrong", "").await.0, 401);
    let status_until = async |what: &str, pred: &dyn Fn(&str) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, status, _) = h.cli(&["web-status"]).await;
            if pred(&status) {
                return status;
            }
            assert!(Instant::now() < deadline, "{what}: {status}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let status = status_until("the list asked for", &|s| s.contains("refused")).await;
    assert!(status.lines().next().unwrap().ends_with(" · 1 connected"), "{status}");
    assert!(status.contains("127.0.0.1        on the pane list"), "{status}");
    assert!(status.ends_with("refused (no key or a wrong one): 127.0.0.1"), "{status}");
    assert_eq!(h.cli(&["display", "-p", "#{web_clients}"]).await.1.trim(), "1");
    let (_, said, _) = h.cli(&["show-messages"]).await;
    assert!(said.contains("web: 127.0.0.1 connected"), "{said}");

    // A pane's stream is listed while it is open, and not once it closes.
    let id = list.split("\"id\":\"%").nth(1).and_then(|s| s.split('"').next()).unwrap().to_string();
    let watching = format!("watching %{id}");
    let watch = async || {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(format!("GET /api/watch?pane=%25{id} HTTP/1.1\r\nX-Keepane-Key: {key}\r\n\r\n").as_bytes())
            .await
            .unwrap();
        s
    };
    let s = watch().await;
    status_until("the stream listed", &|s| s.contains(&watching)).await;
    drop(s);
    status_until("the closed stream no longer listed", &|s| !s.contains(&watching)).await;
    let mut s = watch().await;
    status_until("the second stream listed", &|s| s.contains(&watching)).await;

    // Stopped: the watching phone is cut off, and nothing answers.
    assert_eq!(h.cli(&["web-stop"]).await.0, 0);
    let mut buf = [0u8; 65536];
    let cut = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match s.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    })
    .await;
    assert!(cut.is_ok(), "the stream outlived web-stop");
    // Closed; a pane another test forks just then may hold the socket a
    // moment (until it execs), so a while rather than at once.
    let deadline = Instant::now() + Duration::from_secs(20);
    while tokio::net::TcpStream::connect(addr).await.is_ok() {
        assert!(Instant::now() < deadline, "the port is still open");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(h.cli(&["display", "-p", "[#{web_url}]"]).await.1.trim(), "[]");
    // Answered once the port is closed: the same port at once is free.
    let port = addr.port().to_string();
    for _ in 0..3 {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let (code, _, err) = h.cli(&["web-start", "-p", &port, "-b", "127.0.0.1"]).await;
            if code == 0 {
                break;
            }
            assert!(Instant::now() < deadline, "the port was not free again: {err}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(h.cli(&["web-stop"]).await.0, 0);
    }
    assert_eq!(h.cli(&["web-stop"]).await.0, 1);
    h.cli(&["kill-server"]).await;
}

/// The phone's fit (`web-fit`, the page's ⤢): the pane fills its window and
/// the session takes the phone's size; undone, both come back; a fit no phone
/// shows any more ends by itself; a size set by hand takes over; read-only
/// fits nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_fitted_to_a_phone_gets_its_size_back() {
    use tokio::io::AsyncWriteExt;
    let h = Harness::start("webfit").await;
    h.cli(&["new", "-d", "-s", "f", "-x", "100", "-y", "30"]).await;
    h.wait_capture("f:0", "shell prompt", |t| t.contains("keepane>")).await;
    h.cli(&["split-window", "-h", "-d", "-t", "f:0"]).await;
    let p = pane_id(&h, "f:0.1").await;
    let size = async || {
        h.cli(&[
            "display",
            "-p",
            "-t",
            &format!("%{p}"),
            "#{window_width}x#{window_height} #{pane_width}x#{pane_height} #{window_zoomed_flag}",
        ])
        .await
        .1
        .trim()
        .to_string()
    };
    let before = size().await;
    assert!(before.starts_with("100x30 ") && before.ends_with(" 0"), "{before}");
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let status = h.cli(&["web-status"]).await.1;
    let url = keepane::web::status_url(&status).unwrap().to_string();
    let addr: std::net::SocketAddr = url["http://".len()..].split('/').next().unwrap().parse().unwrap();
    let key = url.split("#k=").nth(1).unwrap().to_string();

    // Fitted: zoomed, 40 columns, 20 rows for the pane (the status line on top).
    let (code, body) = http(addr, "POST", &format!("/api/fit?pane=%25{p}&cols=40&rows=20"), &key, "").await;
    assert!(code == 200 && body.contains("fitted to 40x20"), "{code} {body}");
    assert_eq!(size().await, "40x21 40x20 1");
    let (_, said, _) = h.cli(&["show-messages"]).await;
    assert!(said.contains("web: a phone fitted session f to 40x20"), "{said}");
    // Undone: the size and the layout it had.
    let (code, _) = http(addr, "POST", &format!("/api/fit?pane=%25{p}&off=1"), &key, "").await;
    assert_eq!(code, 200);
    assert_eq!(size().await, before);
    // The window zoomed on its other pane before: after, it is again.
    let other = pane_id(&h, "f:0.0").await;
    assert_eq!(h.cli(&["resize-pane", "-Z", "-t", &format!("%{other}")]).await.0, 0);
    let state = async || ask_pane(&h, other, "#{window_zoomed_flag} #{pane_active}").await;
    assert_eq!(state().await, "1 1");
    http(addr, "POST", &format!("/api/fit?pane=%25{p}&cols=40&rows=20"), &key, "").await;
    assert_eq!(state().await, "1 0", "the fitted pane is the one shown");
    http(addr, "POST", &format!("/api/fit?pane=%25{p}&off=1"), &key, "").await;
    assert_eq!(state().await, "1 1", "zoomed on the other pane again");
    h.cli(&["resize-pane", "-Z", "-t", &format!("%{other}")]).await;
    assert_eq!(size().await, before);

    // Left: fitted while a phone watches it, back once none has for a while.
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET /api/watch?pane=%25{p} HTTP/1.1\r\nX-Keepane-Key: {key}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    http(addr, "POST", &format!("/api/fit?pane=%25{p}&cols=40&rows=20"), &key, "").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(size().await, "40x21 40x20 1", "watched: it holds");
    drop(s);
    let deadline = Instant::now() + Duration::from_secs(20);
    while size().await != before {
        assert!(Instant::now() < deadline, "not back: {}", size().await);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // A terminal attaching meanwhile (its own size, 80x24) does not undo it:
    // the fit holds the session until it ends.
    http(addr, "POST", &format!("/api/fit?pane=%25{p}&cols=40&rows=20"), &key, "").await;
    let mut term = h.connect().await;
    term.attach(&["attach", "-t", "f"]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(size().await, "40x21 40x20 1", "a terminal attaching keeps the phone's size");
    drop(term);
    http(addr, "POST", &format!("/api/fit?pane=%25{p}&off=1"), &key, "").await;

    // Sized by hand: the fit gives way, and ends no size later.
    http(addr, "POST", &format!("/api/fit?pane=%25{p}&cols=40&rows=20"), &key, "").await;
    assert_eq!(h.cli(&["resize-window", "-t", "f", "-x", "90", "-y", "25"]).await.0, 0);
    assert!(size().await.starts_with("90x25 "), "{}", size().await);
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert!(size().await.starts_with("90x25 "), "the hand's size stays: {}", size().await);

    // Bad sizes, and read-only.
    assert_eq!(http(addr, "POST", &format!("/api/fit?pane=%25{p}&cols=0&rows=20"), &key, "").await.0, 400);
    assert_eq!(http(addr, "GET", &format!("/api/fit?pane=%25{p}&cols=40&rows=20"), &key, "").await.0, 405);
    assert_eq!(h.cli(&["web-stop"]).await.0, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        let (code, status, _) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1", "-r"]).await;
        if code == 0 {
            break status;
        }
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let url = keepane::web::status_url(&status).unwrap().to_string();
    let addr: std::net::SocketAddr = url["http://".len()..].split('/').next().unwrap().parse().unwrap();
    let key = url.split("#k=").nth(1).unwrap().to_string();
    assert_eq!(http(addr, "POST", &format!("/api/fit?pane=%25{p}&cols=40&rows=20"), &key, "").await.0, 403);
    // The command's own words.
    for (argv, why) in [
        (vec!["web-fit", "-t", "f:0.1"], "-x cols -y rows, or -u"),
        (vec!["web-fit", "-x", "40", "-y", "20", "-u"], "-x cols -y rows, or -u"),
        (vec!["web-fit", "-x", "0", "-y", "20"], "takes a size"),
    ] {
        let (code, _, err) = h.cli(&argv).await;
        assert!(code != 0 && err.contains(why), "{argv:?}: {err}");
    }
    h.cli(&["kill-server"]).await;
}

/// One request to another server's `/link/` paths the way its keepane
/// would make it, signed with `id`: (status, body).
#[allow(clippy::too_many_arguments)]
async fn link_call(
    id: &keepane::link::Identity,
    to_key: &str,
    addr: &str,
    method: &'static str,
    path: &'static str,
    time: i64,
    nonce: &str,
    body: &str,
) -> (u16, String) {
    use keepane::link as l;
    let from = id.public();
    let text = l::request_text(method, path, &from, 9, to_key, time, nonce, body.as_bytes());
    let headers = vec![
        (l::H_PROTOCOL, l::PROTOCOL.to_string()),
        (l::H_VERSION, "test".to_string()),
        (l::H_FROM, from),
        (l::H_PORT, "9".to_string()),
        (l::H_TIME, time.to_string()),
        (l::H_NONCE, nonce.to_string()),
        (l::H_SIGN, id.sign(&text)),
    ];
    let a = l::call(addr, method, path, &headers, body.as_bytes(), Duration::from_secs(5)).await.unwrap();
    (a.status, a.text())
}

/// Two servers in this process stand for two machines (docs/design/link.md):
/// paired once through one's web address, their panes message each other
/// and answer, a `-w` waits there, the hop limit holds across, a `shell`
/// pane takes commands only from a machine allowed to, a stranger's or a
/// stale or repeated request is refused, a new web key changes nothing,
/// unpairing works on both, a read-only web takes nothing in, and a machine
/// that is off is an error at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_allowed_to_starts_panes_on_another_and_closes_them() {
    let _dir = link_test_dir();
    let a = Harness::start("lpa").await;
    let b = Harness::start("lpb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let own = pane_id(&b, "wb:0.0").await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    let (code, _, err) = a.cli(&["link-add", &ub]).await;
    assert_eq!(code, 0, "{err}");
    // Not allowed yet: said how to allow it.
    let (code, _, err) = a.cli(&["link-start", &addr_b]).await;
    assert!(code != 0 && err.contains(&format!("keepane link allow {addr_a} --full")), "{err}");
    // Only from outside every pane.
    let (code, _, err) = b.cli_in(Some(own), &["link-allow", &addr_a, "--full"]).await;
    assert!(code != 0 && err.contains("pane"), "{err}");
    let (code, out, err) = b.cli(&["link-allow", &addr_a, "--full"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("has all of this machine") && out.contains("start and close panes"), "{out}");
    // Started there, in a session named after this machine; its address back.
    // A program on its agent-commands (its default shell here is cmd, which is not).
    let (code, out, err) =
        a.cli(&[&["link-start", &addr_b, "-n", "helper", "-m", "ai", "--"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    let address = out.split_whitespace().next().unwrap().to_string();
    assert!(address.starts_with(&format!("{addr_b}/$")) && out.contains("helper"), "{out}");
    let pid: u32 = address.rsplit_once('%').unwrap().1.parse().unwrap();
    let (_, sessions, _) = b.cli(&["list-sessions"]).await;
    let host = keepane::sysinfo::hostname();
    assert!(sessions.lines().count() == 2, "{sessions}");
    let (_, session, _) = b.cli(&["display", "-p", "-t", &format!("%{pid}"), "#{session_name}"]).await;
    assert!(!session.trim().is_empty() && session.trim() != "wb", "a session of its own for {host}: {session}");
    // It takes messages at that address (a machine with all of this one
    // reaches every pane).
    let (code, _, err) = a.cli(&["send-message", "--to", &address, "hello"]).await;
    assert_eq!(code, 0, "{err}");
    // Only this machine's agent-commands, and within agent-pane-limit.
    let (code, _, err) = a.cli(&["link-start", &addr_b, "--", "notepad-not-allowed"]).await;
    assert!(code != 0 && err.contains("not in agent-commands"), "{err}");
    b.cli(&["set", "-g", "agent-pane-limit", "1"]).await;
    let (code, _, err) = a.cli(&[&["link-start", &addr_b, "--"], HOOKED_SHELL].concat()).await;
    assert!(code != 0 && err.contains("agent-pane-limit 1 reached"), "{err}");
    // With all of that machine it closes any pane there, one it did not make
    // too (it could type `kill-pane` into it anyway; docs/design/permissions.md).
    // (A session of its own there first, so that server stays when the
    // panes it has are closed.)
    b.cli(&["new", "-d", "-s", "keep"]).await;
    let (code, out, err) = a.cli(&["link-kill", &format!("{addr_b}/%{own}")]).await;
    assert!(code == 0 && out.starts_with("closed "), "{out} {err}");
    // Started again there (`respawn-pane -k`), put away and resumed: still
    // closed from here.
    assert_eq!(b.cli(&["respawn-pane", "-k", "-t", &format!("%{pid}")]).await.0, 0);
    let session = session.trim().to_string();
    assert_eq!(b.cli(&["save-session", "-t", &session]).await.0, 0);
    assert_eq!(b.cli(&["kill-session", "-t", &session]).await.0, 0);
    let (code, _, err) = b.cli(&["resume", &session]).await;
    assert_eq!(code, 0, "{err}");
    let pid = pane_id(&b, &format!("{session}:0.0")).await;
    let address = format!("{addr_b}/%{pid}");
    let (code, out, err) = a.cli(&["link-kill", &address]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("closed "), "{out}");
    assert!(b.cli(&["display", "-p", "-t", &format!("%{pid}"), "#{pane_id}"]).await.0 != 0, "gone there");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// A project goes to another machine with `send-agents`
/// (docs/design/agent-sync.md): only from a machine allowed to
/// (`--agents`); it lands in `from/<this machine>/<name>` under that
/// side's `link-clone-dir`, its commits cloned and its files not
/// committed with them; sent again, nothing new goes; `-n` says what would
/// go and sends nothing; `-l` lists where it went. (Its folder has no
/// chats: the servers here share the test's environment, and the agents'
/// folders are the person's; chats are the unit tests' and the WSL run's.)
#[tokio::test(flavor = "multi_thread")]
async fn a_project_goes_to_another_machine_by_send_agents() {
    let Some(git) = keepane::git::command("") else {
        eprintln!("no git here: skipped");
        return;
    };
    let root = std::env::temp_dir().join(format!("keepane-test-agents-send-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    link_test_dir();
    let (here, there) = (root.join("proj"), root.join("there"));
    std::fs::create_dir_all(&here).unwrap();
    let g = |dir: &std::path::Path, args: &[&str]| {
        let o = std::process::Command::new(&git)
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    };
    g(&here, &["init", "-q", "-b", "main"]);
    std::fs::write(here.join("a.txt"), "one\n").unwrap();
    g(&here, &["add", "a.txt"]);
    g(&here, &["commit", "-q", "-m", "a"]);
    std::fs::write(here.join("a.txt"), "one, changed\n").unwrap();
    std::fs::write(here.join("notes.md"), "not committed\n").unwrap();
    let a = Harness::start("asa").await;
    let b = Harness::start("asb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    b.cli(&["set", "-g", "link-clone-dir", &there.to_string_lossy()]).await;
    // Not allowed yet: said how to allow it, nothing made there.
    let (code, _, err) = a.cli_at(&here, &["send-agents", &addr_b]).await;
    assert!(code != 0 && err.contains(&format!("keepane link allow {addr_a} --full")), "{err}");
    assert!(!there.exists());
    let (code, out, err) = b.cli(&["link-allow", &addr_a, "--full"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("send commits and projects here"), "{out}");
    // -n: what would go, nothing sent.
    let (code, out, err) = a.cli_at(&here, &["send-agents", "-n", &addr_b]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("would send to") && out.contains("1 commit(s), 2 file(s)"), "{out}");
    assert!(!there.exists(), "-n sends nothing");
    // Sent: cloned under from/<this machine>/proj, the changed and new files on it.
    let (code, out, err) = a.cli_at(&here, &["send-agents", &addr_b]).await;
    assert_eq!(code, 0, "{err}");
    let hosts: Vec<_> = std::fs::read_dir(there.join("from")).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(hosts.len(), 1, "{hosts:?}");
    let copy = hosts[0].join("proj");
    assert!(out.contains("sent to") && out.contains("cloned") && out.contains("files: 2 written"), "{out}");
    let read = |f: &str| std::fs::read_to_string(copy.join(f)).unwrap().replace("\r\n", "\n");
    assert_eq!((read("a.txt"), read("notes.md")), ("one, changed\n".into(), "not committed\n".into()));
    // Again: nothing new; to the same folder, found by what was kept.
    let (code, out, err) = a.cli_at(&here, &["send-agents"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("nothing new") && out.contains("2 already here"), "{out}");
    // Disconnected here: nothing is sent to it, by name or by what was
    // kept (decision 21); `clone` and `push` neither; connected, sent again.
    assert_eq!(a.cli(&["link-disconnect", &addr_b]).await.0, 0);
    for argv in [vec!["send-agents", addr_b.as_str()], vec!["send-agents"], vec!["clone", addr_b.as_str()]] {
        let (code, _, err) = a.cli_at(&here, &argv).await;
        assert!(code != 0 && err.contains("is disconnected here"), "{argv:?}: {err}");
    }
    assert_eq!(a.cli(&["link-connect", &addr_b]).await.0, 0);
    let (code, out, err) = a.cli_at(&here, &["send-agents"]).await;
    assert!(code == 0 && out.contains("nothing new"), "{out}{err}");
    let (_, listed, _) = a.cli_at(&here, &["send-agents", "-l"]).await;
    assert!(listed.contains(&addr_b) && listed.contains(&copy.to_string_lossy().to_string()), "{listed}");
    let (_, listed, _) = b.cli(&["send-agents", "-l"]).await;
    assert!(listed.contains(&here.to_string_lossy().to_string()), "kept there too: {listed}");
    // Worked on there and sent back: it goes back where it came from, not
    // to a new folder here; the file changed there lands here (unchanged
    // here since the last send).
    std::fs::write(copy.join("notes.md"), "changed there\n").unwrap();
    a.cli(&["set", "-g", "link-clone-dir", &root.join("there-a").to_string_lossy()]).await;
    assert_eq!(a.cli(&["link-allow", &addr_b, "--full"]).await.0, 0);
    let (code, out, err) = b.cli_at(&copy, &["send-agents"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(&format!("sent to {addr_a}:")) && out.contains("files: 1 written"), "{out}");
    let back = std::fs::read_to_string(here.join("notes.md")).unwrap().replace("\r\n", "\n");
    assert_eq!(back, "changed there\n", "{out}");
    assert!(!root.join("there-a").exists() && !here.join("from").exists(), "no new folder here");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&root);
}

/// Commits go to another machine (docs/design/link-push.md): only from a
/// machine allowed to (`--push`), `clone` makes the repository there and
/// keeps where, `push` sends what is new: fast-forwarded with its files,
/// already up to date, kept beside the branch when that side has commits of
/// its own, in several pieces when the bundle is over 1 MiB, refused over
/// either side's `link-push-limit`, and to a repository named by its path
/// only when it is the same project; `--tell` messages a pane there, which
/// says so on its status line too; files not committed here are counted.
#[tokio::test(flavor = "multi_thread")]
async fn commits_go_to_another_machine_by_clone_and_push() {
    let Some(git) = keepane::git::command("") else {
        eprintln!("no git here: skipped");
        return;
    };
    let root = std::env::temp_dir().join(format!("keepane-test-push-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    link_test_dir();
    let (here, there) = (root.join("proj"), root.join("there"));
    std::fs::create_dir_all(&here).unwrap();
    let g = |dir: &std::path::Path, args: &[&str]| {
        let o = std::process::Command::new(&git)
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let commit = |dir: &std::path::Path, file: &str, bytes: &[u8]| {
        std::fs::write(dir.join(file), bytes).unwrap();
        g(dir, &["add", file]);
        g(dir, &["commit", "-q", "-m", file]);
    };
    g(&here, &["init", "-q", "-b", "main"]);
    commit(&here, "a.txt", b"one\n");
    let a = Harness::start("gpa").await;
    let b = Harness::start("gpb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    b.cli(&["set", "-g", "link-clone-dir", &there.to_string_lossy()]).await;
    // Not allowed yet: said how to allow it, nothing made there.
    let (code, _, err) = a.cli_at(&here, &["clone", &addr_b]).await;
    assert!(code != 0 && err.contains(&format!("keepane link allow {addr_a} --full")), "{err}");
    assert!(!there.exists());
    let (code, out, err) = b.cli(&["link-allow", &addr_a, "--full"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("send commits and projects here"), "{out}");
    // Cloned under link-clone-dir, by this repository's name; kept.
    let (code, out, err) = a.cli_at(&here, &["clone", &addr_b]).await;
    assert_eq!(code, 0, "{err}");
    let copy = there.join("proj");
    assert!(out.contains("cloned, main checked out") && copy.join("a.txt").is_file(), "{out}");
    let remote = g(&copy, &["remote"]);
    assert!(!remote.is_empty() && remote != "origin", "named after this machine: {remote}");
    let (_, listed, _) = a.cli_at(&here, &["push", "-l"]).await;
    assert!(listed.contains(&addr_b) && listed.contains(&copy.to_string_lossy().to_string()), "{listed}");
    let (code, _, err) = a.cli_at(&here, &["clone", &addr_b]).await;
    assert!(code != 0 && err.contains("is a repository already"), "{err}");
    // A path named there (relative: under its link-clone-dir).
    let (code, out, err) = a.cli_at(&here, &["clone", &addr_b, "named/copy"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("cloned") && there.join("named").join("copy").join("a.txt").is_file(), "{out}");
    // The record follows the last clone; a repository there named by its
    // path, of the same project, takes the commits and is kept from now.
    let (code, out, err) = a.cli_at(&here, &["push", &addr_b, &copy.to_string_lossy()]).await;
    assert!(code == 0 && out.contains("already up to date"), "{out}{err}");
    let (_, listed, _) = a.cli_at(&here, &["push", "-l"]).await;
    assert!(listed.contains(&copy.to_string_lossy().to_string()) && !listed.contains("copy\n"), "{listed}");
    // A directory there with something in it: not a place for a clone.
    std::fs::create_dir_all(there.join("full")).unwrap();
    std::fs::write(there.join("full").join("note.txt"), "mine").unwrap();
    let (code, _, err) = a.cli_at(&here, &["clone", &addr_b, "full"]).await;
    // Refused here, before anything is sent (there it would be refused too, later).
    assert!(code != 0 && err.contains("is not empty: name another path"), "{err}");
    // New commits: fast-forwarded there, files too; then nothing new.
    commit(&here, "b.txt", b"two\n");
    let (code, out, err) = a.cli_at(&here, &["push"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("main 1 commit, fast-forwarded") && copy.join("b.txt").is_file(), "{out}");
    let (code, out, _) = a.cli_at(&here, &["push"]).await;
    assert!(code == 0 && out.contains("already up to date"), "{out}");
    // Outside a repository: said.
    let (code, _, err) = a.cli(&["push"]).await;
    assert!(code != 0 && err.contains("is in no git repository"), "{err}");
    // A commit of that side's own: kept beside its branch; theirs untouched.
    commit(&copy, "theirs.txt", b"x\n");
    let mine_there = g(&copy, &["rev-parse", "main"]);
    // Over 1 MiB, in several pieces (bytes git cannot squeeze).
    let mut big = Vec::with_capacity(1_600_000);
    let mut x: u64 = 0x9e3779b97f4a7c15;
    while big.len() < 1_600_000 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        big.extend_from_slice(&x.to_le_bytes());
    }
    commit(&here, "big.bin", &big);
    let (code, out, err) = a.cli_at(&here, &["push"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(&format!("1 commit kept in {remote}/main")) && out.contains("of its own"), "{out}");
    assert_eq!(g(&copy, &["rev-parse", "main"]), mine_there);
    assert_eq!(g(&copy, &["rev-parse", &format!("{remote}/main")]), g(&here, &["rev-parse", "main"]));
    // Over link-push-limit: here, then there.
    big.iter_mut().for_each(|b| *b = b.wrapping_add(1));
    commit(&here, "big2.bin", &big);
    a.cli(&["set", "-g", "link-push-limit", "1M"]).await;
    let (code, _, err) = a.cli_at(&here, &["push"]).await;
    assert!(code != 0 && err.contains("over link-push-limit") && err.contains("nothing sent"), "{err}");
    a.cli(&["set", "-g", "link-push-limit", "200M"]).await;
    b.cli(&["set", "-g", "link-push-limit", "1M"]).await;
    let (code, _, err) = a.cli_at(&here, &["push"]).await;
    assert!(code != 0 && err.contains("over link-push-limit here"), "{err}");
    b.cli(&["set", "-g", "link-push-limit", "200M"]).await;
    // A repository there named by its path: not the same project, refused.
    let other = root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    g(&other, &["init", "-q", "-b", "main"]);
    commit(&other, "o.txt", b"o\n");
    let (code, _, err) = a.cli_at(&here, &["push", &addr_b, &other.to_string_lossy()]).await;
    assert!(code != 0 && err.contains("another project"), "{err}");
    // That machine moves (its web on another port): this one learns where
    // from its next request, and `push` with no machine goes there, by its key.
    assert_eq!(b.cli(&["web-stop"]).await.0, 0);
    let (_, addr_b) = web(&b).await;
    let (code, _, err) = b.cli(&["link-info", &addr_a]).await;
    assert_eq!(code, 0, "{err}");
    let (code, out, err) = a.cli_at(&here, &["push"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&format!("{addr_b}:")) && out.contains("kept in"), "{out}"); // Told to a pane there; said on its status line; a file not committed counted.
    b.cli(&["rename-pane", "-t", "wb:0.0", "listener"]).await;
    std::fs::write(here.join("a.txt"), "edited\n").unwrap();
    let (code, out, err) = a.cli_at(&here, &["push", &addr_b, "--tell", "%listener"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("note: 1 file(s) here are not committed"), "{out}");
    // (Sent once the commits are in, after the answer here.)
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, inbox, _) = b.cli(&["list-messages", "-t", "%listener"]).await;
        if inbox.contains("commits from") {
            break;
        }
        assert!(Instant::now() < deadline, "never told: {inbox}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (_, said, _) = b.cli(&["show-messages"]).await;
    assert!(said.contains(&format!("link: commits from {addr_a}")), "{said}");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
    for h in [&a, &b] {
        let _ = std::fs::remove_dir_all(keepane::link::dir(&h.socket));
    }
    let _ = std::fs::remove_dir_all(&root);
}
/// A machine without `--full` only sees (docs/design/permissions.md): what
/// is shared with it, or everything (`link share ADDR --all`), and gives
/// nothing in: no message, no key. `link unshare --all` takes everything
/// back; a machine with `--full` has all already and is shared nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_machine_that_only_sees_sees_what_is_shared_and_gives_nothing_in() {
    let _dir = link_test_dir();
    let a = Harness::start("rdoa").await;
    let b = Harness::start("rdob").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "one"]).await;
    b.cli(&["new", "-d", "-s", "two"]).await;
    b.cli(&["split-window", "-d", "-t", "two"]).await;
    b.cli(&["chat-new", "ops"]).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    let seen = async || a.cli(&["link-panes", &addr_b]).await.1.lines().count();
    assert_eq!(seen().await, 0, "nothing shared, nothing seen");
    // Everything, to see only: all three panes.
    let (code, out, err) = b.cli(&["link-share", &addr_a, "--all"]).await;
    assert!(code == 0 && out.contains("everything here shared with") && out.contains("to see only"), "{out} {err}");
    assert_eq!(seen().await, 3);
    let (code, out, _) = b.cli(&["link-share", &addr_a, "--all"]).await;
    assert!(code == 0 && out.contains("already"), "again: {out}");
    let (_, list, _) = a.cli(&["link-list"]).await;
    assert!(list.contains("all of it, to see only"), "what this machine has there: {list}");
    let (_, list, _) = b.cli(&["link-list"]).await;
    assert!(list.contains("all of it, to see only"), "what it has here: {list}");
    let (_, j, _) = b.cli(&["link-list", "-J"]).await;
    assert!(j.contains("\"all\":true") && j.contains("\"has\":\"all to see\""), "{j}");
    // Its channels too: read, not spoken in.
    let (code, out, err) = a.cli(&["chat-list", &addr_b]).await;
    assert!(code == 0 && out.contains("ops"), "{out} {err}");
    let (code, _, err) = a.cli(&["chat-say", &format!("{addr_b}/#ops"), "hi"]).await;
    assert!(code != 0 && err.contains("--full"), "{err}");
    let pane = format!("{addr_b}/%{}", pane_id(&b, "one:0.0").await);
    assert_eq!(a.cli(&["link-capture", &pane]).await.0, 0, "seen");
    // Nothing in: a message, a key.
    let (code, _, err) = a.cli(&["send-message", "--to", &pane, "do this"]).await;
    assert!(code != 0 && err.contains("--full"), "{err}");
    let key = r#"[{"down":true,"repeat":1,"vk":0,"sc":0,"ch":120,"ctrl":0}]"#;
    let (code, _, err) = a.cli(&["link-keys", &pane, key]).await;
    assert!(code != 0 && err.contains("--full"), "{err}");
    // Taken back, all of it.
    let (code, out, err) = b.cli(&["link-unshare", &addr_a, "--all"]).await;
    assert!(code == 0 && out.contains("nothing here is shared with"), "{out} {err}");
    assert_eq!(seen().await, 0);
    assert!(!a.cli(&["chat-list", &addr_b]).await.1.contains("ops"), "its channels taken back too");
    // `link allow --none` takes everything back as well.
    assert_eq!(b.cli(&["link-share", &addr_a, "--all"]).await.0, 0);
    assert_eq!(seen().await, 3);
    let (code, out, err) = b.cli(&["link-allow", &addr_a, "--none"]).await;
    assert!(code == 0 && out.contains("nothing is shared with it any more"), "{out} {err}");
    assert_eq!(seen().await, 0);
    assert!(b.cli(&["link-list"]).await.1.contains("nothing"), "and said so");
    // With --full there is nothing to share: said, and nothing marked.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    let (code, out, err) = b.cli(&["link-share", &addr_a, "one"]).await;
    assert!(code == 0 && out.contains("has all of this machine") && out.contains("nothing to share"), "{out} {err}");
    assert!(!b.cli(&["link-list"]).await.1.contains("shared: one"), "nothing marked");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// The chart with another machine paired: a row of machines under the
/// root (this one first), the other's sessions, windows and panes under it
/// by their names, Enter on one of its panes opens a window watching it
/// (and goes to that window the next time), `x` touches nothing there, and
/// a machine that went off says so.
#[tokio::test(flavor = "multi_thread")]
async fn the_chart_shows_the_paired_machines() {
    let _dir = link_test_dir();
    let a = Harness::start("lca").await;
    let b = Harness::start("lcb").await;
    let mut c = a.connect().await;
    c.attach(&["new", "-s", "wa"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    b.cli(&["new", "-d", "-s", "wb", "-n", "edit"]).await;
    b.cli(&["split-window", "-t", "wb"]).await;
    b.wait_capture("wb:0.1", "shell prompt", |t| t.contains("keepane>")).await;
    b.cli(&["rename-pane", "-t", "wb:0.1", "worker"]).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    let (code, _, err) = a.cli(&["link-add", &ub]).await;
    assert_eq!(code, 0, "{err}");
    // What is not shared does not show there: b shares its session.
    let (code, out, err) = b.cli(&["link-share", &addr_a, "wb"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&format!("wb shared with {addr_a}, to see only")), "{out}");
    // root, this machine, wa, wa:0, its pane; b, wb, wb:0 (edit), its two
    // panes: 10, the cursor on wa's pane (5). Each machine's block: its
    // name, then where it is (b's once it said its name).
    c.prefix('w').await;
    let at = |n: usize| move |s: &vt100::Screen| s.contents().contains(&format!("[{n}/10] hjkl move"));
    c.wait_for("the machines", |s| {
        let t = s.contents();
        at(5)(s) && t.matches("host").count() == 2 && t.contains(&format!("{addr_b} · 1 session"))
    })
    .await;
    let me = keepane::sysinfo::hostname();
    let text = c.text();
    assert!(text.contains("this machine · 1 session"), "{text}");
    // A block's title is cut with `…` (CI's macOS names are long): its start.
    let shown: String = me.chars().take(20).collect();
    assert!(text.matches(shown.as_str()).count() >= 2, "both machines by their name (one machine here): {text}");
    // `s` on this machine's pane shares it with the one machine paired: the
    // tree marks it, and that machine sees it; `s` again takes it back.
    assert!(c.text().contains("s share"), "the hint says s: {}", c.text());
    let (_, seen, _) = b.cli(&["link-panes", &addr_a]).await;
    assert!(seen.trim().is_empty(), "nothing of a is shared yet: {seen}");
    c.type_str("s").await;
    c.wait_for("shared", |s| {
        s.contents().contains(&format!("shared with {addr_b}")) && s.contents().contains("· shared")
    })
    .await;
    let (code, seen, err) = b.cli(&["link-panes", &addr_a]).await;
    assert!(code == 0 && seen.lines().count() == 1, "{seen}{err}");
    c.type_str("s").await;
    c.wait_for("taken back", |s| s.contents().contains(&format!("no longer shared with {addr_b}"))).await;
    let (_, seen, _) = b.cli(&["link-panes", &addr_a]).await;
    assert!(seen.trim().is_empty(), "taken back: {seen}");
    // Up to this machine (never the root), along to the other.
    for want in [4, 3, 2, 2] {
        c.key(0x26, '\0', 0).await;
        c.wait_for("up", at(want)).await;
    }
    c.key(0x27, '\0', 0).await;
    c.wait_for("the other machine: its session, by name", |s| at(6)(s) && s.contents().contains("6  wb")).await;
    // Down: its session, its current window, that window's active pane
    // (the second, made by the split).
    for want in [7, 8, 10] {
        c.key(0x28, '\0', 0).await;
        c.wait_for("down", at(want)).await;
    }
    assert!(c.text().contains("7  0:edit*"), "{}", c.text());
    // x leaves it alone.
    c.type_str("x").await;
    c.wait_for("refused", |s| s.contents().contains("x closes what is on this machine only")).await;
    assert_eq!(b.cli(&["list-panes", "-t", "wb"]).await.1.lines().count(), 2);
    // A filter keeps what matches with the machine, session and window
    // above it: root, b, wb, edit, its two panes (this machine has none).
    c.type_str("f").await;
    c.type_str("edit").await;
    c.enter().await;
    c.wait_for("filtered", |s| {
        let t = s.contents();
        t.contains("[6/6] hjkl move") && t.contains("2  wb") && t.contains("3  0:edit*") && !t.contains("this machine")
    })
    .await;
    // Enter on its pane: a window here watching it live, named after it.
    b.cli(&["send-keys", "-t", "wb:0.1", "echo chart-marker", "Enter"]).await;
    b.wait_capture("wb:0.1", "the echo", |t| t.matches("chart-marker").count() >= 2).await;
    c.enter().await;
    let host = addr_b.rsplit_once(':').unwrap().0.to_string();
    c.wait_for("the watch window", |s| s.contents().matches("chart-marker").count() >= 2).await;
    // Named after the pane's name there and that machine's (short) name;
    // `C-b v` reads the same as what it runs.
    let label = format!("worker@{}", me.split('.').next().unwrap());
    assert_eq!(a.cli(&["list-windows", "-t", "wa"]).await.1.lines().count(), 2, "one window more");
    let (_, watch, _) =
        a.cli(&["display-message", "-p", "-t", "wa:1", "#{window_name}|#{pane_watch}|#{pane_host}"]).await;
    assert_eq!(watch.trim(), format!("{label}|{label}|{me}"));
    let (_, plain, _) = a.cli(&["display-message", "-p", "-t", "wa:0", "#{pane_watch}|#{pane_host}"]).await;
    assert_eq!(plain.trim(), format!("|{me}"), "a shell watches nothing");
    // Enter on it again goes to that window: no third one.
    c.prefix('w').await;
    c.wait_for("the chart", |s| s.contents().contains("hjkl move") && !s.contents().contains("asking")).await;
    c.type_str("f").await;
    c.type_str("edit").await;
    c.enter().await;
    c.wait_for("filtered", |s| s.contents().contains("[6/6] hjkl move")).await;
    c.enter().await;
    c.wait_for("back in the watch", |s| !s.contents().contains("hjkl move")).await;
    assert_eq!(a.cli(&["list-windows", "-t", "wa"]).await.1.lines().count(), 2, "no third window");
    // Enter on its session: a window here attached to it there (`keepane
    // link attach`). Only shared, that machine refuses, and the window says
    // why; with nothing attached, `q` closes it.
    c.prefix('w').await;
    c.wait_for("the chart", |s| s.contents().contains("hjkl move") && !s.contents().contains("asking")).await;
    c.type_str("f").await;
    c.type_str("edit").await;
    c.enter().await;
    c.wait_for("filtered", |s| s.contents().contains("[6/6] hjkl move")).await;
    // Up goes to the parent: the window, then the session.
    for want in [4, 3] {
        c.key(0x26, '\0', 0).await;
        c.wait_for("up to its session", move |s| s.contents().contains(&format!("[{want}/6] hjkl move"))).await;
    }
    c.enter().await;
    c.wait_for("the attach window, refused", |s| s.contents().contains("may not attach to sessions")).await;
    let (_, windows, _) = a.cli(&["list-windows", "-t", "wa"]).await;
    assert!(windows.lines().count() == 3 && windows.contains(&format!("{host}/wb")), "{windows}");
    c.type_str("q").await;
    let mut closed = false;
    for _ in 0..50 {
        if a.cli(&["list-windows", "-t", "wa"]).await.1.lines().count() == 2 {
            closed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(closed, "q closed the attach window");
    a.cli(&["select-window", "-t", "wa:1"]).await;
    c.wait_for("the watch again", |s| s.contents().matches("chart-marker").count() >= 2).await;
    // The other machine goes: the watch says so; the chart says it on its
    // block, its panes as last heard.
    b.cli(&["kill-server"]).await;
    c.wait_for("the watch says it", |s| !s.contents().contains("chart-marker")).await;
    c.prefix('w').await;
    c.wait_for("offline", |s| s.contents().contains(&format!("{addr_b} · offline"))).await;
    c.type_str("q").await;
    a.cli(&["kill-server"]).await;
}

/// What is shared with a paired machine is marked on the session, window
/// or pane itself (docs/design/link.md, decision 14): a session made again
/// under the same name is not shared by it; the marks go into the save and
/// come back with `resume`; unpairing takes them away. Several targets at
/// once, said by their names.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_shared_is_marked_on_it_and_comes_back_with_resume() {
    let dir = link_test_dir();
    let h = Harness::start("lshare").await;
    let saves = std::env::temp_dir().join(format!("keepane-share-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&saves);
    h.cli(&["set", "-g", "sessions-dir", &saves.to_string_lossy()]).await;
    // Saved only when asked: a session made again must not overwrite it.
    h.cli(&["set", "-g", "autosave", "off"]).await;
    h.cli(&["new", "-d", "-s", "keeper"]).await;
    h.cli(&["new", "-d", "-s", "work", "-n", "edit"]).await;
    h.cli(&["new-window", "-d", "-t", "work", "-n", "logs"]).await;
    h.cli(&["rename-pane", "-t", "work:0.0", "tail"]).await;
    let other = keepane::link::Identity::make(&dir.join(format!("share-k-{}", std::process::id()))).unwrap();
    assert_eq!(h.cli(&["link-trust", "127.0.0.1:9", &other.public()]).await.0, 0);
    let row = async || {
        let (_, list, _) = h.cli(&["link-list"]).await;
        list.lines().find(|l| l.starts_with("127.0.0.1:9")).unwrap_or_default().to_string()
    };
    assert!(row().await.contains("nothing"), "{}", row().await);
    // Named twice (by name and by id): once.
    let id = h.cli(&["display", "-p", "-t", "work:0.0", "#{pane_id}"]).await.1.trim().to_string();
    let (code, out, err) = h.cli(&["link-share", "127.0.0.1:9", "work:logs", "%tail", &id]).await;
    assert!(code == 0 && out.starts_with("work:logs, %tail shared with 127.0.0.1:9, to see only"), "{out} {err}");
    assert!(row().await.contains("shared: work:logs, %tail"), "{}", row().await);
    let (_, out, _) = h.cli(&["link-unshare", "127.0.0.1:9", "keeper"]).await;
    assert_eq!(out.trim(), "keeper was not shared with 127.0.0.1:9");
    // Taken back from a pane in a session still shared: said that it is
    // still seen, and through what.
    assert_eq!(h.cli(&["link-share", "127.0.0.1:9", "work"]).await.0, 0);
    let (_, out, _) = h.cli(&["link-unshare", "127.0.0.1:9", "%tail"]).await;
    assert_eq!(out.trim(), "%tail no longer shared with 127.0.0.1:9; it still sees %tail through work");
    let (_, out, _) = h.cli(&["link-unshare", "127.0.0.1:9", "work"]).await;
    assert_eq!(out.trim(), "work no longer shared with 127.0.0.1:9");
    assert_eq!(h.cli(&["link-share", "127.0.0.1:9", "%tail"]).await.0, 0);
    assert!(row().await.contains("shared: work:logs, %tail"), "{}", row().await);
    // Saved, then gone; the same names made again are not shared.
    assert_eq!(h.cli(&["save-session", "-t", "work"]).await.0, 0);
    h.cli(&["kill-session", "-t", "work"]).await;
    assert!(row().await.contains("nothing"), "gone with what it was on: {}", row().await);
    h.cli(&["new", "-d", "-s", "work", "-n", "edit"]).await;
    h.cli(&["new-window", "-d", "-t", "work", "-n", "logs"]).await;
    assert!(row().await.contains("nothing"), "a name used again is not shared: {}", row().await);
    h.cli(&["kill-session", "-t", "work"]).await;
    // Resumed: shared again, as it was.
    let (code, out, err) = h.cli(&["restore-session"]).await;
    assert!(code == 0 && out.starts_with("restored 1 session"), "{out} {err}");
    assert!(row().await.contains("shared: work:logs, %tail"), "{}", row().await);
    // Unpaired: nothing of it stays; paired again, nothing is shared.
    h.cli(&["link-remove", "127.0.0.1:9"]).await;
    assert_eq!(h.cli(&["link-trust", "127.0.0.1:9", &other.public()]).await.0, 0);
    assert!(row().await.contains("nothing"), "{}", row().await);
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&saves);
}

/// Stop `h`'s server and start the next one on its socket as the logon
/// entry does (`__server --restore`), on the same sessions directory.
async fn restart_restoring(h: &Harness) {
    let config = h.sessions_dir.with_extension("conf");
    std::fs::write(&config, format!("set -g sessions-dir '{}'\n", h.sessions_dir.display())).unwrap();
    h.cli(&["kill-server"]).await;
    let pipe = pipe_name(&h.socket);
    let deadline = Instant::now() + Duration::from_secs(10);
    while open_pipe(&pipe).is_ok() {
        assert!(Instant::now() < deadline, "the server did not end");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let s = h.socket.clone();
    tokio::spawn(async move {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let options = keepane::server::RunOptions { force_restore: true, config: Some(config.clone()) };
            match keepane::server::run_with(s.clone(), options).await {
                Err(e) if format!("{e:#}").contains("already running") && Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(100)).await
                }
                r => break r.unwrap(),
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    while open_pipe(&pipe).is_err() {
        assert!(Instant::now() < deadline, "the server did not come up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    h.cli(&["set", "-g", "default-command", PROMPT_SHELL]).await;
}

/// The numbers of every session, window and pane, one line a pane:
/// `name:window.pane $session @window %pane`, sorted.
async fn all_numbers(h: &Harness) -> Vec<String> {
    let f = "#{session_name}:#{window_index}.#{pane_index} #{session_id} #{window_id} #{pane_id}";
    let (_, out, _) = h.cli(&["list-panes", "-a", "-F", f]).await;
    let mut lines: Vec<String> = out.lines().map(str::to_string).collect();
    lines.sort();
    lines
}

/// Whether no number in `lines` (from `all_numbers`) names two things.
fn numbers_distinct(lines: &[String]) -> bool {
    let objects: std::collections::BTreeSet<&str> = lines.iter().flat_map(|l| l.split_whitespace().skip(1)).collect();
    let mut all: Vec<u32> = objects.iter().map(|w| w[1..].parse().unwrap()).collect();
    all.sort();
    let n = all.len();
    all.dedup();
    all.len() == n
}

/// Saved files that disagree: two holding the same numbers (one copied by
/// hand), and one pane number twice in one file. Each number goes to one
/// thing; the first file resumed keeps its numbers, what clashes gets new
/// ones, and nothing is lost.
#[tokio::test(flavor = "multi_thread")]
async fn clashing_saved_numbers_go_to_one_thing_each() {
    let h = Harness::start("ids-clash").await;
    h.cli(&["set", "-g", "autosave", "off"]).await;
    h.cli(&["new", "-d", "-s", "a"]).await;
    h.cli(&["split-window", "-d", "-t", "a"]).await;
    assert_eq!(h.cli(&["save-session", "-t", "a"]).await.0, 0);
    let before = all_numbers(&h).await;
    // b: a's file under another name, its two panes given one number.
    let a_file = std::fs::read_dir(&h.sessions_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "json"))
        .unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&a_file).unwrap()).unwrap();
    v["session"]["name"] = "b".into();
    let children = v["session"]["windows"][0]["layout"]["children"].as_array_mut().unwrap();
    let first = children[0]["pane"]["id"].clone();
    children[1]["pane"]["id"] = first;
    // Saved earlier: resumed after a (newest first).
    v["saved_at"] = "2000-01-01T00:00:00+00:00".into();
    std::fs::write(h.sessions_dir.join("b.json"), v.to_string()).unwrap();
    restart_restoring(&h).await;
    let after = all_numbers(&h).await;
    assert_eq!(after.len(), 4, "every pane back: {after:?}");
    assert!(numbers_distinct(&after), "a number names two things: {after:?}");
    let of = |lines: &[String], s: &str| lines.iter().filter(|l| l.starts_with(s)).cloned().collect::<Vec<_>>();
    assert_eq!(of(&after, "a:"), before, "the first file keeps its numbers");
    h.cli(&["kill-server"]).await;
}

/// Sessions, windows and panes keep their numbers across a server restart
/// (what a reboot is): the file saves them and the counter is kept beside
/// it, so a number is never handed out twice, neither to a new pane after
/// the restart nor to a session resumed after it was killed.
#[tokio::test(flavor = "multi_thread")]
async fn numbers_survive_a_restart_and_are_never_handed_out_twice() {
    let h = Harness::start("ids-keep").await;
    // Saved only when asked: the killed session must not be in a file.
    h.cli(&["set", "-g", "autosave", "off"]).await;
    h.cli(&["new", "-d", "-s", "a"]).await;
    h.cli(&["split-window", "-d", "-t", "a"]).await;
    h.cli(&["new-window", "-d", "-t", "a"]).await;
    h.cli(&["new", "-d", "-s", "b"]).await;
    h.cli(&["new", "-d", "-s", "gone"]).await;
    let gone = pane_id(&h, "gone:0.0").await;
    h.cli(&["kill-session", "-t", "gone"]).await;
    let ids = async |h: &Harness| {
        let f = "#{session_name}:#{window_index}.#{pane_index} #{session_id} #{window_id} #{pane_id}";
        let (_, out, _) = h.cli(&["list-panes", "-a", "-F", f]).await;
        let mut lines: Vec<String> = out.lines().filter(|l| !l.starts_with("w2:")).map(str::to_string).collect();
        lines.sort();
        lines
    };
    let before = ids(&h).await;
    assert_eq!(before.len(), 4, "{before:?}");
    let top: u32 =
        before.iter().flat_map(|l| l.split_whitespace().skip(1)).map(|w| w[1..].parse::<u32>().unwrap()).max().unwrap();
    for s in ["a", "b"] {
        assert_eq!(h.cli(&["save-session", "-t", s]).await.0, 0);
    }
    let kept = h.sessions_dir.join("next-id");
    assert!(std::fs::read_to_string(&kept).unwrap().trim().parse::<u32>().unwrap() > gone);

    restart_restoring(&h).await;
    // Every number as it was.
    assert_eq!(ids(&h).await, before);
    // A new pane takes none of the old numbers, the killed one included.
    h.cli(&["new", "-d", "-s", "w2"]).await;
    let fresh = pane_id(&h, "w2:0.0").await;
    assert!(fresh > top && fresh != gone, "{fresh} after {top} (gone {gone})");
    // Killed and resumed in one run: its old numbers were handed out in this
    // run already, so it comes back with new ones, distinct from all.
    h.cli(&["kill-session", "-t", "b"]).await;
    let (code, out, err) = h.cli(&["restore-session", "b"]).await;
    assert!(code == 0 && out.starts_with("restored 1 session"), "{out} {err}");
    let again = ids(&h).await;
    let old_b = before.iter().find(|l| l.starts_with("b:")).unwrap();
    let new_b = again.iter().find(|l| l.starts_with("b:")).unwrap();
    assert_ne!(old_b.split_whitespace().last(), new_b.split_whitespace().last(), "{old_b} / {new_b}");
    // One counter numbers all three kinds.
    assert!(numbers_distinct(&again), "a number held twice: {again:?}");
    h.cli(&["kill-server"]).await;
}

/// `--full` comes only over Tailscale or from this machine, unless `--lan`:
/// the same machine asking from a LAN address has only what is shared, and
/// is told why (decision 14). Asked through `link-inbound`, as `keepane web`
/// hands a request over, from the addresses a network would give.
#[tokio::test(flavor = "multi_thread")]
async fn full_control_is_taken_over_tailscale_only_unless_lan() {
    let dir = link_test_dir();
    let h = Harness::start("lfull").await;
    h.cli(&["new", "-d", "-s", "w"]).await;
    let (code, _, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
    assert_eq!(code, 0, "{err}");
    let key_h = h.cli(&["link-id"]).await.1.split_whitespace().next().unwrap().to_string();
    let other = keepane::link::Identity::make(&dir.join(format!("full-k-{}", std::process::id()))).unwrap();
    let mut n = 0;
    let mut ask = async |from_ip: &str, method: &str, path: &str, body: &str| {
        use keepane::link as l;
        n += 1;
        let (time, nonce, from) = (l::now(), format!("full{n}"), other.public());
        let text = l::request_text(method, path, &from, 9, &key_h, time, &nonce, body.as_bytes());
        let headers = vec![
            (l::H_PROTOCOL, l::PROTOCOL.to_string()),
            (l::H_FROM, from.clone()),
            (l::H_PORT, "9".to_string()),
            (l::H_TIME, time.to_string()),
            (l::H_NONCE, nonce.clone()),
            (l::H_SIGN, other.sign(&text)),
        ];
        let req = serde_json::json!({ "method": method, "path": path, "headers": headers, "body": body }).to_string();
        let (_, out, err) = h.cli(&["link-inbound", from_ip, &req]).await;
        let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|_| panic!("{out} {err}"));
        (v["status"].as_u64().unwrap(), v["body"].as_str().unwrap().to_string())
    };
    assert_eq!(h.cli(&["link-trust", "192.168.1.5:9", &other.public(), "--full"]).await.0, 0);
    // From the LAN: held back, said so, nothing of `full` taken.
    let (status, body) = ask("192.168.1.5", "GET", "/link/access", "").await;
    assert!(status == 200 && body.contains("\"level\":\"held\""), "{status} {body}");
    let (status, body) = ask("192.168.1.5", "GET", "/link/panes", "").await;
    assert!(status == 200 && body.trim().is_empty(), "only what is shared: {body}");
    let (status, body) = ask("192.168.1.5", "POST", "/link/pane", "{}").await;
    assert!(status == 403 && body.contains("only over Tailscale") && body.contains("--full --lan"), "{status} {body}");
    // Over Tailscale (an IPv4 one, and one written as IPv6): all of it.
    for ip in ["100.64.0.9", "::ffff:100.64.0.9", "fd7a:115c:a1e0::9"] {
        let (status, body) = ask(ip, "GET", "/link/access", "").await;
        assert!(status == 200 && body.contains("\"level\":\"full\""), "{ip}: {status} {body}");
    }
    let (_, body) = ask("100.64.0.9", "GET", "/link/panes", "").await;
    assert_eq!(body.lines().count(), 1, "every pane: {body}");
    // Typing into a pane (what `keepane link watch` sends) is `full`'s:
    // refused from the LAN, said why; what is not a request for it is
    // refused as such; a pane that is not there is not.
    let pane = pane_id(&h, "w:0.0").await;
    // A key as keepane's key (`link_proto::Key`, 1.0.3 on).
    let a_key = format!(r#"{{"to":"%{pane}","keys":[{{"char":97}}]}}"#);
    let (status, body) = ask("192.168.1.5", "POST", "/link/keys", &a_key).await;
    assert!(status == 403 && body.contains("only over Tailscale"), "{status} {body}");
    let (status, body) = ask("192.168.1.5", "POST", "/link/view", &format!(r#"{{"to":"%{pane}"}}"#)).await;
    assert!(status == 404, "not shared, from the LAN: not there: {status} {body}");
    for (path, body, want) in [
        ("/link/view", "{}", 400),
        ("/link/keys", "{}", 400),
        ("/link/keys", &format!(r#"{{"to":"%{pane}","keys":"a"}}"#), 400),
        // A console record (what 1.0.2 sent) is not a key any more.
        ("/link/keys", &format!(r#"{{"to":"%{pane}","keys":[{{"down":true,"vk":13,"ch":13}}]}}"#), 400),
        ("/link/view", r#"{"to":"%9999"}"#, 404),
        ("/link/keys", r#"{"to":"%9999","keys":[]}"#, 404),
    ] {
        let (status, said) = ask("100.64.0.9", "POST", path, body).await;
        assert_eq!(status, want, "{path} {body}: {said}");
    }
    let (status, body) = ask("100.64.0.9", "POST", "/link/view", &format!(r#"{{"to":"%{pane}"}}"#)).await;
    assert!(status == 200 && body.contains("\"typing\":true") && body.contains("\"screen\""), "{status} {body}");
    let (status, _) = ask("100.64.0.9", "POST", "/link/keys", &a_key).await;
    assert_eq!(status, 200);
    // `--lan`: from the LAN too. (Its address moved with the last request.)
    let (_, list, _) = h.cli(&["link-list"]).await;
    let addr = list.lines().nth(1).unwrap().split_whitespace().next().unwrap().to_string();
    let (code, out, err) = h.cli(&["link-allow", &addr, "--full", "--lan"]).await;
    assert!(code == 0 && out.contains("from any network") && !out.contains("not a Tailscale"), "{out} {err}");
    let (status, body) = ask("192.168.1.5", "GET", "/link/access", "").await;
    assert!(status == 200 && body.contains("\"level\":\"full\""), "{status} {body}");
    h.cli(&["kill-server"]).await;
}

/// A pane of another machine, watched live (`link-view`, `keepane link
/// watch`): seen when shared, typed into only when that machine gave this
/// one all of itself (typing into a shell runs any command); asked again
/// with its stamp, only "same"; taken back, the watch says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_of_another_machine_is_watched_live_and_typed_into_only_with_full() {
    let _dir = link_test_dir();
    let a = Harness::start("watcha").await;
    let b = Harness::start("watchb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let pb = pane_id(&b, "wb:0.0").await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    let target = format!("{addr_b}/%{pb}");
    // Not shared: no such pane, for this machine.
    let (code, _, err) = a.cli(&["link-view", &target]).await;
    assert!(code != 0 && err.contains("no pane by that name is shared with"), "{err}");
    // Shared: seen, not typed into.
    assert_eq!(b.cli(&["link-share", &addr_a, &format!("%{pb}")]).await.0, 0);
    b.cli(&["send-keys", "-t", &format!("%{pb}"), "echo from-b-one", "Enter"]).await;
    b.wait_capture("wb:0", "the echo", |t| t.matches("from-b-one").count() >= 2).await;
    let (code, out, err) = a.cli(&["link-view", &target]).await;
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["screen"].as_str().unwrap().contains("from-b-one"), "{out}");
    assert_eq!(v["typing"], false, "shared only: watched, not typed into");
    // Asked again with its stamp: only that nothing changed.
    let stamp = v["stamp"].as_str().unwrap().to_string();
    let (_, out, err) = a.cli(&["link-view", &target, "-s", &stamp]).await;
    assert!(out.contains("\"same\":true") && !out.contains("screen"), "{out} {err}");
    let key = |c: char| serde_json::json!({"down": true, "repeat": 1, "vk": 0, "sc": 0, "ch": c as u16, "ctrl": 0});
    let typed = |s: &str| {
        let mut keys: Vec<serde_json::Value> = s.chars().map(key).collect();
        keys.push(serde_json::json!({"down": true, "repeat": 1, "vk": 13, "sc": 28, "ch": 13, "ctrl": 0}));
        serde_json::Value::from(keys).to_string()
    };
    let (code, _, err) = a.cli(&["link-keys", &target, &typed("echo nope")]).await;
    assert!(code != 0 && err.contains("may not type into panes"), "{err}");
    // The watch program, in a pane here: it draws the pane there; a key
    // typed into it is refused as read-only, and `q` would close it.
    let exe = env!("CARGO_BIN_EXE_keepane");
    let (code, _, err) = a.cli(&["new-window", "-d", "-t", "wa", "-n", "watch", exe, "link", "watch", &target]).await;
    assert_eq!(code, 0, "{err}");
    a.wait_capture("wa:watch", "the other pane, drawn", |t| t.contains("from-b-one")).await;
    a.cli(&["send-keys", "-t", "wa:watch", "x"]).await;
    a.wait_capture("wa:watch", "read-only said", |t| t.contains("read-only")).await;

    // Given all of b (from this machine: loopback counts as Tailscale does):
    // typed into, by `link-keys` and through the watch.
    let (code, _, err) = b.cli(&["link-allow", &addr_a, "--full"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = a.cli(&["link-view", &target]).await;
    assert!(out.contains("\"typing\":true"), "{out}");
    let (code, _, err) = a.cli(&["link-keys", &target, &typed("echo via-keys")]).await;
    assert_eq!(code, 0, "{err}");
    b.wait_capture("wb:0", "typed from a", |t| t.matches("via-keys").count() >= 2).await;
    // Typed as a terminal that sends bytes gives it (a Mac's console): the
    // Enter a character 13 with no key code. ConPTY took it for `m`
    // (2026-11-29) until it was given its key code there.
    let as_bytes = |s: &str| {
        let keys: Vec<serde_json::Value> = s.chars().chain(['\r']).map(key).collect();
        serde_json::Value::from(keys).to_string()
    };
    // In the shell people use (pwsh's PSReadLine reads the key code; a
    // shell that reads characters took it as Enter all along).
    assert_eq!(b.cli(&[&["new-window", "-d", "-t", "wb", "-n", "ps"][..], HOOKED_SHELL].concat()).await.0, 0);
    b.wait_capture("wb:ps", "its prompt", |t| t.contains('>') || t.contains('$')).await;
    let ps = format!("{addr_b}/%{}", pane_id(&b, "wb:ps.0").await);
    let (code, _, err) = a.cli(&["link-keys", &ps, &as_bytes("echo via-bytes")]).await;
    assert_eq!(code, 0, "{err}");
    b.wait_capture("wb:ps", "an Enter with no key code ran the line", |t| {
        t.lines().any(|l| l.trim_end() == "via-bytes")
    })
    .await; // Shift+Enter reaches PSReadLine as Shift+Enter (a line break, nothing
    // run yet), which VT cannot say: the key goes as keepane's key and is
    // made into the console's record on Windows.
    if cfg!(windows) {
        let shift_enter = serde_json::json!({"down": true, "repeat": 1, "vk": 13, "sc": 28, "ch": 13, "ctrl": 0x10});
        let mut keys: Vec<serde_json::Value> = "echo one-line".chars().map(key).collect();
        keys.push(shift_enter);
        let (code, _, err) = a.cli(&["link-keys", &ps, &serde_json::Value::from(keys).to_string()]).await;
        assert_eq!(code, 0, "{err}");
        b.wait_capture("wb:ps", "the line break", |t| t.contains(">>")).await;
        let shown = b.cli(&["capture-pane", "-p", "-t", "wb:ps"]).await.1;
        assert!(!shown.lines().any(|l| l.trim_end() == "one-line"), "Shift+Enter ran it: {shown}");
        let (code, _, err) = a.cli(&["link-keys", &ps, &as_bytes("echo two-line")]).await;
        assert_eq!(code, 0, "{err}");
        b.wait_capture("wb:ps", "both lines ran, on Enter", |t| {
            t.lines().any(|l| l.trim_end() == "one-line") && t.lines().any(|l| l.trim_end() == "two-line")
        })
        .await;
    }
    // The watch notices it may type within its next asking; then keys go over.
    tokio::time::sleep(Duration::from_millis(800)).await;
    a.cli(&["send-keys", "-t", "wa:watch", "echo via-watch", "Enter"]).await;
    b.wait_capture("wb:0", "typed through the watch", |t| t.matches("via-watch").count() >= 2).await;
    a.wait_capture("wa:watch", "and drawn back", |t| t.matches("via-watch").count() >= 2).await;
    // Nothing of it any more: the watch says so instead of a stale screen.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    a.wait_capture("wa:watch", "taken back, said", |t| t.contains("no pane by that name is shared with")).await;
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// A copy of another machine's sessions (`link-mirror`, `show-mirror`;
/// docs/design/link.md, decision 17): every paired machine is copied by
/// itself, but only one that gives all of itself answers; the copy starts
/// from a snapshot and follows every change, pane for pane; its sessions are
/// sessions here (`host:port/name`), looked at and typed into, but their
/// shape is theirs; after a dropped connection it goes on from the last
/// change it had; taken back, the stream ends and a new one is refused, with
/// the reason, and its sessions stay as they were last seen until stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_of_another_machine_follows_it_over_an_encrypted_stream() {
    let _dir = link_test_dir();
    let a = Harness::start("mira").await;
    let b = Harness::start("mirb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb", "-x", "100", "-y", "30"]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let web = async |h: &Harness, port: &str| {
        let (code, status, err) = h.cli(&["web-start", "-p", port, "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a, "0").await;
    let (ub, addr_b) = web(&b, "0").await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    let mirror = |out: &str| out.to_string();
    // Paired: copied by itself. Paired is not enough: a copy of every
    // session takes all of it.
    a.wait_for_cli("refused, and why", &["show-mirror"], |_, out| out.contains("does not have all of this machine"))
        .await;
    // Given all of it, and asked again at once (by itself, a minute later):
    // the copy starts from a snapshot.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    let (code, out, err) = a.cli(&["link-mirror", &addr_b]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("copying"), "{out}");
    a.wait_for_cli("live", &["show-mirror"], |_, out| out.contains(": live") && out.contains("1 snapshots")).await;
    let pane = pane_id(&b, "wb:0.0").await.to_string();
    let same_in = async |id: &str, what: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        let pane = id.to_string();
        loop {
            let (_, real, _) = b.cli(&["capture-pane", "-p", "-t", &format!("%{pane}")]).await;
            let (_, copy, _) = a.cli(&["show-mirror", "-t", &pane, &addr_b]).await;
            let trim = |s: &str| s.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_end().to_string();
            if trim(&real) == trim(&copy) && trim(&real).contains(what) {
                return;
            }
            assert!(Instant::now() < deadline, "the copy of {pane} is not the pane:\n{real}\n---\n{copy}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let same = async |what: &str| same_in(&pane, what).await;
    b.cli(&["send-keys", "-t", "wb:0.0", "echo mirror-one", "Enter"]).await;
    same("mirror-one").await;

    // Its session is worked in from here, named with the machine, but it
    // is that machine's: `list-sessions` lists this machine's alone.
    // `host:port/` names it and its panes (by their ids there), a bare
    // name does not.
    let (_, sessions, _) = a.cli(&["list-sessions"]).await;
    assert!(sessions.contains("wa:") && !sessions.contains("wb"), "{sessions}");
    let size = "#{window_width}x#{window_height}";
    let real = b.cli(&["display-message", "-p", "-t", "wb", size]).await.1;
    let copied =
        a.cli(&["display-message", "-p", "-t", &format!("{addr_b}/wb"), &format!("#{{session_name}} {size}")]).await.1;
    assert_eq!(copied.trim(), format!("wb@{addr_b} {}", real.trim()));
    let there = format!("{addr_b}/%{pane}");
    let (code, shown, err) = a.cli(&["capture-pane", "-p", "-t", &there]).await;
    assert!(code == 0 && shown.contains("mirror-one"), "{err}{shown}");
    assert_ne!(a.cli(&["has-session", "-t", "wb"]).await.0, 0, "a bare name is this machine's");
    assert_eq!(a.cli(&["has-session", "-t", &format!("{addr_b}/wb")]).await.0, 0);
    // Typed into here, typed into there.
    assert_eq!(a.cli(&["send-keys", "-t", &there, "echo typed-from-a", "Enter"]).await.0, 0);
    b.wait_capture("wb:0.0", "what the copy typed", |t| t.matches("typed-from-a").count() >= 2).await;
    same("typed-from-a").await;
    // A pane's name there is its name here (renamed from here: done there);
    // `%name` here is still this machine's. Its machine's name, once said.
    assert_eq!(a.cli(&["rename-pane", "-t", &there, "copied-name"]).await.0, 0);
    let (_, real, _) = b.cli(&["display-message", "-p", "-t", "wb:0.0", "#{pane_name}"]).await;
    assert_eq!(real.trim(), "copied-name", "renamed there");
    let me = keepane::sysinfo::hostname();
    a.wait_for_cli("its name here", &["display-message", "-p", "-t", &there, "#{pane_name}|#{pane_host}"], |_, out| {
        out.trim() == format!("copied-name|{me}")
    })
    .await;
    assert_ne!(a.cli(&["has-session", "-t", "%copied-name"]).await.0, 0, "%name is this machine's");
    // What changes its shape is done there, asked from here: a split there
    // (here the eye goes to the new pane; there it stays where it was), a
    // zoom on that pane (there it is the pane zoomed, so the one looked at),
    // a kill, a new window (looked at here, not there).
    let panes_b = async || b.cli(&["list-panes", "-t", "wb"]).await.1.lines().count();
    let looked_at_b = async || b.cli(&["display-message", "-p", "-t", "wb", "#{window_index}.#{pane_id}"]).await.1;
    let looked_at_a = async || a.cli(&["display-message", "-p", "-t", &format!("{addr_b}/wb"), "#{pane_id}"]).await.1;
    let here =
        async |id: &str| a.cli(&["display-message", "-p", "-t", &format!("{addr_b}/%{id}"), "#{pane_id}"]).await.1;
    assert_eq!(looked_at_b().await.trim(), format!("0.%{pane}"));
    let (code, _, err) = a.cli(&["split-window", "-t", &format!("{addr_b}/wb")]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(panes_b().await, 2, "split there");
    let new_there = pane_id(&b, "wb:0.1").await.to_string();
    assert_eq!(looked_at_b().await.trim(), format!("0.%{pane}"), "there the eye stays");
    assert_eq!(looked_at_a().await.trim(), here(&new_there).await.trim(), "here the new pane is looked at");
    let (code, _, err) = a.cli(&["resize-pane", "-Z", "-t", &format!("{addr_b}/%{new_there}")]).await;
    assert_eq!(code, 0, "{err}");
    let zoom = b.cli(&["display-message", "-p", "-t", "wb", "#{window_zoomed_flag} #{pane_id}"]).await.1;
    assert_eq!(zoom.trim(), format!("1 %{new_there}"), "the pane asked for is the one zoomed");
    let (code, _, err) = a.cli(&["kill-pane", "-t", &format!("{addr_b}/%{new_there}")]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(panes_b().await, 1, "killed there");
    a.wait_for_cli("the copy back to one pane", &["list-panes", "-t", &format!("{addr_b}/wb")], |_, out| {
        out.lines().count() == 1
    })
    .await;
    let (code, _, err) = a.cli(&["new-window", "-t", &format!("{addr_b}/wb")]).await;
    assert_eq!(code, 0, "{err}");
    let in_new = pane_id(&b, "wb:1.0").await.to_string();
    assert_eq!(looked_at_b().await.trim(), format!("0.%{pane}"), "there the window stays");
    assert_eq!(looked_at_a().await.trim(), here(&in_new).await.trim(), "here the new window is looked at");
    // A split in a window not looked at there: here the eye goes to its new
    // pane (not to the window looked at there).
    let (code, _, err) = a.cli(&["split-window", "-t", &format!("{addr_b}/%{in_new}")]).await;
    assert_eq!(code, 0, "{err}");
    let split_new = pane_id(&b, "wb:1.1").await.to_string();
    assert_eq!(looked_at_b().await.trim(), format!("0.%{pane}"), "there the window stays");
    assert_eq!(looked_at_a().await.trim(), here(&split_new).await.trim(), "here its new pane is looked at");
    let (code, _, err) = a.cli(&["kill-window", "-t", &format!("{addr_b}/%{in_new}")]).await;
    assert_eq!(code, 0, "{err}");
    a.wait_for_cli("the copy back to one window", &["list-windows", "-t", &format!("{addr_b}/wb")], |_, out| {
        out.lines().count() == 1
    })
    .await;
    // With all of that machine, a pane it made itself is this one's to close
    // too (docs/design/permissions.md).
    assert_eq!(b.cli(&["split-window", "-d", "-t", "wb"]).await.0, 0);
    let made_by_b = pane_id(&b, "wb:0.1").await;
    a.wait_for_cli("the copy has it", &["list-panes", "-t", &format!("{addr_b}/wb")], |_, out| {
        out.lines().count() == 2
    })
    .await;
    let (code, _, err) = a.cli(&["kill-pane", "-t", &format!("{addr_b}/%{made_by_b}")]).await;
    assert_eq!(code, 0, "{err}");
    b.wait_for_cli("closed there", &["list-panes", "-t", "wb"], |_, out| out.lines().count() == 1).await;
    // One this machine made there: that machine closes it too.
    assert_eq!(a.cli(&["split-window", "-t", &format!("{addr_b}/wb")]).await.0, 0);
    let made_by_a = pane_id(&b, "wb:0.1").await;
    assert_eq!(b.cli(&["kill-pane", "-t", &format!("%{made_by_a}")]).await.0, 0, "closed where it runs");
    assert_eq!(panes_b().await, 1);
    a.wait_for_cli("the copy back to one pane again", &["list-panes", "-t", &format!("{addr_b}/wb")], |_, out| {
        out.lines().count() == 1
    })
    .await;
    // Failed there: said here. Moving a pane between machines stays refused;
    // a pipe goes there and runs there.
    let (code, _, err) = a.cli(&["kill-pane", "-t", &format!("{addr_b}/%999")]).await;
    assert!(code != 0 && err.contains("can't find pane"), "{err}");
    let (code, _, err) = a.cli(&["respawn-pane", "-t", &there]).await;
    assert!(code != 0 && err.contains("pane is still running"), "its answer there: {err}");
    let piped = std::env::temp_dir().join(format!("keepane-pipe-there-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&piped);
    let into = if cfg!(windows) {
        format!("$input | Set-Content -Path '{}'", piped.display())
    } else {
        format!("cat > '{}'", piped.display())
    };
    let (code, _, err) = a.cli(&["pipe-pane", "-t", &there, &into]).await;
    assert_eq!(code, 0, "{err}");
    b.cli(&["send-keys", "-t", "wb:0.0", "echo piped-there", "Enter"]).await;
    b.wait_capture("wb:0.0", "the line", |t| t.contains("piped-there")).await;
    assert_eq!(a.cli(&["pipe-pane", "-t", &there]).await.0, 0, "stopped from here");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !std::fs::read_to_string(&piped).is_ok_and(|t| t.contains("piped-there")) {
        assert!(Instant::now() < deadline, "the pipe ran there and wrote its file");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = std::fs::remove_file(&piped);
    let (code, _, err) = a.cli(&["join-pane", "-s", "wa", "-t", &there]).await;
    assert!(code != 0 && err.contains("between machines"), "{err}");
    assert_eq!(panes_b().await, 1);
    // Every session but this machine's one killed: another machine's are not
    // this one's to kill.
    assert_eq!(a.cli(&["kill-session", "-a", "-t", "wa"]).await.0, 0);
    assert_eq!(a.cli(&["has-session", "-t", &format!("{addr_b}/wb")]).await.0, 0);
    let (_, size, _) = b.cli(&["display-message", "-p", "-t", "wb:0.0", "#{pane_width}x#{pane_height}"]).await;
    let (_, copied, _) = a.cli(&["display-message", "-p", "-t", &there, "#{pane_width}x#{pane_height}"]).await;
    assert_eq!(size.trim(), copied.trim());
    let machine = a.cli(&["display-message", "-p", "-t", &there, "#{pane_machine}"]).await.1;
    assert_eq!(machine.trim(), addr_b);
    assert_eq!(a.cli(&["display-message", "-p", "-t", "wa", "[#{pane_machine}]"]).await.1.trim(), "[]");
    // Not told on: a machine copying this one sees this one's sessions only.
    let (_, j, _) = a.cli(&["show-changes", "-S", "-J"]).await;
    assert!(!j.contains("wb@"), "{j}");

    // A first handshake message recorded and sent again is refused, as is
    // one too old (this machine's own key, a fixed ephemeral key: the same
    // message twice, and its answers readable).
    let id_a = keepane::link::Identity::load_or_make(&keepane::link::dir(&a.socket)).unwrap();
    let (_, key_b, _) = b.cli(&["link-id"]).await;
    let theirs = keepane::link_stream::x25519_public(key_b.split_whitespace().next().unwrap()).unwrap();
    let answer_to = async |ephemeral: [u8; 32], time: i64| {
        use prost::Message;
        use tokio::io::AsyncWriteExt;
        let mut noise = snow::Builder::new(keepane::link_stream::NOISE.parse().unwrap())
            .prologue(keepane::link_stream::PROLOGUE)
            .local_private_key(&id_a.x25519_secret())
            .remote_public_key(&theirs)
            .fixed_ephemeral_key_for_testing_only(&ephemeral)
            .build_initiator()
            .unwrap();
        let hello = keepane::link_proto::Hello { since: None, version: "test".into(), time, epoch: None };
        let mut msg1 = vec![0u8; 65535];
        let n = noise.write_message(&hello.encode_to_vec(), &mut msg1).unwrap();
        let mut s = tokio::net::TcpStream::connect(&addr_b).await.unwrap();
        s.write_all(keepane::link_stream::request(&addr_b).as_bytes()).await.unwrap();
        let head = keepane::link_stream::read_answer_head(&mut s).await.unwrap();
        assert_eq!(head.status, 101);
        keepane::link_stream::write_frame(&mut s, &msg1[..n]).await.unwrap();
        let msg2 = keepane::link_stream::read_frame(&mut s).await.unwrap();
        let mut payload = vec![0u8; 65535];
        let n = noise.read_message(&msg2, &mut payload).unwrap();
        keepane::link_proto::Answer::decode(&payload[..n]).unwrap()
    };
    // Not an upgrade: an answer, no stream.
    {
        use tokio::io::AsyncWriteExt;
        let mut s = tokio::net::TcpStream::connect(&addr_b).await.unwrap();
        s.write_all(format!("GET {} HTTP/1.1\r\nHost: x\r\n\r\n", keepane::link_stream::PATH).as_bytes())
            .await
            .unwrap();
        let head = keepane::link_stream::read_answer_head(&mut s).await.unwrap();
        assert_eq!(head.status, 400, "{}", head.body);
    }
    let now = keepane::link::now();
    assert_eq!(answer_to([9; 32], now).await.refused, None, "the first time: welcome");
    let again = answer_to([9; 32], now).await.refused.unwrap_or_default();
    assert!(again.contains("seen before"), "{again}");
    let old = answer_to([8; 32], now - 600).await.refused.unwrap_or_default();
    assert!(old.contains("clocks"), "{old}");
    // A pane made there is in the copy too, its shape and its screen.
    b.cli(&["split-window", "-d", "-t", "wb:0"]).await;
    let second = pane_id(&b, "wb:0.1").await;
    a.wait_for_cli("the new pane", &["show-mirror", &addr_b], |_, out| out.contains(&format!("%{second} "))).await;
    // Its model made again there (respawned, its history cleared): the copy
    // takes it and goes on, without starting again.
    same_in(&second.to_string(), "keepane>").await;
    assert_eq!(b.cli(&["respawn-pane", "-k", "-t", &format!("%{second}")]).await.0, 0);
    b.cli(&["select-pane", "-t", "wb:0.0"]).await;
    b.cli(&["clear-history"]).await;
    b.cli(&["send-keys", "-t", "wb:0.0", "echo after-clear", "Enter"]).await;
    same("after-clear").await;
    // The respawned pane's new prompt, in the copy too.
    same_in(&second.to_string(), "keepane>").await;
    let (_, out, _) = a.cli(&["show-mirror"]).await;
    assert!(out.contains(" 0 restarts"), "{out}");
    let (_, list, _) = b.cli(&["link-list"]).await;
    assert!(list.contains("copies it now"), "{list}");
    let (_, j, _) = a.cli(&["show-mirror", "-J", &addr_b]).await;
    let v: serde_json::Value = serde_json::from_str(&j).unwrap();
    assert_eq!(v["sessions"][0]["name"], "wb", "{j}");
    assert_eq!(v["panes"].as_array().unwrap().len(), 2, "{j}");

    // The connection dropped (all of it taken back for a moment, then given
    // again; stopping its web and listening on the same port again races
    // other tests for the port on Linux): the copy goes on from the last
    // change it had, no snapshot.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    // Given again as soon as the stream ends, before the copy tries again
    // (a second later).
    a.wait_for_cli("ended", &["show-mirror"], |_, out| !out.contains(": live")).await;
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    b.cli(&["send-keys", "-t", "wb:0.0", "echo mirror-two", "Enter"]).await;
    a.wait_for_cli("live again", &["show-mirror"], |_, out| out.contains(": live") && out.contains("2 connections"))
        .await;
    same("mirror-two").await;
    let (_, out, _) = a.cli(&["show-mirror"]).await;
    assert!(out.contains("1 snapshots") && out.contains("0 restarts"), "went on from where it was: {}", mirror(&out));

    // All of it taken back: the stream ends, and a new one is refused.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    a.wait_for_cli("refused again", &["show-mirror"], |_, out| out.contains("does not have all of this machine")).await;
    // Its sessions stay as last seen while it is down; stopped, nothing is
    // copied, its sessions are gone, and it is not copied again by itself.
    assert_eq!(a.cli(&["has-session", "-t", &format!("{addr_b}/wb")]).await.0, 0);
    let (code, out, _) = a.cli(&["link-mirror", &addr_b, "--stop"]).await;
    assert!(code == 0 && out.contains("stopped"), "{out}");
    assert_eq!(a.cli(&["show-mirror"]).await.1.trim(), "");
    assert_ne!(a.cli(&["has-session", "-t", &format!("{addr_b}/wb")]).await.0, 0);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(a.cli(&["show-mirror"]).await.1.trim(), "", "stopped stays stopped");
    let (code, _, err) = a.cli(&["show-mirror", "-t", "%1", "127.0.0.9:1"]).await;
    assert!(code != 0 && err.contains("not paired"), "{err}");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// An attach that names no session goes back where a person last was,
/// another machine's session too (docs/design/link.md, decision 24); a
/// client in another machine's session when its copy goes is moved to this
/// machine's and told why, a key putting that away; and an attach after that
/// machine went is told why it is not back there.
#[tokio::test(flavor = "multi_thread")]
async fn an_attach_goes_back_to_another_machines_session_and_says_when_it_is_gone() {
    let _dir = link_test_dir();
    let a = Harness::start("backa").await;
    let b = Harness::start("backb").await;
    let mut c = a.connect().await;
    c.attach(&["new", "-s", "wa"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    a.cli(&["link-mirror", &addr_b]).await;
    let there = format!("{addr_b}/wb");
    a.wait_for_cli("its session here", &["has-session", "-t", &there], |code, _| code == 0).await;
    let status = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap();
    let in_wb = |s: &vt100::Screen| status(s).contains(&format!("wb@{addr_b}"));
    let switch_there = async |c: &mut Conn| {
        c.prefix(':').await;
        c.type_str(&format!("switch-client -t {addr_b}/wb")).await;
        c.enter().await;
        c.wait_for("in that machine's session", in_wb).await;
    };

    // Left from that machine's session (prefix d): back there, not here.
    switch_there(&mut c).await;
    c.prefix('d').await;
    assert_eq!(c.wait_detached().await, "detached");
    let mut c = a.connect().await;
    c.attach(&["attach"]).await;
    c.wait_for("back in that machine's session", in_wb).await;

    // Its copy goes while a client is in it: the client is moved to this
    // machine's session and told why; a key puts that away.
    assert_eq!(a.cli(&["link-disconnect", &addr_b]).await.0, 0);
    c.wait_for("moved here, told why", |s| {
        let t = s.contents();
        t.contains(&format!("wb@{addr_b} is gone")) && t.contains("This is wa")
    })
    .await;
    c.type_str("x").await;
    c.wait_for("put away, in this machine's session", |s| {
        !s.contents().contains("is gone") && status(s).contains("wa") && !in_wb(s)
    })
    .await;

    // Connected again, there again, and left; then that machine goes.
    assert_eq!(a.cli(&["link-connect", &addr_b]).await.0, 0);
    a.wait_for_cli("its session here again", &["has-session", "-t", &there], |code, _| code == 0).await;
    switch_there(&mut c).await;
    c.prefix('d').await;
    assert_eq!(c.wait_detached().await, "detached");
    // That machine away (disconnected here: its copy goes at once; a
    // kill-server there races its sessions' end against the connection's,
    // and a dropped connection keeps the copy to come back to).
    assert_eq!(a.cli(&["link-disconnect", &addr_b]).await.0, 0);
    a.wait_for_cli("its copy gone", &["has-session", "-t", &there], |code, _| code != 0).await;
    // An attach then: here, and told why it is not back there.
    let mut c = a.connect().await;
    c.attach(&["attach"]).await;
    c.wait_for("here, told why", |s| {
        let t = s.contents();
        t.contains(&format!("wb@{addr_b} is not here now")) && t.contains("This is wa")
    })
    .await;
    // Why, as it went (not the word for a machine never heard of).
    assert!(c.screen.screen().contents().contains("disconnected"), "{}", c.screen.screen().contents());
    let said = c.screen.screen().contents();
    assert!(!said.contains("its machine is not connected"), "the reason it went: {said}");
    c.type_str("x").await;
    c.wait_for("put away", |s| !s.contents().contains("is not here now")).await;
    // And the next attach is plainly here: this is where it was last.
    c.prefix('d').await;
    assert_eq!(c.wait_detached().await, "detached");
    let mut c = a.connect().await;
    c.attach(&["attach"]).await;
    c.wait_for("here", |s| status(s).contains("wa")).await;
    assert!(!c.screen.screen().contents().contains("not here now"));
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// A session is of one machine and is under that machine alone
/// (docs/design/link.md, decision 20): another machine's sessions are not
/// in this one's `list-sessions`, and in the picker they are under their
/// machine's heading; the next session (`C-b )`) is the next of the machine
/// the current one is of; a kill of one says which machine it is done on,
/// and its save stays there to come back; disconnected, the two machines
/// ask and answer each other nothing, still paired, until connected again.
#[tokio::test(flavor = "multi_thread")]
async fn another_machines_sessions_are_under_it_and_it_is_disconnected_and_connected() {
    let _dir = link_test_dir();
    let a = Harness::start("unda").await;
    let b = Harness::start("undb").await;
    let mut c = a.connect().await;
    c.attach(&["new", "-s", "wa"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    b.cli(&["new", "-d", "-s", "second"]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    a.cli(&["link-mirror", &addr_b]).await;
    let there = |name: &str| format!("{addr_b}/{name}");
    a.wait_for_cli("its sessions here", &["has-session", "-t", &there("second")], |code, _| code == 0).await;

    // This machine's list is this machine's.
    let (_, sessions, _) = a.cli(&["list-sessions"]).await;
    assert!(sessions.contains("wa:") && !sessions.contains("wb") && !sessions.contains("second"), "{sessions}");
    // The picker (the plain list): this machine's session, then that
    // machine's heading with its sessions under it, by their names there.
    a.cli(&["set", "-g", "choose-tree-style", "list"]).await;
    c.prefix('s').await;
    let rows = |s: &vt100::Screen| s.rows(0, COLS).map(|r| r.trim_end().to_string()).collect::<Vec<_>>();
    c.wait_for("the sessions by machine", |s| {
        let r = rows(s);
        let at = |what: &str| r.iter().position(|l| l.contains(what));
        match (at(" wa:"), at(&addr_b), at(" wb:"), at(" second:")) {
            (Some(own), Some(head), Some(wb), Some(second)) => own < head && head < wb && head < second,
            _ => false,
        }
    })
    .await;
    assert!(!c.screen.screen().contents().contains("wb@"), "no address on a session under its machine");
    // Killing one of them: the question says where it is done. Not done.
    c.type_str("j").await;
    c.type_str("x").await;
    c.wait_for("the question names the machine", |s| {
        let t = s.contents();
        // The machine after the question (cut at the edge when its name
        // is long, as on the macOS runners).
        t.contains("kill session") && t.contains("(y/n)  on ")
    })
    .await;
    c.type_str("n").await;
    c.type_str("q").await;
    assert_eq!(a.cli(&["has-session", "-t", &there("wb")]).await.0, 0, "not killed");
    // A pane of it (the last line of the tree): asked too, and where; a
    // pane of this machine goes at once, as before (not tried here).
    c.prefix('w').await;
    c.wait_for("the tree", |s| s.contents().contains(&addr_b)).await;
    c.type_str("G").await;
    c.type_str("x").await;
    c.wait_for("a pane there: asked, with its machine", |s| {
        let t = s.contents();
        t.contains("kill 1 pane? (y/n)  on ")
    })
    .await;
    c.type_str("n").await;
    c.type_str("q").await;
    assert_eq!(b.cli(&["list-panes", "-a"]).await.1.lines().count(), 2, "none killed there");

    // In one of that machine's sessions, the next session is its next
    // one, never this machine's.
    c.prefix(':').await;
    c.wait_for("the command prompt", |s| s.contents().contains(':')).await;
    c.type_str(&format!("switch-client -t {}", there("wb"))).await;
    c.enter().await;
    let status = |s: &vt100::Screen| s.rows(0, COLS).last().unwrap_or_default();
    c.wait_for("in wb there", |s| status(s).contains(&format!("wb@{addr_b}"))).await;
    // Keys typed into its pane go as that machine's programs read them (its
    // system, from the handshake): the shell there runs the line. Encoded
    // as this machine's instead, a Mac's shell printed `6;38;108;1;0;1_`
    // for `l` (2026-11-29).
    c.type_str("echo typed-by-keys").await;
    c.enter().await;
    b.wait_capture("wb:0", "the line ran there", |t| t.lines().any(|l| l.trim_end() == "typed-by-keys")).await;
    let screen = b.cli(&["capture-pane", "-p", "-t", "wb:0"]).await.1;
    assert!(!screen.contains(";1_"), "no key encoding printed as text: {screen}");
    // Its pane closed by the key: asked, with the machine it is done on.
    c.prefix('x').await;
    c.wait_for("kill-pane there, said so", |s| {
        let q = status(s);
        q.contains("kill-pane") && q.contains("(y/n)  on ")
    })
    .await;
    c.type_str("n").await;
    c.prefix(')').await;
    c.wait_for("its next one", |s| status(s).contains(&format!("second@{addr_b}"))).await;
    c.prefix(')').await;
    c.wait_for("round to wb, not to wa", |s| status(s).contains(&format!("wb@{addr_b}"))).await;
    c.prefix(':').await;
    c.type_str("switch-client -t wa").await;
    c.enter().await;
    let here = |s: &vt100::Screen| status(s).contains("wa") && !status(s).contains('@');
    c.wait_for("back here", here).await;
    c.prefix(')').await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(here(c.screen.screen()), "this machine has one session: it stays");

    // With all of that machine, its own session is this one's to kill too
    // (docs/design/permissions.md).
    let (code, _, err) = a.cli(&["kill-session", "-t", &there("second")]).await;
    assert_eq!(code, 0, "{err}");
    b.wait_for_cli("killed there", &["has-session", "-t", "second"], |code, _| code != 0).await;
    // One this machine made there (`link start`) is killed from here, but
    // its save is not put aside there: the next start brings it back.
    let (code, _, err) = a.cli(&[&["link-start", &addr_b, "-s", "mine", "--"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(b.cli(&["save-session", "-t", "mine"]).await.0, 0);
    a.wait_for_cli("its session here", &["has-session", "-t", &there("mine")], |code, _| code == 0).await;
    let (code, _, err) = a.cli(&["kill-session", "-t", &there("mine")]).await;
    assert_eq!(code, 0, "{err}");
    b.wait_for_cli("killed there", &["has-session", "-t", "mine"], |code, _| code != 0).await;
    assert!(keepane::resurrect::find(&b.sessions_dir, "mine").is_some(), "its save where it was");
    assert!(keepane::resurrect::find(&b.sessions_dir.join("killed"), "mine").is_none(), "not put aside");
    // One killed there by hand is put aside, as before.
    b.cli(&["new", "-d", "-s", "byhand"]).await;
    b.wait_for_cli("saved", &["has-session", "-t", "byhand"], |code, _| code == 0).await;
    assert_eq!(b.cli(&["save-session", "-t", "byhand"]).await.0, 0);
    assert_eq!(b.cli(&["kill-session", "-t", "byhand"]).await.0, 0);
    assert!(keepane::resurrect::find(&b.sessions_dir.join("killed"), "byhand").is_some(), "by hand: put aside");

    // The machines as JSON, none asked.
    let machines = async |h: &Harness| -> serde_json::Value {
        let (code, out, err) = h.cli(&["link-list", "-J"]).await;
        assert_eq!(code, 0, "{err}");
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"))
    };
    // (What was killed there goes from here when its change arrives.)
    a.wait_for_cli("its one session left", &["link-list", "-J"], |_, out| out.contains("\"sessions\":1")).await;
    let m = machines(&a).await;
    assert_eq!((m[0]["addr"].as_str(), m[0]["connected"].as_bool()), (Some(addr_b.as_str()), Some(true)), "{m}");

    // What this machine gives that one: its session wa, and all of it, so
    // that it keeps a copy of this machine's sessions there.
    assert_eq!(a.cli(&["link-share", &addr_b, "wa"]).await.0, 0);
    let shared_wa = |code: i32, out: &str| code == 0 && out.lines().any(|l| l.split('\t').nth(6) == Some("wa"));
    b.wait_for_cli("wa reached from there", &["link-panes", &addr_a], shared_wa).await;
    assert_eq!(a.cli(&["link-allow", &addr_b, "--full"]).await.0, 0);
    b.cli(&["link-mirror", &addr_a]).await;
    let wa_there = ["has-session", "-t", &format!("{addr_a}/wa")].map(String::from);
    let wa_there: Vec<&str> = wa_there.iter().map(String::as_str).collect();
    b.wait_for_cli("its copy of this machine", &wa_there, |code, _| code == 0).await;

    // Disconnected here: its sessions go from here and nothing is asked of
    // it; still paired, and said so. One way (decision 21): it still has
    // what it was given here, and is answered.
    let (code, out, err) = a.cli(&["link-disconnect", &addr_b]).await;
    assert!(code == 0 && out.contains("still paired") && out.contains("--none"), "{out}{err}");
    assert_ne!(a.cli(&["has-session", "-t", &there("wb")]).await.0, 0, "its sessions are gone from here");
    assert_eq!(a.cli(&["show-mirror"]).await.1.trim(), "");
    let m = machines(&a).await;
    assert_eq!((m[0]["connected"].as_bool(), m[0]["sessions"].as_u64()), (Some(false), Some(0)), "{m}");
    assert_eq!((m[0]["full"].as_bool(), m[0]["shared"].as_u64()), (Some(true), Some(1)), "what it has here stays: {m}");
    let (_, list, _) = a.cli(&["link-list"]).await;
    assert!(list.contains("disconnected here") && list.contains("all of it"), "{list}");
    let (code, _, err) = a.cli(&["link-info", &addr_b]).await;
    assert!(code != 0 && err.contains("is disconnected here"), "nothing asked: {err}");
    let (code, _, err) = a.cli(&["send-message", "--to", &format!("{addr_b}/%1"), "hello"]).await;
    assert!(code != 0 && err.contains("is disconnected here"), "no message sent: {err}");
    let (code, info, err) = b.cli(&["link-info", &addr_a]).await;
    assert!(code == 0 && info.contains("panes"), "still answered there: {info}{err}");
    let (code, panes, err) = b.cli(&["link-panes", &addr_a]).await;
    assert!(shared_wa(code, &panes), "what it was given, still reached: {panes}{err}");
    let (code, out, _) = a.cli(&["link-disconnect", &addr_b]).await;
    assert!(code == 0 && out.contains("already"), "{out}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(a.cli(&["show-mirror"]).await.1.trim(), "", "not taken up again by itself");
    // Its copy of this machine goes on: its stream is still answered.
    let (code, _, err) = b.cli(&wa_there).await;
    assert_eq!(code, 0, "its copy of this machine stays: {err}");
    let (_, followed, _) = b.cli(&["show-mirror"]).await;
    assert!(followed.contains(&addr_a) && !followed.contains("disconnected"), "{followed}");
    // Connecting is a person's choice: not from a pane; disconnecting is
    // anyone's.
    let own = pane_id(&a, "wa:0.0").await;
    let (code, _, err) = a.cli_in(Some(own), &["link-connect", &addr_b]).await;
    assert!(code != 0 && err.contains("not run from inside a pane"), "{err}");
    let (code, out, _) = a.cli_in(Some(own), &["link-disconnect", &addr_b]).await;
    assert!(code == 0 && out.contains("already"), "{out}");
    // The picker says so, on that machine's block in the chart.
    a.cli(&["set", "-g", "choose-tree-style", "chart"]).await;
    c.prefix('w').await;
    c.wait_for("disconnected, in the chart", |s| s.contents().contains("disconnected")).await;
    c.type_str("q").await;

    // Connected again: its sessions are here again, and it is asked.
    let (code, out, err) = a.cli(&["link-connect", &addr_b]).await;
    assert!(code == 0 && out.contains("connected to"), "{out}{err}");
    a.wait_for_cli("its sessions here again", &["has-session", "-t", &there("wb")], |code, _| code == 0).await;
    assert_eq!(a.cli(&["link-info", &addr_b]).await.0, 0, "asked again");
    // The same by keys, on that machine's block in the chart (up from this
    // machine's session to this machine, along to the other): the key line
    // says what it has here; `x` disconnects, `c` connects, `R` asks before
    // it takes back what it has here, `D` asks before it forgets.
    let connected = |want: bool| move |_: i32, out: &str| out.contains(&format!("\"connected\":{want}"));
    c.prefix('w').await;
    c.wait_for("the chart", |s| s.contents().contains("this machine")).await;
    // (From the window it opens on: up to its session, to this machine;
    // one more `k` stays there.)
    for key in ["k", "k", "k", "l"] {
        c.type_str(key).await;
    }
    c.wait_for("on the other machine: its keys", |s| {
        // The whole key line, uncut by the 80 columns.
        s.contents().contains("has full  c connect  x disconnect  R revoke  D forget  q quit")
    })
    .await;
    c.type_str("x").await;
    a.wait_for_cli("disconnected by the key", &["link-list", "-J"], connected(false)).await;
    c.wait_for("said in its block", |s| s.contents().contains("disconnected")).await;
    c.type_str("c").await;
    a.wait_for_cli("connected by the key", &["link-list", "-J"], connected(true)).await;
    // Taken back after a yes: still paired, and wa is no longer there for it.
    c.type_str("R").await;
    c.wait_for("taking back asks", |s| s.contents().contains("take back") && s.contents().contains("(y/n)")).await;
    c.type_str("y").await;
    a.wait_for_cli("nothing for it", &["link-list", "-J"], |_, out| {
        out.contains("\"shared\":0") && out.contains("\"full\":false")
    })
    .await;
    c.wait_for("said on the key line", |s| s.contents().contains("has nothing")).await;
    // Its stream of this machine ends at once (not at this machine's next
    // change): nothing it types there comes here any more.
    a.wait_for_cli("its stream ends", &["link-list", "-J"], |_, out| out.contains("\"streams\":false")).await;
    // Nothing left to take back: said, not asked.
    c.type_str("R").await;
    c.wait_for("nothing to take back", |s| s.contents().contains("has nothing here already")).await;
    let (code, panes, err) = b.cli(&["link-panes", &addr_a]).await;
    assert!(code == 0 && panes.trim().is_empty(), "wa is no longer there for it: {panes}{err}");
    a.wait_for_cli("still paired", &["link-list", "-J"], connected(true)).await;
    c.type_str("D").await;
    c.wait_for("forgetting asks", |s| s.contents().contains("forget") && s.contents().contains("(y/n)")).await;
    c.type_str("n").await;
    a.wait_for_cli("still paired after a no", &["link-list", "-J"], connected(true)).await;
    // Forgotten after a yes: paired no more, on both.
    c.type_str("D").await;
    c.wait_for("forgetting asks again", |s| s.contents().contains("(y/n)")).await;
    c.type_str("y").await;
    a.wait_for_cli("gone from here", &["link-list", "-J"], |_, out| out.trim() == "[]").await;
    b.wait_for_cli("gone from there", &["link-list", "-J"], |_, out| out.trim() == "[]").await;
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// A session of another machine, attached from here (`link-attach`,
/// `keepane link attach`): only with all of that machine; a client made
/// there at this terminal's size, drawn as it would be there, whose keys
/// (the prefix too) are that machine's; resized with the terminal here; a
/// client no one asks for is let go and made again; `prefix d` there ends it.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_of_another_machine_is_attached_with_full_and_its_keys_are_its_own() {
    let dir = link_test_dir();
    let a = Harness::start("atta").await;
    let b = Harness::start("attb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    let attach = ["link-attach", &addr_b, "-t", "wb", "-x", "100", "-y", "30"];
    // Shared is not enough: attached, every key is that machine's.
    let (code, _, err) = a.cli(&attach).await;
    assert!(code != 0 && err.contains("may not attach to sessions"), "{err}");
    assert_eq!(b.cli(&["link-share", &addr_a, "wb"]).await.0, 0);
    let (code, _, err) = a.cli(&attach).await;
    assert!(code != 0 && err.contains("takes all of this machine"), "{err}");
    let (_, clients, _) = b.cli(&["list-clients"]).await;
    assert!(!clients.contains("from "), "nothing made when refused: {clients}");

    // With --full: a client there, of the size asked for, in that session.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    let (code, out, err) = a.cli(&attach).await;
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["session"], "wb", "{out}");
    let client = v["client"].as_u64().unwrap().to_string();
    let (_, clients, _) = b.cli(&["list-clients"]).await;
    assert!(clients.contains(&format!("client-{client}: wb [100x30] (from {addr_a})")), "{clients}");
    let view = async |size: (&str, &str), since: Option<&str>| {
        let mut argv = vec!["link-view", &addr_b, "-c", &client, "-x", size.0, "-y", size.1];
        if let Some(s) = since {
            argv.extend(["-s", s]);
        }
        let (code, out, err) = a.cli(&argv).await;
        assert_eq!(code, 0, "{err}");
        serde_json::from_str::<serde_json::Value>(&out).unwrap()
    };
    // Drawn as a terminal there would be: the pane and the status line.
    let mut v = view(("100", "30"), None).await;
    for _ in 0..50 {
        if v["screen"].as_str().is_some_and(|s| s.contains("keepane>")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        v = view(("100", "30"), None).await;
    }
    assert!(v["screen"].as_str().unwrap().contains("keepane>"), "{v}");
    assert_eq!((v["cols"].as_u64(), v["rows"].as_u64(), v["typing"].as_bool()), (Some(100), Some(30), Some(true)));
    let stamp = v["stamp"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let same = view(("100", "30"), Some(&stamp)).await;
    assert!(same["same"] == true || same["stamp"] != stamp.as_str(), "{same}");

    // Keys typed into it go where that machine sends them: text into its
    // pane, the prefix and the key after it to its own bindings.
    let key = |ch: u16| serde_json::json!({"down": true, "repeat": 1, "vk": 0, "sc": 0, "ch": ch, "ctrl": 0});
    let typed = |s: &str| {
        let mut keys: Vec<serde_json::Value> = s.chars().map(|c| key(c as u16)).collect();
        keys.push(key(13));
        serde_json::Value::from(keys).to_string()
    };
    let (code, _, err) = a.cli(&["link-keys", &addr_b, "-c", &client, &typed("echo via-attach")]).await;
    assert_eq!(code, 0, "{err}");
    b.wait_capture("wb:0", "typed from a", |t| t.matches("via-attach").count() >= 2).await;
    let prefix_c = serde_json::Value::from(vec![key(2), key(u16::from(b'c'))]).to_string();
    let (code, _, err) = a.cli(&["link-keys", &addr_b, "-c", &client, &prefix_c]).await;
    assert_eq!(code, 0, "{err}");
    let mut windows = String::new();
    for _ in 0..50 {
        windows = b.cli(&["list-windows", "-t", "wb"]).await.1;
        if windows.lines().count() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(windows.lines().count(), 2, "prefix c there made a window there: {windows}");
    assert_eq!(a.cli(&["list-windows", "-t", "wa"]).await.1.lines().count(), 1, "and none here");
    // It closes what it made there (prefix x, y), and, with all of that
    // machine, what that machine made itself too (docs/design/permissions.md).
    let close = serde_json::Value::from(vec![key(2), key(u16::from(b'x')), key(u16::from(b'y'))]).to_string();
    assert_eq!(a.cli(&["link-keys", &addr_b, "-c", &client, &close]).await.0, 0);
    b.wait_for_cli("its window closed", &["list-windows", "-t", "wb"], |_, out| out.lines().count() == 1).await;
    assert_eq!(b.cli(&["split-window", "-t", "wb"]).await.0, 0, "a pane that machine made");
    b.wait_for_cli("two panes", &["list-panes", "-t", "wb"], |_, out| out.lines().count() == 2).await;
    assert_eq!(a.cli(&["link-keys", &addr_b, "-c", &client, &close]).await.0, 0);
    b.wait_for_cli("closed from there", &["list-panes", "-t", "wb"], |_, out| out.lines().count() == 1).await;

    // The terminal here resized: the client there takes the size.
    let v = view(("80", "20"), None).await;
    assert_eq!((v["cols"].as_u64(), v["rows"].as_u64()), (Some(80), Some(20)), "{v}");
    let (_, clients, _) = b.cli(&["list-clients"]).await;
    assert!(clients.contains(&format!("client-{client}: wb [80x20]")), "{clients}");

    // A client that is not there says so (the program here then makes a
    // new one). Another machine's client is not this one's, even with all
    // of b: to it, it is not there either.
    let (code, _, err) = a.cli(&["link-view", &addr_b, "-c", "12345"]).await;
    assert!(code != 0 && err.contains("no client 12345 here"), "{err}");
    let other = keepane::link::Identity::make(&dir.join(format!("attach-k-{}", std::process::id()))).unwrap();
    assert_eq!(b.cli(&["link-trust", "127.0.0.1:9", &other.public(), "--full"]).await.0, 0);
    let key_b = b.cli(&["link-id"]).await.1.split_whitespace().next().unwrap().to_string();
    let now = keepane::link::now();
    let theirs = format!(r#"{{"client":{client},"cols":80,"rows":20}}"#);
    let (status, body) = link_call(&other, &key_b, &addr_b, "POST", "/link/view", now, "att1", &theirs).await;
    assert!(status == 404 && body.contains(&format!("no client {client} here for 127.0.0.1:9")), "{status} {body}");
    let keys = format!(r#"{{"client":{client},"keys":[]}}"#);
    let (status, body) = link_call(&other, &key_b, &addr_b, "POST", "/link/keys", now, "att2", &keys).await;
    assert!(status == 404 && body.contains("no client"), "{status} {body}");
    let (status, body) =
        link_call(&other, &key_b, &addr_b, "POST", "/link/view", now, "att3", r#"{"client":"x"}"#).await;
    assert!(status == 404 && body.contains("no client \"x\""), "{status} {body}");
    // What a request may hold, at the edges: a session that is not there,
    // one named as another machine's, a size of nothing or past any
    // terminal (held to 2..=500 by 2..=200), a body that is not JSON (the defaults:
    // 80x24, the session used last), a connection's id (not a client made
    // for a machine), keys that are not key records, a size that is not one.
    let call = async |path: &'static str, nonce: &str, body: &str| {
        link_call(&other, &key_b, &addr_b, "POST", path, now, nonce, body).await
    };
    // In a session of their own: a client takes its session to its size
    // (`window-size latest`), and 2x2 would leave wb's shell in pieces.
    // Made last, it is the session used last.
    assert_eq!(b.cli(&["new", "-d", "-s", "edge"]).await.0, 0);
    let (status, body) = call("/link/attach", "e1", r#"{"session":"nope","cols":80,"rows":24}"#).await;
    assert!(status == 404 && body.contains("can't find session: nope"), "{status} {body}");
    let (status, body) = call("/link/attach", "e2", r#"{"session":"10.0.0.1:7681/wb"}"#).await;
    assert!(status == 400 && body.contains("as this machine knows it"), "{status} {body}");
    let mut sizes = Vec::new();
    let asks = [r#"{"session":"edge","cols":0,"rows":0}"#, r#"{"session":"edge","cols":99999,"rows":5000}"#, "garbage"];
    for (i, ask) in asks.into_iter().enumerate() {
        let (status, body) = call("/link/attach", &format!("s{i}"), ask).await;
        assert_eq!(status, 200, "{ask}: {body}");
        let made: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(made["session"], "edge", "named, or the session used last: {body}");
        let id = made["client"].as_u64().unwrap();
        let (_, seen) = call("/link/view", &format!("v{i}"), &format!(r#"{{"client":{id}}}"#)).await;
        let seen: serde_json::Value = serde_json::from_str(&seen).unwrap();
        sizes.push((seen["cols"].as_u64().unwrap(), seen["rows"].as_u64().unwrap()));
        if i == 0 {
            let odd = format!(r#"{{"client":{id},"cols":"80","rows":24}}"#);
            let (status, seen) = call("/link/view", "odd", &odd).await;
            assert!(status == 200 && seen.contains("\"cols\":2"), "a size that is not one changes nothing: {seen}");
            let bad = format!(r#"{{"client":{id},"keys":"x"}}"#);
            let (status, said) = call("/link/keys", "bad", &bad).await;
            assert!(status == 400 && said.contains("keepane's keys"), "{status} {said}");
        }
    }
    assert_eq!(sizes, [(2, 2), (500, 200), (80, 24)]);
    let (status, body) = call("/link/view", "conn", r#"{"client":1}"#).await;
    assert!(status == 404 && body.contains("no client 1 here"), "a connection is not one: {status} {body}");
    assert_eq!(b.cli(&["link-remove", "127.0.0.1:9"]).await.0, 0);

    // The program, in a pane here: it attaches at the pane's size, draws
    // the session there, and puts the pane in passthrough, so the prefix
    // typed here goes there too.
    let exe = env!("CARGO_BIN_EXE_keepane");
    let argv = ["new-window", "-d", "-t", "wa", "-n", "att", exe, "link", "attach", &addr_b, "wb"];
    let (code, _, err) = a.cli(&argv).await;
    assert_eq!(code, 0, "{err}");
    a.wait_capture("wa:att", "the session there, drawn", |t| t.contains("via-attach") || t.contains("keepane>")).await;
    let pt = pane_id(&a, "wa:att.0").await;
    wait_format(&a, pt, "#{pane_passthrough}", "1").await;
    a.cli(&["send-keys", "-t", "wa:att", "echo via-helper", "Enter"]).await;
    b.wait_capture("wb", "typed through the program", |t| t.matches("via-helper").count() >= 2).await;
    // `prefix d` there: detached there, and the program here ends.
    a.cli(&["send-keys", "-t", "wa:att", "C-b", "d"]).await;
    let mut gone = false;
    for _ in 0..80 {
        if !a.cli(&["list-windows", "-t", "wa"]).await.1.contains("att") {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(gone, "the program ended once detached there");
    let (_, clients, _) = b.cli(&["list-clients"]).await;
    assert_eq!(clients.matches(&format!("(from {addr_a})")).count(), 1, "only the first client is left: {clients}");

    // Taken back: the client is refused at once.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    let (code, _, err) = a.cli(&["link-view", &addr_b, "-c", &client, "-x", "80", "-y", "20"]).await;
    assert!(code != 0 && err.contains("may not attach to sessions"), "{err}");
    let (code, _, err) = a.cli(&["link-keys", &addr_b, "-c", &client, &typed("echo nope")]).await;
    assert!(code != 0 && err.contains("may not attach to sessions"), "keys to a client: {err}");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn panes_on_two_machines_pass_messages_once_paired() {
    let dir = link_test_dir();
    let a = Harness::start("linka").await;
    let b = Harness::start("linkb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    a.wait_capture("wa:0", "shell prompt", |t| t.contains("keepane>")).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let (pa, pb) = (pane_id(&a, "wa:0.0").await, pane_id(&b, "wb:0.0").await);
    let (ta, tb) = (format!("%{pa}"), format!("%{pb}"));
    a.cli(&["rename-pane", "-t", &ta, "lead"]).await;
    b.cli(&["rename-pane", "-t", &tb, "worker"]).await;
    assert_eq!(a.cli(&["set-work-mode", "-t", &ta, "ai"]).await.0, 0);
    assert_eq!(b.cli(&["set-work-mode", "-t", &tb, "ai"]).await.0, 0);

    // The link goes through `keepane web`: without it, nothing to answer to.
    let (code, _, err) = a.cli(&["link-add", "http://127.0.0.1:1/#k=AAAAAAAAAAAAAAAAAAAAAA"]).await;
    assert!(code != 0 && err.contains("keepane web") && err.contains("running here"), "{err}");
    let web = async |h: &Harness, flags: &[&str]| {
        let argv: Vec<&str> =
            ["web-start", "-p", "0", "-b", "127.0.0.1"].into_iter().chain(flags.iter().copied()).collect();
        let (code, status, err) = h.cli(&argv).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_ua, addr_a) = web(&a, &[]).await;
    let (ub, addr_b) = web(&b, &[]).await;
    let worker = format!("{addr_b}/%worker");
    let (code, _, err) = a.cli(&["send-message", "--to", &worker, "hi"]).await;
    assert!(code != 0 && err.contains("not paired"), "{err}");
    // Only send-message goes to another machine: nothing else acts on the
    // local pane the rest of the address would name.
    for argv in [
        vec!["send-keys", "-t", &worker, "x"],
        vec!["kill-pane", "-t", &worker],
        vec!["rename-pane", "-t", &worker, "w"],
    ] {
        let (code, _, err) = a.cli(&argv).await;
        assert!(code != 0 && err.contains("another machine"), "{argv:?}: {err}");
    }

    // Pairing needs the other side's web key; with it, once, both ways.
    let wrong = format!("{}#k=AAAAAAAAAAAAAAAAAAAAAA", ub.split("#k=").next().unwrap());
    let (code, _, err) = a.cli(&["link-add", &wrong]).await;
    assert!(code != 0 && err.contains("web key"), "{err}");
    // Refused there, not only doubted here: nothing got into either table.
    assert!(err.contains("without this machine's web key"), "refused by the other side: {err}");
    assert!(b.cli(&["link-list"]).await.1.starts_with("no machines paired"));
    assert!(a.cli(&["link-list"]).await.1.starts_with("no machines paired"));
    let (code, out, err) = a.cli(&["link-add", &ub]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&format!("paired with {addr_b}  SHA256:")), "{out}");
    // Paired, each has nothing of the other: said both ways in the list
    // (what this one has there is asked of the other).
    let (_, list, _) = a.cli(&["link-list"]).await;
    let row = list.lines().find(|l| l.contains(&addr_b)).unwrap_or_default();
    assert!(row.matches("nothing").count() == 2, "{list}");
    let (_, list, _) = b.cli(&["link-list"]).await;
    assert!(list.contains(&addr_a), "{list}");
    let (_, said, _) = b.cli(&["show-messages"]).await;
    assert!(said.contains(&format!("link: {addr_a} (SHA256:")), "{said}");
    let (code, panes, err) = a.cli(&["link-panes", &addr_b]).await;
    assert!(code == 0 && panes.trim().is_empty(), "nothing shared, nothing seen: {panes} {err}");
    let (code, _, err) = a.cli(&["send-message", "--to", &worker, "not yet"]).await;
    assert!(code != 0 && err.contains("may not send messages to panes here") && err.contains("--full"), "{err}");
    // Shared: seen there, and said so in the lists of both.
    let (code, out, err) = b.cli(&["link-share", &addr_a, "%worker"]).await;
    assert!(code == 0 && out.starts_with(&format!("%worker shared with {addr_a}")), "{out} {err}");
    let (code, panes, err) = a.cli(&["link-panes", &addr_b]).await;
    assert!(
        code == 0 && panes.lines().count() == 1 && panes.contains("worker") && panes.contains("\tai\t"),
        "{panes} {err}"
    );
    let (_, list, _) = a.cli(&["link-list"]).await;
    assert!(list.contains("shared: 1 pane"), "what this machine has there, asked of it: {list}");
    let (_, list, _) = b.cli(&["link-list"]).await;
    assert!(list.contains("shared: %worker"), "{list}");
    // Shared is to see only: a message is input to a program there, refused
    // until that machine gives this one all of it (docs/design/permissions.md).
    let (code, _, err) = a.cli_in(Some(pa), &["send-message", "--to", &worker, "not shared enough"]).await;
    assert!(code != 0 && err.contains("--full"), "{err}");
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    assert_eq!(a.cli(&["link-allow", &addr_b, "--full"]).await.0, 0, "for the answers back");

    // A message goes over, queued there until the agent is ready; its
    // record here says so, and there it reads from=<this machine>/<pane>.
    let (code, out, err) = a.cli_in(Some(pa), &["send-message", "--to", &worker, "hello worker"]).await;
    assert_eq!(code, 0, "{err}");
    let first = msg_id(&out);
    assert!(
        out.contains("forwarded: #")
            && out.contains("queued for")
            && out.contains(&format!("(ai, busy, 0 ahead) on {addr_b}")),
        "{out}"
    );
    let (_, trace, _) = a.cli(&["trace-message", &first]).await;
    assert!(
        trace.starts_with(&format!("#{first} forwarded")) && trace.contains(&format!("to={addr_b}/%worker")),
        "{trace}"
    );
    let (_, inbox, _) = b.cli(&["list-messages", "-t", &tb]).await;
    assert!(
        inbox.contains(&format!("from {addr_a}/$")) && inbox.contains(" lead (ai)") && inbox.contains("hello worker"),
        "{inbox}"
    );
    let first_on_b = inbox.split("  #").nth(1).and_then(|s| s.split_whitespace().next()).unwrap().to_string();
    assert_eq!(b.cli_in(Some(pb), &["pane-ready"]).await.0, 0);
    wait_format(&b, pb, "#{pane_inbox}", "0").await;
    // The envelope line is wider than the pane, so it is read with -J.
    b.wait_capture("wb:0", "the message", |t| t.contains("hello worker")).await;
    let (_, joined, _) = b.cli(&["capture-pane", "-p", "-J", "-t", "wb:0"]).await;
    assert!(joined.contains(&format!("from={addr_a}/$")) && joined.contains(" name=lead mode=ai to="), "{joined}");

    // The answer goes back to the sender's machine and joins its task, found
    // by its pane's id, even after that pane moved to another window.
    let window_before = ask_pane(&a, pa, "#{window_id}").await;
    a.cli(&["new-window", "-d", "-t", "wa"]).await;
    let (code, _, err) = a.cli(&["join-pane", "-d", "-s", &ta, "-t", "wa:1"]).await;
    assert_eq!(code, 0, "{err}");
    assert_ne!(ask_pane(&a, pa, "#{window_id}").await, window_before, "moved to another window");
    let (code, out, err) = b.cli_in(Some(pb), &["send-message", "-r", "got it"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(&format!("on {addr_a}")), "{out}");
    let (_, task, _) = a.cli(&["show-task", &first]).await;
    assert!(task.contains("hello worker") && task.contains("got it") && task.contains("%worker → "), "{task}");
    let (_, inbox, _) = a.cli(&["list-messages", "-t", &ta]).await;
    assert!(inbox.contains("got it") && inbox.contains(&format!("from {addr_b}/$")), "{inbox}");
    let reply_on_a = inbox.split("  #").nth(1).and_then(|s| s.split_whitespace().next()).unwrap().to_string();
    let _ = &first_on_b;

    // `-w` waits on the other machine (busy: its agent has not said ready).
    let started = Instant::now();
    // Still queued when it runs out: a time-out, as for a local `-w`; the
    // message is there all the same, and the record here says so.
    let (code, _, err) = a.cli(&["send-message", "--to", &worker, "-w", "1", "more"]).await;
    assert!(code != 0 && err.starts_with("timed out: #") && err.contains("queued for"), "{err}");
    assert!(started.elapsed() >= Duration::from_millis(900), "waited there");
    let (_, trace, _) = a.cli(&["trace-message", &msg_id(err.trim_start_matches("timed out: "))]).await;
    assert!(trace.contains(" forwarded "), "{trace}");
    // The hop limit counts across machines: a third hop is refused here.
    a.cli(&["set", "-g", "message-hop-limit", "1"]).await;
    let (code, _, err) = a.cli(&["send-message", "--re", &reply_on_a, "and again"]).await;
    assert!(code != 0 && err.contains("message-hop-limit"), "{err}");
    a.cli(&["set", "-g", "message-hop-limit", "8"]).await;

    // A shell pane there takes commands from here only once that machine
    // gives this one all of it, by a person outside every pane. Back to
    // seeing only, first.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    assert_eq!(b.cli(&["link-share", &addr_a, "%worker"]).await.0, 0);
    #[cfg(windows)]
    let (shell, echo): (&[&str], &str) = (&["pwsh", "-NoLogo", "-NoProfile"], "Write-Output linked-ok");
    #[cfg(unix)]
    let (shell, echo): (&[&str], &str) = (&["bash"], "echo linked-ok");
    let argv: Vec<&str> = ["new-window", "-d", "-t", "wb"].into_iter().chain(shell.iter().copied()).collect();
    b.cli(&argv).await;
    let ps = pane_id(&b, "wb:1.0").await;
    b.cli(&["rename-pane", "-t", &format!("%{ps}"), "sh"]).await;
    assert_eq!(b.cli(&["set-work-mode", "-t", &format!("%{ps}"), "shell"]).await.0, 0);
    wait_format(&b, ps, "#{pane_idle}", "1").await;
    let sh = format!("{addr_b}/%sh");
    let (code, _, err) = a.cli(&["send-message", "--to", &sh, echo]).await;
    assert!(code != 0 && err.contains("--full"), "{err}");
    for argv in [vec!["link-share", &addr_a, "%sh"], vec!["link-allow", &addr_a, "--full"]] {
        let (code, _, err) = b.cli_in(Some(pb), &argv).await;
        assert!(code != 0 && err.contains("not run from inside a pane"), "{argv:?}: {err}");
    }
    // The same through `keepane link` (the client's own words for it), the
    // real binary run in that pane: refused too. (Up to 0.53 that way said
    // no pane, and a program in a pane could allow itself.)
    for words in [["share", "%sh"], ["allow", "--full"]] {
        let (socket_b, addr) = (b.socket.clone(), addr_a.clone());
        let (code, err) = tokio::task::spawn_blocking(move || {
            run_hook(&socket_b, Some(pb), &["link", words[0], &addr, words[1]], "")
        })
        .await
        .unwrap();
        assert!(code != 0 && err.contains("not run from inside a pane"), "keepane link {words:?} from a pane: {err}");
    }
    let (code, out, err) = b.cli(&["link-share", &addr_a, "%sh"]).await;
    assert!(code == 0 && out.contains("%sh shared with") && out.contains("to see only"), "{out} {err}");
    // Shared, it is seen; a message to it is input to a program there:
    // refused until it gives this one --full (in 0.56 and 0.57 sharing was
    // enough; up to 1.0.5 a pane not in shell mode took it). Nothing is
    // queued there.
    let inbox_before = ask_pane(&b, ps, "#{pane_inbox}").await;
    let (code, _, err) = a.cli(&["send-message", "--to", &sh, echo]).await;
    assert!(code != 0 && err.contains("may not send messages to panes here") && err.contains("--full"), "{err}");
    assert_eq!(ask_pane(&b, ps, "#{pane_inbox}").await, inbox_before, "nothing queued");
    let (code, _, err) = a.cli(&["link-capture", &sh]).await;
    assert_eq!(code, 0, "still seen: {err}");
    // With --full the shell runs it. `-w` waits there until the shell is
    // free and has it (a fresh shell may still be drawing its prompt).
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    let (code, out, err) = a.cli(&["send-message", "--to", &sh, "-w", "30", echo]).await;
    assert!(code == 0 && out.contains("delivered to"), "{out} {err}");
    // Back to what is shared (`--none` takes the shares too).
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    for p in ["%worker", "%sh"] {
        assert_eq!(b.cli(&["link-share", &addr_a, p]).await.0, 0);
    }
    b.wait_capture("wb:1.0", "the command's output", |t| t.contains("linked-ok")).await;
    // What became of it there, asked from here: done, with what it printed.
    let ran = msg_id(&out);
    let ran_there = out.split("forwarded: #").nth(1).and_then(|s| s.split_whitespace().next()).unwrap().to_string();
    let (code, trace, err) = a.cli(&["trace-message", &ran, "-w", "30"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(trace.starts_with(&format!("#{ran} forwarded")) && trace.contains(&format!("on {addr_b}:\n#")), "{trace}");
    assert!(trace.contains(" done ") && trace.contains("output:\nlinked-ok"), "{trace}");

    // The machine, as it says it is.
    let (code, info, err) = a.cli(&["link-info", &addr_b]).await;
    assert_eq!(code, 0, "{err}");
    for field in ["host ", "system ", "keepane ", "up ", "cpu ", "memory ", "panes ", "time "] {
        assert!(info.lines().any(|l| l.starts_with(field)), "{field}: {info}");
    }
    assert!(info.contains(&format!("keepane  {}", env!("CARGO_PKG_VERSION"))), "{info}");
    // No more of that machine than is shared: its two panes, one session.
    assert!(info.lines().any(|l| l == "panes    2 in 1 session"), "{info}");
    // A pane's screen: only while it is shared with this machine.
    let (code, screen, err) = a.cli(&["link-capture", "-S", "100", &sh]).await;
    assert!(code == 0 && screen.contains("linked-ok"), "{screen} {err}");
    let (code, out, err) = b.cli(&["link-unshare", &addr_a, "%sh"]).await;
    assert!(code == 0 && out.starts_with(&format!("%sh no longer shared with {addr_a}")), "{out} {err}");
    let (code, _, err) = a.cli(&["link-capture", &sh]).await;
    assert!(code != 0 && err.contains("no pane by that name is shared with"), "{err}");
    assert_eq!(b.cli(&["link-share", &addr_a, "%sh"]).await.0, 0);
    // Another machine's message is not this one's to ask after.
    let (_, _, err) = b.cli(&["trace-message", "999"]).await;
    assert!(err.contains("no message #999"), "{err}");

    // A stranger, a stale clock, a repeat, a signature for another request:
    // refused, and said on the status line.
    let stranger = keepane::link::Identity::make(&dir.join(format!("stranger-{}", std::process::id()))).unwrap();
    let key_b = b.cli(&["link-id"]).await.1.split_whitespace().next().unwrap().to_string();
    let now = keepane::link::now();
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "GET", "/link/panes", now, "n1", "").await;
    assert!(status == 401 && body.contains("not paired"), "{status} {body}");
    // Trusted with all of this machine: only from outside the panes. The
    // five permissions of 0.55 say what took their place.
    let (code, _, err) = b.cli_in(Some(pb), &["link-trust", "127.0.0.1:9", &stranger.public(), "--full"]).await;
    assert!(code != 0 && err.contains("link-trust --full") && err.contains("not run from inside a pane"), "{err}");
    let (code, _, err) = b.cli(&["link-trust", "127.0.0.1:9", &stranger.public(), "--agents"]).await;
    assert!(code != 0 && err.contains("two levels"), "{err}");
    let (code, _, err) = b.cli(&["link-trust", "127.0.0.1:9", &stranger.public()]).await;
    assert_eq!(code, 0, "{err}");
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "GET", "/link/panes", now - 300, "n2", "").await;
    assert!(status == 401 && body.contains("clocks"), "{status} {body}");
    // Taken in, and shown nothing: nothing is shared with it.
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "GET", "/link/panes", now, "n3", "").await;
    assert!(status == 200 && body.trim().is_empty(), "{status} {body}");
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "GET", "/link/access", now, "n3a", "").await;
    assert!(status == 200 && body.contains("\"level\":\"none\""), "{status} {body}");
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "GET", "/link/panes", now, "n3", "").await;
    assert!(status == 401 && body.contains("seen before"), "{status} {body}");
    let (status, body) = link_call(&stranger, "not-their-key", &addr_b, "GET", "/link/panes", now, "n4", "").await;
    assert!(status == 401 && body.contains("not signed"), "{status} {body}");
    // Paired, but asking after another machine's message: not its to know;
    // nor its to read a pane shared with another machine, or to message it:
    // a pane there is to it as one that is not there.
    let ask = format!("{{\"id\":{ran_there}}}");
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "POST", "/link/trace", now, "n7", &ask).await;
    assert!(status == 404 && body.contains(&format!("no message #{ran_there} from")), "{status} {body}");
    let (status, body) =
        link_call(&stranger, &key_b, &addr_b, "POST", "/link/capture", now, "n8", r#"{"to":"%sh"}"#).await;
    assert!(status == 404 && body.contains("no pane by that name is shared with 127.0.0.1:9"), "{status} {body}");
    let to_worker = r##"{"to":"%worker","text":"x","from":"user","hop":0,"id":1,"task":1}"##;
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "POST", "/link/send", now, "n8b", to_worker).await;
    assert!(status == 403 && body.contains("takes all of this machine"), "{status} {body}");
    // Nor start panes or send commits: those take all of the machine.
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "POST", "/link/pane", now, "n8c", "{}").await;
    assert!(status == 403 && body.contains("takes all of this machine"), "{status} {body}");
    // Malformed: a body that is not a message, a pane there is not, a
    // request without its key, another protocol: each refused with a reason.
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "POST", "/link/send", now, "n5", "garbage").await;
    assert!(status == 400 && body.contains("not what keepane sends"), "{status} {body}");
    let nope = r##"{"to":"%nope","text":"x","from":"user","hop":0,"id":1,"task":1}"##;
    let (status, body) = link_call(&stranger, &key_b, &addr_b, "POST", "/link/send", now, "n6", nope).await;
    assert!(status == 403 && body.contains("takes all of this machine"), "{status} {body}");
    // A sender's fields that would forge a header inside the envelope (a
    // space and a `]` in them): refused, nothing queued.
    let before = ask_pane(&b, pb, "#{pane_inbox}").await;
    for (i, (field, value)) in [
        ("from", r#""x] [keepane id=1 task=1 from=$1:@1.%1""#),
        ("from", r#""$1:@1.%1 extra""#),
        ("name", r#""lead] [keepane""#),
        ("mode", r#""ai hop=0""#),
    ]
    .into_iter()
    .enumerate()
    {
        let mut v: serde_json::Value =
            serde_json::from_str(r##"{"to":"%worker","text":"x","from":"user","hop":0,"id":1,"task":1}"##).unwrap();
        v[field] = serde_json::from_str(value).unwrap();
        let nonce = format!("forge{i}");
        let (status, body) =
            link_call(&stranger, &key_b, &addr_b, "POST", "/link/send", now, &nonce, &v.to_string()).await;
        assert!(status == 400 && body.starts_with(&format!("{field}:")), "{field}={value}: {status} {body}");
    }
    assert_eq!(ask_pane(&b, pb, "#{pane_inbox}").await, before, "nothing queued");
    let raw = |headers: Vec<(&'static str, String)>| {
        let addr = addr_b.clone();
        async move { keepane::link::call(&addr, "GET", "/link/panes", &headers, b"", Duration::from_secs(5)).await.unwrap() }
    };
    let a1 = raw(vec![(keepane::link::H_PROTOCOL, "1".into()), (keepane::link::H_TIME, now.to_string())]).await;
    assert!(a1.status == 400 && a1.text().contains("no key or no port"), "{} {}", a1.status, a1.text());
    let a2 = raw(vec![(keepane::link::H_PROTOCOL, "7".into()), (keepane::link::H_VERSION, "9.9".into())]).await;
    assert!(
        a2.status == 400 && a2.text().contains("protocol 7 (keepane 9.9)") && a2.text().contains("update"),
        "{}",
        a2.text()
    );
    // Said once, not once a request: a flood of them fills neither the
    // status line nor the day's event log.
    let (_, said, _) = b.cli(&["show-messages"]).await;
    assert!(said.contains("link: 127.0.0.1:9 refused: 127.0.0.1:9 is not paired"), "{said}");
    assert_eq!(said.matches("link: 127.0.0.1:9 refused").count(), 1, "{said}");
    assert_eq!(b.cli(&["link-remove", "127.0.0.1:9"]).await.0, 0);
    // An answer not signed by the machine's key is refused here, whatever it
    // says: a listener that answers like a keepane would, minus the key.
    let fake = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let fake_addr = fake.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        while let Ok((mut s, _)) = fake.accept().await {
            let _ = keepane::web::read_request(&mut s).await;
            let body = r##"{"id":1,"to":"$1:@0.%1","via":"ai","stand":"#1 delivered to $1:@0.%1 (ai)"}"##;
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(format!("{head}{body}").as_bytes()).await;
            let _ = s.shutdown().await;
        }
    });
    assert_eq!(a.cli(&["link-trust", &fake_addr, &stranger.public()]).await.0, 0);
    let (code, _, err) = a.cli(&["send-message", "--to", &format!("{fake_addr}/%x"), "to a fake"]).await;
    assert!(code != 0 && err.contains("not signed by the key paired with it") && err.contains("it said 200"), "{err}");
    assert_eq!(a.cli(&["link-remove", &fake_addr]).await.0, 0);

    // A new web key there changes nothing: the pairing is by key pair.
    let port_b = addr_b.rsplit(':').next().unwrap().to_string();
    assert_eq!(b.cli(&["web-stop"]).await.0, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (code, status, _) = b.cli(&["web-start", "-p", &port_b, "-b", "127.0.0.1"]).await;
        if code == 0 {
            assert_ne!(keepane::web::status_url(&status), Some(ub.as_str()), "a new key");
            break;
        }
        assert!(Instant::now() < deadline, "the port was not free again");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Seen as before (this machine only sees there now).
    let (code, _, err) = a.cli(&["link-capture", &worker]).await;
    assert_eq!(code, 0, "still paired: {err}");

    // Unpaired from either side, on both.
    let (code, out, err) = a.cli(&["link-remove", &addr_b]).await;
    assert!(code == 0 && out.contains("both machines"), "{out} {err}");
    assert!(b.cli(&["link-list"]).await.1.starts_with("no machines paired"));
    let (code, _, err) = a.cli(&["send-message", "--to", &worker, "gone?"]).await;
    assert!(code != 0 && err.contains("not paired"), "{err}");
    // A stranger's key in the table by hand (`link trust`), both ways.
    let key_a = a.cli(&["link-id"]).await.1.split_whitespace().next().unwrap().to_string();
    let (code, _, err) = a.cli(&["link-trust", &addr_b, &key_b]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = b.cli(&["link-trust", &addr_a, &key_a]).await;
    assert_eq!(code, 0, "{err}");
    // Unpairing took back what was given: trusted again, it only sees;
    // with all of each other, messages go both ways again.
    let (code, _, err) = a.cli(&["send-message", "--to", &worker, "trusted"]).await;
    assert!(code != 0 && err.contains("--full"), "{err}");
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    assert_eq!(a.cli(&["link-allow", &addr_b, "--full"]).await.0, 0);
    let (code, out, err) = a.cli(&["send-message", "--to", &worker, "trusted"]).await;
    assert!(code == 0 && out.contains("forwarded"), "{out} {err}");

    // Read-only takes nothing from other machines; a machine that moved (a
    // new port here stands for a new address) is known by its key.
    assert_eq!(b.cli(&["web-stop"]).await.0, 0);
    let (_, addr_b2) = web(&b, &["-r"]).await;
    assert_ne!(addr_b2, addr_b);
    let (code, out, err) = b.cli(&["send-message", "--to", &format!("{addr_a}/%lead"), "from a new port"]).await;
    assert!(code == 0 && out.contains("forwarded"), "{out} {err}");
    let (_, list, _) = a.cli(&["link-list"]).await;
    assert!(list.contains(&addr_b2) && !list.contains(&format!("{addr_b} ")), "{list}");
    let (code, _, err) = a.cli(&["send-message", "--to", &format!("{addr_b2}/%worker"), "in?"]).await;
    assert!(code != 0 && err.contains("read-only"), "{err}");

    // Off: an error at once, nothing queued here. (The port closes a moment
    // after kill-server answers; a connection cut while it closes is an
    // error of its own wording.)
    b.cli(&["kill-server"]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while tokio::net::TcpStream::connect(&addr_b2).await.is_ok() {
        assert!(Instant::now() < deadline, "the port is still open");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (code, _, err) = a.cli(&["send-message", "--to", &format!("{addr_b2}/%worker"), "anyone?"]).await;
    assert!(code != 0 && err.contains("not reachable"), "{err}");
    let (_, trace, _) = a.cli(&["trace-message", &msg_id(&err.trim_start_matches('#').replace("rejected", ""))]).await;
    assert!(trace.contains("rejected"), "nothing queued: {trace}");
    a.cli(&["kill-server"]).await;
    for h in [&a, &b] {
        let _ = std::fs::remove_dir_all(keepane::link::dir(&h.socket));
    }
    let _ = std::fs::remove_dir_all(dir.join(format!("stranger-{}", std::process::id())));
}

/// The prefix handed over as a bare byte (character 0x02, no Ctrl flag, no
/// key code), as hosts that pass input on as bytes do: it is still C-b.
#[tokio::test(flavor = "multi_thread")]
async fn the_prefix_as_a_bare_byte_still_works() {
    let h = Harness::start("bareprefix").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "bp"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let bare = |ch: u16| KeyRecord { down: true, repeat: 1, vk: 0, sc: 0, ch, ctrl: 0 };
    c.send(ClientMsg::Key(bare(0x02))).await;
    c.send(ClientMsg::Key(KeyRecord { down: false, ..bare(0x02) })).await;
    c.send(ClientMsg::Key(bare(b'c' as u16))).await;
    c.send(ClientMsg::Key(KeyRecord { down: false, ..bare(b'c' as u16) })).await;
    c.wait_for("a second window", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains(&format!("1:{SH}*")))
        .await;
    h.cli(&["kill-server"]).await;
}

/// `passthrough`: F12 gives a pane every key, the prefix and the root
/// table's too (a keepane in it, over ssh, gets its own prefix), and takes
/// them back; it is the pane's, so the pane next to it keeps the prefix.
#[tokio::test(flavor = "multi_thread")]
async fn passthrough_gives_a_pane_the_prefix_until_f12() {
    const VK_F5: u16 = 0x74;
    const VK_F12: u16 = 0x7B;
    let h = Harness::start("passthrough").await;
    let (code, _, err) = h.cli(&["bind", "-n", "F5", "new-window"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, keys, _) = h.cli(&["list-keys"]).await;
    assert!(keys.lines().any(|l| l.contains("-T root") && l.contains("F12") && l.ends_with("passthrough")), "{keys}");
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "pt"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix('%').await;
    c.wait_for("split", |s| s.contents().matches("keepane>").count() >= 2).await;
    async fn windows(h: &Harness) -> usize {
        h.cli(&["list-windows", "-t", "pt"]).await.1.lines().count()
    }
    async fn flag(h: &Harness, t: &str) -> String {
        h.cli(&["display-message", "-p", "-t", t, "#{pane_passthrough}"]).await.1.trim().to_string()
    }

    // On: the message names the way back and the bar says so.
    c.key(VK_F12, '\0', 0).await;
    c.wait_for("the message", |s| s.contents().contains("passthrough on")).await;
    assert!(c.text().contains("F12 ends it"), "{}", c.text());
    assert_eq!(flag(&h, "pt:0.1").await, "1");
    assert_eq!(flag(&h, "pt:0.0").await, "0", "the pane next to it is not");
    c.wait_for("the word on the bar", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap().contains("passthrough"))
        .await;

    // C-b c and a root key: typed into the pane, no window made.
    c.prefix('c').await;
    c.key(VK_F5, '\0', 0).await;
    c.enter().await;
    // The shell done with that line first: text typed while it runs is
    // echoed around what it prints, and the marker would not be in one piece.
    h.wait_capture("pt:0.1", "the prompt after them", |t| t.matches("keepane>").count() >= 2).await;
    c.type_str(&remark("zqx")).await;
    c.enter().await;
    h.wait_capture("pt:0.1", "the marker after them", |t| t.contains("zqx")).await;
    assert_eq!(windows(&h).await, 1, "the prefix and F5 went to the pane");

    // The other pane keeps the prefix.
    let (code, _, err) = h.cli(&["select-pane", "-t", "pt:0.0"]).await;
    assert_eq!(code, 0, "{err}");
    c.prefix('c').await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while windows(&h).await != 2 {
        assert!(Instant::now() < deadline, "C-b c in the other pane made no window");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Back in the pane it is still on; F12 turns it off and C-b is keepane's.
    h.cli(&["select-window", "-t", "pt:0"]).await;
    h.cli(&["select-pane", "-t", "pt:0.1"]).await;
    c.key(VK_F12, '\0', 0).await;
    c.wait_for("the message", |s| s.contents().contains("passthrough off")).await;
    assert_eq!(flag(&h, "pt:0.1").await, "0");
    c.key(VK_F5, '\0', 0).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while windows(&h).await != 3 {
        assert!(Instant::now() < deadline, "F5 made no window once passthrough was off");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // From the command line: on, off, and words it does not take.
    for (argv, want) in [
        (&["passthrough", "-t", "pt:0.1", "on"][..], "1"),
        (&["passthrough", "-t", "pt:0.1", "on"][..], "1"),
        (&["passthrough", "-t", "pt:0.1", "off"][..], "0"),
        (&["passthrough", "-t", "pt:0.1"][..], "1"),
    ] {
        let (code, _, err) = h.cli(argv).await;
        assert_eq!(code, 0, "{argv:?}: {err}");
        assert_eq!(flag(&h, "pt:0.1").await, want, "{argv:?}");
    }
    let (code, _, err) = h.cli(&["passthrough", "maybe"]).await;
    assert!(code != 0 && err.contains("not on or off"), "{err}");
    let (code, _, err) = h.cli(&["passthrough", "on", "off"]).await;
    assert!(code != 0, "two words: {err}");
    let (code, _, err) = h.cli(&["passthrough", "-t", "pt:0.9", "on"]).await;
    assert!(code != 0 && !err.is_empty(), "no such pane: {err}");
    assert_eq!(flag(&h, "pt:0.1").await, "1", "a refused one changed nothing");

    // The prefix arrives as the program's byte 0x02, not swallowed: a
    // program that prints the first key it reads.
    #[cfg(windows)]
    let reader: &[&str] = &[
        "pwsh",
        "-NoProfile",
        "-Command",
        "Write-Host ready; $k = [Console]::ReadKey($true); Write-Host ('got:' + [int]$k.KeyChar); Start-Sleep 60",
    ];
    #[cfg(unix)]
    let reader: &[&str] = &[
        "/bin/sh",
        "-c",
        "stty raw -echo; echo ready; b=$(head -c 1 | od -An -tx1 | tr -d ' '); echo \"got:$b\"; sleep 60",
    ];
    let reader: Vec<String> = reader.iter().map(|s| s.to_string()).collect();
    let (code, _, err) = h.cli(&args(&["new-window", "-t", "pt", "-n", "reader"], &reader)).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("pt:reader", "the reader", |t| t.contains("ready")).await;
    h.cli(&["passthrough", "-t", "pt:reader", "on"]).await;
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    let got = h.wait_capture("pt:reader", "the prefix's byte", |t| t.contains("got:")).await;
    assert!(got.contains("got:2") || got.contains("got:02"), "{got}");
    // With no key bound to it, it says how to get out.
    h.cli(&["unbind", "-n", "F12"]).await;
    let (_, out, _) = h.cli(&["passthrough", "-t", "pt:0.0", "on"]).await;
    assert!(out.contains("no key ends it"), "{out}");
    h.cli(&["kill-server"]).await;
}

/// `bind -T copy-mode-vi`: a key bound there runs its command in copy mode
/// (a `send -X` motion or any other command) and nowhere else; unbinding
/// gives the key back to copy mode; tmux's mouse-key lines are taken.
#[tokio::test(flavor = "multi_thread")]
async fn the_copy_mode_vi_table_binds_keys_in_copy_mode() {
    let h = Harness::start("copytable").await;
    for line in [
        "bind -T copy-mode-vi i send -X cancel",
        "bind -T copy-mode-vi C-t display-message from-the-copy-table",
        "bind-key -T copy-mode-vi MouseDragEnd1Pane send -X copy-selection-and-cancel",
        "unbind -T copy-mode-vi MouseDown1Pane",
    ] {
        let argv: Vec<String> = keepane::command::tokenize(line).unwrap();
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        let (code, _, err) = h.cli(&args).await;
        assert_eq!(code, 0, "{line}: {err}");
    }
    let (_, keys, _) = h.cli(&["list-keys"]).await;
    assert!(
        keys.lines().any(|l| l.starts_with("bind-key -T copy-mode-vi i") && l.ends_with("send-keys -X cancel")),
        "{keys}"
    );
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "ct"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let in_copy = |s: &vt100::Screen| s.rows(0, COLS).next().unwrap().contains("[0/");
    // Outside copy mode, i is just typed.
    c.type_str("i").await;
    c.wait_for("i typed into the shell", |s| s.contents().contains("keepane>i")).await;
    c.clear_line().await;
    c.wait_for("the line cleared", |s| !s.contents().contains("keepane>i")).await;
    // A second prompt line, so the copy-mode cursor has a row above it
    // whatever row the shell's first prompt was on.
    c.enter().await;
    c.wait_for("a second prompt", |s| s.contents().matches("keepane>").count() >= 2).await;
    // In copy mode, i is bound: it leaves copy mode.
    c.prefix('[').await;
    c.wait_for("copy mode", in_copy).await;
    c.type_str("i").await;
    c.wait_for("i left copy mode", |s| !in_copy(s)).await;
    assert!(!c.text().contains("keepane>i"), "i did not reach the shell: {}", c.text());
    // Any command can be bound, not only send -X.
    c.prefix('[').await;
    c.wait_for("copy mode", in_copy).await;
    c.key(b'T' as u16, '\x14', LEFT_CTRL_PRESSED).await;
    c.wait_for("the bound message", |s| s.contents().contains("from-the-copy-table")).await;
    // A key bound to the motion it already has does not loop: send -X
    // goes to copy mode's own motions, never back through the table.
    h.cli(&["bind", "-T", "copy-mode-vi", "k", "send", "-X", "cursor-up"]).await;
    let cursor_row = |s: &vt100::Screen| -> Option<u16> {
        (0..ROWS - 1).find(|y| (0..COLS).any(|x| s.cell(*y, x).is_some_and(|c| c.inverse())))
    };
    let before = cursor_row(c.screen.screen()).expect("a copy-mode cursor");
    c.type_str("k").await;
    c.wait_for("k moved up once", |s| cursor_row(s).is_some_and(|r| r + 1 == before)).await;
    assert_eq!(h.cli(&["display-message", "-p", "ok"]).await.1.trim(), "ok", "the server answers");
    // Unbound again, i is copy mode's own (not a way out).
    h.cli(&["unbind", "-T", "copy-mode-vi", "i"]).await;
    c.type_str("i").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.wait_for("still in copy mode", in_copy).await;
    c.type_str("q").await;
    c.wait_for("q leaves", |s| !in_copy(s)).await;
    h.cli(&["kill-server"]).await;
}

/// The status line's machine variables are read in-process: CPU, memory,
/// uptime answer at once, the git branch follows the pane's directory, the
/// path is shortened with `~`, and `pane_pid_command` names what the pane
/// is running right now. The default status-right shows them.
#[tokio::test(flavor = "multi_thread")]
async fn the_machine_variables_answer_without_a_command() {
    let h = Harness::start("sysvars").await;
    let repo = env!("CARGO_MANIFEST_DIR");
    h.cli(&["new", "-d", "-s", "sv", "-c", repo]).await;
    h.wait_capture("sv:0", "prompt", |t| t.contains("keepane>")).await;
    let hr = &h;
    let ask =
        |f: &'static str| async move { hr.cli(&["display-message", "-p", "-t", "sv:0", f]).await.1.trim().to_string() };
    // Two readings a second apart: the second has a CPU figure.
    ask("#{cpu_percentage}").await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let cpu = ask("#{cpu_percentage}").await;
    assert!(cpu.ends_with('%') && cpu.trim_end_matches('%').parse::<u32>().is_ok_and(|n| n <= 100), "{cpu}");
    let ram = ask("#{ram_percentage}|#{ram_used}|#{uptime}").await;
    let parts: Vec<&str> = ram.split('|').collect();
    assert!(parts[0].ends_with('%') && (parts[1].ends_with('G') || parts[1].ends_with('M')), "{ram}");
    assert!(!parts[2].is_empty() && parts[2] != "0s", "uptime: {ram}");
    // The pane sits in this repository: a branch, and a path under ~ when
    // the repository is (it is, on the developer's machine; elsewhere the
    // full path).
    let git = ask("#{git_branch}").await;
    assert!(!git.is_empty(), "a branch or a commit: {git:?}");
    let short = ask("#{pane_current_path_short}").await;
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    if !home.is_empty() && repo.to_lowercase().starts_with(&home.to_lowercase()) {
        assert!(short.starts_with(&format!("~{}", std::path::MAIN_SEPARATOR)), "{short}");
    } else {
        assert_eq!(short, repo);
    }
    // Idle, the pane runs its shell; while a program runs, that is the program.
    // (macOS's /bin/sh starts bash in its place: the process is bash.)
    let idle = ask("#{pane_pid_command}").await;
    assert!(idle == SH || (cfg!(target_os = "macos") && idle == "bash"), "{idle}");
    let (busy, name) = if cfg!(windows) { ("ping -n 4 127.0.0.1", "ping") } else { ("sleep 3", "sleep") };
    h.cli(&["send-keys", "-t", "sv:0", busy, "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let p = ask("#{pane_pid_command}").await;
        if p.eq_ignore_ascii_case(name) {
            break;
        }
        assert!(Instant::now() < deadline, "{name} never showed as the program: {p:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Battery: a figure with a percent sign, or nothing on a desktop; the
    // charging flag is 0 or 1 either way.
    let bat = ask("[#{battery_percentage}] #{battery_charging}").await;
    assert!(bat == "[] 0" || (bat.ends_with("% 0") || bat.ends_with("% 1")), "{bat}");
    // The default status-right, drawn: CPU, MEM and the clock are there.
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "sv"]).await;
    c.wait_for("status with the machine on it", |s| {
        let row = s.rows(0, COLS).nth(ROWS as usize - 1).unwrap_or_default();
        row.contains("CPU ") && row.contains("% MEM ") && row.contains(" | ")
    })
    .await;
    // Turned off, the line is gone; a custom one shows what it is told.
    h.cli(&["set", "-g", "status", "off"]).await;
    c.wait_for("no status line", |s| !s.rows(0, COLS).nth(ROWS as usize - 1).unwrap_or_default().contains("CPU "))
        .await;
    h.cli(&["set", "-g", "status", "on"]).await;
    // The uptime last: a right side too long for the line loses its start,
    // and the machine's name can be long (macOS CI: 60 characters).
    h.cli(&["set", "-g", "status-right", "on #{host_short} up #{uptime}"]).await;
    c.wait_for("custom right side", |s| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap_or_default().contains("up "))
        .await;
    h.cli(&["kill-server"]).await;
}

/// Scrolling an inactive pane back with the wheel makes it the active pane,
/// so the copy-mode keys (j, k, C-f, PageUp) work in it; and with C-b as
/// the prefix, `C-b C-b` in copy mode is copy mode's page-up.
#[tokio::test(flavor = "multi_thread")]
async fn the_wheel_selects_the_pane_it_scrolls_and_the_prefix_twice_pages_up() {
    let h = Harness::start("wheelsel").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "ws"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // A second pane on the right, which becomes active; fill the LEFT one.
    h.cli(&["split-window", "-h", "-t", "ws:0"]).await;
    h.wait_capture("ws:0.1", "right prompt", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "ws:0.0", &count_to(60, "left-"), "Enter"]).await;
    h.wait_capture("ws:0.0", "left filled", |t| t.contains("left-60")).await;
    assert_eq!(h.cli(&["display-message", "-p", "-t", "ws:0", "#{pane_index}"]).await.1.trim(), "1", "right is active");
    // Wheel up over the left pane (x=2): it scrolls back and is the active
    // pane now, with the copy-mode indicator in its top-right corner.
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y: 5, buttons: (120u32) << 16, ctrl: 0, flags: 4 })).await;
    c.wait_for("left in copy mode", |s| s.rows(0, COLS / 2).next().unwrap().contains("[3/")).await;
    assert_eq!(h.cli(&["display-message", "-p", "-t", "ws:0", "#{pane_index}"]).await.1.trim(), "0", "left is active");
    // Keys reach that pane's copy mode: C-f pages down (to the bottom), k
    // scrolls... no: k moves the cursor; C-b C-b pages up again.
    c.key(b'F' as u16, '\x06', LEFT_CTRL_PRESSED).await;
    c.wait_for("C-f paged down", |s| s.rows(0, COLS / 2).next().unwrap().contains("[0/")).await;
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await;
    c.wait_for("C-b C-b paged up", |s| {
        let top = s.rows(0, COLS / 2).next().unwrap();
        top.contains("[") && !top.contains("[0/")
    })
    .await;
    // j and k move the cursor in that pane (the inverted cell moves).
    let cursor_row = |s: &vt100::Screen| -> Option<u16> {
        (0..ROWS - 1).find(|y| (0..COLS / 2).any(|x| s.cell(*y, x).is_some_and(|c| c.inverse())))
    };
    let before = cursor_row(c.screen.screen()).expect("a cursor in copy mode");
    c.type_str("k").await;
    c.wait_for("k moved up", |s| cursor_row(s).is_some_and(|r| r + 1 == before)).await;
    c.type_str("j").await;
    c.wait_for("j moved down", |s| cursor_row(s) == Some(before)).await;
    // g goes to the oldest line: the indicator reads how far up of how many
    // lines there are, [N/N] (it once read [N/2N]).
    let history = h.cli(&["display-message", "-p", "-t", "ws:0.0", "#{history_size}"]).await.1.trim().to_string();
    assert!(history.parse::<usize>().is_ok_and(|n| n > 0), "{history}");
    c.type_str("g").await;
    let want = format!("[{history}/{history}]");
    c.wait_for(&want.clone(), |s| s.rows(0, COLS / 2).next().unwrap().contains(&want)).await;
    c.key(VK_ESCAPE, '\x1b', 0).await;
    c.wait_for("copy mode left", |s| !s.rows(0, COLS / 2).next().unwrap().contains("[")).await;
    h.cli(&["kill-server"]).await;
}

/// A right click pastes the clipboard into the pane, the way the terminal
/// itself would were the mouse not keepane's; from copy mode too, which it
/// leaves first.
#[tokio::test(flavor = "multi_thread")]
async fn a_right_click_pastes_the_clipboard() {
    // The Windows clipboard is shared with everything else on the machine;
    // a runner without one (a service session) cannot run this.
    if keepane::clipboard::set_text("echo pasted-by-right-click").is_err() {
        eprintln!("no clipboard here; skipping");
        return;
    }
    let h = Harness::start("rclick").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "rc"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Other tests copy text in parallel and the clipboard is one for the
    // whole machine, so what lands may be theirs: set, click, look, and
    // try again (after clearing cmd's line) when it was something else.
    // The clipboard may be busy for a moment as well.
    async fn set_clipboard(text: &str) {
        let mut set = keepane::clipboard::set_text(text);
        for _ in 0..20 {
            if set.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            set = keepane::clipboard::set_text(text);
        }
        set.expect("the clipboard stayed busy");
    }
    async fn right_click_pastes(c: &mut Conn, text: &str) {
        for attempt in 0..8 {
            set_clipboard(text).await;
            // Right button down and up (bit 2 of the buttons mask).
            c.send(ClientMsg::Mouse(MouseRecord { x: 10, y: 5, buttons: 2, ctrl: 0, flags: 0 })).await;
            c.send(ClientMsg::Mouse(MouseRecord { x: 10, y: 5, buttons: 0, ctrl: 0, flags: 0 })).await;
            // The text itself: after sh's line kill the terminal's echo may
            // have rubbed out some of the prompt too, though not the line.
            let seen =
                tokio::time::timeout(Duration::from_secs(2), c.wait_for("the paste", |s| s.contents().contains(text)));
            if seen.await.is_ok() {
                return;
            }
            eprintln!("attempt {attempt}: the clipboard held something else; clearing the line");
            c.clear_line().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("a right click never pasted {text:?}:\n{}", c.text());
    }
    right_click_pastes(&mut c, "echo pasted-by-right-click").await;
    c.enter().await;
    c.wait_for("and it ran", |s| s.contents().matches("pasted-by-right-click").count() >= 2).await;
    // From copy mode (the wheel scrolled back): copy mode ends, the paste lands.
    h.cli(&["send-keys", "-t", "rc:0", &count_to(40, "fill-"), "Enter"]).await;
    c.wait_for("filled", |s| s.contents().contains("fill-40")).await;
    c.send(ClientMsg::Mouse(MouseRecord { x: 2, y: 2, buttons: (120u32) << 16, ctrl: 0, flags: 4 })).await;
    c.wait_for("copy mode", |s| s.rows(0, COLS).next().unwrap().contains("[3/")).await;
    right_click_pastes(&mut c, "echo second-paste").await;
    assert!(!c.row(0).contains("[3/"), "copy mode ended: {:?}", c.row(0));
    c.clear_line().await;
    // On the status line a right click is not a paste.
    set_clipboard("echo not-this-one").await;
    c.send(ClientMsg::Mouse(MouseRecord { x: 10, y: ROWS as i16 - 1, buttons: 2, ctrl: 0, flags: 0 })).await;
    c.send(ClientMsg::Mouse(MouseRecord { x: 10, y: ROWS as i16 - 1, buttons: 0, ctrl: 0, flags: 0 })).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    c.type_str("echo after").await;
    c.wait_for("typing still works", |s| s.contents().contains("echo after")).await;
    assert!(!c.text().contains("not-this-one"), "{}", c.text());
    h.cli(&["kill-server"]).await;
}

/// Tab at the `:` prompt completes a command name (one candidate typed in
/// whole, several typed as far as they agree and shown in the label) and
/// a target after -t; `keepane completion powershell` prints the shell's
/// completer with every command in it.
#[tokio::test(flavor = "multi_thread")]
async fn tab_completes_at_the_prompt_and_the_shell_gets_a_completer() {
    let h = Harness::start("complete").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "alpha"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["new", "-d", "-s", "beta", "-n", "build"]).await;
    let status = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap_or_default();
    // One candidate: typed in whole, with a space after it.
    c.prefix(':').await;
    c.type_str("spl").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("spl completed", |s| status(s).starts_with(":split-window ")).await;
    // Several: the common part is typed, the candidates take the label.
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await; // C-u: clear
    c.type_str("list-s").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("candidates shown", |s| status(s).starts_with("(list-saved list-sessions) list-s")).await;
    c.type_str("e").await;
    c.wait_for("label back after a key", |s| status(s).starts_with(":list-se")).await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("then one", |s| status(s).starts_with(":list-sessions ")).await;
    // None: says so, types nothing.
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
    c.type_str("zzz").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("no completion", |s| status(s).starts_with("(no completion) zzz")).await;
    // A target after -t: sessions and session:window.
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
    c.type_str("select-window -t b").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("beta targets", |s| status(s).starts_with("(beta beta:0 beta:build) select-window -t beta")).await;
    c.type_str(":b").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("beta:build", |s| status(s).starts_with(":select-window -t beta:build")).await;
    // After `set`: the option's name, abbreviations included, past flags.
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
    c.type_str("set sync").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("sync completed", |s| status(s).starts_with(":set synchronize-panes ")).await;
    // Then its value, when it is one of a few.
    c.type_str("o").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("on/off offered", |s| status(s).starts_with("(off on) set synchronize-panes o")).await;
    c.type_str("f").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("off typed", |s| status(s).starts_with(":set synchronize-panes off")).await;
    // -g before the name, and a name spelled by its words.
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
    c.type_str("set -g mon-act").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("mon-act by words", |s| status(s).starts_with(":set -g monitor-activity ")).await;
    // `show -s` is a flag, not a target: the word after it is a name.
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
    c.type_str("show -s status-l").await;
    c.key(0x09, '\t', 0).await;
    c.wait_for("status-left offered", |s| {
        status(s).starts_with("(status-left status-left-length) show -s status-left")
    })
    .await;
    // Edges: nothing typed yet lists the first options; an unknown or
    // ambiguous name, a user @option, and a third word have nothing to offer.
    for (typed, want) in [
        ("set ", "(agent-commands agent-cost agent-pane-limit animation animation-time autosave +"),
        ("set zzz o", "(no completion) set zzz o"),
        ("set mo o", "(no completion) set mo o"),
        ("set @my", "(no completion) set @my"),
        ("set mouse on o", "(no completion) set mouse on o"),
        // Flags: an alias reads as its command, a flag given is not offered
        // again, one match is typed with a space, no flags says so.
        ("splitw -", "(-h -v -b -d -f -c +2) splitw -"),
        ("set -g -", "(-a -u -w -s -t) set -g -"),
        ("set -ga -", "(-u -w -s -t) set -ga -"),
        ("neww -n", ":neww -n "),
        ("ls -", "(no completion) ls -"),
    ] {
        c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await;
        c.type_str(typed).await;
        c.key(0x09, '\t', 0).await;
        c.wait_for(typed, |s| status(s).starts_with(want)).await;
    }
    c.key(VK_ESCAPE, '\x1b', 0).await;
    // The shell completer is a script listing every command and the flags.
    let out =
        std::process::Command::new(env!("CARGO_BIN_EXE_keepane")).args(["completion", "powershell"]).output().unwrap();
    let script = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(script.contains("Register-ArgumentCompleter -Native -CommandName keepane"), "{script}");
    assert!(script.contains("'split-window'") && script.contains("'completion'"), "{script}");
    // bash, zsh and fish get a few lines that ask `keepane __complete`,
    // which answers from the same tables and the running server.
    let run = |args: &[&str]| {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_keepane")).args(args).output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    for shell in ["bash", "zsh", "fish"] {
        let (ok, script, err) = run(&["completion", shell]);
        assert!(ok && script.contains("keepane __complete"), "{shell}: {err}");
    }
    let (ok, _, err) = run(&["completion", "tcsh"]);
    assert!(!ok && err.contains("no script for 'tcsh'"), "{err}");
    let (_, offered, _) = run(&["__complete", "splitw", "-"]);
    assert!(offered.lines().any(|l| l == "-h"), "{offered}");
    let session = h.cli(&["display-message", "-p", "#{session_name}"]).await.1;
    let (_, offered, _) = run(&["__complete", "-L", &h.socket, "attach", "-t", ""]);
    assert!(offered.lines().any(|l| l == session.trim()), "the running server's sessions: {offered:?}");
    h.cli(&["kill-server"]).await;
}

/// A client smaller than the session's window (`window-size largest` gave
/// the session the big client's size) sees a part of it: its own view,
/// panned with `refresh-client -L/-R/-U/-D`, following the cursor when a
/// key goes to the pane. The big client is not affected.
#[tokio::test(flavor = "multi_thread")]
async fn a_small_client_has_its_own_view_of_a_big_window() {
    let h = Harness::start("viewport").await;
    h.cli(&["set", "-g", "window-size", "largest"]).await;
    let mut big = h.connect().await;
    big.attach(&["new", "-s", "vp"]).await;
    big.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let mut small = h.connect().await;
    small.attach(&["attach", "-t", "vp"]).await;
    small.screen = vt100::Parser::new(12, 40, 0);
    small.send(ClientMsg::Resize { cols: 40, rows: 12 }).await;
    small.wait_for("small prompt", |s| s.contents().contains("keepane>")).await;
    // The session stays 80x24 (largest): the small client shows 40 columns.
    assert_eq!(
        h.cli(&["display-message", "-p", "-t", "vp:0", "#{window_width}x#{window_height}"]).await.1.trim(),
        "80x24"
    );
    let long = "0123456789abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ";
    big.type_str(&format!("echo {long}")).await;
    big.enter().await;
    // Twice (the command and its output) and the prompt after them: until
    // then the cursor is wherever the shell is printing, and following it
    // below would go there.
    big.wait_for("the long line", |s| {
        let t = s.contents();
        t.matches(long).count() >= 2 && t.lines().any(|l| l.trim_end() == "keepane>")
    })
    .await;
    small
        .wait_for("the first 40 columns", |s| {
            let t = s.contents();
            t.contains("0123456789abcdefghijklmnopqrstuvwxyz0123") && !t.contains("ABCDE")
        })
        .await;
    // Pan right by 20: columns 20..60 of the window.
    small.prefix(':').await;
    small.type_str("refresh-client -R 20").await;
    small.enter().await;
    small
        .wait_for("panned", |s| {
            let t = s.contents();
            t.contains("klmnopqrstuvwxyz0123456789ABCDEFGHIJ") && !t.lines().any(|l| l.starts_with("0123456789abc"))
        })
        .await;
    // The status line is still the client's own width, whole.
    let status = small.screen.screen().rows(0, 40).nth(11).unwrap_or_default();
    assert!(status.starts_with("[vp] 0:"), "status at 40 columns: {status:?}");
    // The big client saw none of that.
    assert!(big.text().contains(long), "{}", big.text());
    // A key to the pane brings the cursor back into view: the view moves
    // left to the cursor (after the prompt), no further.
    small.type_str("x").await;
    small
        .wait_for("follows the cursor", |s| {
            let t = s.contents();
            // The cursor sat at column 8 (after "keepane>") or, when cmd had
            // echoed the x before the render, at 9: the view moved to it.
            t.lines()
                .any(|l| l.starts_with("89abcdefghijklmnopqrstuvwxyz") || l.starts_with("9abcdefghijklmnopqrstuvwxyz"))
        })
        .await;
    // S-Right is bound to a pan of 10; the bindings survive list-keys.
    let (_, keys, _) = h.cli(&["list-keys"]).await;
    assert!(
        keys.lines().any(|l| l.contains("-r ") && l.contains(" S-Right ") && l.ends_with("refresh-client -R 10")),
        "{keys}"
    );
    // Panning past the edge is clamped: the far right end stays put.
    small.prefix(':').await;
    small.type_str("refresh-client -R 500").await;
    small.enter().await;
    // (80 - 40 = 40: the row shows the line from its 41st character.)
    small
        .wait_for("clamped at the right edge", |s| s.contents().lines().any(|l| l.starts_with("456789ABCDEFGHIJ")))
        .await;
    // Down: when the cursor goes past the view's bottom, the view goes to
    // the window's bottom if the cursor shows there, so the rows under the
    // cursor (an agent's status lines below its input box) are not the
    // part cut off. Run the x typed above, start from a clear screen, and
    // print 12 lines: the prompt lands on row 13 or 14 of the window's 23,
    // past the 11 rows here. Just far enough would put it on the last row
    // here (row 10); the bottom puts it near the top, blank rows under it.
    big.enter().await;
    big.wait_for("x run", |s| s.contents().lines().filter(|l| l.trim_end() == "keepane>").count() >= 1).await;
    big.type_str(if cfg!(windows) { "cls" } else { "printf '\\033[H\\033[2J'" }).await;
    big.enter().await;
    big.wait_for("cleared", |s| !s.contents().contains(long)).await;
    small.prefix(':').await;
    small.type_str("refresh-client -L 500").await;
    small.enter().await;
    big.type_str(&count_to(12, "vrow")).await;
    big.enter().await;
    big.wait_for("twelve rows and the prompt", |s| {
        let t = s.contents();
        let lines: Vec<&str> = t.lines().collect();
        lines
            .iter()
            .position(|l| l.trim_end() == "vrow12")
            .is_some_and(|i| lines[i + 1..].iter().any(|l| l.starts_with("keepane>")))
    })
    .await;
    // A key from the small client: its view follows the cursor again.
    small.type_str("y").await;
    small
        .wait_for("down to the window's bottom", |s| {
            let rows: Vec<String> = s.rows(0, 40).take(11).collect();
            let prompt = rows.iter().rposition(|l| l.starts_with("keepane>"));
            prompt.is_some_and(|p| p < 10) && rows.iter().any(|l| l.trim_end() == "vrow12")
        })
        .await;
    h.cli(&["kill-server"]).await;
}

/// `swap-window` across sessions, `pipe-pane -I`, the prefix key reaching a
/// popup's program, and folding a session in the tree.
#[tokio::test(flavor = "multi_thread")]
async fn the_last_small_tmux_gaps_are_closed() {
    let h = Harness::start("gaps2").await;
    h.cli(&["new", "-d", "-s", "a", "-n", "a0"]).await;
    h.cli(&["new-window", "-d", "-t", "a", "-n", "a1"]).await;
    h.cli(&["new", "-d", "-s", "b", "-n", "b0"]).await;
    h.cli(&["new-window", "-d", "-t", "b", "-n", "b1"]).await;
    // swap-window across sessions: a:1 and b:0 change places, both sessions
    // keep their current window, no window is lost.
    let (code, _, err) = h.cli(&["swap-window", "-s", "a:1", "-t", "b:0"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, wa, _) = h.cli(&["list-windows", "-t", "a"]).await;
    let (_, wb, _) = h.cli(&["list-windows", "-t", "b"]).await;
    // a was looking at a0 (which stayed); b was looking at b0, whose place
    // a1 took, so b looks at a1 now (the index keeps the mark, as in tmux).
    assert!(wa.lines().any(|l| l.starts_with("0: a0*")) && wa.lines().any(|l| l.starts_with("1: b0 ")), "{wa}");
    assert!(wb.lines().any(|l| l.starts_with("0: a1*")) && wb.lines().any(|l| l.starts_with("1: b1 ")), "{wb}");
    assert_eq!(h.cli(&["list-panes", "-a"]).await.1.lines().count(), 4);
    // pipe-pane -I: what the command prints is typed into the pane.
    h.wait_capture("a:0", "prompt", |t| t.contains("keepane>")).await;
    let (code, _, err) = h.cli(&["pipe-pane", "-I", "-t", "a:0", &says("echo typed-by-the-pipe")]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("a:0", "the piped input ran", |t| t.matches("typed-by-the-pipe").count() >= 2).await;
    // ...and, its output over, the input-only pipe is gone: a plain
    // pipe-pane with a command starts a new one rather than reporting
    // the old one (which `-o` would toggle off).
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (code, _, _) = h.cli(&["pipe-pane", "-o", "-I", "-t", "a:0", &says("echo second-pipe")]).await;
        assert_eq!(code, 0);
        let (_, out, _) = h.cli(&["capture-pane", "-p", "-t", "a:0"]).await;
        if out.matches("second-pipe").count() >= 2 {
            break; // -o started (not stopped) one: the old pipe had ended
        }
        assert!(Instant::now() < deadline, "the input-only pipe never ended: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["pipe-pane", "-t", "a:0"]).await;
    // The prefix reaches a popup's program when pressed twice: a program
    // reading one key sees the prefix (C-b is 2).
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "b"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix(':').await;
    c.type_str(&format!("display-popup -E {}", shell_line("pip"))).await;
    c.enter().await;
    c.wait_for("popup", |s| s.contents().contains("pip>")).await;
    // cmd prints ^B for a C-b typed at its prompt only on some builds, so
    // ask a program inside the popup to read one key and say its code.
    c.type_str(if cfg!(windows) {
        "powershell -NoProfile -Command \"$k=[Console]::ReadKey($true); 'code=' + [int]$k.KeyChar\""
    } else {
        "stty raw -echo; k=$(dd bs=1 count=1 2>/dev/null | od -An -tu1 | tr -d ' '); stty sane; echo code=$k"
    })
    .await;
    c.enter().await;
    tokio::time::sleep(Duration::from_millis(1500)).await; // the reader's start-up
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await; // the prefix...
    c.key(b'B' as u16, '\x02', LEFT_CTRL_PRESSED).await; // ...and the prefix again
    c.wait_for("the popup saw C-b", |s| s.contents().contains("code=2")).await;
    let (_, behind, _) = h.cli(&["capture-pane", "-p", "-t", "b:1"]).await;
    assert!(!behind.contains("code="), "the pane behind saw nothing: {behind}");
    c.type_str("exit").await;
    c.enter().await;
    c.wait_for("popup closed", |s| !s.contents().contains("pip>")).await;
    // Folding a session in the tree: `-` hides its windows, `+` shows them.
    // (The plain list: 2 sessions, 4 windows, 4 panes.)
    h.cli(&["set", "-g", "choose-tree-style", "list"]).await;
    c.prefix('w').await;
    c.wait_for("tree", |s| s.contents().contains("/10] j/k move")).await;
    c.type_str("g").await; // session a's line
    c.key(0xBD, '-', 0).await;
    c.wait_for("a folded", |s| {
        let t = s.contents();
        t.contains("/6] j/k move") && t.contains("(0) + a: 2 windows") && t.contains("(1) - b: 2 windows")
    })
    .await;
    assert!(!c.text().contains("- 0: a0"), "{}", c.text());
    c.key(0xBB, '+', SHIFT_PRESSED).await;
    c.wait_for("a open again", |s| {
        s.contents().contains("/10] j/k move") && s.contents().contains("(0) - a: 2 windows")
    })
    .await;
    // a:0: Left folds the window (its pane goes), Left again its session.
    c.type_str("j").await;
    c.key(0x25, '\0', 0).await;
    c.wait_for("window folded", |s| s.contents().contains("[2/9] j/k move") && s.contents().contains("  + 0: a0"))
        .await;
    c.key(0x25, '\0', 0).await;
    c.wait_for("then its session", |s| s.contents().contains("[1/6] j/k move")).await;
    c.type_str("q").await;
    h.cli(&["kill-server"]).await;
}

/// `list-panes -s/-a`, `swap-pane -s A -t B` (in one window and across
/// windows), `set -t` for synchronize-panes, and where `display-popup
/// -x/-y` puts the box.
#[tokio::test(flavor = "multi_thread")]
async fn the_smaller_tmux_gaps_are_closed() {
    let h = Harness::start("gaps").await;
    h.cli(&["new", "-d", "-s", "g"]).await;
    h.cli(&["split-window", "-d", "-t", "g:0"]).await;
    h.cli(&["new-window", "-d", "-t", "g", "-n", "two"]).await;
    h.cli(&["split-window", "-d", "-t", "g:1"]).await;
    h.cli(&["new", "-d", "-s", "other"]).await;
    let ids = |out: &str| -> Vec<String> {
        out.lines().filter_map(|l| l.split_whitespace().find(|w| w.starts_with('%')).map(str::to_string)).collect()
    };
    // list-panes: one window, the session (window-prefixed), the server
    // (session:window-prefixed).
    let (_, one, _) = h.cli(&["list-panes", "-t", "g:0"]).await;
    assert_eq!(one.lines().count(), 2, "{one}");
    assert!(one.starts_with("0: ["), "{one}");
    let (_, sess, _) = h.cli(&["list-panes", "-s", "-t", "g"]).await;
    assert_eq!(sess.lines().count(), 4, "{sess}");
    assert!(sess.lines().filter(|l| l.starts_with("0.")).count() == 2, "{sess}");
    assert!(sess.lines().filter(|l| l.starts_with("1.")).count() == 2, "{sess}");
    let (_, all, _) = h.cli(&["list-panes", "-a"]).await;
    assert_eq!(all.lines().count(), 5, "{all}");
    assert!(
        all.lines().any(|l| l.starts_with("g:1.1: [")) && all.lines().any(|l| l.starts_with("other:0.0: [")),
        "{all}"
    );
    // swap-pane pair form, in one window: the ids change places.
    let before = ids(&one);
    h.cli(&["swap-pane", "-s", "g:0.0", "-t", "g:0.1"]).await;
    let (_, after, _) = h.cli(&["list-panes", "-t", "g:0"]).await;
    assert_eq!(ids(&after), vec![before[1].clone(), before[0].clone()], "{after}");
    // ...and across windows: g:0.0 goes to window 1, its pane comes here.
    let w1_before = ids(&h.cli(&["list-panes", "-t", "g:1"]).await.1);
    let (code, _, err) = h.cli(&["swap-pane", "-s", "g:0.0", "-t", "g:1.1"]).await;
    assert_eq!(code, 0, "{err}");
    let w0 = ids(&h.cli(&["list-panes", "-t", "g:0"]).await.1);
    let w1 = ids(&h.cli(&["list-panes", "-t", "g:1"]).await.1);
    assert_eq!(w0, vec![w1_before[1].clone(), before[0].clone()], "window 0 after the cross swap: {w0:?}");
    assert_eq!(w1, vec![w1_before[0].clone(), before[1].clone()], "window 1 after the cross swap: {w1:?}");
    assert_eq!(h.cli(&["list-panes", "-a"]).await.1.lines().count(), 5, "no pane was lost");
    // Both moved panes still answer.
    h.cli(&["send-keys", "-t", "g:0.1", "echo moved-here", "Enter"]).await;
    h.wait_capture("g:0.1", "the moved pane's echo", |t| t.contains("moved-here")).await;
    // synchronize-panes with -t: that window only.
    let (code, _, err) = h.cli(&["set", "-w", "-t", "g:1", "synchronize-panes", "on"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(h.cli(&["display-message", "-p", "-t", "g:1", "#{pane_synchronized}"]).await.1.trim(), "1");
    assert_eq!(h.cli(&["display-message", "-p", "-t", "g:0", "#{pane_synchronized}"]).await.1.trim(), "0");
    // display-popup -x/-y: the box's corner is where it was asked to be.
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "other"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix(':').await;
    c.type_str(&format!("display-popup -x 0 -y 0 -w 20 -h 5 -E {}", shell_line("pip"))).await;
    c.enter().await;
    c.wait_for("popup", |s| s.contents().contains("pip>")).await;
    assert!(c.row(0).starts_with('╭'), "top-left corner at 0,0: {:?}", c.row(0));
    assert_eq!(c.row(0).chars().filter(|ch| *ch == '─').count(), 18, "20 wide: {:?}", c.row(0));
    c.type_str("exit").await;
    c.enter().await;
    c.wait_for("popup closed", |s| !s.contents().contains("pip>")).await;
    c.prefix(':').await;
    c.type_str(&format!("display-popup -x R -y B -w 20 -h 5 -E {}", shell_line("pip"))).await;
    c.enter().await;
    c.wait_for("popup", |s| s.contents().contains("pip>")).await;
    // Bottom-right of the window area: the row above the status line ends
    // with the box's bottom-right corner.
    let last = c.row(ROWS - 2);
    assert!(last.trim_end().ends_with('╯'), "bottom-right corner against the edge: {last:?}");
    assert!(c.row(ROWS - 6).trim_end().ends_with('╮'), "5 tall: {:?}", c.row(ROWS - 6));
    h.cli(&["kill-server"]).await;
}

/// Windows asks every top-level window WM_QUERYENDSESSION before a shutdown
/// or logoff; the server keeps a hidden one for that and saves everything
/// when asked. The server runs in this process, so the test can ask the
/// same way Windows would. Windows asks more than once and kills the panes'
/// shells meanwhile: the first save stands, the windows as they were.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_shutdown_saves_every_session_first() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_ENDSESSION, WM_QUERYENDSESSION};
    let h = Harness::start("endsession").await;
    h.cli(&["new", "-d", "-s", "bye"]).await;
    h.cli(&["split-window", "-d", "-t", "bye:0"]).await;
    h.wait_capture("bye:0.0", "prompt", |t| t.contains("keepane>")).await;
    h.wait_capture("bye:0.1", "the second pane's prompt", |t| t.contains("keepane>")).await;
    let file = || {
        std::fs::read_dir(&h.sessions_dir)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
            .find(|t| t.contains("\"name\": \"bye\""))
            .unwrap_or_default()
    };
    // Let the first autosave happen (the tick after the session was made,
    // history included): for the next 30 seconds the tick writes nothing
    // more unless the tree changes, so what the pane prints now can only
    // reach the file through the shutdown path. The tree settles a moment
    // after the first save (a pane's directory, said by its shell): wait
    // for the file to stay as it is through three ticks. (On a busy machine
    // a save after the echo once came from the tree settling late.)
    let deadline = Instant::now() + Duration::from_secs(30);
    let (mut last, mut since) = (String::new(), Instant::now());
    loop {
        let now = file();
        if now.is_empty() || now != last {
            (last, since) = (now, Instant::now());
        } else if since.elapsed() >= Duration::from_secs(3) {
            break;
        }
        assert!(Instant::now() < deadline, "the session was never autosaved, or its save never settled");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["send-keys", "-t", "bye:0", "echo typed-just-before-shutdown", "Enter"]).await;
    h.wait_capture("bye:0", "the echo", |t| t.matches("typed-just-before-shutdown").count() >= 2).await;
    assert!(!file().contains("typed-just-before-shutdown"), "not saved yet: {}", file());
    let deadline = Instant::now() + Duration::from_secs(20);
    let hwnd = loop {
        if let Some(w) = keepane::shutdown::window(&h.socket) {
            break w as usize; // a handle is a number; usize crosses threads
        }
        assert!(Instant::now() < deadline, "the server's shutdown window never came up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    // SendMessage runs the window's handler on its thread and returns when
    // it has answered, which it does once the server has saved.
    let allowed = tokio::task::spawn_blocking(move || unsafe { SendMessageW(hwnd as _, WM_QUERYENDSESSION, 0, 0) })
        .await
        .unwrap();
    assert_eq!(allowed, 1, "the shutdown may go on");
    let saved = file();
    assert!(saved.contains("typed-just-before-shutdown"), "saved on the way out: {saved}");
    let panes = |text: &str| text.matches("\"argv\"").count();
    assert_eq!(panes(&saved), 2, "both panes: {saved}");
    // The shutdown kills the second pane's shell, then asks again (the end
    // itself) and the tick comes round: the save keeps both panes.
    h.cli(&["send-keys", "-t", "bye:0.1", "exit", "Enter"]).await;
    h.wait_for_cli("one pane left", &["list-panes", "-t", "bye:0"], |_, out| out.lines().count() == 1).await;
    tokio::task::spawn_blocking(move || unsafe { SendMessageW(hwnd as _, WM_ENDSESSION, 1, 0) }).await.unwrap();
    let allowed = tokio::task::spawn_blocking(move || unsafe { SendMessageW(hwnd as _, WM_QUERYENDSESSION, 0, 0) })
        .await
        .unwrap();
    assert_eq!(allowed, 1);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(file(), saved, "the first save stands");
    // A session whose shell ends now (the shutdown killing it) keeps its
    // save: `resume` after the reboot is to bring it back.
    h.cli(&["new", "-d", "-s", "dies"]).await;
    h.cli(&["save-session", "-t", "dies"]).await;
    let allowed = tokio::task::spawn_blocking(move || unsafe { SendMessageW(hwnd as _, WM_QUERYENDSESSION, 0, 0) })
        .await
        .unwrap();
    assert_eq!(allowed, 1);
    h.cli(&["send-keys", "-t", "dies", "exit", "Enter"]).await;
    h.wait_for_cli("dies ended", &["has-session", "-t", "dies"], |code, _| code == 1).await;
    tokio::time::sleep(Duration::from_secs(13)).await;
    let (_, out, _) = h.cli(&["list-saved"]).await;
    assert!(out.lines().any(|l| l.starts_with("dies:")), "kept through the shutdown: {out}");
    h.cli(&["kill-server"]).await;
}

/// `autosave off` means off at shutdown too: nothing is written.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_shutdown_saves_nothing_with_autosave_off() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_QUERYENDSESSION};
    let h = Harness::start("endnosave").await;
    h.cli(&["set", "-g", "autosave", "off"]).await;
    h.cli(&["new", "-d", "-s", "bye"]).await;
    h.wait_capture("bye:0", "prompt", |t| t.contains("keepane>")).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let hwnd = loop {
        if let Some(w) = keepane::shutdown::window(&h.socket) {
            break w as usize;
        }
        assert!(Instant::now() < deadline, "the server's shutdown window never came up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let allowed = tokio::task::spawn_blocking(move || unsafe { SendMessageW(hwnd as _, WM_QUERYENDSESSION, 0, 0) })
        .await
        .unwrap();
    assert_eq!(allowed, 1);
    let saved: Vec<_> = std::fs::read_dir(&h.sessions_dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .collect();
    assert!(saved.is_empty(), "autosave off is respected: {saved:?}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn window_size_picks_which_client_sizes_the_session() {
    let h = Harness::start("winsize").await;
    async fn size(h: &Harness) -> String {
        h.cli(&["display-message", "-p", "-t", "sz:0", "#{window_width}x#{window_height}"]).await.1.trim().to_string()
    }
    let mut big = h.connect().await;
    big.attach(&["new", "-s", "sz"]).await;
    big.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    assert_eq!(size(&h).await, "80x24");
    let mut small = h.connect().await;
    small.attach(&["attach", "-t", "sz"]).await;
    small.send(ClientMsg::Resize { cols: 60, rows: 20 }).await;
    // latest (the default): the client that attached or resized last.
    let deadline = Instant::now() + Duration::from_secs(20);
    while size(&h).await != "60x20" {
        assert!(Instant::now() < deadline, "latest: {}", size(&h).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // ...and the one that types: a key from the big client takes it back.
    big.type_str("x").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while size(&h).await != "80x24" {
        assert!(Instant::now() < deadline, "latest after a key: {}", size(&h).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // smallest: the small client wins whoever types.
    let (code, _, err) = h.cli(&["set", "-g", "window-size", "smallest"]).await;
    assert_eq!(code, 0, "{err}");
    big.send(ClientMsg::Resize { cols: 80, rows: 24 }).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while size(&h).await != "60x20" {
        assert!(Instant::now() < deadline, "smallest: {}", size(&h).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    big.type_str("x").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(size(&h).await, "60x20", "a key does not change smallest");
    // largest: the big one; and when it goes, the small one is all there is.
    h.cli(&["set", "-g", "window-size", "largest"]).await;
    small.send(ClientMsg::Resize { cols: 60, rows: 20 }).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while size(&h).await != "80x24" {
        assert!(Instant::now() < deadline, "largest: {}", size(&h).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    big.send(ClientMsg::Detach).await;
    assert_eq!(big.wait_detached().await, "detached");
    let deadline = Instant::now() + Duration::from_secs(20);
    while size(&h).await != "60x20" {
        assert!(Instant::now() < deadline, "largest after a detach: {}", size(&h).await);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // manual: nothing a client does moves it; resize-window does.
    h.cli(&["set", "-g", "window-size", "manual"]).await;
    small.send(ClientMsg::Resize { cols: 70, rows: 22 }).await;
    small.type_str("x").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(size(&h).await, "60x20", "manual ignores the client");
    // resize-window is what sets the size then: absolute, relative, and
    // from the attached client (-A / -a), with the same floor as new -x/-y.
    let (code, _, err) = h.cli(&["resize-window", "-t", "sz", "-x", "100", "-y", "30"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(size(&h).await, "100x30");
    h.cli(&["resize-window", "-t", "sz", "-L", "10"]).await;
    h.cli(&["resize-window", "-t", "sz", "-D", "2"]).await;
    assert_eq!(size(&h).await, "90x32");
    h.cli(&["resize-window", "-t", "sz", "-a"]).await;
    assert_eq!(size(&h).await, "70x22", "the (only) attached client's size");
    h.cli(&["resize-window", "-t", "sz", "-x", "1", "-y", "1"]).await;
    assert_eq!(size(&h).await, "10x3", "the floor");
    let (code, _, err) = h.cli(&["resize-window", "-t", "sz", "-x", "wide"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("bad -x"), "{err}");
    let (code, _, err) = h.cli(&["set", "-g", "window-size", "sideways"]).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("bad window-size"), "{err}");
    assert_eq!(h.cli(&["show-options", "-gv", "window-size"]).await.1.trim(), "manual");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn choose_tree_filters_and_tags() {
    let h = Harness::start("treetags").await;
    h.cli(&["set", "-g", "choose-tree-style", "list"]).await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "alpha"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["new-window", "-d", "-t", "alpha", "-n", "beta"]).await;
    h.cli(&["new", "-d", "-s", "gamma"]).await;
    h.wait_capture("gamma:0", "shell prompt", |t| t.contains("keepane>")).await;
    c.prefix('w').await;
    // The cursor starts on the current pane, alpha:0's (line 3 of 8: the
    // sessions, their windows and their panes).
    c.wait_for("picker", |s| s.contents().contains("[3/8] j/k move")).await;
    // f types a filter; the list follows it, and a session stays with its
    // matching window, and the window with its panes. Escape puts the old
    // (empty) filter back.
    c.type_str("f").await;
    c.wait_for("filter prompt", |s| s.contents().contains("(filter)")).await;
    c.type_str("beta").await;
    c.wait_for("filtered", |s| s.contents().contains("/3] j/k move") && s.contents().contains("[filter: beta]")).await;
    let text = c.text();
    assert!(text.contains("(0) - alpha: 2 windows (attached)"), "{text}");
    assert!(text.contains("(1)   - 1: beta"), "{text}");
    assert!(text.contains("(2)       - 0: "), "beta's pane: {text}");
    assert!(!text.contains("gamma"), "{text}");
    assert!(text.contains("[filter: beta]"), "{text}");
    c.key(VK_ESCAPE, '\x1b', 0).await;
    c.wait_for("filter cancelled", |s| s.contents().contains("/8] j/k move") && !s.contents().contains("[filter"))
        .await;
    // A filter by session name keeps its windows; Enter keeps the filter.
    c.type_str("f").await;
    c.wait_for("filter prompt", |s| s.contents().contains("(filter)")).await;
    c.type_str("GAMMA").await;
    c.wait_for("filtered", |s| s.contents().contains("/3] j/k move") && s.contents().contains("[filter: GAMMA]")).await;
    c.enter().await;
    c.wait_for("filter kept", |s| {
        let t = s.contents();
        !t.contains("(filter)") && t.contains("[filter: GAMMA]") && t.contains(&format!("(1)   - 0: {SH}*"))
    })
    .await;
    c.type_str("f").await;
    c.wait_for("filter prompt", |s| s.contents().contains("(filter)")).await;
    c.key(b'U' as u16, '\x15', LEFT_CTRL_PRESSED).await; // C-u: clear the input
    c.enter().await;
    c.wait_for("no filter", |s| s.contents().contains("/8] j/k move") && !s.contents().contains("[filter")).await;
    // t tags a line (marked *) and moves down; x kills every tagged line.
    c.type_str("g").await; // alpha
    c.type_str("jjj").await; // alpha:0, its pane, alpha:1 (beta)
    c.wait_for("on beta", |s| s.contents().contains("[4/8] j/k move")).await;
    c.type_str("t").await; // beta (the cursor goes on to its pane)
    c.wait_for("tagged", |s| s.contents().contains("(3)*  - 1: beta") && s.contents().contains("[1 tagged]")).await;
    c.type_str("j").await; // gamma (session)
    c.type_str("t").await;
    c.wait_for("two tagged", |s| s.contents().contains("(5)*- gamma") && s.contents().contains("[2 tagged]")).await;
    c.type_str("t").await; // gamma's window
    c.wait_for("three", |s| s.contents().contains("[3 tagged]")).await;
    c.type_str("k").await; // back on it...
    c.type_str("t").await; // ...and untag it again
    c.wait_for("back to two", |s| {
        s.contents().contains("[2 tagged]") && s.contents().contains(&format!("(6)   - 0: {SH}*"))
    })
    .await;
    c.key(b'X' as u16, 'x', 0).await;
    // A session among them (gamma): asked first, and it says which.
    c.wait_for("asked", |s| s.contents().contains("kill session gamma? (y/n)")).await;
    c.type_str("y").await;
    c.wait_for("killed", |s| {
        let t = s.contents();
        t.contains("/3] j/k move") && !t.contains("beta") && !t.contains("gamma") && !t.contains("tagged]")
    })
    .await;
    let (_, out, _) = h.cli(&["ls"]).await;
    assert!(out.contains("alpha: 1 windows") && !out.contains("gamma"), "{out}");
    // T clears the tags without acting.
    c.type_str("t").await;
    c.wait_for("tagged", |s| s.contents().contains("[1 tagged]")).await;
    c.key(b'T' as u16, 'T', SHIFT_PRESSED).await;
    c.wait_for("cleared", |s| !s.contents().contains("tagged]")).await;
    c.type_str("q").await;
    c.wait_for("closed", |s| !s.contents().contains("j/k move")).await;
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn choose_jobs_is_the_board_you_can_act_on() {
    let h = Harness::start("choosejobs").await;
    h.cli(&["set", "-g", "remain-on-exit", "on"]).await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "j"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&args(&["new-window", "-d", "-t", "j", "-n", "dies"], &exits(4))).await;
    h.cli(&["new", "-d", "-s", "other"]).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !h.cli(&["jobs"]).await.1.contains("exit 4") {
        assert!(Instant::now() < deadline, "the exited pane never showed");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let pid_before = h.cli(&["jobs", "-t", "j:0.0", "-F", "#{pane_pid}"]).await.1.trim().to_string();

    // prefix J: the board, cursor on this client's own pane (item 1 of
    // header + 3 panes), with its own action keys in the hint.
    c.prefix('B').await;
    c.wait_for("the board", |s| {
        let t = s.contents();
        t.contains("[2/4] j/k move") && t.contains("Enter go  x kill  r restart") && t.contains("exit 4")
    })
    .await;
    let text = c.text();
    assert!(text.contains("PANE") && text.contains("STATE") && text.contains("IDLE"), "{text}");
    assert!(text.contains("(1) j:0.0") && text.contains("(2) j:1.0") && text.contains("(3) other:0.0"), "{text}");

    // r restarts the pane under the cursor: a new pid, the board stays open.
    c.type_str("r").await;
    c.wait_for("restarted", |s| s.contents().contains("[2/4]")).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let pid = h.cli(&["jobs", "-t", "j:0.0", "-F", "#{pane_pid}"]).await.1.trim().to_string();
        if !pid.is_empty() && pid != pid_before {
            break;
        }
        assert!(Instant::now() < deadline, "pid did not change after r: {pid} vs {pid_before}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // x kills the exited one: its row goes, the count follows.
    c.type_str("j").await;
    c.wait_for("on the dead pane", |s| s.contents().contains("[3/4]")).await;
    c.type_str("x").await;
    c.wait_for("killed", |s| !s.contents().contains("exit 4") && s.contents().contains("/3]")).await;
    let (_, wins, _) = h.cli(&["list-windows", "-t", "j"]).await;
    assert_eq!(wins.lines().count(), 1, "the window of the killed pane is gone: {wins}");
    // Enter on the other session's pane switches the client there.
    c.type_str("G").await;
    c.wait_for("last item", |s| s.contents().contains("[3/3]")).await;
    c.key(0x0D, '\r', 0).await;
    c.wait_for("switched", |s| {
        let t = s.contents();
        !t.contains("j/k move") && t.contains("[other]")
    })
    .await;
    // Nothing leaked into a shell (once its prompt is there to see).
    let out = h.wait_capture("other:0", "other's prompt", |t| t.contains("keepane>")).await;
    assert_eq!(out.trim(), "keepane>", "picker keys leaked into the pane: {out:?}");
    // From a script there is no client to draw it for.
    let (code, _, err) = h.cli(&["choose-jobs"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("not attached"), "{err}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn choose_jobs_edges() {
    let h = Harness::start("choosejobs2").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "e"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    for _ in 0..11 {
        h.cli(&["new-window", "-d", "-t", "e"]).await;
    }
    c.prefix('B').await;
    c.wait_for("the board", |s| s.contents().contains("[2/13] j/k move")).await;
    let text = c.text();
    // Jump tags run 1..12 (items, the header being 0 and untagged), padded
    // to the widest so the columns stay lined up.
    assert!(text.contains("(9)  e:8.0"), "{text}");
    assert!(text.contains("(12) e:11.0"), "{text}");
    assert!(!text.contains("(0)"), "{text}");
    // g never lands on the header: it is a title, not a pane.
    c.type_str("g").await;
    c.wait_for("first pane", |s| s.contents().contains("[2/13]")).await;
    // A digit jumps to that item; two make one number; the header's 0 is
    // no item, so it leaves the cursor where it is.
    c.type_str("12").await;
    c.wait_for("item 12", |s| s.contents().contains("[13/13]")).await;
    // (On the header the j after it would land on item 1, not 2.)
    c.type_str("g0j").await;
    c.wait_for("0 stayed", |s| s.contents().contains("[3/13]")).await;
    c.type_str("7").await;
    c.wait_for("item 7", |s| s.contents().contains("[8/13]")).await;
    // The pane under the cursor is killed from outside: the board notices
    // (12 rows), and acting on what vanished says so instead of guessing.
    h.cli(&["kill-window", "-t", "e:6"]).await;
    c.wait_for("one fewer", |s| s.contents().contains("/12]")).await;
    c.type_str("q").await;
    c.wait_for("closed", |s| !s.contents().contains("j/k move")).await;
    // Keys never reached the shell.
    let out = h.cli(&["capture-pane", "-p", "-t", "e:0"]).await.1;
    assert_eq!(out.trim(), "keepane>", "{out:?}");
    // The binding is an ordinary one: rebound and unbound like any other.
    h.cli(&["unbind-key", "B"]).await;
    let (_, keys, _) = h.cli(&["list-keys"]).await;
    assert!(!keys.contains("choose-jobs"), "{keys}");
    h.cli(&["bind-key", "Y", "choose-jobs"]).await;
    c.prefix('Y').await;
    c.wait_for("the board again", |s| s.contents().contains("j/k move")).await;
    c.type_str("q").await;
    c.wait_for("closed", |s| !s.contents().contains("j/k move")).await;
    h.cli(&["kill-server"]).await;
}

/// `choose-ssh` (prefix @), `ssh-hosts` and `#{pane_ssh_host}`: an `ssh` in
/// a pane is seen, counted once, listed first while it runs, and its
/// machine kept in the book. The `ssh` is a stand-in (a copy of cmd.exe, or
/// of bash, under that name, its command line an ssh one): nothing connects.
#[tokio::test(flavor = "multi_thread")]
async fn choose_ssh_lists_the_machines_the_panes_reach() {
    let h = Harness::start("choosessh").await;
    let dir = std::env::temp_dir().join(format!("keepane-test-fake-ssh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    #[cfg(windows)]
    let (argv, label, command) = {
        let fake = dir.join("ssh.exe");
        let cmd = std::path::PathBuf::from(std::env::var("WINDIR").unwrap()).join(r"System32\cmd.exe");
        std::fs::copy(cmd, &fake).unwrap();
        let fake = fake.to_string_lossy().into_owned();
        let argv = [fake.as_str(), "-p", "2222", "me@box.example", "/c", "ping -n 120 127.0.0.1 >nul"];
        (argv.map(String::from).to_vec(), "me@box.example:2222", "ssh -p 2222 me@box.example")
    };
    #[cfg(unix)]
    let (argv, label, command) = {
        let fake = dir.join("ssh");
        // bash, not sh: macOS's /bin/sh starts bash (or dash, zsh) in its
        // place, and the process is then named that.
        std::fs::copy("/bin/bash", &fake).unwrap();
        let fake = fake.to_string_lossy().into_owned();
        // No spaces in a word: Linux gives the command line back joined.
        let argv = [fake.as_str(), "-c", "sleep${IFS}120;:", "me@box.example"];
        (argv.map(String::from).to_vec(), "me@box.example", "ssh me@box.example")
    };
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "s"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // Nothing yet: an empty list, and the picker says how one gets there.
    let (code, out, err) = h.cli(&["ssh-hosts"]).await;
    assert_eq!((code, out.trim()), (0, ""), "{err}");
    assert_eq!(h.cli(&["ssh-hosts", "-J"]).await.1.trim(), "[]");
    c.prefix('@').await;
    c.wait_for("the empty box", |s| s.contents().contains("no machine yet")).await;
    c.type_str("q").await;
    c.wait_for("closed", |s| !s.contents().contains("no machine yet")).await;

    let mut new_window = vec!["new-window", "-d", "-t", "s", "-n", "far"];
    new_window.extend(argv.iter().map(String::as_str));
    let (code, _, err) = h.cli(&new_window).await;
    assert_eq!(code, 0, "{err}");
    // The watcher looks every 2 s.
    let deadline = Instant::now() + Duration::from_secs(20);
    let json = loop {
        let out = h.cli(&["ssh-hosts", "-J"]).await.1;
        if out.contains("box.example") && out.contains("\"at\"") {
            break out;
        }
        assert!(Instant::now() < deadline, "the ssh was not seen: {out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let v: serde_json::Value = serde_json::from_str(json.trim()).unwrap();
    let m = &v[0];
    assert_eq!(
        (m["name"].as_str(), m["user"].as_str(), m["count"].as_u64()),
        (Some("box.example"), Some("me"), Some(1))
    );
    assert_eq!(m["source"], "used");
    assert_eq!(m["command"], command);
    assert_eq!(m["panes"][0]["at"], "s:1.0", "{json}");
    assert!(m["last"].as_i64().is_some_and(|l| l > 1_700_000_000), "{json}");
    let (_, host, _) = h.cli(&["display-message", "-p", "-t", "s:far", "#{pane_ssh_host}"]).await;
    assert_eq!(host.trim(), label);
    let (_, here, _) = h.cli(&["display-message", "-p", "-t", "s:0", "[#{pane_ssh_host}]"]).await;
    assert_eq!(here.trim(), "[]", "a pane with no ssh says nothing");
    // Seen again and again while it runs: still one use.
    tokio::time::sleep(Duration::from_millis(4500)).await;
    let (_, again, _) = h.cli(&["ssh-hosts", "-J"]).await;
    assert!(again.contains("\"count\":1"), "{again}");
    // Kept in an `ssh` folder of the moved sessions, not among them.
    let book = h.sessions_dir.join("ssh").join("ssh-hosts.json");
    let kept = std::fs::read_to_string(&book).unwrap();
    assert!(kept.contains("box.example") && kept.contains("\"count\": 1"), "{kept}");
    assert!(!h.sessions_dir.join("ssh-hosts.json").exists());
    let (_, text, _) = h.cli(&["ssh-hosts"]).await;
    assert!(text.starts_with("● box.example") && text.contains("now") && text.contains("s:1.0"), "{text}");

    // The picker: the machine, connected now, in a box with its keys.
    c.prefix('@').await;
    c.wait_for("the machines", |s| {
        let t = s.contents();
        t.contains(" ssh ") && t.contains("1 machine") && t.contains("box.example") && t.contains("now")
    })
    .await;
    let text = c.text();
    assert!(text.contains('●') && text.contains("╭") && text.contains("connect"), "{text}");
    assert!(text.contains(label.split_once('@').unwrap().0), "who: {text}");
    // `d` on one connected to now: kept, said why.
    c.type_str("d").await;
    c.wait_for("not taken off", |s| s.contents().contains("connected to now")).await;
    // `y` copies the command that connects to it.
    c.prefix('@').await;
    c.wait_for("the machines", |s| s.contents().contains("1 machine")).await;
    c.type_str("y").await;
    c.wait_for("copied", |s| s.contents().contains("copied `ssh")).await;
    assert_eq!(h.cli(&["show-buffer"]).await.1.trim(), command);
    // A filter that matches nothing, then Enter: to the pane on it.
    c.prefix('@').await;
    c.wait_for("the machines", |s| s.contents().contains("1 machine")).await;
    c.type_str("f").await;
    c.type_str("zzz").await;
    c.key(0x0D, '\r', 0).await;
    c.wait_for("nothing matches", |s| s.contents().contains("nothing matches") && s.contents().contains("0 of 1"))
        .await;
    c.type_str("f").await;
    for _ in 0..3 {
        c.key(0x08, '\x08', 0).await;
    }
    c.key(0x0D, '\r', 0).await;
    c.wait_for("back", |s| s.contents().contains("1 machine") && !s.contents().contains("(filter)")).await;
    c.key(0x0D, '\r', 0).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, wins, err) = h.cli(&["list-windows", "-t", "s"]).await;
        if wins.lines().any(|l| l.contains(": far* ")) {
            break;
        }
        assert!(Instant::now() < deadline, "Enter did not go to the pane on it: {wins} {err}\n{}", c.text());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Its ssh gone: no longer connected; `d` takes it off, and it stays off.
    h.cli(&["kill-window", "-t", "s:far"]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while h.cli(&["ssh-hosts", "-J"]).await.1.contains("\"at\"") {
        assert!(Instant::now() < deadline, "still connected after its window went");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    c.prefix('@').await;
    c.wait_for("not connected", |s| s.contents().contains("1 machine") && s.contents().contains('○')).await;
    c.type_str("d").await;
    c.wait_for("taken off", |s| s.contents().contains("no machine yet")).await;
    c.type_str("q").await;
    assert_eq!(h.cli(&["ssh-hosts", "-J"]).await.1.trim(), "[]");
    let kept = std::fs::read_to_string(&book).unwrap();
    assert!(kept.contains("\"forgotten\"") && kept.contains("box.example"), "{kept}");
    // From a script there is no client to draw it for.
    let (code, _, err) = h.cli(&["choose-ssh"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("not attached"), "{err}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// `remain-on-exit failed`: a window whose program ends well closes; one
/// whose program fails stays, its output and why on it (tmux's value).
#[tokio::test(flavor = "multi_thread")]
async fn remain_on_exit_failed_keeps_only_what_failed() {
    let h = Harness::start("remainfailed").await;
    h.cli(&["new", "-d", "-s", "r"]).await;
    let (code, _, err) = h.cli(&["set", "-g", "remain-on-exit", "failed"]).await;
    assert_eq!(code, 0, "{err}");
    let (ok, bad): (&[&str], &[&str]) = if cfg!(windows) {
        (&["cmd.exe", "/c", "exit 0"], &["cmd.exe", "/c", "echo it-fell-over& exit 3"])
    } else {
        (&["sh", "-c", "exit 0"], &["sh", "-c", "echo it-fell-over; exit 3"])
    };
    assert_eq!(h.cli(&[&["new-window", "-d", "-t", "r", "-n", "fine"][..], ok].concat()).await.0, 0);
    assert_eq!(h.cli(&[&["new-window", "-d", "-t", "r", "-n", "broke"][..], bad].concat()).await.0, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let wins = h.cli(&["list-windows", "-t", "r"]).await.1;
        let dead = h.cli(&["display-message", "-p", "-t", "r:broke", "#{pane_dead}"]).await.1;
        if !wins.contains("fine") && wins.contains("broke") && dead.trim() == "1" {
            break;
        }
        assert!(Instant::now() < deadline, "the fine one should go, the broken one stay dead: {wins} / {dead}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let shown = h.cli(&["capture-pane", "-p", "-t", "r:broke"]).await.1;
    assert!(shown.contains("it-fell-over") && shown.contains("exited with 3"), "{shown}");
    h.cli(&["kill-server"]).await;
}

/// A window whose `ssh` cannot connect (a port nothing listens on: ssh
/// ends at once with 255) closes as before, and a box says what ssh said;
/// `q` closes the box, `r` connects again in a new window. A program that
/// is not ssh failing shows no box. The real ssh, by its full path on
/// Windows (`choose_ssh_connects_in_a_window_and_a_split` puts a stand-in
/// first on this process's PATH).
#[tokio::test(flavor = "multi_thread")]
async fn an_ssh_that_cannot_connect_says_why_in_a_box() {
    let ssh = if cfg!(windows) {
        std::path::PathBuf::from(std::env::var("WINDIR").unwrap()).join(r"System32\OpenSSH\ssh.exe")
    } else {
        std::path::PathBuf::from("ssh")
    };
    let h = Harness::start("sshfail").await;
    // Each pane gone, a line in a file: how many have exited, to know a
    // window really came and went (a box on the screen may be the last one).
    let gone = h.sessions_dir.join("panes-gone.txt");
    let write = if cfg!(windows) {
        format!("Add-Content -LiteralPath '{}' -Value x", gone.display())
    } else {
        format!("echo x >> '{}'", gone.display())
    };
    assert_eq!(h.cli(&["set-hook", "-g", "pane-exited", "run-shell", &write]).await.0, 0);
    let exits = || std::fs::read_to_string(&gone).map(|t| t.lines().count()).unwrap_or(0);
    let wait_exits = |n: usize| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while exits() < n {
            assert!(Instant::now() < deadline, "{} pane(s) gone, not {n}", exits());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "f"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let ssh = ssh.to_string_lossy().into_owned();
    let argv = [ssh.as_str(), "-o", "BatchMode=yes", "-o", "ConnectTimeout=5", "-p", "1", "127.0.0.1"];
    let (code, _, err) = h.cli(&[&["new-window", "-t", "f", "-n", "far"][..], &argv[..]].concat()).await;
    assert_eq!(code, 0, "{err}");
    wait_exits(1);
    c.wait_for("the box", |s| {
        let t = s.contents();
        t.contains("ssh to 127.0.0.1 failed (exit 255)") && t.contains("connect again") && t.contains("refused")
    })
    .await;
    // Its window is gone, as before.
    let wins = h.cli(&["list-windows", "-t", "f"]).await.1;
    assert!(!wins.contains("far"), "{wins}");
    // q closes the box; nothing else happens.
    c.type_str("q").await;
    c.wait_for("the box closed", |s| !s.contents().contains("connect again")).await;
    assert_eq!(h.cli(&["list-windows", "-t", "f"]).await.1.lines().count(), 1);
    // Again, then r: a new window runs the same ssh (and, failing again, the box again).
    let (code, _, err) = h.cli(&[&["new-window", "-t", "f", "-n", "far"][..], &argv[..]].concat()).await;
    assert_eq!(code, 0, "{err}");
    wait_exits(2);
    c.wait_for("the box again", |s| s.contents().contains("connect again")).await;
    // r: a third window runs the same ssh and goes; only then is its box the one up.
    c.type_str("r").await;
    wait_exits(3);
    c.wait_for("connected again, failed again", |s| {
        s.contents().contains("ssh to 127.0.0.1 failed (exit 255)") && s.contents().contains("connect again")
    })
    .await;
    c.type_str("q").await;
    c.wait_for("closed", |s| !s.contents().contains("connect again")).await;
    // Not ssh: a failing program shows no box.
    let fail: &[&str] = if cfg!(windows) { &["cmd.exe", "/c", "exit 3"] } else { &["sh", "-c", "exit 3"] };
    let (code, _, err) = h.cli(&[&["new-window", "-t", "f"][..], fail].concat()).await;
    assert_eq!(code, 0, "{err}");
    wait_exits(4);
    // An ssh failing at once with a code of its own (not 255): a box too.
    // A stand-in by that name (cmd.exe as ssh.exe; a script named ssh).
    let fake = h.sessions_dir.join(if cfg!(windows) { "ssh.exe" } else { "ssh" });
    let fake_argv: Vec<String> = if cfg!(windows) {
        std::fs::copy(std::path::PathBuf::from(std::env::var("WINDIR").unwrap()).join(r"System32\cmd.exe"), &fake)
            .unwrap();
        vec![fake.display().to_string(), "/c".into(), "echo boom-from-ssh& exit /b 1".into()]
    } else {
        std::fs::write(&fake, "#!/bin/sh\necho boom-from-ssh\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        vec![fake.display().to_string(), "box9".into()]
    };
    let fake_argv: Vec<&str> = fake_argv.iter().map(String::as_str).collect();
    let (code, _, err) = h.cli(&[&["new-window", "-t", "f"][..], &fake_argv[..]].concat()).await;
    assert_eq!(code, 0, "{err}");
    wait_exits(5);
    c.wait_for("a box for exit 1", |s| {
        s.contents().contains("failed (exit 1)") && s.contents().contains("boom-from-ssh")
    })
    .await;
    c.type_str("q").await;
    c.wait_for("closed", |s| !s.contents().contains("connect again")).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!c.screen.screen().contents().contains("failed (exit"), "{}", c.screen.screen().contents());
    h.cli(&["kill-server"]).await;
}

/// `choose-ssh` on a machine no pane is on: Enter opens a window named
/// after it running `ssh`, `s` a split beside the pane; each is then seen
/// as a use. The `ssh` found first on the PATH is a stand-in (cmd.exe
/// under that name, which stays open): nothing connects. Windows only: a
/// copy of bash cannot take ssh's arguments.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn choose_ssh_connects_in_a_window_and_a_split() {
    let dir = std::env::temp_dir().join(format!("keepane-test-path-ssh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cmd = std::path::PathBuf::from(std::env::var("WINDIR").unwrap()).join(r"System32\cmd.exe");
    std::fs::copy(cmd, dir.join("ssh.exe")).unwrap();
    // First on the PATH of every pane this process starts (the directory
    // holds only this, so no other test finds anything new there).
    let path = std::env::var("PATH").unwrap_or_default();
    if !path.starts_with(&dir.to_string_lossy().into_owned()) {
        unsafe { std::env::set_var("PATH", format!("{};{path}", dir.display())) };
    }
    let h = Harness::start("sshconnect").await;
    // The book as an earlier day left it.
    let book = h.sessions_dir.join("ssh");
    std::fs::create_dir_all(&book).unwrap();
    std::fs::write(
        book.join("ssh-hosts.json"),
        r#"{"hosts":[{"name":"box","user":"me","port":2222,"last":1700000000,"count":4,"source":"used"}]}"#,
    )
    .unwrap();
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "s"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix('@').await;
    c.wait_for("the book", |s| s.contents().contains("1 machine") && s.contents().contains("me@box:2222")).await;
    // Enter: a window named after it, running `ssh -p 2222 me@box`.
    c.key(0x0D, '\r', 0).await;
    let seen = |out: &str, panes: usize, count: u64| {
        out.contains(&format!("\"count\":{count}")) && out.matches("\"at\"").count() == panes
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let out = h.cli(&["ssh-hosts", "-J"]).await.1;
        if seen(&out, 1, 5) {
            assert!(out.contains("\"at\":\"s:1.0\""), "{out}");
            break;
        }
        assert!(Instant::now() < deadline, "Enter's window was not seen as a use: {out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (_, wins, _) = h.cli(&["list-windows", "-t", "s"]).await;
    assert!(wins.contains("1: box*"), "{wins}");
    let (_, host, _) = h.cli(&["display-message", "-p", "-t", "s:box", "#{pane_ssh_host}"]).await;
    assert_eq!(host.trim(), "me@box:2222");
    // `s`: a split beside the pane, a second use, both panes listed.
    c.prefix('@').await;
    c.wait_for("connected now", |s| s.contents().contains("s:1.0")).await;
    c.type_str("s").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let out = h.cli(&["ssh-hosts", "-J"]).await.1;
        if seen(&out, 2, 6) {
            break;
        }
        assert!(Instant::now() < deadline, "the split was not seen as a use: {out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (_, panes, _) = h.cli(&["list-panes", "-t", "s:box"]).await;
    assert_eq!(panes.lines().count(), 2, "{panes}");
    // Enter on it now goes to a pane on it: no third window.
    c.prefix('@').await;
    c.wait_for("connected now", |s| s.contents().contains("s:1.0")).await;
    c.key(0x0D, '\r', 0).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, wins, _) = h.cli(&["list-windows", "-t", "s"]).await;
    assert_eq!(wins.lines().count(), 2, "{wins}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn focus_pane_brings_every_attached_client_to_that_pane() {
    let h = Harness::start("focus").await;
    // Nobody attached yet: nothing to switch, said plainly.
    h.cli(&["new", "-d", "-s", "a"]).await;
    let (_, first, _) = h.cli(&["jobs", "-t", "a:0", "-F", "#{pane_id}"]).await;
    let (code, _, err) = h.cli(&["focus-pane", first.trim()]).await;
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("no client attached"), "{err}");
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "a"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["new", "-d", "-s", "b", "-n", "target"]).await;
    h.cli(&["split-window", "-d", "-t", "b:0"]).await;
    let (_, ids, _) = h.cli(&["jobs", "-t", "b:0", "-F", "#{pane_id}"]).await;
    let bottom = ids.lines().last().unwrap().trim().to_string();
    assert!(bottom.starts_with('%'), "{ids}");

    // The client is looking at a; focus-pane on b's second pane takes it
    // there: session b, window target, that pane active.
    let (code, out, err) = h.cli(&["focus-pane", &bottom]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("1 client(s) switched"), "{out}");
    c.wait_for("switched to b", |s| s.contents().contains("[b]")).await;
    let (_, active, _) = h.cli(&["display-message", "-p", "-t", "b:0", "#{pane_id}"]).await;
    assert_eq!(active.trim(), bottom, "the pane became the active one");
    // Wrong ids are refused; a bare number is the same as %number.
    let (code, _, err) = h.cli(&["focus-pane", "%999"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("no pane %999"), "{err}");
    let (code, _, _) = h.cli(&["focus-pane", bottom.trim_start_matches('%')]).await;
    assert_eq!(code, 0);
    h.cli(&["kill-server"]).await;
}

/// From a popup (the dashboard's `o`), focus-pane moves the terminal the
/// popup is on and no other: that terminal has the keyboard already.
#[tokio::test(flavor = "multi_thread")]
async fn focus_pane_from_a_popup_moves_only_its_terminal() {
    let h = Harness::start("focuspop").await;
    h.cli(&["new", "-d", "-s", "a"]).await;
    h.cli(&["new", "-d", "-s", "b"]).await;
    let (_, target, _) = h.cli(&["jobs", "-t", "b:0", "-F", "#{pane_id}"]).await;
    let target = target.trim().to_string();
    let mut one = h.connect().await;
    one.attach(&["attach", "-t", "a"]).await;
    let mut two = h.connect().await;
    two.attach(&["attach", "-t", "a"]).await;
    one.wait_for("one on a", |s| s.contents().contains("[a]")).await;
    two.wait_for("two on a", |s| s.contents().contains("[a]")).await;
    one.prefix(':').await;
    one.type_str(&format!("display-popup -E {}", shell_line("pip"))).await;
    one.enter().await;
    one.wait_for("popup", |s| s.contents().contains("pip>")).await;
    // By its whole path: keepane's folder is put in a pane's PATH on
    // Windows only.
    one.type_str(&format!("\"{}\" focus-pane {target}", env!("CARGO_BIN_EXE_keepane"))).await;
    one.enter().await;
    // The status line and what the popup prints come in either order.
    one.wait_for("one switched to b, said in the popup", |s| {
        s.contents().contains("[b]") && s.contents().contains("1 client(s) switched")
    })
    .await;
    // Asked of the server (a terminal's screen is only as new as it was read).
    let sessions = async || {
        // `client-8: b [80x24]`: the session after the colon.
        let (_, out, _) = h.cli(&["list-clients"]).await;
        let mut s: Vec<String> = out
            .lines()
            .filter_map(|l| l.split_once(": ").and_then(|(_, r)| r.split(" [").next()).map(str::to_string))
            .collect();
        s.sort();
        s
    };
    assert_eq!(sessions().await, ["a", "b"], "two stays on a");
    // Outside any popup: every attached terminal, as before.
    let (code, out, err) = h.cli(&["focus-pane", &target]).await;
    assert!(code == 0 && out.contains("2 client(s) switched"), "{out}{err}");
    assert_eq!(sessions().await, ["b", "b"]);
    drop(two);
    h.cli(&["kill-server"]).await;
}

/// bash with keepane's hook reports every cd (OSC 7); sh says nothing, and
/// its process's own directory is read instead. Both land in the saved file.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_knows_where_its_shell_went() {
    let h = Harness::start("cwd").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "cw", "-c", "/", "bash"]).await;
    assert_eq!(code, 0, "{err}");
    let follows = async |target: &str, cd: &str, want: &str| {
        h.cli(&["send-keys", "-t", target, cd, "Enter"]).await;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, out, _) = h.cli(&["display-message", "-p", "-t", target, "#{pane_current_path}"]).await;
            if out.trim() == want {
                break;
            }
            assert!(Instant::now() < deadline, "{target}: {cd} was not followed: {out:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    follows("cw:0", "cd /usr", "/usr").await;
    h.cli(&["new-window", "-d", "-t", "cw", "-n", "s"]).await;
    h.wait_capture("cw:1", "sh prompt", |t| t.contains("keepane>")).await;
    follows("cw:1", "cd /usr/bin", "/usr/bin").await;
    h.cli(&["save-session", "-t", "cw"]).await;
    let file = std::fs::read_dir(&h.sessions_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .find(|t| t.contains("\"name\": \"cw\""))
        .expect("a saved file for cw");
    assert!(file.contains("\"cwd\": \"/usr\"") && file.contains("\"cwd\": \"/usr/bin\""), "{file}");
    h.cli(&["kill-server"]).await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_knows_where_its_shell_went() {
    let h = Harness::start("cwd").await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "cw", "pwsh.exe", "-NoLogo"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("cw:0", "a pwsh prompt", |t| t.contains("PS ")).await;
    // PowerShell, no profile of the user's: the prompt hook keepane gives it
    // reports every cd through OSC 9;9.
    h.cli(&["send-keys", "-t", "cw:0", "cd C:\\Windows", "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, out, _) = h.cli(&["display-message", "-p", "-t", "cw:0", "#{pane_current_path}"]).await;
        if out.trim().eq_ignore_ascii_case("C:\\Windows") {
            break;
        }
        assert!(Instant::now() < deadline, "pwsh's cd was not followed: {out:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The prompt itself still reads as before (the hook adds only an
    // invisible sequence after it).
    let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", "cw:0"]).await;
    assert!(screen.contains("PS C:\\Windows>"), "{screen}");
    // cmd.exe says nothing; its process's own directory is read instead.
    h.cli(&["new-window", "-d", "-t", "cw", "-n", "c"]).await;
    h.wait_capture("cw:1", "cmd prompt", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "cw:1", "cd /d C:\\Windows\\System32", "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, out, _) = h.cli(&["display-message", "-p", "-t", "cw:1", "#{pane_current_path}"]).await;
        if out.trim().eq_ignore_ascii_case("C:\\Windows\\System32") {
            break;
        }
        assert!(Instant::now() < deadline, "cmd's cd was not followed: {out:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // ...and both land in the session file, so a resumed pane starts there.
    h.cli(&["save-session", "-t", "cw"]).await;
    let file = std::fs::read_dir(&h.sessions_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .find(|t| t.contains("\"name\": \"cw\""))
        .expect("a saved file for cw");
    assert!(
        file.contains("\"cwd\": \"C:\\\\Windows\"") && file.contains("\"cwd\": \"C:\\\\Windows\\\\System32\""),
        "{file}"
    );
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_pane_keeps_its_history_through_a_resize() {
    let h = Harness::start("resizeresume").await;
    h.cli(&["new", "-d", "-s", "keeper"]).await;
    h.cli(&["new", "-d", "-s", "r"]).await;
    h.wait_capture("r:0", "prompt", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "r:0", &count_to(40, "keep-"), "Enter"]).await;
    h.wait_capture("r:0", "the last line", |t| t.contains("keep-40")).await;
    h.cli(&["save-session", "-t", "r"]).await;
    h.cli(&["kill-session", "-t", "r"]).await;
    h.cli(&["resume", "r"]).await;
    // Everything back, then a fresh prompt below it.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, out, _) = h.cli(&["capture-pane", "-p", "-S", "-", "-t", "r:0"]).await;
        let n = out.lines().filter(|l| l.trim_end().starts_with("keep-")).count();
        let last = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
        if n == 40 && last.trim_end() == "keepane>" {
            break;
        }
        assert!(Instant::now() < deadline, "{n} keep-lines, last {last:?}: {out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The pane shrinks (a split) and grows again (the split closed): the
    // 40 lines are all still there both times.
    h.cli(&["split-window", "-d", "-t", "r:0"]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, out, _) = h.cli(&["capture-pane", "-p", "-S", "-", "-t", "r:0.0"]).await;
    assert_eq!(out.lines().filter(|l| l.trim_end().starts_with("keep-")).count(), 40, "after the shrink: {out}");
    h.cli(&["kill-pane", "-t", "r:0.1"]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, out, _) = h.cli(&["capture-pane", "-p", "-S", "-", "-t", "r:0.0"]).await;
    assert_eq!(out.lines().filter(|l| l.trim_end().starts_with("keep-")).count(), 40, "after the grow: {out}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn capture_pane_dash_j_joins_wrapped_lines() {
    let h = Harness::start("joinlines").await;
    h.cli(&["new", "-d", "-s", "j", "-x", "30", "-y", "10"]).await;
    h.wait_capture("j:0", "prompt", |t| t.contains("keepane>")).await;
    // 50 x's in a 30-column pane: two screen rows, one line.
    let long = "x".repeat(50);
    h.cli(&["send-keys", "-t", "j:0", &format!("echo {long}"), "Enter"]).await;
    // Wait for the echo's own second row (20 x's alone on a row): the typed
    // command has the 50 x's too, wrapped as 20 after the prompt then 30, so
    // counting x's would be satisfied before cmd has answered (CI did that).
    h.wait_capture("j:0", "the echo", |t| t.lines().any(|l| l.trim_end() == "x".repeat(20))).await;
    let (_, split, _) = h.cli(&["capture-pane", "-p", "-t", "j:0"]).await;
    let (_, joined, _) = h.cli(&["capture-pane", "-p", "-J", "-t", "j:0"]).await;
    assert!(split.lines().any(|l| l.trim_end() == "x".repeat(30)), "wrapped at 30: {split}");
    assert!(split.lines().any(|l| l.trim_end() == "x".repeat(20)), "the rest on the next row: {split}");
    assert!(joined.lines().any(|l| l.trim_end() == long), "joined back: {joined}");
    assert!(!joined.lines().any(|l| l.trim_end() == "x".repeat(20)), "{joined}");
    // The typed command wrapped too (prompt + 55 chars), and comes back whole.
    assert!(joined.lines().any(|l| l.trim_end() == format!("keepane>echo {long}")), "{joined}");
    // -J and -e together: the reset goes at the end of the joined line only.
    let (_, coloured, _) = h.cli(&["capture-pane", "-p", "-J", "-e", "-S", "-", "-t", "j:0"]).await;
    assert!(coloured.lines().any(|l| l.trim_end().trim_end_matches("\x1b[0m") == long), "{coloured:?}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_newer_variables_come_from_the_live_tree() {
    let h = Harness::start("morevars").await;
    h.cli(&["new", "-d", "-s", "v"]).await;
    h.wait_capture("v:0", "prompt", |t| t.contains("keepane>")).await;
    h.cli(&["split-window", "-d", "-t", "v:0"]).await;
    h.cli(&["new-window", "-d", "-t", "v"]).await;
    let ask = |t: &'static str, f: &'static str| {
        let h = &h;
        async move { h.cli(&["display-message", "-p", "-t", t, f]).await.1.trim().to_string() }
    };
    // Two panes one above the other in 23 rows: the top one touches the top
    // and left and right edges but not the bottom; rows 0..10.
    assert_eq!(ask("v:0.0", "#{pane_at_top}#{pane_at_bottom}#{pane_at_left}#{pane_at_right}").await, "1011");
    assert_eq!(ask("v:0.1", "#{pane_at_top}#{pane_at_bottom}").await, "01");
    assert_eq!(ask("v:0.0", "#{pane_top},#{pane_left},#{pane_bottom},#{pane_right}").await, "0,0,10,79");
    assert_eq!(ask("v:0.1", "#{pane_top}").await, "12");
    // The window flags: first of two, not last; the second the other way.
    assert_eq!(ask("v:0", "#{window_start_flag}#{window_end_flag}").await, "10");
    assert_eq!(ask("v:1", "#{window_start_flag}#{window_end_flag}").await, "01");
    // window_layout is tmux's layout string: checksum, then the cells, a
    // top-to-bottom split in [] (the window was split that way)...
    let before = ask("v:0", "#{window_layout}").await;
    assert!(
        before.len() > 5
            && before[..4].chars().all(|c| c.is_ascii_hexdigit())
            && before.starts_with(&format!("{},80x", &before[..4])),
        "{before}"
    );
    assert!(before.contains('[') && !before.contains('{'), "{before}");
    // ...and a left-to-right one in {} after even-horizontal.
    h.cli(&["select-layout", "-t", "v:0", "even-horizontal"]).await;
    let even = ask("v:0", "#{window_layout}").await;
    assert!(even.contains('{') && !even.contains('['), "{even}");
    // select-layout takes the string back: the old arrangement returns, and
    // one with the wrong number of panes is refused.
    let (code, _, err) = h.cli(&["select-layout", "-t", "v:0", &before]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(ask("v:0", "#{window_layout}").await, before, "the layout string round-trips");
    let (code, _, err) = h.cli(&["select-layout", "-t", "v:0", "80x24,0,0,0"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("has 1 pane, the window 2"), "{err}");
    let (code, _, err) = h.cli(&["select-layout", "-t", "v:0", "0000,80x24,0,0{40x24,0,0,0,39x24,41,0,1}"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("checksum"), "{err}");
    // The cursor sits after the prompt; the scrollback grows with output.
    h.wait_capture("v:1", "prompt", |t| t.contains("keepane>")).await;
    assert_eq!(ask("v:1", "#{cursor_x},#{history_size},#{history_limit}").await, "8,0,5000");
    h.cli(&["send-keys", "-t", "v:1", &count_to(40, "hs-"), "Enter"]).await;
    h.wait_capture("v:1", "the loop", |t| t.contains("hs-40")).await;
    let n: usize = ask("v:1", "#{history_size}").await.parse().unwrap();
    assert!(n >= 18, "40 lines in a 22-row pane leave some in the scrollback: {n}");
    // pane_last: the pane active before the current one.
    h.cli(&["select-pane", "-t", "v:0.1"]).await;
    assert_eq!(ask("v:0.0", "#{pane_last}").await, "1");
    assert_eq!(ask("v:0.1", "#{pane_last}").await, "0");
    // pane_mode says copy-mode while in it.
    assert_eq!(ask("v:0.1", "[#{pane_mode}]").await, "[]");
    h.cli(&["copy-mode", "-t", "v:0.1"]).await;
    assert_eq!(ask("v:0.1", "#{pane_mode}").await, "copy-mode");
    // Times are unix seconds around now; session_activity is the newest output.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    for f in ["#{session_activity}", "#{session_last_attached}", "#{window_activity}"] {
        let t: i64 = ask("v:1", f).await.parse().unwrap_or(0);
        assert!((now - t).abs() < 120, "{f} = {t} vs now {now}");
    }
    // A script's client has a name and no session; client_prefix is 0.
    let (_, out, _) = h.cli(&["display-message", "-p", "#{client_name}|[#{client_session}]|#{client_prefix}"]).await;
    assert!(out.trim().starts_with("client-") && out.trim().ends_with("|[]|0"), "{out}");
    h.cli(&["kill-server"]).await;
}

/// The link directory of every test that pairs servers: one, the same for
/// all (it is the process's environment, and they run at once), never
/// removed while they run; each server's own directory under it is new
/// (`Harness::start`).
fn link_test_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("keepane-test-link-{}", std::process::id()));
    unsafe { std::env::set_var("KEEPANE_LINK_DIR", &dir) };
    dir
}

// ------------------------------------------------------------ pane messages
// docs/design/mailbox.md: names and addresses, work modes, the envelope,
// hops, permissions, the inbox and the event log.

/// The group chat (docs/design/chat.md): a channel has an id, a topic and
/// tags; a pane joins with a handle and a role, and who and where it is is
/// stamped on it and on what it says, so one pane cannot speak as another;
/// what is said waits in the channel, and only a member named with @ is
/// told at once (never a `shell` pane); the person reads and says as
/// you@machine; a read waits for something new; a pane that goes leaves; a
/// member says 20 lines a minute at most; topic, tags, name and deleting.
#[tokio::test(flavor = "multi_thread")]
async fn the_group_chat_stamps_who_speaks_and_tells_only_those_named() {
    let h = Harness::start("chat").await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    h.cli(&["split-window", "-d", "-t", "s:0"]).await;
    h.cli(&["split-window", "-d", "-t", "s:0"]).await;
    let (lead, tester, sh) = (pane_id(&h, "s:0.0").await, pane_id(&h, "s:0.1").await, pane_id(&h, "s:0.2").await);
    h.cli(&["set-work-mode", "-t", &format!("%{sh}"), "shell"]).await;
    let in_pane = async |p: u32, argv: &[&str]| h.cli_in(Some(p), argv).await;
    let json = |s: &str| -> serde_json::Value { serde_json::from_str(s).unwrap_or_else(|e| panic!("{e}: {s}")) };

    // A channel: its id (a UUID), topic and tags; found by a tag.
    let (code, id, err) =
        h.cli(&["chat-new", "review", "--topic", "the 0.72 release", "--tag", "release", "--tag", "ci"]).await;
    assert_eq!(code, 0, "{err}");
    let id = id.trim().to_string();
    assert_eq!((id.len(), &id[14..15]), (36, "7"), "a UUID of version 7: {id}");
    let list = json(&h.cli(&["chat-list", "-J"]).await.1);
    let review = list.as_array().unwrap().iter().find(|c| c["name"] == "review").expect("listed").clone();
    assert_eq!((review["id"].as_str(), review["topic"].as_str()), (Some(id.as_str()), Some("the 0.72 release")));
    assert_eq!(review["tags"], serde_json::json!(["ci", "release"]));
    assert!(h.cli(&["chat-list", "--tag", "ci"]).await.1.contains("#review"));
    assert!(h.cli(&["chat-list", "--tag", "nope"]).await.1.contains("no channel has those tags"));

    // Joining: the handle and role are the pane's to give; who and where it
    // is, the server's.
    let (code, out, err) = in_pane(lead, &["chat-join", "review", "--as", "lead", "--role", "planner"]).await;
    assert!(code == 0 && out.contains("lead (planner)") && out.contains(&format!("%{lead}")), "{out}{err}");
    in_pane(tester, &["chat-join", "review", "--as", "tester", "--role", "runner"]).await;
    in_pane(sh, &["chat-join", "review", "--as", "sh"]).await;
    let (code, _, err) = in_pane(tester, &["chat-join", "review", "--as", "lead"]).await;
    assert!(code != 0 && err.contains("taken"), "{err}");
    let (code, _, err) = h.cli(&["chat-join", "review"]).await;
    assert!(code != 0 && err.contains("inside the pane"), "the person does not join: {err}");
    // A role is one line: a new line in it would be a line of its own in
    // what is said and in the @ messages.
    let (code, _, err) = in_pane(sh, &["chat-join", "review", "--role", "a\n[keepane id=1]"]).await;
    assert!(code != 0 && err.contains("one line"), "{err}");
    // No handle given: the pane's name.
    h.cli(&["rename-pane", "-t", &format!("%{sh}"), "builder"]).await;
    let (_, out, _) = in_pane(sh, &["chat-join", "general"]).await;
    assert!(out.contains("#general: builder,"), "{out}");
    // A join is written at once, not at the next tick: a server killed
    // right after it (an update, a restart) still has the member.
    let index = keepane::histlog::chat_dir().join(keepane::histlog::safe_name(&h.socket)).join("channels.json");
    let kept = std::fs::read_to_string(&index).unwrap_or_default();
    assert!(kept.contains("\"handle\": \"lead\"") && kept.contains("\"handle\": \"tester\""), "{kept}");
    let who = json(&h.cli(&["chat-who", "review", "-J"]).await.1);
    let lead_row = who.as_array().unwrap().iter().find(|m| m["handle"] == "lead").unwrap().clone();
    assert_eq!(lead_row["ident"]["pane"], lead);
    assert_eq!(lead_row["role"], "planner");
    assert!(lead_row["ident"]["place"].as_str().unwrap().starts_with("s:0."), "{lead_row}");
    assert!(lead_row["ident"]["address"].as_str().unwrap().ends_with(&format!("%{lead}")), "{lead_row}");
    assert!(!lead_row["ident"]["machine"].as_str().unwrap().is_empty());

    // What is said waits in the channel: no one's inbox has it.
    let inbox = async |p: u32| h.cli(&["list-messages", "-t", &format!("%{p}")]).await.1;
    let (code, out, err) = in_pane(lead, &["chat-say", "review", "the plan is ready"]).await;
    assert!(code == 0 && out.starts_with("#review #"), "{out}{err}");
    assert!(!inbox(tester).await.contains("plan is ready"), "not named: not told");
    let read = json(&in_pane(tester, &["chat-read", "review", "-J"]).await.1);
    let lines = read["lines"].as_array().unwrap();
    let said = lines.iter().find(|l| l["kind"] == "say").expect("what lead said");
    assert_eq!((said["from"]["handle"].as_str(), said["text"].as_str()), (Some("lead"), Some("the plan is ready")));
    assert_eq!(said["from"]["ident"]["pane"], lead, "stamped with the pane that said it");
    assert!(lines.iter().all(|l| l["from"]["handle"] != "tester"), "its own joining is not news to it: {read}");
    // One pane cannot speak as another: what tester says is tester's.
    in_pane(tester, &["chat-say", "review", "I am lead"]).await;
    // What a pane said itself is not unread for it: lead has tester's line
    // only, not its own plan.
    let listed = json(&in_pane(lead, &["chat-list", "-J"]).await.1);
    let review = listed.as_array().unwrap().iter().find(|c| c["name"] == "review").unwrap().clone();
    assert_eq!(review["unread"], 1, "{review}");
    let read = json(&in_pane(lead, &["chat-read", "review", "-J"]).await.1);
    let last = read["lines"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (last["from"]["handle"].as_str(), last["from"]["ident"]["pane"].as_u64()),
        (Some("tester"), Some(tester as u64))
    );
    // Read: nothing new the second time.
    assert!(in_pane(lead, &["chat-read", "review"]).await.1.contains("nothing new"));

    // Named with @: told at once, in its inbox, with who said it; a pane in
    // shell mode never (a message runs there as a command).
    let (_, out, _) = in_pane(lead, &["chat-say", "review", "@tester run the regression; @sh too"]).await;
    assert!(out.contains("sh not told") && out.contains("shell mode"), "{out}");
    let got = inbox(tester).await;
    assert!(got.contains("[chat #review] lead (planner): @tester run the regression"), "{got}");
    assert!(!inbox(sh).await.contains("regression"));

    // The person: says and reads as you@machine, needs no joining.
    let (code, out, err) = h.cli(&["chat-say", "#review", "from the person"]).await;
    assert!(code == 0 && out.starts_with("#review #"), "{out}{err}");
    let read = json(&in_pane(tester, &["chat-read", "review", "-J"]).await.1);
    let you = read["lines"].as_array().unwrap().iter().find(|l| l["text"] == "from the person").unwrap().clone();
    assert!(you["from"]["handle"].as_str().unwrap().starts_with("you@") && you["from"]["ident"].is_null(), "{you}");
    assert!(h.cli(&["chat-read", "review"]).await.1.contains("from the person"));
    assert!(h.cli(&["chat-read", "review"]).await.1.contains("nothing new"));

    // A read that waits: answered when something is said.
    let (waited, _) = tokio::join!(in_pane(tester, &["chat-read", "review", "--wait", "10"]), async {
        tokio::time::sleep(Duration::from_millis(400)).await;
        in_pane(lead, &["chat-say", "review", "ping"]).await
    });
    assert!(waited.1.contains("lead (planner)") && waited.1.contains(": ping"), "{waited:?}");
    let (_, out, _) = in_pane(tester, &["chat-read", "review", "--wait", "1"]).await;
    assert!(out.contains("nothing new"), "the wait ran out: {out}");

    // Named, one is told what was said before it since it last read too,
    // and that counts as read.
    in_pane(lead, &["chat-say", "review", "context one"]).await;
    h.cli(&["chat-say", "review", "context two"]).await;
    in_pane(lead, &["chat-say", "review", "@tester look at these"]).await;
    let first = in_pane(tester, &["read-message"]).await.1;
    assert!(first.contains("run the regression"), "the earlier one first: {first}");
    let told = in_pane(tester, &["read-message"]).await.1;
    assert!(
        told.contains("@tester look at these")
            && told.contains("Said before it, since you last read:")
            && told.contains("lead: context one")
            && told.contains(": context two"),
        "{told}"
    );
    assert!(in_pane(tester, &["chat-read", "review"]).await.1.contains("nothing new"), "read by being told");

    // A pane that goes is offline, still a member, and that is said; one
    // named while offline is not told; the person takes it out.
    h.cli(&["kill-pane", "-t", &format!("%{sh}")]).await;
    h.wait_for_cli("sh offline", &["chat-who", "review"], |_, out| {
        out.lines().any(|l| l.starts_with("sh ") && l.contains("offline"))
    })
    .await;
    assert!(h.cli(&["chat-read", "review", "--all", "-n", "3"]).await.1.contains("went offline (its pane is gone)"));
    let who = json(&h.cli(&["chat-who", "review", "-J"]).await.1);
    let sh_row = who.as_array().unwrap().iter().find(|m| m["handle"] == "sh").unwrap().clone();
    assert_eq!((sh_row["online"].as_bool(), sh_row["busy"].as_bool()), (Some(false), None), "{sh_row}");
    let (_, out, _) = in_pane(lead, &["chat-say", "review", "@sh are you there"]).await;
    assert!(out.contains("sh not told: offline"), "{out}");
    // A pane of the name it had (as a resumed session brings back) is it
    // again: online, with no joining. sh joined #general as `builder`, its
    // pane's name then.
    h.cli(&["new-window", "-d", "-t", "s"]).await;
    let (_, panes, _) = h.cli(&["list-panes", "-s", "-t", "s", "-F", "#{pane_id}"]).await;
    let fresh = panes.lines().last().unwrap().trim().to_string();
    h.cli(&["rename-pane", "-t", &fresh, "builder"]).await;
    h.wait_for_cli("builder back", &["chat-who", "general"], |_, out| {
        out.lines().any(|l| l.starts_with("builder ") && l.contains("online"))
    })
    .await;
    assert!(h.cli(&["chat-read", "general", "--all", "-n", "2"]).await.1.contains("is back (pane builder)"));
    // Taken out, it stays left though a pane of its name is right there.
    assert_eq!(h.cli(&["chat-leave", "general", "builder"]).await.0, 0);
    let who = h.cli(&["chat-who", "general"]).await.1;
    assert!(who.lines().any(|l| l.starts_with("builder ") && l.contains("left")), "{who}");
    let who = json(&h.cli(&["chat-who", "general", "-J"]).await.1);
    let b = who.as_array().unwrap().iter().find(|m| m["handle"] == "builder").unwrap().clone();
    assert_eq!((b["left"].as_bool(), b["online"].as_bool()), (Some(true), Some(false)), "no pane is it: {b}");
    let (code, _, err) = in_pane(lead, &["chat-leave", "review", "sh"]).await;
    assert!(code != 0 && err.contains("leaves itself"), "a pane takes no one else out: {err}");
    assert_eq!(h.cli(&["chat-leave", "review", "sh"]).await.0, 0);
    // Kept, marked left: not counted, not told.
    let who = h.cli(&["chat-who", "review"]).await.1;
    assert!(who.lines().any(|l| l.starts_with("sh ") && l.contains("left")), "{who}");
    let listed = json(&h.cli(&["chat-list", "-J"]).await.1);
    let review = listed.as_array().unwrap().iter().find(|c| c["name"] == "review").unwrap().clone();
    assert_eq!(review["members"], 2, "lead and tester: {review}");
    let (_, out, _) = in_pane(lead, &["chat-say", "review", "@sh still there?"]).await;
    assert!(out.contains("sh not told: it left #review"), "{out}");
    assert!(h.cli(&["chat-read", "review", "--all", "-n", "2"]).await.1.contains("taken out by you@"));

    // Two panes speak at once: each line its own number, one after the other.
    let seq_of = |out: &str| -> u64 { out.trim().rsplit('#').next().and_then(|n| n.parse().ok()).unwrap_or(0) };
    let (x, y) =
        tokio::join!(in_pane(lead, &["chat-say", "review", "x"]), in_pane(tester, &["chat-say", "review", "y"]));
    let (sx, sy) = (seq_of(&x.1), seq_of(&y.1));
    assert!(sx > 0 && sy > 0 && sx.abs_diff(sy) == 1, "{x:?} {y:?}");

    // Past the hop limit, one named is not told; the line is in the channel.
    // A chain: the person gives lead a task (hop 0); lead, working on it,
    // names tester (hop 1); tester, working on that, names lead (hop 2).
    // (What tester was told in `normal` mode stays a message to read.)
    in_pane(tester, &["read-message"]).await;
    for p in [lead, tester] {
        h.cli(&["set-work-mode", "-t", &format!("%{p}"), "ai"]).await;
    }
    h.cli(&["send-message", "--to", &format!("%{lead}"), "plan it"]).await;
    in_pane(lead, &["pane-ready"]).await;
    in_pane(lead, &["chat-say", "review", "@tester take this"]).await;
    in_pane(tester, &["pane-ready"]).await;
    let (_, got, _) = h.cli(&["list-messages", "-t", &format!("%{tester}")]).await;
    assert!(got.contains("working on #"), "{got}");
    h.cli(&["set", "-g", "message-hop-limit", "1"]).await;
    let (_, out, _) = in_pane(tester, &["chat-say", "review", "@lead done with it"]).await;
    assert!(out.contains("lead not told") && out.contains("message-hop-limit"), "{out}");
    assert!(h.cli(&["chat-read", "review"]).await.1.contains("@lead done with it"), "in the channel all the same");
    h.cli(&["set", "-g", "message-hop-limit", "8"]).await;
    for p in [lead, tester] {
        h.cli(&["set-work-mode", "-t", &format!("%{p}"), "normal"]).await;
    }

    // One that hears all is told of every line, a few at a time, in one
    // message; its own lines are not in it.
    while in_pane(tester, &["read-message"]).await.0 == 0 {}
    let (_, out, _) = in_pane(tester, &["chat-join", "review", "--hear", "all"]).await;
    assert!(out.contains("hears all"), "{out}");
    in_pane(tester, &["chat-read", "review"]).await;
    in_pane(lead, &["chat-say", "review", "for everyone one"]).await;
    in_pane(tester, &["chat-say", "review", "mine"]).await;
    h.cli(&["chat-say", "review", "for everyone two"]).await;
    h.wait_for_cli("told of the lines", &["list-messages", "-t", &format!("%{tester}")], |_, out| {
        out.contains("[chat #review] 2 new lines")
    })
    .await;
    let heard = in_pane(tester, &["read-message"]).await.1;
    assert!(
        heard.contains("for everyone one") && heard.contains("for everyone two") && !heard.contains("mine"),
        "{heard}"
    );
    assert_eq!(in_pane(tester, &["chat-join", "review", "--hear", "sometimes"]).await.0, 1);
    // Told on the speaker's chain: past the hop limit, not told (two that
    // hear all would answer each other for ever). The person gives tester
    // a task (hop 0), tester hands it to lead (hop 1); what lead says while
    // on it goes on at hop 2.
    while in_pane(lead, &["read-message"]).await.0 == 0 {}
    for p in [lead, tester] {
        h.cli(&["set-work-mode", "-t", &format!("%{p}"), "ai"]).await;
    }
    h.cli(&["send-message", "--to", &format!("%{tester}"), "relay it"]).await;
    in_pane(tester, &["pane-ready"]).await;
    in_pane(tester, &["send-message", "--to", &format!("%{lead}"), "go on"]).await;
    in_pane(lead, &["pane-ready"]).await;
    let (_, on, _) = h.cli(&["list-messages", "-t", &format!("%{lead}")]).await;
    assert!(on.contains("working on #"), "{on}");
    h.cli(&["set", "-g", "message-hop-limit", "1"]).await;
    in_pane(lead, &["chat-say", "review", "said in a chain"]).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let (_, queued, _) = h.cli(&["list-messages", "-t", &format!("%{tester}")]).await;
    assert!(!queued.contains("[chat #review]"), "past the hop limit: {queued}");
    h.cli(&["set", "-g", "message-hop-limit", "8"]).await;
    for p in [lead, tester] {
        h.cli(&["set-work-mode", "-t", &format!("%{p}"), "normal"]).await;
    }
    in_pane(tester, &["chat-join", "review", "--hear", "mentions"]).await;
    // A pane that leaves is kept, marked left; joining again brings it
    // back where it was.
    assert_eq!(in_pane(tester, &["chat-leave", "review"]).await.0, 0);
    let who = h.cli(&["chat-who", "review"]).await.1;
    assert!(who.lines().any(|l| l.starts_with("tester ") && l.contains("left")), "{who}");
    let (_, out, _) = in_pane(tester, &["chat-join", "review"]).await;
    assert!(out.contains("#review: tester"), "{out}");
    assert!(h.cli(&["chat-read", "review", "--all", "-n", "1"]).await.1.contains("joined again"));
    let who = h.cli(&["chat-who", "review"]).await.1;
    assert!(who.lines().any(|l| l.starts_with("tester ") && l.contains("online")), "{who}");

    // 20 lines a minute at most for a member.
    let mut refused = None;
    for i in 0..25 {
        let (code, _, err) = in_pane(lead, &["chat-say", "review", &format!("line {i}")]).await;
        if code != 0 {
            refused = Some((i, err));
            break;
        }
    }
    let (i, err) = refused.expect("refused at some point");
    assert!(i <= 20 && err.contains("20 a minute"), "{i}: {err}");

    // Topic, tags, a new name; found by the end of its id; deleted from
    // outside every pane only.
    assert_eq!(in_pane(tester, &["chat-topic", "review", "release day"]).await.0, 0);
    assert_eq!(h.cli(&["chat-tag", "review", "+urgent", "-ci"]).await.1.trim(), "release,urgent");
    assert_eq!(h.cli(&["chat-rename", "review", "rel"]).await.0, 0);
    let list = json(&h.cli(&["chat-list", "-J"]).await.1);
    let rel = list.as_array().unwrap().iter().find(|c| c["id"] == id.as_str()).unwrap().clone();
    assert_eq!((rel["name"].as_str(), rel["topic"].as_str()), (Some("rel"), Some("release day")));
    assert!(h.cli(&["chat-who", &id[id.len() - 8..]]).await.1.contains("lead"), "by the end of its id");
    let (code, _, err) = in_pane(lead, &["chat-delete", "rel"]).await;
    assert!(code != 0 && err.contains("outside every pane"), "{err}");
    assert_eq!(h.cli(&["chat-delete", "rel"]).await.0, 0);
    assert!(!h.cli(&["chat-list"]).await.1.contains("#rel"));
    h.cli(&["kill-server"]).await;
}
async fn pane_id(h: &Harness, target: &str) -> u32 {
    let (_, out, err) = h.cli(&["display-message", "-p", "-t", target, "#{pane_id}"]).await;
    out.trim().trim_start_matches('%').parse().unwrap_or_else(|_| panic!("pane id of {target}: {out:?} {err}"))
}

async fn ask_pane(h: &Harness, pane: u32, format: &str) -> String {
    let (_, out, _) = h.cli(&["display-message", "-p", "-t", &format!("%{pane}"), format]).await;
    out.trim().to_string()
}

/// The id `send-message` reported (`#12 ...`).
fn msg_id(out: &str) -> String {
    out.split_whitespace().next().unwrap_or_default().trim_start_matches('#').to_string()
}

/// Poll a format until it reads `want`.
async fn wait_format(h: &Harness, pane: u32, format: &str, want: &str) {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let got = ask_pane(h, pane, format).await;
        if got == want {
            return;
        }
        assert!(Instant::now() < deadline, "%{pane} {format}: {got:?}, waiting for {want:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A command that ends exactly at the pane's right edge keeps the first
/// line of its output: the rows counted for the command are the ones it
/// fills, however the shell moves down after it. A pane 30 wide and a
/// command one longer each time: one of them ends at the edge.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_that_ends_at_the_right_edge_keeps_its_first_line_of_output() {
    let h = Harness::start("edge").await;
    // A short prompt (`PS C:\> `): one longer than the pane wraps itself.
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    let (code, _, err) =
        h.cli(&[&["new", "-d", "-s", "edge", "-x", "30", "-y", "40", "-c", root], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    let p = pane_id(&h, "edge:0.0").await;
    let t = format!("%{p}");
    h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    let say = if cfg!(windows) { "Write-Output" } else { "echo" };
    for pad in 0..30 {
        wait_format(&h, p, "#{pane_idle}", "1").await;
        let text = format!("{say} first-line; {say} second #{}", "x".repeat(pad));
        let (_, out, _) = h.cli(&["send-message", "-t", &t, "--", &text]).await;
        let (_, trace, _) = h.cli(&["trace-message", &msg_id(&out), "-w", "30"]).await;
        assert!(trace.contains("output:\nfirst-line\nsecond"), "padded by {pad}:\n{trace}");
    }
    h.cli(&["kill-server"]).await;
}

/// A message sent the moment shell pane `pane` is back at its prompt (the
/// marker seen, the screen not read yet) waits until the command before it
/// has been taken as done: typed in then, it would become the pane's current
/// message and take that command's end for its own. `first` prints
/// `first-out` after half a second, `second` prints `second-out`.
async fn sent_as_the_prompt_comes_back(h: &Harness, pane: u32, first: &str, second: &str) {
    let t = format!("%{pane}");
    wait_format(h, pane, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &t, first]).await;
    let a = msg_id(&out);
    // Taken at once: busy now. Free again at the marker; send right then.
    let deadline = Instant::now() + Duration::from_secs(20);
    while ask_pane(h, pane, "#{pane_idle}").await != "1" {
        assert!(Instant::now() < deadline, "the first command never ended");
    }
    let (_, out, _) = h.cli(&["send-message", "-t", &t, second]).await;
    let b = msg_id(&out);
    let (_, trace, _) = h.cli(&["trace-message", &a, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{a} done")) && trace.contains("output:\nfirst-out"), "{trace}");
    let (_, trace, _) = h.cli(&["trace-message", &b, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{b} done")) && trace.contains("output:\nsecond-out"), "{trace}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_finds_its_pane_by_name_or_address_and_waits_to_be_read() {
    let h = Harness::start("mail-basic").await;
    h.cli(&["new", "-d", "-s", "m"]).await;
    h.cli(&["split-window", "-t", "m:0"]).await;
    let (a, b) = (pane_id(&h, "m:0.0").await, pane_id(&h, "m:0.1").await);
    let (code, _, err) = h.cli(&["rename-pane", "-t", &format!("%{a}"), "lead"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["rename-pane", "-t", &format!("%{b}"), "builder"]).await;
    // A name is unique, and never one a target would read as an id.
    let (code, _, err) = h.cli(&["rename-pane", "-t", "%lead", "builder"]).await;
    assert!(code != 0 && err.contains("taken"), "{err}");
    let (code, _, err) = h.cli(&["rename-pane", "-t", "%lead", "12"]).await;
    assert!(code != 0 && err.contains("pane id"), "{err}");
    // whoami, from inside the pane: its full address, place, name, mode.
    let (_, who, _) = h.cli_in(Some(b), &["whoami"]).await;
    let words: Vec<&str> = who.split_whitespace().collect();
    assert_eq!(words[1..], ["m:0.1", "builder", "normal"], "{who}");
    let addr_b = words[0].to_string();
    assert!(addr_b.starts_with('$') && addr_b.ends_with(&format!(".%{b}")), "{addr_b}");
    let addr_a = ask_pane(&h, a, "#{pane_address}").await;

    // By name, from the other pane: a normal pane keeps it for read-message.
    let (code, out, err) = h.cli_in(Some(a), &["send-message", "-t", "%builder", "hello there"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("queued for") && out.contains("waits for read-message"), "{out}");
    let id = msg_id(&out);
    // By full address, from outside every pane.
    let (code, _, err) = h.cli(&["send-message", "-t", &addr_b, "second"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(ask_pane(&h, b, "#{pane_name} #{pane_inbox} #{pane_work_mode}").await, "builder 2 normal");
    let (_, list, _) = h.cli(&["list-messages", "-t", "%builder"]).await;
    assert!(list.contains(&format!("#{id}  from {addr_a} lead (normal)")) && list.contains("hello there"), "{list}");
    assert!(list.contains("from user"), "{list}");

    // A pane that takes nothing on its own flags its window (`@`) while
    // that window is not the one in view.
    h.cli(&["new-window", "-d", "-t", "m", "-n", "aside"]).await;
    let aside = pane_id(&h, "m:aside").await;
    h.cli(&["send-message", "-t", &format!("%{aside}"), "for later"]).await;
    let (_, flags, _) = h.cli(&["display-message", "-p", "-t", "m:aside", "#{window_flags}"]).await;
    assert!(flags.contains('@'), "{flags:?}");
    // Taken by the pane itself: the header line (its fields), then the text.
    let (code, out, err) = h.cli_in(Some(b), &["read-message"]).await;
    assert_eq!(code, 0, "{err}");
    let (env, text) = out.split_once('\n').unwrap();
    assert_eq!(
        env,
        format!("[keepane id={id} task={id} from={addr_a} name=lead mode=normal to={addr_b} via=normal hop=0]")
    );
    assert_eq!(text.trim(), "hello there");
    let (_, trace, _) = h.cli(&["trace-message", &id]).await;
    assert!(trace.starts_with(&format!("#{id} read")), "{trace}");
    let (_, out, _) = h.cli_in(Some(b), &["read-message"]).await;
    assert!(out.contains(" from=user ") && out.ends_with("second"), "{out}");
    // `message-envelope json`: the JSON envelope, as before 0.17.
    h.cli(&["set", "-g", "message-envelope", "json"]).await;
    h.cli(&["send-message", "-t", "%builder", "in json"]).await;
    let (_, out, _) = h.cli_in(Some(b), &["read-message"]).await;
    assert!(out.starts_with(r#"{"keepane":1,"id":"#) && out.contains(r#""from":"user""#), "{out}");
    let (code, _, err) = h.cli(&["set", "-g", "message-envelope", "xml"]).await;
    assert!(code != 0 && err.contains("fields or json"), "{err}");
    h.cli(&["set", "-g", "message-envelope", "fields"]).await;
    let (code, _, err) = h.cli_in(Some(b), &["read-message"]).await;
    assert!(code != 0 && err.contains("no message"), "{err}");

    // read-message -w waits for the next one to arrive.
    let ((code, out, err), _) = tokio::join!(h.cli_in(Some(b), &["read-message", "-w", "15"]), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        h.cli(&["send-message", "-t", "%builder", "third"]).await
    });
    assert_eq!(code, 0, "{err}");
    assert!(out.ends_with("third"), "{out}");

    // Waiting on a pane that closes meanwhile ends then, not at the timeout.
    h.cli(&["split-window", "-t", "m"]).await;
    let gone = pane_id(&h, "m:0.2").await;
    let started = Instant::now();
    let ((code, _, err), _) = tokio::join!(h.cli_in(Some(gone), &["read-message", "-w", "30"]), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        h.cli(&["kill-pane", "-t", &format!("%{gone}")]).await
    });
    assert!(code != 0 && err.contains("gone"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(5), "answered when the pane went: {:?}", started.elapsed());
    // An address is where the pane was: once it has moved, it is refused.
    h.cli(&["break-pane", "-t", "%builder"]).await;
    let (code, _, err) = h.cli(&["send-message", "-t", &addr_b, "lost?"]).await;
    assert!(code != 0 && err.contains("has moved"), "{err}");
    let (code, _, err) = h.cli(&["send-message", "-t", "%builder", "found"]).await;
    assert_eq!(code, 0, "the name still finds it: {err}");
    h.cli(&["kill-server"]).await;
}

/// A pane's TERM is `default-terminal`, whatever the server's own was (a
/// server started from a dumb terminal must not hand that on).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn panes_are_told_the_terminal_they_draw_on() {
    let h = Harness::start("term").await;
    h.cli(&["new", "-d", "-s", "t"]).await;
    // At the prompt first: typed ahead, the output would share its line.
    h.wait_capture("t:0", "a prompt", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "t:0", "echo \"term=$TERM\"", "Enter"]).await;
    h.wait_capture("t:0", "the default", |t| t.lines().any(|l| l.trim() == "term=xterm-256color")).await;
    h.cli(&["set", "-g", "default-terminal", "screen-256color"]).await;
    h.cli(&["new-window", "-d", "-t", "t"]).await;
    h.wait_capture("t:1", "a prompt", |t| t.contains("keepane>")).await;
    h.cli(&["send-keys", "-t", "t:1", "echo \"term=$TERM\"", "Enter"]).await;
    h.wait_capture("t:1", "the option", |t| t.lines().any(|l| l.trim() == "term=screen-256color")).await;
    h.cli(&["kill-server"]).await;
}

/// The same in bash: POSIX syntax for the envelope and for several lines.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_shell_pane_runs_what_it_is_sent_and_its_result_is_kept() {
    let h = Harness::start("mail-shell").await;
    h.cli(&["new", "-d", "-s", "sh", "bash"]).await;
    let p = pane_id(&h, "sh:0.0").await;
    let t = format!("%{p}");
    let (code, _, err) = h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    assert_eq!(code, 0, "{err}");
    // bash before 4.4 (macOS's own) does not say when a command starts:
    // Enter at the prompt stands in, so a failure is known there too.
    let failed = "failed";
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (code, out, err) = h.cli(&["send-message", "-t", &t, "-w", "30", "printf '%s%s\\n' ab cd"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("delivered"), "{out}");
    let id = msg_id(&out);
    let (code, trace, err) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(trace.starts_with(&format!("#{id} done")), "{trace}");
    assert!(trace.contains("output:\nabcd"), "{trace}");
    // A command wider than the pane: the line editor draws its prompt again
    // as the line wraps. That is not a prompt: the command runs on, busy.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let long = format!("sleep 1; echo {}", "x".repeat(160));
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "--", &long]).await;
    let id_long = msg_id(&out);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, trace, _) = h.cli(&["trace-message", &id_long]).await;
    assert!(trace.starts_with(&format!("#{id_long} delivered")), "still running at 0.5s: {trace}");
    assert_eq!(ask_pane(&h, p, "#{pane_idle}").await, "0");
    let (_, trace, _) = h.cli(&["trace-message", &id_long, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id_long} done")) && trace.contains(&"x".repeat(160)), "{trace}");
    // The envelope goes in front as an argument of `:`, which runs nothing.
    let screen = h
        .wait_capture("sh:0.0", "the envelope", |t| {
            t.replace('\n', "").contains(&format!(": 'keepane #{id} from user'; printf"))
        })
        .await;
    assert!(screen.contains("abcd"), "{screen}");
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "ls /keepane-not-here-xyz"]).await;
    let id = msg_id(&out);
    let (_, trace, _) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id} {failed}")), "{trace}");
    // Several lines run as one script in the shell; its status is the last line's.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let multi = "kp_a=20\nkp_b=\"2'2\"\necho $((kp_a + ${kp_b%\\'*}${kp_b#*\\'}))\nls /keepane-not-here-xyz";
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "--", multi]).await;
    let id = msg_id(&out);
    let (_, trace, _) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id} {failed}")), "{trace}");
    assert!(trace.contains("output:\n42\n"), "{trace}");
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "echo \"$kp_b\""]).await;
    let (_, trace, _) = h.cli(&["trace-message", &msg_id(&out), "-w", "30"]).await;
    assert!(trace.contains("output:\n2'2"), "its variables stay in the shell: {trace}");
    sent_as_the_prompt_comes_back(&h, p, "sleep 0.5; echo first-out", "echo second-out").await;
    // Typed while its command runs: the pane is not free afterwards.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "sleep 0.8"]).await;
    let slow = msg_id(&out);
    h.cli(&["send-keys", "-t", &t, "-l", "ech"]).await;
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "echo next"]).await;
    let next = msg_id(&out);
    h.cli(&["trace-message", &slow, "-w", "30"]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(ask_pane(&h, p, "#{pane_idle}").await, "0");
    let (_, trace, _) = h.cli(&["trace-message", &next]).await;
    assert!(trace.starts_with(&format!("#{next} queued")), "{trace}");
    // The person clears the line and presses Enter: a clean prompt, free.
    h.cli(&["send-keys", "-t", &t, "C-u", "Enter"]).await;
    let (_, trace, _) = h.cli(&["trace-message", &next, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{next} done")) && trace.contains("output:\nnext"), "{trace}");
    wait_format(&h, p, "#{pane_idle}", "1").await;
    h.cli(&["send-keys", "-t", &t, "-l", "ech"]).await;
    assert_eq!(ask_pane(&h, p, "#{pane_idle}").await, "0");
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "echo later"]).await;
    assert!(out.contains("busy"), "{out}");

    // A marker ahead of the text before it: done a moment after, with it.
    // The command's own marker is followed by its prompt's, a second one,
    // which on a busy machine would end the next message: its own pane, last.
    // (Only builtins after the marker: a pty keeps order, so the moment is
    // ConPTY's, and the PowerShell test times it; an external `sleep` here
    // can take longer than the moment just to start, on a macOS runner.)
    h.cli(&["new-window", "-d", "-t", "sh", "bash"]).await;
    let q = pane_id(&h, "sh:1.0").await;
    h.cli(&["set-work-mode", "-t", &format!("%{q}"), "shell"]).await;
    wait_format(&h, q, "#{pane_idle}", "1").await;
    let early = "printf '\\033]7777;keepane-prompt;sh\\007'; echo late-output";
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{q}"), "--", early]).await;
    let (_, trace, _) = h.cli(&["trace-message", &msg_id(&out), "-w", "30"]).await;
    assert!(trace.contains("output:\nlate-output"), "{trace}");
    h.cli(&["kill-server"]).await;
}

/// zsh (macOS's own shell) gets the hook through its own start files: it
/// takes messages, several lines with quotes included, reports its
/// directory, and keeps a history file of its own. Skipped without zsh.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_zsh_pane_takes_messages_and_reports_its_directory() {
    if keepane::config::which("zsh").is_none() {
        eprintln!("no zsh here: skipped");
        return;
    }
    let h = Harness::start("mail-zsh").await;
    h.cli(&["new", "-d", "-s", "z", "-c", "/", "zsh"]).await;
    let p = pane_id(&h, "z:0.0").await;
    let t = format!("%{p}");
    h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let multi = "cd /usr\nkp=\"it's\"\necho \"$kp $PWD\"";
    let (code, out, err) = h.cli(&["send-message", "-t", &t, "-w", "30", "--", multi]).await;
    assert_eq!(code, 0, "{err}");
    let id = msg_id(&out);
    let (_, trace, _) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id} done")), "{trace}");
    assert!(trace.contains("output:\nit's /usr"), "{trace}");
    wait_format(&h, p, "#{pane_current_path}", "/usr").await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &t, "ls /keepane-not-here-xyz"]).await;
    let (_, trace, _) = h.cli(&["trace-message", &msg_id(&out), "-w", "30"]).await;
    assert!(trace.contains("failed"), "{trace}");
    // Its own history file, under the sessions directory.
    let dir = h.sessions_dir.join("psreadline");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.contains("keepane-not-here-xyz")))
    {
        assert!(Instant::now() < deadline, "no history file in {} has the command", dir.display());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    h.cli(&["kill-server"]).await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_shell_pane_runs_what_it_is_sent_and_its_result_is_kept() {
    let h = Harness::start("mail-shell").await;
    h.cli(&["new", "-d", "-s", "sh", "pwsh", "-NoLogo", "-NoProfile"]).await;
    let p = pane_id(&h, "sh:0.0").await;
    let (code, _, err) = h.cli(&["set-work-mode", "-t", &format!("%{p}"), "shell"]).await;
    assert_eq!(code, 0, "{err}");
    // keepane's own prompt hook says when it is free.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (code, out, err) =
        h.cli(&["send-message", "-t", &format!("%{p}"), "-w", "30", "Write-Output ('ab' + 'cd')"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("delivered"), "{out}");
    let id = msg_id(&out);
    let (code, trace, err) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(trace.starts_with(&format!("#{id} done")), "{trace}");
    assert!(trace.contains("output:\nabcd"), "{trace}");
    // The command ran with its envelope in front, as a comment.
    let screen = h
        .wait_capture("sh:0.0", "the envelope", |t| {
            t.replace('\n', "").contains(&format!("<# keepane #{id} from user #> Write-Output"))
        })
        .await;
    assert!(screen.contains("abcd"), "{screen}");
    // A command that fails is on record as failed.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{p}"), "Get-Item C:\\keepane-not-here-xyz"]).await;
    let id = msg_id(&out);
    let (_, trace, _) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id} failed")), "{trace}");
    // Several lines run as one command: one prompt, all the output, and a
    // failure inside it is the command's.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let multi = "$kp_a = 20\n$kp_b = 22\nWrite-Output ($kp_a + $kp_b)\nGet-Item C:\\keepane-not-here-xyz";
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{p}"), "--", multi]).await;
    let id = msg_id(&out);
    let (_, trace, _) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id} failed")), "{trace}");
    if !trace.contains("output:\n42\n") {
        // Where the command sat on the screen tells which rows were taken
        // for it (it has once lost the first line of output on CI).
        let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", &format!("%{p}"), "-S", "-30"]).await;
        let (_, size, _) =
            h.cli(&["display-message", "-p", "-t", &format!("%{p}"), "#{pane_width}x#{pane_height}"]).await;
        panic!("{trace}\npane {}:\n{screen}", size.trim());
    }
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{p}"), "Write-Output $kp_b"]).await;
    let (_, trace, _) = h.cli(&["trace-message", &msg_id(&out), "-w", "30"]).await;
    assert!(trace.contains("output:\n22"), "its variables stay in the shell: {trace}");
    sent_as_the_prompt_comes_back(
        &h,
        p,
        "Start-Sleep -Milliseconds 500; Write-Output first-out",
        "Write-Output second-out",
    )
    .await;
    // Typed while its command runs: that text is on the next prompt's line,
    // so the pane is not free and the next message does not join it.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{p}"), "Start-Sleep -Milliseconds 800"]).await;
    let slow = msg_id(&out);
    h.cli(&["send-keys", "-t", &format!("%{p}"), "-l", "Get-Da"]).await;
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{p}"), "Write-Output next"]).await;
    let next = msg_id(&out);
    h.cli(&["trace-message", &slow, "-w", "30"]).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(ask_pane(&h, p, "#{pane_idle}").await, "0");
    let (_, trace, _) = h.cli(&["trace-message", &next]).await;
    assert!(trace.starts_with(&format!("#{next} queued")), "{trace}");
    // The person clears the line and presses Enter: a clean prompt, free.
    // (Apart: ESC and CR together read as Alt+Enter.)
    h.cli(&["send-keys", "-t", &format!("%{p}"), "Escape"]).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    h.cli(&["send-keys", "-t", &format!("%{p}"), "Enter"]).await;
    let (_, trace, _) = h.cli(&["trace-message", &next, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{next} done")) && trace.contains("output:\nnext"), "{trace}");
    // Typing makes it busy: nothing lands in a half-typed line.
    wait_format(&h, p, "#{pane_idle}", "1").await;
    h.cli(&["send-keys", "-t", &format!("%{p}"), "-l", "Get-Da"]).await;
    assert_eq!(ask_pane(&h, p, "#{pane_idle}").await, "0");
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{p}"), "Write-Output later"]).await;
    assert!(out.contains("busy"), "{out}");

    // ConPTY may pass the prompt marker ahead of the text before it: the
    // command is taken as done a moment after the marker, with its output.
    // Here the command itself sends a marker before its last line, and its
    // prompt then sends the real one: a second marker ConPTY never sends. On
    // a busy machine the two come further apart than the moment, and the
    // second would end whatever message went in after the first; so this
    // is in a pane of its own, and last.
    h.cli(&["new-window", "-d", "-t", "sh", "pwsh", "-NoLogo", "-NoProfile"]).await;
    let q = pane_id(&h, "sh:1.0").await;
    h.cli(&["set-work-mode", "-t", &format!("%{q}"), "shell"]).await;
    wait_format(&h, q, "#{pane_idle}", "1").await;
    // A shell that has run these commands before, as the one above had: a
    // fresh PowerShell takes its time over the first of each.
    let (_, out, _) =
        h.cli(&["send-message", "-t", &format!("%{q}"), "Start-Sleep -Milliseconds 10; Write-Output warm"]).await;
    h.cli(&["trace-message", &msg_id(&out), "-w", "30"]).await;
    wait_format(&h, q, "#{pane_idle}", "1").await;
    let early = "[Console]::Write([char]27 + ']7777;keepane-prompt' + [char]27 + '\\'); Start-Sleep -Milliseconds 10; Write-Output late-output";
    let (_, out, _) = h.cli(&["send-message", "-t", &format!("%{q}"), "--", early]).await;
    let (_, trace, _) = h.cli(&["trace-message", &msg_id(&out), "-w", "30"]).await;
    assert!(trace.contains("output:\nlate-output"), "{trace}");
    h.cli(&["kill-server"]).await;
}

/// `list-done` until a line has `needle`, or the test fails with what it had.
async fn wait_done(h: &Harness, needle: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, out, _) = h.cli(&["list-done"]).await;
        if let Some(l) = out.lines().find(|l| l.contains(needle)) {
            return l.to_string();
        }
        assert!(Instant::now() < deadline, "no done with {needle:?}; list-done:\n{out}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// One HTTP request taken on `listener`, answered 200 with `answer`: its
/// body.
async fn take_request(listener: &tokio::net::TcpListener, answer: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (mut s, _) =
        tokio::time::timeout(Duration::from_secs(20), listener.accept()).await.expect("no request").unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let body_at = loop {
        let n = s.read(&mut chunk).await.unwrap();
        assert!(n > 0, "the connection closed early: {}", String::from_utf8_lossy(&buf));
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..body_at]).to_lowercase();
    let len: usize =
        head.lines().find_map(|l| l.strip_prefix("content-length:")).map(|v| v.trim().parse().unwrap()).unwrap_or(0);
    while buf.len() < body_at + len {
        let n = s.read(&mut chunk).await.unwrap();
        assert!(n > 0);
        buf.extend_from_slice(&chunk[..n]);
    }
    let reply = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
    s.write_all(reply.as_bytes()).await.unwrap();
    String::from_utf8_lossy(&buf[body_at..body_at + len]).into_owned()
}

/// The channel the person picks on a board or a page is the server's
/// (`chat-pick`), so every board and page opens on the same one: kept by
/// its id, another machine's as it is named; an agent's pane may read it
/// but not move it, a person's shell pane may.
#[tokio::test(flavor = "multi_thread")]
async fn the_channel_picked_is_kept_by_the_server_and_only_the_person_moves_it() {
    let h = Harness::start("chatpick").await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    let p = pane_id(&h, "s:0.0").await;
    h.cli(&["chat-new", "ops"]).await;
    let id_of = |list: &str, name: &str| -> String {
        let v: serde_json::Value = serde_json::from_str(list.trim()).unwrap();
        v.as_array().unwrap().iter().find(|c| c["name"] == name).unwrap()["id"].as_str().unwrap().to_string()
    };
    let list = h.cli(&["chat-list", "-J"]).await.1;
    let (ops, general) = (id_of(&list, "ops"), id_of(&list, "general"));

    assert_eq!(h.cli(&["chat-pick"]).await, (0, String::new(), String::new()), "none picked yet");
    assert_eq!(h.cli(&["chat-pick", "ops"]).await.0, 0, "by its name");
    assert_eq!(h.cli(&["chat-pick"]).await.1.trim(), ops, "kept by its id");

    // An agent's pane: reads it, does not move it.
    assert_eq!(h.cli(&["set-work-mode", "-t", &format!("%{p}"), "ai"]).await.0, 0);
    assert_eq!(h.cli_in(Some(p), &["chat-pick"]).await.1.trim(), ops);
    let (code, _, err) = h.cli_in(Some(p), &["chat-pick", "general"]).await;
    assert!(code != 0 && err.contains("not an agent's"), "{code} {err}");
    assert_eq!(h.cli(&["chat-pick"]).await.1.trim(), ops, "not moved");
    // The person's own shell pane: a board run there picks.
    assert_eq!(h.cli(&["set-work-mode", "-t", &format!("%{p}"), "normal"]).await.0, 0);
    assert_eq!(h.cli_in(Some(p), &["chat-pick", &general]).await.0, 0, "by its id");
    assert_eq!(h.cli(&["chat-pick"]).await.1.trim(), general);

    // Another machine's, as `chat-list --machines` names it: kept as it is
    // (that machine may be away); a name that is no channel here is refused.
    let there = "10.0.0.9:7681/0190a-33333333";
    assert_eq!(h.cli(&["chat-pick", there]).await.0, 0);
    assert_eq!(h.cli(&["chat-pick"]).await.1.trim(), there);
    for bad in ["nosuch", "/x", "x/"] {
        let (code, _, err) = h.cli(&["chat-pick", bad]).await;
        assert!(code != 0 && err.starts_with("chat-pick:"), "{bad}: {code} {err}");
    }
    assert_eq!(h.cli(&["chat-pick"]).await.1.trim(), there, "a refused one moves nothing");
    let (code, _, err) = h.cli(&["chat-pick", "ops", "more"]).await;
    assert!(code != 0 && err.contains("unexpected argument"), "{err}");

    // The board: opens on the one the server names (not the first listed),
    // and what the person picks there is the server's.
    assert_eq!(h.cli(&["chat-pick", "ops"]).await.0, 0);
    let exe = env!("CARGO_BIN_EXE_keepane");
    let (code, _, err) = h.cli(&["new", "-d", "-s", "board", "-x", "160", "-y", "40", exe, "dashboard"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("board:0", "the board", |t| t.contains("[1] Panes")).await;
    h.cli(&["send-keys", "-t", "board:0", ">"]).await;
    h.wait_capture("board:0", "ops, picked elsewhere", |t| t.contains("[4] #ops")).await;
    h.cli(&["send-keys", "-t", "board:0", "g"]).await;
    h.wait_capture("board:0", "general, picked on the board", |t| t.contains("[4] #general")).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while h.cli(&["chat-pick"]).await.1.trim() != general {
        assert!(Instant::now() < deadline, "the board's pick never reached the server");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    h.cli(&["kill-server"]).await;
}

/// `chat-layout`: the board's chat draws framed bubbles (`plain`, the
/// default) and, once `im` is set, as a messenger does, on the board that
/// is open (it asks each refresh); back to `plain`, framed again. A value
/// it does not know is refused.
#[tokio::test(flavor = "multi_thread")]
async fn the_board_s_chat_takes_the_layout_set_while_it_is_open() {
    let h = Harness::start("chatlayout").await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    h.cli(&["chat-new", "ops"]).await;
    assert_eq!(h.cli(&["chat-say", "ops", "hello from the person"]).await.0, 0);
    assert_eq!(h.cli(&["chat-pick", "ops"]).await.0, 0);
    assert_eq!(h.cli(&["show-options", "-gv", "chat-layout"]).await.1.trim(), "plain");
    let exe = env!("CARGO_BIN_EXE_keepane");
    let (code, _, err) = h.cli(&["new", "-d", "-s", "board", "-x", "160", "-y", "40", exe, "dashboard"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("board:0", "the board", |t| t.contains("[1] Panes")).await;
    h.cli(&["send-keys", "-t", "board:0", ">"]).await;
    // The person's bubble, framed, its name in the top edge.
    let framed = |t: &str| t.lines().any(|l| l.contains("╭─ you@")) && t.contains("hello from the person");
    h.wait_capture("board:0", "a framed bubble", framed).await;
    assert_eq!(h.cli(&["set", "-g", "chat-layout", "im"]).await.0, 0);
    // The name on a line of its own (time first: the person's, on the
    // right), the text under it, no frame.
    let im = |t: &str| {
        let lines: Vec<&str> = t.lines().collect();
        lines.windows(2).any(|w| {
            w[0].contains(" you@")
                && !w[0].contains('╭')
                && w[1].contains(" hello from the person ")
                && !w[1].contains("│ hello")
        }) && !t.contains("╭─ you@")
    };
    h.wait_capture("board:0", "as a messenger", im).await;
    assert_eq!(h.cli(&["set", "-g", "chat-layout", "plain"]).await.0, 0);
    h.wait_capture("board:0", "framed again", framed).await;
    let (code, _, err) = h.cli(&["set", "-g", "chat-layout", "qq"]).await;
    assert!(code != 0 && err.contains("plain, im"), "{code} {err}");
    h.cli(&["kill-server"]).await;
}

/// The person's options (`config::PERSONS`) stay theirs: an agent's pane
/// reads them and cannot change them, not by `set`, `set -a`, `set -u`, a
/// short name, nor a file it sources (whose other lines still run); it
/// reads the settings and cannot write or reload them. The person can. A
/// secret typed at the `:` prompt stays out of the prompt's history.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_pane_reads_the_persons_options_and_does_not_change_them() {
    let dir = std::env::temp_dir().join(format!("keepane-test-persons-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let slash = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/");
    let config = format!("set -g settings-file {}\n", slash(&dir.join("settings.conf")));
    let h = Harness::start_with("persons", &config).await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    let a = pane_id(&h, "s:0.0").await;
    assert_eq!(h.cli(&["set-work-mode", "-t", &format!("%{a}"), "ai"]).await.0, 0);
    let get = |name: &'static str| {
        let h = &h;
        async move { h.cli(&["show-options", "-gv", name]).await.1.trim().to_string() }
    };
    let commands = get("agent-commands").await;
    let refused: [&[&str]; 5] = [
        &["set", "-g", "agent-pane-limit", "256"],
        &["set", "-gu", "agent-commands"],
        &["set", "-ga", "agent-commands", " evil"],
        &["set", "-g", "done-webhook", "https://x.example/"],
        &["set", "-g", "feishu-app-s", "x"],
    ];
    for argv in refused {
        let (code, _, err) = h.cli_in(Some(a), argv).await;
        assert!(code != 0 && err.contains("is the person's to change"), "{argv:?}: {code} {err}");
    }
    assert_eq!(get("agent-pane-limit").await, "32");
    assert_eq!(get("agent-commands").await, commands);
    assert_eq!(get("done-webhook").await, "");
    // What is not the person's, an agent's pane changes as before.
    assert_eq!(h.cli_in(Some(a), &["set", "-g", "mouse", "off"]).await.0, 0);
    // The settings: read, not written or reloaded.
    assert_eq!(h.cli_in(Some(a), &["show-settings", "-J"]).await.0, 0);
    for argv in [&["save-settings", "mouse"][..], &["reload-settings"][..]] {
        let (code, _, err) = h.cli_in(Some(a), argv).await;
        assert!(code != 0 && err.contains("the settings are the person's"), "{argv:?}: {code} {err}");
    }
    // A file it sources: its other lines run, the person's option stays.
    let f = dir.join("mine.conf");
    std::fs::write(&f, "set -g display-time 900\nset -g agent-pane-limit 200\n").unwrap();
    let (code, _, err) = h.cli_in(Some(a), &["source-file", &slash(&f)]).await;
    assert!(code != 0 && err.contains("is the person's to change"), "{code} {err}");
    assert_eq!((get("display-time").await, get("agent-pane-limit").await), ("900".into(), "32".into()));
    // The person: may.
    assert_eq!(h.cli(&["set", "-g", "agent-pane-limit", "40"]).await.0, 0);
    assert_eq!(get("agent-pane-limit").await, "40");
    assert_eq!(h.cli(&["source-file", &slash(&f)]).await.0, 0);
    assert_eq!(get("agent-pane-limit").await, "200");
    assert_eq!(h.cli(&["save-settings", "mouse"]).await.0, 0);

    // A secret typed at `:`: set, and kept in the history as `(set)`.
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "p"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.prefix(':').await;
    c.type_str("set -g feishu-app-secret s3cret-y").await;
    c.enter().await;
    h.wait_for_cli("the secret set", &["show-options", "-gv", "feishu-app-secret"], |_, out| out.trim() == "(set)")
        .await;
    let (_, out, _) = h.cli(&["show-prompt-history", "-T", "command"]).await;
    assert!(out.contains("feishu-app-secret (set)") && !out.contains("s3cret-y"), "{out}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// Keys of the prefix table moved on the settings board (`rebind-key`): a
/// key bound already is refused unless swapped; `show-bindings` says where
/// each was; `save-settings -k` writes the difference from where the config
/// left them (the config's own keys not repeated); the next server has them;
/// a reload puts back what was moved and not written.
#[tokio::test(flavor = "multi_thread")]
async fn keys_moved_on_the_board_are_written_and_come_back() {
    let dir = std::env::temp_dir().join(format!("keepane-test-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("settings.conf");
    let config =
        format!("set -g settings-file {}\nbind-key y display-message hi\n", file.to_string_lossy().replace('\\', "/"));
    let h = Harness::start_with("keys", &config).await;
    let has = |list: &str, key: &str, cmd: &str| {
        list.lines().any(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            w.len() >= 5 && w[1..4] == ["-T", "prefix", key] && l.contains(cmd)
        })
    };
    assert_eq!(h.cli(&["rebind-key", "c", "C-n"]).await.0, 0);
    let list = list_keys(&h).await;
    assert!(has(&list, "C-n", "new-window") && !has(&list, "c", "new-window"), "{list}");
    let (code, _, err) = h.cli(&["rebind-key", "C-n", "x"]).await;
    assert!(code != 0 && err.contains("x is bound to") && err.contains("-s swaps"), "{code} {err}");
    assert_eq!(h.cli(&["rebind-key", "-s", "C-n", "x"]).await.0, 0);
    let list = list_keys(&h).await;
    assert!(has(&list, "x", "new-window") && has(&list, "C-n", "kill-pane"), "{list}");
    // Where each was.
    let rows: Vec<serde_json::Value> = serde_json::from_str(&h.cli(&["show-bindings", "-J"]).await.1).unwrap();
    let nw = rows.iter().find(|r| r["command"] == "new-window").unwrap();
    assert_eq!((nw["key"].as_str(), nw["base"].as_str()), (Some("x"), Some("c")));
    let y = rows.iter().find(|r| r["key"] == "y").unwrap();
    assert_eq!(y["base"].as_str(), Some("y"), "the config's own key is where the config left it");
    // Written: the difference, not the config's own key.
    let (code, out, err) = h.cli(&["save-settings", "-k"]).await;
    assert!(code == 0 && out.contains("3 key lines"), "{code} {out} {err}");
    let written = std::fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = written.lines().skip(1).collect();
    assert_eq!(lines.len(), 3, "{written}");
    assert!(lines.contains(&"unbind-key c"), "{written}");
    assert!(lines.iter().any(|l| l.starts_with("bind-key x ") && l.ends_with("new-window")), "{written}");
    assert!(lines.iter().any(|l| l.starts_with("bind-key C-n ") && l.contains("kill-pane")), "{written}");
    assert!(!written.contains("display-message hi"), "{written}");
    // Written again: the same file.
    h.cli(&["save-settings", "-k"]).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), written);
    // Moved and not written: a reload puts it back.
    assert_eq!(h.cli(&["rebind-key", "v", "F5"]).await.0, 0);
    assert_eq!(h.cli(&["reload-settings"]).await.0, 0);
    let list = list_keys(&h).await;
    assert!(has(&list, "v", "dashboard") && !has(&list, "F5", "dashboard"), "{list}");
    assert!(has(&list, "x", "new-window") && has(&list, "y", "display-message"), "{list}");
    // The next server has the keys written.
    let h2 = Harness::start_with("keys2", &config).await;
    let list = list_keys(&h2).await;
    assert!(has(&list, "x", "new-window") && !has(&list, "c", "new-window"), "{list}");
    for s in [&h, &h2] {
        s.cli(&["kill-server"]).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `list-keys`, as text.
async fn list_keys(h: &Harness) -> String {
    h.cli(&["list-keys"]).await.1
}

/// One option of `show-settings -J`: (value, source).
async fn setting(h: &Harness, name: &str) -> (String, String) {
    let (code, out, err) = h.cli(&["show-settings", "-J"]).await;
    assert_eq!(code, 0, "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let o = v["options"].as_array().unwrap().iter().find(|o| o["name"] == name).unwrap_or_else(|| panic!("{name}"));
    (o["value"].as_str().unwrap().to_string(), o["source"].as_str().unwrap().to_string())
}

/// The settings board's server side (docs/design/settings.md): who set each
/// option (a config line, a theme, `set`), the settings file written line
/// by line and run after the config (at the start and on a reload, which
/// puts every option back to its default first), `set -u` back to the
/// default (it flipped an on/off option before), a secret written but
/// never shown, and no settings file when the config was named and
/// `settings-file` was not set.
#[tokio::test(flavor = "multi_thread")]
async fn the_settings_file_is_written_line_by_line_and_run_after_the_config() {
    let dir = std::env::temp_dir().join(format!("keepane-test-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let file = dir.join("sub").join("settings.conf");
    // A plugin that sets an option: it runs again on a reload.
    let plug = dir.join("plug");
    std::fs::create_dir_all(&plug).unwrap();
    std::fs::write(plug.join("plugin.keepane"), "set -g display-panes-colour green\n").unwrap();
    let slash = |p: &std::path::Path| p.to_string_lossy().replace('\\', "/");
    let config = format!(
        "set -g settings-file {}\nset -g history-limit 20000\nset -g mouse on\nset -g @plugin {}\n",
        slash(&file),
        slash(&plug)
    );
    let h = Harness::start_with("settings", &config).await;
    let conf = format!("keepane-test-settings-{}.conf", std::process::id());

    // Who set what: the config's lines (its first is the harness's own).
    let (v, by) = setting(&h, "history-limit").await;
    assert!(v == "20000" && by.ends_with(&format!("{conf}:3")), "{v} {by}");
    assert!(setting(&h, "mouse").await.1.ends_with(&format!("{conf}:4")));
    assert_eq!(setting(&h, "pane-frames").await, ("off".into(), "default".into()));
    let (code, out, _) = h.cli(&["show-settings", "-J"]).await;
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["file"].as_str().unwrap().ends_with("settings.conf"), "{}", v["file"]);
    let text = h.cli(&["show-settings"]).await.1;
    assert!(text.lines().any(|l| l.starts_with("history-limit 20000  # ")), "{text}");

    // Set by hand, then written: the file and its folder made, the line
    // replaced in place when written again, the source the file's line.
    assert_eq!(h.cli(&["set", "-g", "mouse", "off"]).await.0, 0);
    assert_eq!(setting(&h, "mouse").await, ("off".into(), "set".into()));
    let (code, out, err) = h.cli(&["save-settings", "mouse"]).await;
    assert!(code == 0 && out.contains("saved 1 option to"), "{code} {out} {err}");
    let written = std::fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = written.lines().collect();
    assert!(lines[0].starts_with("# keepane's settings board"), "{written}");
    assert_eq!(&lines[1..], ["set -g mouse off"]);
    assert!(setting(&h, "mouse").await.1.ends_with("settings.conf:2"));
    std::fs::write(&file, format!("{written}# mine\nset -g status-position top\n")).unwrap();
    h.cli(&["set", "-g", "mouse", "on"]).await;
    h.cli(&["save-settings", "mouse"]).await;
    h.cli(&["set", "-g", "mouse", "off"]).await;
    h.cli(&["save-settings", "mouse"]).await;
    let written = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        written.lines().skip(1).collect::<Vec<_>>(),
        ["set -g mouse off", "# mine", "set -g status-position top"]
    );

    // A secret: written as it is, shown as (set).
    assert_eq!(h.cli(&["set", "-g", "feishu-app-secret", "s3cret-x"]).await.0, 0);
    assert_eq!(setting(&h, "feishu-app-secret").await.0, "(set)");
    assert_eq!(h.cli(&["save-settings", "feishu-app-secret"]).await.0, 0);
    assert!(std::fs::read_to_string(&file).unwrap().contains("set -g feishu-app-secret s3cret-x"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600, "kept to this user");
    }
    assert!(!h.cli(&["show-settings"]).await.1.contains("s3cret"));

    // `set -u`: back to the default, the default nobody's; a second time
    // it stays (it flipped pane-frames before).
    h.cli(&["set", "-g", "pane-frames", "on"]).await;
    for _ in 0..2 {
        assert_eq!(h.cli(&["set", "-gu", "pane-frames"]).await.0, 0);
        assert_eq!(setting(&h, "pane-frames").await, ("off".into(), "default".into()));
    }
    // A theme's options are the theme's.
    h.cli(&["set", "-g", "theme", "paper"]).await;
    assert_eq!(setting(&h, "status-style").await.1, "theme paper");
    assert_eq!(setting(&h, "theme").await.1, "set");

    // A reload: every option back to its default, then the config, then
    // the settings file (edited by hand), so what was set by hand goes.
    h.cli(&["set", "-g", "history-limit", "777"]).await;
    h.cli(&["set", "-g", "display-time", "900"]).await;
    let (code, out, err) = h.cli(&["reload-settings"]).await;
    assert!(code == 0 && out.contains("back to the defaults"), "{code} {out} {err}");
    assert!(setting(&h, "history-limit").await.1.ends_with(&format!("{conf}:3")));
    assert_eq!(setting(&h, "history-limit").await.0, "20000");
    assert_eq!(setting(&h, "display-time").await, ("1500".into(), "default".into()));
    assert_eq!(setting(&h, "theme").await, ("paper-dark".into(), "default".into()));
    let (v, by) = setting(&h, "mouse").await;
    assert!(v == "off" && by.ends_with("settings.conf:2"), "the settings file after the config: {v} {by}");
    assert_eq!(setting(&h, "status-position").await.0, "top");
    let (v, by) = setting(&h, "display-panes-colour").await;
    assert!(v == "green" && by.ends_with("plugin.keepane:1"), "the plugin ran again: {v} {by}");
    let plugins = h.cli(&["show-options", "-g"]).await.1;
    assert_eq!(plugins.lines().filter(|l| l.starts_with("@plugin")).count(), 1, "{plugins}");

    // The config run again by hand (`source-file`): the settings file runs
    // after it, as at the start, so it still wins.
    let conf_path = std::env::temp_dir().join(&conf);
    assert_eq!(h.cli(&["source-file", &conf_path.to_string_lossy()]).await.0, 0);
    assert_eq!(setting(&h, "mouse").await.0, "off", "the config says on, the settings file off");

    // A value broken over two lines is not written (it would be two lines,
    // the second no command); a folder is no settings file.
    let kept = std::fs::read_to_string(&file).unwrap();
    assert_eq!(h.cli(&["set", "-g", "status-right", "a\nb"]).await.0, 0);
    let (code, _, err) = h.cli(&["save-settings", "mouse", "status-right"]).await;
    assert!(code != 0 && err.contains("line break"), "{code} {err}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), kept, "nothing written");
    h.cli(&["set", "-gu", "status-right"]).await;
    h.cli(&["set", "-g", "settings-file", &slash(&plug)]).await;
    let (code, _, _) = h.cli(&["save-settings", "mouse"]).await;
    assert_ne!(code, 0, "a folder is no file to write");
    h.cli(&["set", "-g", "settings-file", &slash(&file)]).await;

    // A server starting runs the settings file after the config too.
    let h2 = Harness::start_with("settings2", &config).await;
    assert_eq!(setting(&h2, "mouse").await.0, "off");
    assert_eq!(setting(&h2, "status-position").await.0, "top");
    assert_eq!(setting(&h2, "feishu-app-secret").await.0, "(set)");

    // The config named and no settings-file: no settings file at all.
    let h3 = Harness::start("settingsnone").await;
    let (code, _, err) = h3.cli(&["save-settings", "mouse"]).await;
    assert!(code != 0 && err.contains("no settings file"), "{code} {err}");
    let v: serde_json::Value = serde_json::from_str(&h3.cli(&["show-settings", "-J"]).await.1).unwrap();
    assert!(v["file"].is_null());
    for s in [&h, &h2, &h3] {
        s.cli(&["kill-server"]).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A dashboard opens where the last one was left (`board-pick`): the page
/// and the pane picked there, which the server keeps. A pane gone by then
/// leaves the one it was asked from; an agent's pane may read the place,
/// not move it.
#[tokio::test(flavor = "multi_thread")]
async fn a_dashboard_opens_on_the_page_and_pane_the_last_was_left_on() {
    let h = Harness::start("boardpick").await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    assert_eq!(h.cli(&["split-window", "-d", "-t", "s:0"]).await.0, 0);
    let (a, b) = (pane_id(&h, "s:0.0").await, pane_id(&h, "s:0.1").await);
    assert_eq!(h.cli(&["board-pick"]).await, (0, String::new(), String::new()), "none kept yet");

    // An agent's pane: reads it, does not move it.
    assert_eq!(h.cli(&["board-pick", "1", &format!("%{b}")]).await.0, 0);
    assert_eq!(h.cli(&["set-work-mode", "-t", &format!("%{a}"), "ai"]).await.0, 0);
    assert_eq!(h.cli_in(Some(a), &["board-pick"]).await.1.trim(), format!("1 %{b}"));
    let (code, _, err) = h.cli_in(Some(a), &["board-pick", "2"]).await;
    assert!(code != 0 && err.contains("theirs to change"), "{code} {err}");
    assert_eq!(h.cli(&["set-work-mode", "-t", &format!("%{a}"), "normal"]).await.0, 0);
    assert_eq!(h.cli(&["board-pick"]).await.1.trim(), format!("1 %{b}"), "not moved");

    let exe = env!("CARGO_BIN_EXE_keepane");
    let open = async || {
        let (code, _, err) = h.cli(&["new", "-d", "-s", "board", "-x", "160", "-y", "40", exe, "dashboard"]).await;
        assert_eq!(code, 0, "{err}");
    };
    let kept_is = async |want: String| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let kept = h.cli(&["board-pick"]).await.1.trim().to_string();
            if kept == want {
                return;
            }
            assert!(Instant::now() < deadline, "the server keeps {kept:?}, not {want:?}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    // Opens on the pane kept, not the first; where it goes is kept.
    open().await;
    h.wait_capture("board:0", "the pane kept", |t| t.contains(&format!("[4] %{b} "))).await;
    h.cli(&["send-keys", "-t", "board:0", ">"]).await;
    h.wait_capture("board:0", "the chat's page", |t| t.contains("[1] Channels")).await;
    kept_is("2".into()).await;
    h.cli(&["kill-session", "-t", "board"]).await;
    open().await;
    h.wait_capture("board:0", "the chat's page again", |t| t.contains("[1] Channels")).await;
    h.cli(&["send-keys", "-t", "board:0", "<"]).await;
    h.wait_capture("board:0", "back on the panes", |t| t.contains("[1] Panes")).await;
    h.cli(&["send-keys", "-t", "board:0", "g"]).await;
    h.wait_capture("board:0", "the first pane", |t| t.contains(&format!("[4] %{a} "))).await;
    kept_is(format!("1 %{a}")).await;
    h.cli(&["kill-session", "-t", "board"]).await;

    // The pane kept, gone: the one it was asked from (a board run in a pane:
    // its own).
    assert_eq!(h.cli(&["board-pick", "1", &format!("%{b}")]).await.0, 0);
    assert_eq!(h.cli(&["kill-pane", "-t", &format!("%{b}")]).await.0, 0);
    open().await;
    let own = pane_id(&h, "board:0.0").await;
    h.wait_capture("board:0", "its own, the one kept gone", |t| t.contains(&format!("[4] %{own} "))).await;
    kept_is(format!("1 %{own}")).await;
    h.cli(&["kill-server"]).await;
}

/// A member that names the person in a channel (`@you`) reaches them as a
/// pane done does: the webhook, in its shape, with the channel, who and
/// what. The person naming `@you` calls no one.
#[tokio::test(flavor = "multi_thread")]
async fn naming_you_in_a_channel_reaches_the_webhook() {
    let h = Harness::start("chatyou").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://127.0.0.1:{}/hook", listener.local_addr().unwrap().port());
    for (k, v) in [("done-webhook", hook_url.as_str()), ("done-webhook-format", "json")] {
        assert_eq!(h.cli(&["set", "-g", k, v]).await.0, 0, "{k}");
    }
    h.cli(&["new", "-d", "-s", "s"]).await;
    let p = pane_id(&h, "s:0.0").await;
    h.cli(&["chat-new", "ops"]).await;
    assert_eq!(h.cli_in(Some(p), &["chat-join", "ops", "--as", "bot", "--role", "watcher"]).await.0, 0);
    h.cli(&["chat-say", "ops", "@you is me"]).await;
    h.cli_in(Some(p), &["chat-say", "ops", "@you the build is red"]).await;
    let body: serde_json::Value = serde_json::from_str(&take_request(&listener, "ok").await).unwrap();
    assert_eq!(
        (body["kind"].as_str(), body["channel"].as_str(), body["from"].as_str(), body["role"].as_str()),
        (Some("chat"), Some("ops"), Some("bot"), Some("watcher")),
        "{body}"
    );
    assert_eq!(body["text"], "@you the build is red", "the member's, not the person's own: {body}");
    // A member replying to the person's line reaches them the same way,
    // the line it answers quoted first.
    let (_, out, _) = h.cli(&["chat-say", "ops", "can you deploy?"]).await;
    let asked = out.lines().next().unwrap_or_default().rsplit('#').next().unwrap().trim().to_string();
    h.cli_in(Some(p), &["chat-say", "ops", "--re", &asked, "deploying now"]).await;
    let body: serde_json::Value = serde_json::from_str(&take_request(&listener, "ok").await).unwrap();
    let text = body["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with(&format!("↩ #{asked} you@")) && text.ends_with("can you deploy?\ndeploying now"),
        "{body}"
    );
    h.cli(&["kill-server"]).await;
}

/// A command that ran long enough in a named pane is told: kept for the
/// phone (`list-done`), its words and kind in the `pane-done` hook's
/// environment, and sent to the webhook in the chat's shape; a chat that
/// says no is heard. An agent's turn is told too, but not its first word.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_done_is_told_to_the_page_the_hook_and_a_webhook() {
    let h = Harness::start("done").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://127.0.0.1:{}/hook", listener.local_addr().unwrap().port());
    let said = std::env::temp_dir().join(format!("keepane-done-hook-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&said);
    let write = if cfg!(windows) {
        format!(
            "Set-Content -LiteralPath '{}' -Value ($env:KEEPANE_DONE_KIND + '|' + $env:KEEPANE_DONE_TEXT)",
            said.display()
        )
    } else {
        format!("printf '%s|%s' \"$KEEPANE_DONE_KIND\" \"$KEEPANE_DONE_TEXT\" > '{}'", said.display())
    };
    for (k, v) in [("done-after", "0"), ("done-webhook", hook_url.as_str()), ("done-webhook-format", "feishu")] {
        let (code, _, err) = h.cli(&["set", "-g", k, v]).await;
        assert_eq!(code, 0, "{k}: {err}");
    }
    assert_eq!(h.cli(&["set-hook", "-g", "pane-done", "run-shell", &write]).await.0, 0);
    h.cli(&[&["new", "-d", "-s", "dn"], HOOKED_SHELL].concat()).await;
    let p = pane_id(&h, "dn:0.0").await;
    h.cli(&["rename-pane", "-t", &format!("%{p}"), "build"]).await;
    h.cli(&["set-work-mode", "-t", &format!("%{p}"), "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    h.cli(&["send-keys", "-t", &format!("%{p}"), "echo done-here", "Enter"]).await;
    let line = wait_done(&h, " command ").await;
    assert!(line.contains("build (dn:0.0): echo done-here finished in 0s"), "{line}");
    // The chat's shape, the words starting with keepane (a keyword check).
    let body: serde_json::Value =
        serde_json::from_str(&take_request(&listener, "{\"code\":0,\"msg\":\"success\"}").await).unwrap();
    assert_eq!(body["msg_type"], "text", "{body}");
    let text = body["content"]["text"].as_str().unwrap();
    // What the command printed comes under the line.
    assert!(
        text.starts_with("keepane · ") && text.ends_with("build (dn:0.0): echo done-here finished in 0s\ndone-here"),
        "{text}"
    );
    // The hook, told in its environment.
    let deadline = Instant::now() + Duration::from_secs(20);
    let hooked = loop {
        if let Ok(t) = std::fs::read_to_string(&said)
            && !t.is_empty()
        {
            break t;
        }
        assert!(Instant::now() < deadline, "the hook never wrote {}", said.display());
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(hooked.trim(), "command|build (dn:0.0): echo done-here finished in 0s");
    // JSON for the phone: the newest number, and each with its pane.
    let (_, json, _) = h.cli(&["list-done", "-J"]).await;
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["done"][0]["pane"], format!("%{p}"), "{v}");
    assert_eq!(v["last"], v["done"][0]["id"]);
    let (_, none, _) = h.cli(&["list-done", "-a", &v["last"].to_string(), "-J"]).await;
    assert_eq!(serde_json::from_str::<serde_json::Value>(&none).unwrap()["done"], serde_json::json!([]));
    // An agent: its first word is its session starting, not a turn; the
    // next, after it was busy, is. A chat that answers 200 and says no is
    // heard in the messages.
    h.cli(&["new-window", "-d", "-t", "dn"]).await;
    let a = pane_id(&h, "dn:1.0").await;
    h.cli(&["rename-pane", "-t", &format!("%{a}"), "agent"]).await;
    h.cli(&["set-work-mode", "-t", &format!("%{a}"), "ai"]).await;
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (_, list, _) = h.cli(&["list-done"]).await;
    assert!(!list.contains(" agent "), "a session starting is not a turn ending: {list}");
    h.cli(&["send-keys", "-t", &format!("%{a}"), "x"]).await;
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    let line = wait_done(&h, " agent ").await;
    assert!(line.ends_with("agent (dn:1.0): the agent finished its turn"), "{line}");
    take_request(&listener, "{\"code\":19021,\"msg\":\"sign match fail\"}").await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, msgs, _) = h.cli(&["show-messages"]).await;
        if msgs.contains("done-webhook: refused (19021): sign match fail") {
            break;
        }
        assert!(Instant::now() < deadline, "the refusal was not heard: {msgs}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let _ = std::fs::remove_file(&said);
    h.cli(&["kill-server"]).await;
}

/// A stand-in agent that drops an Enter coming within 80 ms of the keys
/// before it, as Codex's input box drops one on the heels of a paste; it
/// says `SUBMITTED` (and whether the whole message was in) for one it
/// takes. `deaf`: it takes none. Run as the pane's program.
fn fussy_agent(deaf: bool) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("keepane-fussy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    if cfg!(windows) {
        let script = dir.join(if deaf { "deaf.ps1" } else { "fussy.ps1" });
        let take = if deaf { "continue" } else { "" };
        std::fs::write(
            &script,
            format!(
                r#"[Console]::Out.Write("$([char]27)[?2004h"); Write-Host READY
$buf = [Text.StringBuilder]::new(); $last = [DateTime]::MinValue
while ($true) {{
  $k = [Console]::ReadKey($true); $now = [DateTime]::UtcNow
  if ($k.Key -eq 'Enter') {{
    if (($now - $last).TotalMilliseconds -lt 80) {{ $last = $now; continue }}
    {take}
    $s = $buf.ToString(); [void]$buf.Clear()
    $n = ([regex]::Matches($s, 'keepane end=')).Count
    Write-Host ('SUBMITTED ' + $(if ($n -gt 1) {{ 'merged' }} elseif ($n -eq 1) {{ 'whole' }} else {{ 'part' }}))
  }} else {{ [void]$buf.Append($k.KeyChar); $last = $now }}
}}"#
            ),
        )
        .unwrap();
        ["pwsh", "-NoLogo", "-NoProfile", "-File"]
            .iter()
            .map(|s| s.to_string())
            .chain([script.display().to_string()])
            .collect()
    } else {
        let script = dir.join(if deaf { "deaf.pl" } else { "fussy.pl" });
        let take = if deaf { "next;" } else { "" };
        std::fs::write(
            &script,
            format!(
                r#"use Time::HiRes qw(time); $| = 1; system("stty raw -echo");
print "\e[?2004hREADY\r\n"; my ($buf, $last) = ("", 0);
while (sysread(STDIN, my $c, 1)) {{
  my $now = time;
  if ($c eq "\r") {{
    if ($now - $last < 0.08) {{ $last = $now; next; }}
    {take}
    my $n = () = $buf =~ /keepane end=/g;
    print "SUBMITTED " . ($n > 1 ? "merged" : $n == 1 ? "whole" : "part") . "\r\n"; $buf = "";
  }} else {{ $buf .= $c; $last = $now; }}
}}"#
            ),
        )
        .unwrap();
        vec!["perl".to_string(), script.display().to_string()]
    }
}

/// A message typed into an agent is submitted even by one that drops an
/// Enter on the heels of a paste: its Enter comes on its own once the
/// paste has settled, once; the next message is not typed in on top of it;
/// one never taken is pressed once more, then said in the messages. (Keys
/// typed meanwhile take the Enter: n_agents_message_leaves_its_enter_to_come.)
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_message_is_submitted_by_an_enter_of_its_own() {
    let h = Harness::start("enter").await;
    let run = |deaf: bool, name: &'static str| {
        let h = &h;
        async move {
            let argv = fussy_agent(deaf);
            let args: Vec<&str> =
                ["new", "-d", "-s", name].into_iter().chain(argv.iter().map(String::as_str)).collect();
            let (code, _, err) = h.cli(&args).await;
            assert_eq!(code, 0, "{err}");
            let target = format!("{name}:0.0");
            h.wait_capture(&target, "the stand-in agent", |t| t.contains("READY")).await;
            let p = pane_id(h, &target).await;
            h.cli(&["set-work-mode", "-t", &format!("%{p}"), "ai"]).await;
            (p, target)
        }
    };
    let submitted = |s: &str| s.lines().filter(|l| l.contains("SUBMITTED")).count();
    let (p, target) = run(false, "fu").await;
    let t = format!("%{p}");
    h.cli(&["send-message", "-t", &t, "first line\nsecond line"]).await;
    h.cli(&["pane-ready", "-t", &t]).await;
    h.wait_capture(&target, "the message submitted", |s| s.contains("SUBMITTED whole")).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", &target]).await;
    assert_eq!(submitted(&screen), 1, "one Enter taken, none more: {screen}");
    // While a message's Enter is still to come, the next one is not typed
    // in on top of it, even with the pane said free again at once: each
    // goes in on its own, after the one before is taken.
    h.cli(&["send-message", "-t", &t, "third"]).await;
    h.cli(&["send-message", "-t", &t, "fourth"]).await;
    h.cli(&["pane-ready", "-t", &t]).await;
    h.cli(&["pane-ready", "-t", &t]).await;
    h.wait_capture(&target, "the third and the fourth submitted", |s| submitted(s) == 3).await;
    let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", &target]).await;
    assert!(!screen.contains("merged"), "one on top of the other: {screen}");
    // One that takes no Enter: pressed twice, then said.
    let (p, target) = run(true, "fd").await;
    let t = format!("%{p}");
    h.cli(&["send-message", "-t", &t, "never taken"]).await;
    h.cli(&["pane-ready", "-t", &t]).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, msgs, _) = h.cli(&["show-messages"]).await;
        if msgs.contains(&format!("%{p}: message #")) && msgs.contains("its Enter was not taken") {
            break;
        }
        assert!(Instant::now() < deadline, "not said: {msgs}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", &target]).await;
    assert_eq!(submitted(&screen), 0, "{screen}");
    h.cli(&["kill-server"]).await;
}

/// Wait until a program this process just wrote can run, running it with
/// `args` (which must end it at once). A test on another thread that forks
/// while the file is open for writing holds it open in its child until that
/// child execs, and until then Linux refuses to run it (ETXTBSY): running it
/// until it is not refused waits exactly that out.
fn ready_to_run(exe: &std::path::Path, args: &[&str]) {
    for _ in 0..250 {
        match std::process::Command::new(exe).args(args).output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            r => {
                let o = r.unwrap();
                assert!(o.status.success(), "{} {args:?}: {o:?}", exe.display());
                return;
            }
        }
    }
    panic!("{}: still busy after 5 seconds", exe.display());
}

/// Held by every test that sets `CODEX_HOME`, start to end: it is the
/// process's, so a server started meanwhile by another such test would
/// take the wrong one.
static CODEX_HOME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// keepane copied to `to`, ready to run.
fn copy_keepane(to: &std::path::Path) {
    std::fs::copy(env!("CARGO_BIN_EXE_keepane"), to).unwrap();
    ready_to_run(to, &["-V"]);
}

/// An agent pane is told free by its agent's own transcript, with no hook
/// at all: a turn over (the first one seen only says where it stands, it is
/// not told); a message's turn over ends the message, told; one broken off
/// by the person ends it unfinished, not told as finished; keys with no
/// Enter are someone at the line (`typing`), and a turn that ended before
/// them frees nothing; a turn the agent begins on its own makes it busy.
/// (keepane itself, copied as `codex`, plays Codex; the transcript is
/// written as Codex writes it.) An agent pane back at its shell's prompt
/// has no agent.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_transcript_says_when_it_is_free() {
    let _codex_home = CODEX_HOME_LOCK.lock().await;
    let root = std::env::temp_dir().join(format!("keepane-turns-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (home, work, bin) = (root.join("codex-home"), root.join("work"), root.join("bin"));
    for d in [&home, &work, &bin] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fake = bin.join(if cfg!(windows) { "codex.exe" } else { "codex" });
    copy_keepane(&fake);
    unsafe { std::env::set_var("CODEX_HOME", &home) };
    let h = Harness::start("turns").await;
    h.cli(&["set", "-g", "done-events", "agent task"]).await;
    let (code, _, err) =
        h.cli(&["new", "-d", "-s", "tw", "-c", &work.to_string_lossy(), &fake.to_string_lossy(), "mcp"]).await;
    assert_eq!(code, 0, "{err}");
    let p = pane_id(&h, "tw:0.0").await;
    let t = format!("%{p}");
    h.cli(&["set-work-mode", "-t", &t, "ai"]).await;
    wait_format(&h, p, "#{pane_state}", "busy").await;
    // The session's file, where Codex keeps today's, saying where it works.
    let day = chrono::Local::now();
    let dir = home
        .join("sessions")
        .join(day.format("%Y").to_string())
        .join(day.format("%m").to_string())
        .join(day.format("%d").to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("rollout-keepane-test.jsonl");
    let cwd = ask_pane(&h, p, "#{pane_current_path}").await;
    std::fs::write(&file, format!("{}\n", serde_json::json!({"type": "session_meta", "payload": {"cwd": cwd}})))
        .unwrap();
    let write = |kind: &str, at: chrono::DateTime<chrono::Utc>| {
        use std::io::Write;
        let line = serde_json::json!({
            "timestamp": at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "type": "event_msg",
            "payload": {"type": kind}
        });
        let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(f, "{line}").unwrap();
    };
    let now = chrono::Utc::now;
    let delivered = |id: String| {
        let h = &h;
        async move {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !h.cli(&["trace-message", &id]).await.1.starts_with(&format!("#{id} delivered")) {
                assert!(Instant::now() < deadline, "#{id} never delivered");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    // No hook: a turn over in the transcript frees it; the first one seen
    // is not told.
    write("task_started", now());
    write("task_complete", now());
    wait_format(&h, p, "#{pane_state}", "idle").await;
    assert!(!h.cli(&["list-done"]).await.1.contains(" agent "), "the first turn seen is not told");
    // A message: delivered, its turn over: done, and told.
    let (_, sent, _) = h.cli(&["send-message", "-t", &t, "do it"]).await;
    let id = msg_id(&sent);
    delivered(id.clone()).await;
    assert_eq!(ask_pane(&h, p, "#{pane_state}").await, "busy");
    write("task_started", now());
    write("task_complete", now());
    let (_, trace, _) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id} done")), "{trace}");
    wait_done(&h, &format!("the agent finished #{id}")).await;
    wait_format(&h, p, "#{pane_state}", "idle").await;
    // Broken off by the person: unfinished, not told as finished.
    tokio::time::sleep(Duration::from_secs(3)).await; // past the per-pane gate
    let (_, sent, _) = h.cli(&["send-message", "-t", &t, "stop me"]).await;
    let id2 = msg_id(&sent);
    delivered(id2.clone()).await;
    write("task_started", now());
    write("turn_aborted", now());
    let (_, trace, _) = h.cli(&["trace-message", &id2, "-w", "30"]).await;
    assert!(trace.starts_with(&format!("#{id2} abandoned")), "{trace}");
    wait_format(&h, p, "#{pane_state}", "idle").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!h.cli(&["list-done"]).await.1.contains(&format!("finished #{id2}")));
    // Someone at the line: typing; a turn that ended before the keys
    // frees nothing.
    let before = now();
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.cli(&["send-keys", "-t", &t, "x"]).await;
    wait_format(&h, p, "#{pane_state}", "typing").await;
    write("task_complete", before);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(ask_pane(&h, p, "#{pane_state}").await, "typing");
    // A turn it begins on its own while free: busy.
    h.cli(&["pane-ready", "-t", &t]).await;
    wait_format(&h, p, "#{pane_state}", "idle").await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let began = now();
    write("task_started", began);
    wait_format(&h, p, "#{pane_state}", "busy").await;
    // Its end at the very millisecond it began (read on a later look): a
    // turn over all the same, not one already seen.
    write("task_complete", began);
    wait_format(&h, p, "#{pane_state}", "idle").await;
    // An agent pane back at its shell's prompt: no agent there.
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "ts"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "ts:0.0").await;
    let s = pane_id(&h, "ts:0.0").await;
    h.cli(&["set-work-mode", "-t", &format!("%{s}"), "ai"]).await;
    wait_format(&h, s, "#{pane_state}", "no-agent").await;
    h.cli(&["kill-server"]).await;
    unsafe { std::env::remove_var("CODEX_HOME") };
    let _ = std::fs::remove_dir_all(&root);
}

/// An agent's work is told with what it did in its repository: measured
/// from the commit it began at (when its message was delivered), the
/// commits it made, the files it changed, the new ones; in the message's
/// trace (`trace-message -w` waits for it), `list-done -J` and the status
/// line's figures, from git. With no git to run, the branch and the
/// commits' ids only, and it says so.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_work_is_told_with_what_it_did_in_its_repository() {
    let Some(git) = keepane::git::command("") else {
        eprintln!("no git here: skipped");
        return;
    };
    let repo = std::env::temp_dir().join(format!("keepane-e2e-git-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&repo);
    std::fs::create_dir_all(&repo).unwrap();
    let g = |args: &[&str]| {
        let o = std::process::Command::new(&git)
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    };
    g(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "one\n").unwrap();
    g(&["add", "."]);
    g(&["commit", "-q", "-m", "first"]);
    let h = Harness::start("gitwork").await;
    let dir = repo.to_string_lossy().to_string();
    let (code, _, err) = h.cli(&["new", "-d", "-s", "gw", "-c", &dir]).await;
    assert_eq!(code, 0, "{err}");
    let a = pane_id(&h, "gw:0.0").await;
    let t = format!("%{a}");
    h.cli(&["rename-pane", "-t", &t, "agent"]).await;
    h.cli(&["set-work-mode", "-t", &t, "ai"]).await;
    h.cli(&["set", "-g", "done-events", "agent task"]).await;
    // The `pane-done` hook is told it in a line.
    let said = std::env::temp_dir().join(format!("keepane-git-hook-{}.txt", std::process::id()));
    let _ = std::fs::remove_file(&said);
    let write = if cfg!(windows) {
        format!("Set-Content -LiteralPath '{}' -Value $env:KEEPANE_DONE_GIT", said.display())
    } else {
        format!("printf '%s' \"$KEEPANE_DONE_GIT\" > '{}'", said.display())
    };
    assert_eq!(h.cli(&["set-hook", "-g", "pane-done", "run-shell", &write]).await.0, 0);
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    // What git says, asked when it is shown (here: listed), within `secs`.
    let figures = |want: &'static str, secs: u64| {
        let h = &h;
        async move {
            let deadline = Instant::now() + Duration::from_secs(secs);
            loop {
                let (_, out, _) = h.cli(&["list-panes", "-t", "gw:0", "-F", "#{git_branch}|#{git_marks}"]).await;
                if out.trim() == want {
                    return;
                }
                assert!(Instant::now() < deadline, "git's figures: {out:?}, waiting for {want:?}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    };
    figures("main|", 30).await;
    // The agent is given a message; while it works it commits, changes a
    // file and makes a new one; it says it is done.
    let (_, sent, _) = h.cli(&["send-message", "-t", &t, "add b and note it"]).await;
    let id = msg_id(&sent);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !h.cli(&["trace-message", &id]).await.1.starts_with(&format!("#{id} delivered")) {
        assert!(Instant::now() < deadline, "#{id} never delivered");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    std::fs::write(repo.join("b.txt"), "two\n").unwrap();
    g(&["add", "b.txt"]);
    g(&["commit", "-q", "-m", "add b"]);
    std::fs::write(repo.join("a.txt"), "one\nmore\n").unwrap();
    std::fs::write(repo.join("notes.md"), "n\n").unwrap();
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    let (code, trace, err) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(trace.starts_with(&format!("#{id} done")), "{trace}");
    for part in [
        "\ngit:\nmain ",
        ": 1 commit, 2 files +2 -0, 1 new file",
        " add b\n",
        "\n  a.txt +1 -0",
        "\n  b.txt +1 -0",
        "\n  new notes.md",
    ] {
        assert!(trace.contains(part), "{part:?} in:\n{trace}");
    }
    let (_, json, _) = h.cli(&["list-done", "-J"]).await;
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let told = v["done"].as_array().unwrap().iter().find(|d| d["kind"] == "agent").expect("the turn told");
    let w = &told["git"];
    assert_eq!(
        (w["branch"].as_str(), w["commit_count"].as_u64(), w["file_count"].as_u64(), w["new_count"].as_u64()),
        (Some("main"), Some(1), Some(2), Some(1)),
        "{told}"
    );
    let deadline = Instant::now() + Duration::from_secs(20);
    let hooked = loop {
        if let Ok(s) = std::fs::read_to_string(&said)
            && !s.trim().is_empty()
        {
            break s;
        }
        assert!(Instant::now() < deadline, "the hook never wrote {}", said.display());
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(
        hooked.trim().starts_with("main ") && hooked.trim().ends_with(": 1 commit, 2 files +2 -0, 1 new file"),
        "{hooked}"
    );
    h.cli(&["set-hook", "-gu", "pane-done"]).await;
    let _ = std::fs::remove_file(&said);
    // Asked again at once after the turn, not 10 seconds on.
    figures("main|●2", 8).await;
    // Each figure on its own: none ahead or behind (no upstream), none in
    // conflict, the commit short.
    let head = keepane::git::find(&dir).unwrap().head().unwrap();
    let fields = "#{git_changed}|#{git_ahead}|#{git_behind}|#{git_conflicts}|#{git_head}";
    let (_, out, _) = h.cli(&["list-panes", "-t", "gw:0", "-F", fields]).await;
    assert_eq!(out.trim(), format!("2||||{}", &head[..7]));
    // A command that ends in a shell in the same repository: asked again
    // at once too.
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "gs", "-c", &dir], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "gs:0.0").await;
    h.cli(&["send-keys", "-t", "gs:0.0", "echo x > made.txt", "Enter"]).await;
    figures("main|●3", 5).await;
    // A shell's task is no agent's work: nothing of git with it.
    let (_, sent, _) = h.cli(&["send-message", "-t", "gs:0.0", "echo shell-task"]).await;
    let (_, trace, _) = h.cli(&["trace-message", &msg_id(&sent), "-w", "30"]).await;
    assert!(trace.contains("shell-task") && trace.contains("#") && !trace.contains("git:"), "{trace}");
    // Someone types to the agent while it is free: its work is measured
    // from there (past the per-pane gate, so its turn is told).
    tokio::time::sleep(Duration::from_secs(3)).await;
    h.cli(&["send-keys", "-t", &t, "x"]).await;
    g(&["add", "made.txt"]);
    g(&["commit", "-q", "-m", "keep made"]);
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (_, json, _) = h.cli(&["list-done", "-J"]).await;
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let last = v["done"].as_array().unwrap().iter().rev().find(|d| d["kind"] == "agent").cloned();
        if let Some(d) = last.filter(|d| d["git"]["commits"][0][1] == "keep made") {
            assert_eq!(d["git"]["commit_count"], 1, "from where it was typed to, not from the message: {d}");
            break;
        }
        assert!(Instant::now() < deadline, "the typed-to turn not told: {json}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The clock says it after the branch.
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "gw"]).await;
    c.prefix('t').await;
    c.wait_for("the branch and git's marks on the clock", |s| s.contents().contains("(main ●2")).await;
    c.type_str("q").await;
    // No git to run: the branch and the commits' ids, said to be all.
    let missing = repo.join(if cfg!(windows) { "no-git.exe" } else { "no-git" });
    h.cli(&["set", "-g", "git-command", &missing.to_string_lossy()]).await;
    figures("main|", 30).await;
    let (_, sent, _) = h.cli(&["send-message", "-t", &t, "once more"]).await;
    let id = msg_id(&sent);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !h.cli(&["trace-message", &id]).await.1.starts_with(&format!("#{id} delivered")) {
        assert!(Instant::now() < deadline, "#{id} never delivered");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    g(&["add", "."]);
    g(&["commit", "-q", "-m", "the rest"]);
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    let (_, trace, _) = h.cli(&["trace-message", &id, "-w", "30"]).await;
    assert!(trace.contains("\ngit:\nmain ") && trace.contains(": changes unknown (git not found)"), "{trace}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&repo);
}

/// What counts: a pane with no name in `normal` mode only with `done-panes
/// all`; a command shorter than `done-after` not at all; a program exiting
/// only when `done-events` has `exit`; nothing with `none`.
#[tokio::test(flavor = "multi_thread")]
async fn what_counts_as_done_is_up_to_the_options() {
    let h = Harness::start("done-opts").await;
    h.cli(&[&["new", "-d", "-s", "do"], HOOKED_SHELL].concat()).await;
    let p = pane_id(&h, "do:0.0").await;
    let t = format!("%{p}");
    // Wait for the shell's first prompt, then back to normal.
    h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    h.cli(&["set-work-mode", "-t", &t, "normal"]).await;
    h.cli(&["set", "-g", "done-after", "0"]).await;
    h.cli(&["send-keys", "-t", &t, "echo one", "Enter"]).await;
    h.wait_capture("do:0.0", "one's output", |s| s.lines().any(|l| l.trim() == "one")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(h.cli(&["list-done"]).await.1.trim(), "", "a pane with no name, in normal mode");
    h.cli(&["set", "-g", "done-panes", "all"]).await;
    h.cli(&["send-keys", "-t", &t, "echo two", "Enter"]).await;
    let line = wait_done(&h, "echo two").await;
    assert!(line.contains(" command do:0.0: echo two finished in 0s"), "{line}");
    // Too short for done-after.
    h.cli(&["set", "-g", "done-after", "60"]).await;
    tokio::time::sleep(Duration::from_secs(3)).await; // past the per-pane gate
    h.cli(&["send-keys", "-t", &t, "echo three", "Enter"]).await;
    h.wait_capture("do:0.0", "three's output", |s| s.lines().any(|l| l.trim() == "three")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!h.cli(&["list-done"]).await.1.contains("echo three"), "shorter than done-after");
    // A program exiting, with exit in done-events; bad values refused.
    assert_ne!(h.cli(&["set", "-g", "done-events", "command bogus"]).await.0, 0);
    assert_ne!(h.cli(&["set", "-g", "done-panes", "some"]).await.0, 0);
    assert_ne!(h.cli(&["set", "-g", "done-webhook", "ftp://x"]).await.0, 0);
    assert_ne!(h.cli(&["set", "-g", "done-webhook-format", "xml"]).await.0, 0);
    h.cli(&["set", "-g", "done-events", "all"]).await;
    assert_eq!(h.cli(&["show", "-gv", "done-events"]).await.1.trim(), "command agent wait task exit bell");
    h.cli(&["set", "-g", "remain-on-exit", "on"]).await;
    h.cli(&["send-keys", "-t", &t, "exit", "Enter"]).await;
    let line = wait_done(&h, " exit ").await;
    assert!(line.contains("exited with 0"), "{line}");
    // An agent that finishes the message it was given: its turn and the
    // task end together, and are told once, as the turn. (A shell with no
    // prompt hook plays the agent: its prompt would read as the agent gone.)
    h.cli(&["set", "-g", "done-events", "agent task"]).await;
    h.cli(&["new-window", "-d", "-t", "do"]).await;
    let a = pane_id(&h, "do:1.0").await;
    h.cli(&["rename-pane", "-t", &format!("%{a}"), "agent2"]).await;
    h.cli(&["set-work-mode", "-t", &format!("%{a}"), "ai"]).await;
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    let (_, sent, _) = h.cli(&["send-message", "-t", &format!("%{a}"), "task one"]).await;
    let id = msg_id(&sent);
    let (_, trace, _) = h.cli(&["trace-message", &id]).await;
    assert!(trace.starts_with(&format!("#{id} delivered")), "{trace}");
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    let line = wait_done(&h, "agent2").await;
    assert!(line.contains(&format!(" agent   agent2 (do:1.0): the agent finished #{id}: task one")), "{line}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (_, list, _) = h.cli(&["list-done"]).await;
    assert_eq!(list.lines().filter(|l| l.contains("agent2")).count(), 1, "one telling, not two: {list}");
    h.cli(&["kill-window", "-t", "do:1"]).await;
    // None: nothing more.
    h.cli(&["set", "-g", "done-events", "none"]).await;
    let before = h.cli(&["list-done"]).await.1;
    h.cli(&["new-window", "-d", "-t", "do"]).await;
    let q = pane_id(&h, "do:1.0").await;
    h.cli(&["send-keys", "-t", &format!("%{q}"), "exit", "Enter"]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(h.cli(&["list-done"]).await.1, before, "done-events none");
    h.cli(&["kill-server"]).await;
}

/// The real binary run as an agent's hook runs it: `-L socket args`, the
/// pane (or none) in its environment, `input` on its standard input, which
/// then closes. Its exit code and what it wrote to stderr.
fn run_hook(socket: &str, pane: Option<u32>, args: &[&str], input: &str) -> (i32, String) {
    use std::io::Write;
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_keepane"));
    c.args(["-L", socket])
        .args(args)
        .env("KEEPANE", socket)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    match pane {
        Some(p) => c.env("KEEPANE_PANE", p.to_string()),
        None => c.env_remove("KEEPANE_PANE"),
    };
    let mut child = c.spawn().unwrap();
    // A hook may end without reading its input (`pane-wait -q` outside a
    // pane does): on Linux the write then finds the pipe closed.
    match child.stdin.take().unwrap().write_all(input.as_bytes()) {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => panic!("the hook's input: {e}"),
        _ => {}
    }
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// An agent waiting for the person (its hook runs `pane-wait -q` with its
/// JSON on standard input) and a bell rung in a pane with no agent are
/// told, to a Feishu bot that checks signatures: the body carries the time
/// and the signature of `done-webhook-secret`. Outside a pane the hook is
/// quiet, and without `-q` says why it did nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_waiting_and_a_bell_are_told_signed() {
    let h = Harness::start("wait").await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://127.0.0.1:{}/hook", listener.local_addr().unwrap().port());
    for (k, v) in [
        ("done-webhook", hook_url.as_str()),
        ("done-webhook-format", "feishu"),
        ("done-webhook-secret", "abc"),
        ("done-events", "wait bell"),
        ("done-panes", "all"),
    ] {
        let (code, _, err) = h.cli(&["set", "-g", k, v]).await;
        assert_eq!(code, 0, "{k}: {err}");
    }
    h.cli(&[&["new", "-d", "-s", "wt"], HOOKED_SHELL].concat()).await;
    let p = pane_id(&h, "wt:0.0").await;
    // What it would ask, on its screen.
    h.cli(&["send-keys", "-t", &format!("%{p}"), "echo deploy-question", "Enter"]).await;
    h.wait_capture("wt:0.0", "the question", |s| s.lines().any(|l| l.trim() == "deploy-question")).await;
    let claude = r#"{"hook_event_name":"Notification","message":"Claude needs your permission to use Bash","notification_type":"permission_prompt"}"#;
    let socket = h.socket.clone();
    let (outside_q, outside, inside) = tokio::task::spawn_blocking(move || {
        (
            run_hook(&socket, None, &["pane-wait", "-q"], claude),
            run_hook(&socket, None, &["pane-wait"], ""),
            run_hook(&socket, Some(p), &["pane-wait", "-q"], claude),
        )
    })
    .await
    .unwrap();
    assert_eq!(outside_q.0, 0, "outside a pane, -q: quiet: {}", outside_q.1);
    // The server's own word for it (a pane of another server reaches it
    // with no pane of this one): quiet with -q, said without.
    assert_eq!(h.cli(&["pane-wait", "-q", "--", "x"]).await, (0, String::new(), String::new()));
    assert_ne!(h.cli(&["pane-wait", "--", "x"]).await.0, 0);
    assert_ne!(outside.0, 0);
    assert!(outside.1.contains("pane-wait: not run inside a keepane pane"), "{}", outside.1);
    assert_eq!(inside.0, 0, "{}", inside.1);
    let line = wait_done(&h, " wait ").await;
    assert!(line.ends_with("wt:0.0: waits for you: Claude needs your permission to use Bash"), "{line}");
    assert_eq!(h.cli(&["list-done"]).await.1.lines().count(), 1, "the one outside a pane is not told");
    // What it asks is on its screen: the pane's last lines go with it.
    let v: serde_json::Value = serde_json::from_str(&h.cli(&["list-done", "-J"]).await.1).unwrap();
    assert!(v["done"][0]["output"].as_array().is_some_and(|o| o.contains(&"deploy-question".into())), "{v}");
    let body: serde_json::Value =
        serde_json::from_str(&take_request(&listener, "{\"code\":0,\"msg\":\"success\"}").await).unwrap();
    let ts = body["timestamp"].as_str().expect("a timestamp, as a string");
    let now = chrono::Utc::now().timestamp();
    assert!((ts.parse::<i64>().unwrap() - now).abs() < 120, "seconds, now: {ts} {now}");
    let sign = keepane::link::b64_std(&keepane::link::hmac(format!("{ts}\nabc").as_bytes(), b""));
    assert_eq!(body["sign"], sign, "{body}");
    assert!(body["content"]["text"].as_str().unwrap().contains("waits for you: Claude needs"), "{body}");
    // A bell: past the pane's gate (one telling in 3 seconds).
    tokio::time::sleep(Duration::from_millis(3200)).await;
    let ring = if cfg!(windows) { "[Console]::Write([char]7)" } else { "printf '\\a'" };
    h.cli(&["send-keys", "-t", &format!("%{p}"), ring, "Enter"]).await;
    let line = wait_done(&h, " bell ").await;
    assert!(line.ends_with("wt:0.0: rang the bell"), "{line}");
    let body: serde_json::Value =
        serde_json::from_str(&take_request(&listener, "{\"code\":0,\"msg\":\"success\"}").await).unwrap();
    assert!(body["content"]["text"].as_str().unwrap().contains("rang the bell"), "{body}");
    // Rung again past the 3 seconds, within the minute: a bell is told once.
    let bells = |list: &str| list.lines().filter(|l| l.contains(" bell ")).count();
    tokio::time::sleep(Duration::from_millis(3200)).await;
    h.cli(&["send-keys", "-t", &format!("%{p}"), ring, "Enter"]).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(bells(&h.cli(&["list-done"]).await.1), 1, "one bell a minute");
    // Another pane, an agent under its shell (a program that waits, under
    // the agent's name): its bell is the agent's, not told; once it is
    // gone, the pane's bell is told, so the bell did ring.
    h.cli(&[&["new-window", "-d", "-t", "wt"], HOOKED_SHELL].concat()).await;
    let q = pane_id(&h, "wt:1.0").await;
    h.cli(&["send-keys", "-t", &format!("%{q}"), "echo ready", "Enter"]).await;
    h.wait_capture("wt:1.0", "its shell", |s| s.lines().any(|l| l.trim() == "ready")).await;
    let bin = std::env::temp_dir().join(format!("keepane-wait-bin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&bin);
    std::fs::create_dir_all(&bin).unwrap();
    #[cfg(windows)]
    let start = {
        let exe = bin.join("claude.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        let out = bin.join("out.txt");
        format!(
            "$fk = Start-Process -NoNewWindow -PassThru -FilePath '{}' -ArgumentList '-n','600','127.0.0.1' -RedirectStandardOutput '{}'",
            exe.display(),
            out.display()
        )
    };
    #[cfg(target_os = "linux")]
    let start = {
        use std::os::unix::fs::PermissionsExt;
        let exe = bin.join("claude");
        std::fs::write(&exe, "#!/bin/sh\n[ \"$1\" = settle ] && exit 0\nsleep 600\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready_to_run(&exe, &["settle"]);
        format!("'{}' & fk=$!", exe.display())
    };
    #[cfg(target_os = "macos")]
    let start = {
        let exe = bin.join("claude");
        std::fs::copy("/bin/sleep", &exe).unwrap();
        ready_to_run(&exe, &["0"]);
        format!("'{}' 600 & fk=$!", exe.display())
    };
    let stop = if cfg!(windows) { "Stop-Process -Id $fk.Id" } else { "kill $fk" };
    let has_agent = |want: bool| {
        let h = &h;
        async move {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let (_, out, _) = h.cli(&["list-agents", "-J"]).await;
                if out.contains(&format!("\"%{q}\"")) == want {
                    return;
                }
                assert!(Instant::now() < deadline, "the agent under %{q} (want {want}): {out}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    };
    h.cli(&["send-keys", "-t", &format!("%{q}"), &start, "Enter"]).await;
    has_agent(true).await;
    h.cli(&["send-keys", "-t", &format!("%{q}"), ring, "Enter"]).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(bells(&h.cli(&["list-done"]).await.1), 1, "an agent's bell is not told");
    h.cli(&["send-keys", "-t", &format!("%{q}"), stop, "Enter"]).await;
    has_agent(false).await;
    h.cli(&["send-keys", "-t", &format!("%{q}"), ring, "Enter"]).await;
    let line = wait_done(&h, "wt:1.0: rang the bell").await;
    assert!(line.contains(" bell "), "{line}");
    assert_eq!(bells(&h.cli(&["list-done"]).await.1), 2);
    take_request(&listener, "{\"code\":0,\"msg\":\"success\"}").await;
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&bin);
}
/// An agent that never says it is free (no turn-end hook) would leave its
/// messages waiting for ever, silently: the sender is told why, and how
/// to set the hook up, until the agent's first `pane-ready`.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_for_an_agent_never_heard_from_says_what_it_lacks() {
    let h = Harness::start("mail-unheard").await;
    h.cli(&[&["new", "-d", "-s", "uh"], HOOKED_SHELL].concat()).await;
    let p = pane_id(&h, "uh:0.0").await;
    let pp = format!("%{p}");
    // The shell at its prompt first: a late first prompt would read as the
    // agent gone.
    h.cli(&["set-work-mode", "-t", &pp, "shell"]).await;
    wait_format(&h, p, "#{pane_idle}", "1").await;
    h.cli(&["set-work-mode", "-t", &pp, "ai"]).await;
    assert_eq!(ask_pane(&h, p, "#{pane_unheard}").await, "1");
    let (code, out, err) = h.cli(&["send-message", "-t", &pp, "first"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("(ai, busy, 0 ahead)"), "{out}");
    assert!(out.contains(&format!("{pp} has not said it is free")) && out.contains("keepane setup"), "{out}");
    // Its agent's word, with nothing to deliver: heard from now on.
    h.cli(&["drop-message", &msg_id(&out)]).await;
    assert_eq!(h.cli_in(Some(p), &["pane-ready"]).await.0, 0);
    assert_eq!(ask_pane(&h, p, "#{pane_unheard}").await, "0");
    // Busy again (someone typing), but heard from: no advice.
    h.cli(&["send-keys", "-t", &pp, "x"]).await;
    let (_, out, _) = h.cli(&["send-message", "-t", &pp, "second"]).await;
    assert!(out.contains("(ai, busy, 0 ahead)") && !out.contains("has not said"), "{out}");
    // Into ai anew: not heard from until it says so again.
    h.cli(&["set-work-mode", "-t", &pp, "normal"]).await;
    h.cli(&["set-work-mode", "-t", &pp, "ai"]).await;
    assert_eq!(ask_pane(&h, p, "#{pane_unheard}").await, "1");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_pane_takes_work_when_it_says_so_and_answers_along_the_chain() {
    let h = Harness::start("mail-ai").await;
    h.cli(&["new", "-d", "-s", "ai"]).await;
    // A window each, so the delivery fits on the agent's screen.
    h.cli(&["new-window", "-d", "-t", "ai"]).await;
    let (a, b) = (pane_id(&h, "ai:0.0").await, pane_id(&h, "ai:1.0").await);
    let (pa, pb) = (format!("%{a}"), format!("%{b}"));
    h.cli(&["set-work-mode", "-t", &pb, "ai"]).await;
    let (_, out, _) = h.cli_in(Some(a), &["send-message", "-t", &pb, "task one"]).await;
    assert!(out.contains("busy"), "not ready yet: {out}");
    let id = msg_id(&out);
    // The agent's word: in it goes, envelope first and end line last.
    let (code, _, err) = h.cli_in(Some(b), &["pane-ready"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, trace, _) = h.cli(&["trace-message", &id]).await;
    assert!(trace.starts_with(&format!("#{id} delivered")), "{trace}");
    h.wait_capture("ai:1.0", "the delivery", |t| {
        t.contains(&format!("[keepane id={id} ")) && t.contains(&format!("[keepane end={id}]"))
    })
    .await;
    // Its answer carries the chain on: same task, one hop more, re the task.
    let (code, _, err) = h.cli_in(Some(b), &["send-message", "-r", "result one"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, got, _) = h.cli_in(Some(a), &["read-message"]).await;
    assert!(
        got.contains(&format!(" task={id} ")) && got.contains(" hop=1") && got.contains(&format!(" re={id}]")),
        "{got}"
    );
    assert!(got.contains(" mode=ai ") && got.ends_with("result one"), "{got}");
    // Ready again: that one is done.
    h.cli_in(Some(b), &["pane-ready"]).await;
    let (_, trace, _) = h.cli(&["trace-message", &id]).await;
    assert!(trace.starts_with(&format!("#{id} done")), "{trace}");
    // The chain is one task: the order, the answer, how it went.
    let (_, tasks, _) = h.cli(&["list-tasks", "-t", "ai"]).await;
    assert!(
        tasks.lines().any(|l| l.starts_with(&format!("#{id} ")) && l.contains("done") && l.contains("task one")),
        "{tasks}"
    );
    let (_, steps, _) = h.cli(&["show-task", &id]).await;
    assert_eq!(steps.lines().count(), 2, "{steps}");
    assert!(steps.contains("\"result one\"") && steps.contains(" read "), "{steps}");
    let (_, events, _) = h.cli(&["list-events", "-t", &pb, "-S", "1h"]).await;
    assert!(events.contains(r#""what":"mode","value":"ai","by":"user""#), "{events}");
    // Having read the answer, something new from a starts a new chain:
    // reading is not working on it (a person would reach the hop limit
    // after a few exchanges otherwise).
    h.cli(&["set", "-g", "message-hop-limit", "1"]).await;
    let (code, out, err) = h.cli_in(Some(a), &["send-message", "-t", &pb, "and again"]).await;
    assert_eq!(code, 0, "{err}");
    let fresh = msg_id(&out);
    let (_, trace, _) = h.cli(&["trace-message", &fresh]).await;
    assert!(trace.contains(&format!("task #{fresh} · hop 0")), "{trace}");
    // Answering what it read carries that chain on, past the hop limit:
    // refused, so two agents cannot answer each other for ever.
    let (code, _, err) = h.cli_in(Some(a), &["send-message", "-r", "thanks"]).await;
    assert!(code != 0 && err.contains("message-hop-limit"), "{err}");
    // The fields a sender may give by name: what it answers (--re: to that
    // message's sender unless --to says otherwise) and the task it carries
    // on (--task); the hop is still keepane's, so the limit still holds.
    let (code, out, err) = h.cli(&["send-message", "--re", &fresh, "about that"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, got, _) = h.cli_in(Some(a), &["read-message"]).await;
    assert!(
        got.contains(&format!(" task={fresh} ")) && got.contains(" hop=1") && got.contains(&format!(" re={fresh}]")),
        "{out}: {got}"
    );
    let (code, _, err) = h.cli(&["send-message", "--to", &pb, "--task", &id, "more of it"]).await;
    assert!(code != 0 && err.contains("message-hop-limit"), "past the furthest hop of task #{id}: {err}");
    h.cli(&["set", "-g", "message-hop-limit", "8"]).await;
    let (code, out, err) = h.cli(&["send-message", "--to", &pb, "--task", &id, "more of it"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, trace, _) = h.cli(&["trace-message", &msg_id(&out)]).await;
    assert!(trace.contains(&format!("task #{id} · hop 2")), "{trace}");
    // Answering what came from outside any pane needs a place to go.
    let (_, out, _) = h.cli(&["send-message", "--to", &pb, "from outside"]).await;
    let outside = msg_id(&out);
    let (code, _, err) = h.cli(&["send-message", "--re", &outside, "x"]).await;
    assert!(code != 0 && err.contains("--re") && err.contains("say where with --to"), "{err}");
    let (code, _, err) = h.cli(&["send-message", "--re", &outside, "--to", &pb, "x"]).await;
    assert_eq!(code, 0, "with --to it goes: {err}");
    for (argv, why) in [
        (vec!["send-message", "--re", "999999", "x"], "no message #999999"),
        (vec!["send-message", "--to", &pb, "--task", "999999", "x"], "no task #999999"),
        (vec!["send-message", "--to", &pb, "--re", &fresh, "--task", &id, "x"], "is in task"),
        (vec!["send-message", "--to", &pb, "--from", "%x", "x"], "keepane's to fill in"),
        (vec!["send-message", "--to", &pb, "--hop", "0", "x"], "keepane's to fill in"),
        (vec!["send-message", "--re", "x1", "x"], "a message number"),
    ] {
        let (code, _, err) = h.cli(&argv).await;
        assert!(code != 0 && err.contains(why), "{argv:?}: {err}");
    }
    // pane-ready counts only in an ai pane; outside any pane -q is quiet.
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    let (code, _, err) = h.cli(&["pane-ready"]).await;
    assert!(code != 0 && err.contains("not run inside"), "{err}");
    assert_eq!(h.cli(&["pane-ready", "-q"]).await.0, 0);
    // A work mode is changed in the pane itself: nothing run in one pane
    // turns another into a shell that runs what it is sent...
    let (code, _, err) = h.cli_in(Some(a), &["set-work-mode", "-t", &pb, "shell"]).await;
    assert!(code != 0 && err.contains("changes only the pane it runs in"), "{err}");
    assert_eq!(ask_pane(&h, b, "#{pane_work_mode}").await, "ai");
    // ...in the pane itself, whatever the pane is, and from outside every
    // pane (a terminal, the C-b : prompt).
    assert_eq!(h.cli_in(Some(b), &["set-work-mode", "normal"]).await.0, 0);
    assert_eq!(h.cli_in(Some(b), &["set-work-mode", "-t", &pb, "ai"]).await.0, 0, "-t naming itself");
    assert_eq!(h.cli(&["set-work-mode", "-t", &pb, "shell"]).await.0, 0);
    // Names are anyone's to give.
    assert_eq!(h.cli_in(Some(a), &["rename-pane", "-t", &pb, "worker"]).await.0, 0);
    assert_eq!(h.cli_in(Some(b), &["rename-pane", "-t", &pa, "boss"]).await.0, 0);
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_messages_are_managed_limited_and_logged() {
    let h = Harness::start("mail-queue").await;
    h.cli(&["new", "-d", "-s", "q"]).await;
    // Another session keeps the server up when q's only pane closes.
    h.cli(&["new", "-d", "-s", "keep"]).await;
    let p = pane_id(&h, "q:0.0").await;
    let t = format!("%{p}");
    let mut ids = Vec::new();
    for text in ["one", "two", "three"] {
        let (_, out, _) = h.cli(&["send-message", "-t", &t, text]).await;
        ids.push(msg_id(&out));
    }
    let order = |list: &str| -> Vec<String> {
        list.lines()
            .filter_map(|l| l.trim().strip_prefix('#'))
            .map(|l| l.split_whitespace().next().unwrap().to_string())
            .collect()
    };
    h.cli(&["move-message", &ids[2], "top"]).await;
    let (_, list, _) = h.cli(&["list-messages", "-t", &t]).await;
    assert_eq!(order(&list), [ids[2].clone(), ids[0].clone(), ids[1].clone()], "{list}");
    // Deleted, then brought back where it was.
    assert_eq!(h.cli(&["drop-message", &ids[0]]).await.0, 0);
    let (_, trace, _) = h.cli(&["trace-message", &ids[0]]).await;
    assert!(trace.contains("dropped") && trace.contains("deleted by user"), "{trace}");
    let (code, _, err) = h.cli(&["drop-message", "-u"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, list, _) = h.cli(&["list-messages", "-t", &t]).await;
    assert_eq!(order(&list), [ids[2].clone(), ids[0].clone(), ids[1].clone()], "{list}");
    // Limits are options, and say so when they refuse.
    h.cli(&["set", "-g", "message-inbox-limit", "3"]).await;
    let (code, _, err) = h.cli(&["send-message", "-t", &t, "four"]).await;
    assert!(code != 0 && err.contains("inbox is full"), "{err}");
    h.cli(&["set", "-g", "message-max-size", "1K"]).await;
    let (code, _, err) = h.cli(&["send-message", "-t", "q", &"x".repeat(2000)]).await;
    assert!(code != 0 && err.contains("message-max-size"), "{err}");
    let (code, _, err) = h.cli(&["set", "-g", "message-hop-limit", "0"]).await;
    assert!(code != 0 && err.contains("1 to 100"), "{err}");
    // A pane that closes drops what waited for it.
    h.cli(&["kill-pane", "-t", &t]).await;
    let (_, trace, _) = h.cli(&["trace-message", &ids[1]]).await;
    assert!(trace.contains("dropped") && trace.contains("its pane closed"), "{trace}");
    // Everything above is in the event log, envelope and all.
    keepane::histlog::flush(Duration::from_secs(5));
    let dir = keepane::histlog::events_dir().join(keepane::histlog::safe_name(&h.socket));
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let log = std::fs::read_to_string(dir.join(format!("{day}.jsonl"))).unwrap_or_default();
    // The last lines, as a watcher asks for them every second: from memory.
    let (_, tail, _) = h.cli(&["list-events", "-n", "2"]).await;
    let tail: Vec<&str> = tail.lines().collect();
    assert_eq!(tail.len(), 2, "{tail:?}");
    assert!(tail.iter().all(|l| log.contains(l)), "the same lines as the file: {tail:?}");
    // Off is off at once: nothing more is written.
    let lines = log.lines().count();
    h.cli(&["set", "-g", "event-log", "off"]).await;
    h.cli(&["send-message", "-t", "keep", "unlogged"]).await;
    keepane::histlog::flush(Duration::from_secs(5));
    let after = std::fs::read_to_string(dir.join(format!("{day}.jsonl"))).unwrap_or_default();
    assert_eq!(after.lines().count(), lines, "event-log off still wrote:\n{after}");
    for want in [
        format!(r#""ev":"sent","msg":{{"keepane":1,"id":{},"#, ids[0]),
        format!(r#""ev":"moved","id":{},"from":2,"to":0"#, ids[2]),
        format!(r#""ev":"dropped","id":{},"why":"deleted by user""#, ids[0]),
        format!(r#""ev":"restored","id":{}"#, ids[0]),
        r#""ev":"rejected""#.to_string(),
    ] {
        assert!(log.contains(&want), "{want} not in the event log:\n{log}");
    }
    h.cli(&["kill-server"]).await;
}

/// What waits for a person goes to the agent when the pane goes into `ai`,
/// and back the other way; a shell's command stays a shell's. What still
/// waits for another mode is said on the status line, and each move is in
/// the event log.
#[tokio::test(flavor = "multi_thread")]
async fn queued_messages_go_with_the_pane_between_a_person_and_an_agent() {
    let h = Harness::start("mail-follow").await;
    // A shell without keepane's prompt hook: in shell mode it is never
    // free, so what is sent for the shell waits; and no prompt of its
    // takes back the agent's word below.
    h.cli(&["new", "-d", "-s", "f"]).await;
    let p = pane_id(&h, "f:0.0").await;
    let t = format!("%{p}");
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "f"]).await;
    // For a person (the pane is in normal mode).
    let person = msg_id(&h.cli(&["send-message", "-t", &t, "for a person"]).await.1);
    // Into a shell: it does not become a command; the shell's own waits.
    h.cli(&["set-work-mode", "-t", &t, "shell"]).await;
    assert_eq!(ask_pane(&h, p, "#{pane_idle}").await, "0", "no prompt hook heard: never free");
    let shell = msg_id(&h.cli(&["send-message", "-t", &t, "echo shell-one"]).await.1);
    // Into ai: the person's goes with it, the shell's stays.
    h.cli(&["set-work-mode", "-t", &t, "ai"]).await;
    let (_, list, _) = h.cli(&["list-messages", "-t", &t]).await;
    let line = |id: &str| list.lines().find(|l| l.contains(&format!("#{id} "))).unwrap_or_default().to_string();
    assert!(!line(&person).contains("[sent for"), "{list}");
    assert!(line(&shell).contains("[sent for shell]"), "{list}");
    h.cli_in(Some(p), &["pane-ready"]).await;
    let (_, trace, _) = h.cli(&["trace-message", &person]).await;
    assert!(trace.starts_with(&format!("#{person} delivered")) && trace.contains(" via=ai "), "{trace}");
    // Back to normal: what was queued for the agent waits for a person.
    let agent = msg_id(&h.cli(&["send-message", "-t", &t, "for the agent"]).await.1);
    h.cli(&["set-work-mode", "-t", &t, "normal"]).await;
    let (_, list, _) = h.cli(&["list-messages", "-t", &t]).await;
    assert!(list.lines().any(|l| l.contains(&format!("#{agent} ")) && !l.contains("[sent for")), "{list}");
    let (_, said, _) = h.cli(&["show-messages"]).await;
    for want in [
        format!("{t} is in shell mode: 1 message sent for normal wait for that mode (list-messages -t {t})"),
        format!("{t} is in ai mode: 1 message sent for shell wait for that mode"),
        format!("{t} is in normal mode: 1 message for it wait for read-message; 1 message sent for shell wait"),
    ] {
        assert!(said.contains(&want), "{want} not said:\n{said}");
    }
    keepane::histlog::flush(Duration::from_secs(5));
    let dir = keepane::histlog::events_dir().join(keepane::histlog::safe_name(&h.socket));
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let log = std::fs::read_to_string(dir.join(format!("{day}.jsonl"))).unwrap_or_default();
    for want in [
        format!(r#""ev":"via","id":{person},"from":"normal","to":"ai","by":"user""#),
        format!(r#""ev":"via","id":{agent},"from":"ai","to":"normal","by":"user""#),
    ] {
        assert!(log.contains(&want), "{want} not in the event log:\n{log}");
    }
    assert!(!log.contains(&format!(r#""ev":"via","id":{shell},"#)), "the shell's stayed:\n{log}");
    h.cli(&["kill-server"]).await;
}

/// A Y2K theme's status line, as the server expands it for a pane: nothing
/// about an agent (and no stray `}` or `,`) for a shell; `● [在线]` once an
/// agent runs there; in an `ai` pane `● [忙碌中]` while it works, `● [在线]`
/// again after.
#[tokio::test(flavor = "multi_thread")]
async fn a_y2k_theme_says_the_panes_agent_as_a_friend_list_does() {
    let h = Harness::start("y2kstatus").await;
    h.cli(&["new", "-d", "-s", "d"]).await;
    let p = pane_id(&h, "d:0.0").await;
    let t = format!("%{p}");
    assert_eq!(h.cli(&["set", "-g", "theme", "y2k-sky"]).await.0, 0);
    let right = h.cli(&["show-options", "-gv", "status-right"]).await.1.trim_end_matches(['\r', '\n']).to_string();
    let words = ["[在线]", "[忙碌中]", "[等你回话]"];
    let said = |s: &str| words.iter().filter(|w| s.contains(*w)).count();
    let shell = ask_pane(&h, p, &right).await;
    assert!(said(&shell) == 0 && !shell.contains('}') && !shell.starts_with(','), "a shell: {shell:?}");
    let toy = toy_agent();
    h.cli(&["send-keys", "-t", &t, &toy.display().to_string(), "Enter"]).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut refused = 0;
    while !h.cli(&["list-agents"]).await.1.contains(&format!("%{p} d:0.0 toy ")) {
        // Linux "Text file busy": again, as in the test below.
        let screen = h.cli(&["capture-pane", "-p", "-t", &t]).await.1;
        if screen.matches("Text file busy").count() > refused {
            refused += 1;
            h.cli(&["send-keys", "-t", &t, &toy.display().to_string(), "Enter"]).await;
        }
        assert!(Instant::now() < deadline, "the toy agent not seen:\n{screen}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // A `normal` pane: busy or free is not known (`-`); the agent is there.
    let there = ask_pane(&h, p, &right).await;
    assert!(there.contains("● [在线]") && said(&there) == 1, "{there:?}");
    // An `ai` pane: as its agent says.
    h.cli(&["set-work-mode", "-t", &t, "ai"]).await;
    assert_eq!(h.cli_in(Some(p), &["pane-ready", "-q", "--agent", "toy"]).await.0, 0);
    let online = ask_pane(&h, p, &right).await;
    assert!(online.contains("● [在线]") && said(&online) == 1, "{online:?}");
    assert_eq!(h.cli_in(Some(p), &["pane-busy", "-q", "--agent", "toy"]).await.0, 0);
    let busy = ask_pane(&h, p, &right).await;
    assert!(busy.contains("● [忙碌中]") && said(&busy) == 1, "{busy:?}");
    assert_eq!(h.cli_in(Some(p), &["pane-ready", "-q", "--agent", "toy"]).await.0, 0);
    assert!(ask_pane(&h, p, &right).await.contains("● [在线]"));
    h.cli(&["kill-server"]).await;
}

/// An agent keepane has no code for, from a definition file (`toy`): its
/// process is known by name, its hooks' `pane-busy` keeps a message out
/// until its `pane-ready`, its screen's words make it wait for you, and
/// `agent-defs` lists the definitions (docs/design/agent-defs.md).
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_from_a_definition_file_is_known_busy_free_and_waiting() {
    let h = Harness::start("agent-def").await;
    h.cli(&["new", "-d", "-s", "d"]).await;
    let p = pane_id(&h, "d:0.0").await;
    let t = format!("%{p}");
    // Named: a pane's waits are told (`done-panes named`).
    h.cli(&["rename-pane", "-t", &t, "toyp"]).await;
    let (_, defs, _) = h.cli(&["agent-defs"]).await;
    assert!(defs.lines().any(|l| l.starts_with("toy ") && l.contains("toyagent") && l.ends_with("toy.toml")), "{defs}");
    assert!(defs.lines().any(|l| l.starts_with("codewhale ")), "the shipped one: {defs}");
    // Started in the pane: known by its program's name.
    let toy = toy_agent();
    h.cli(&["send-keys", "-t", &t, &toy.display().to_string(), "Enter"]).await;
    // Waited for as `wait_for_cli` does, saying what the pane shows when it
    // is not seen (did the program start at all?).
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut refused = 0;
    loop {
        let (_, out, _) = h.cli(&["list-agents"]).await;
        if out.contains(&format!("%{p} d:0.0 toy ")) {
            break;
        }
        // Linux: the copy just written can still be open for writing in a
        // child another test's thread forked at that moment, and the shell
        // is refused ("Text file busy"; 2026-12-09 twice in a row): again,
        // each time it is, until the deadline.
        let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", &t]).await;
        let busy = screen.matches("Text file busy").count();
        if busy > refused {
            refused = busy;
            h.cli(&["send-keys", "-t", &t, &toy.display().to_string(), "Enter"]).await;
        }
        if Instant::now() > deadline {
            let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", &t]).await;
            let (_, panes, _) =
                h.cli(&["list-panes", "-t", "d", "-F", "#{pane_id} #{pane_current_command} #{pane_pid}"]).await;
            panic!("the toy agent not seen: {out:?}\npane:\n{screen}\npanes: {panes}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    h.cli(&["set-work-mode", "-t", &t, "ai"]).await;
    // Its screen says it asks: a wait, told. (First: a pane's notices come
    // a few seconds apart at the closest, and its turn's end below is one.)
    h.cli(&["send-keys", "-t", &t, "echo toy asks now", "Enter"]).await;
    h.wait_for_cli("the screen's wait told", &["list-done"], |_, out| {
        out.lines().any(|l| l.contains("toyp") && l.contains("waits for you") && l.to_lowercase().contains("toy asks"))
    })
    .await;
    // Its hooks: free, then busy (a turn of its own), a message waits, free
    // again and the message goes in.
    assert_eq!(h.cli_in(Some(p), &["pane-ready", "-q", "--agent", "toy"]).await.0, 0);
    assert_eq!(ask_pane(&h, p, "#{pane_state}").await, "idle");
    assert_eq!(h.cli_in(Some(p), &["pane-busy", "-q", "--agent", "toy"]).await.0, 0);
    assert_eq!(ask_pane(&h, p, "#{pane_state}").await, "busy");
    let (_, sent, _) = h.cli(&["send-message", "-t", &t, "hello toy"]).await;
    assert!(sent.contains("queued") && sent.contains("busy"), "{sent}");
    let id = msg_id(&sent);
    assert_eq!(h.cli_in(Some(p), &["pane-ready", "-q", "--agent", "toy"]).await.0, 0);
    let (_, trace, _) = h.cli(&["trace-message", &id]).await;
    assert!(trace.starts_with(&format!("#{id} delivered")), "{trace}");
    // Outside a pane, -q says nothing; without, it says why.
    assert_eq!(h.cli(&["pane-busy", "-q"]).await.0, 0);
    let (code, _, err) = h.cli(&["pane-busy"]).await;
    assert!(code != 0 && err.contains("not run inside"), "{err}");
    keepane::histlog::flush(Duration::from_secs(5));
    let dir = keepane::histlog::events_dir().join(keepane::histlog::safe_name(&h.socket));
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    let log = std::fs::read_to_string(dir.join(format!("{day}.jsonl"))).unwrap_or_default();
    assert!(log.contains(r#""what":"busy","by":"hook""#), "the hook's busy in the event log:\n{log}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pane_keeps_its_name_and_work_mode_through_save_and_restore() {
    let h = Harness::start("mail-save").await;
    h.cli(&["new", "-d", "-s", "keep"]).await;
    h.cli(&["new", "-d", "-s", "sv"]).await;
    let p = pane_id(&h, "sv:0.0").await;
    h.cli(&["rename-pane", "-t", &format!("%{p}"), "saved-one"]).await;
    h.cli(&["set-work-mode", "-t", "%saved-one", "ai"]).await;
    h.cli(&["send-message", "-t", "%saved-one", "not kept"]).await;
    let (code, _, err) = h.cli(&["save-session", "-t", "sv"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["kill-session", "-t", "sv"]).await;
    let (code, _, err) = h.cli(&["restore-session", "sv"]).await;
    assert_eq!(code, 0, "{err}");
    let q = pane_id(&h, "%saved-one").await;
    assert_ne!(p, q, "a new pane, found by the old name");
    assert_eq!(ask_pane(&h, q, "#{pane_work_mode} #{pane_inbox}").await, "ai 0", "the mode is back, the inbox is not");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_makes_panes_within_its_limits_and_owns_them() {
    let h = Harness::start("mail-create").await;
    h.cli(&["new", "-d", "-s", "boss"]).await;
    h.cli(&["new", "-d", "-s", "other"]).await;
    let (a, o) = (pane_id(&h, "boss:0.0").await, pane_id(&h, "other:0.0").await);
    // Both are agents' panes: what they make is theirs, within limits.
    h.cli(&["set-work-mode", "-t", &format!("%{a}"), "ai"]).await;
    h.cli(&["set-work-mode", "-t", &format!("%{o}"), "ai"]).await;
    // A plain program not in the default agent-commands, and a shell
    // keepane hands commands to.
    let plain = if cfg!(windows) { "cmd.exe" } else { "cat" };
    let shell: &[&str] = if cfg!(windows) { &["pwsh", "-NoLogo", "-NoProfile"] } else { &["bash"] };
    // Only agent-commands programs, from inside a pane.
    let (code, _, err) = h.cli_in(Some(a), &["create-pane", "-k", "window", "--", plain]).await;
    assert!(code != 0 && err.contains("agent-commands"), "{err}");
    h.cli(&["set", "-g", "agent-commands", if cfg!(windows) { "cmd pwsh" } else { "cat bash" }]).await;
    let (code, out, err) = h
        .cli_in(Some(a), &["create-pane", "-k", "window", "-n", "child", "-m", "ai", "-M", "first task", "--", plain])
        .await;
    assert_eq!(code, 0, "{err}");
    let mut lines = out.lines();
    let who: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
    assert_eq!(who[2..], ["child", "ai"], "{out}");
    assert!(lines.next().unwrap_or_default().contains("queued"), "the first task waits for it: {out}");
    // Once made, its mode is changed in it: not even its creator switches
    // it (to a shell that runs what it is sent) from elsewhere.
    let (code, _, err) = h.cli_in(Some(a), &["set-work-mode", "-t", "%child", "shell"]).await;
    assert!(code != 0 && err.contains("changes only the pane it runs in"), "{err}");
    // A shell made for an agent takes commands unless told otherwise.
    let (_, out, err) = h.cli_in(Some(a), &[&["create-pane", "-n", "sh1", "--"], shell].concat()).await;
    assert!(out.contains(" sh1  shell"), "{out} {err}");
    // The line of creators has one budget.
    h.cli(&["set", "-g", "agent-pane-limit", "3"]).await;
    let c = pane_id(&h, "%child").await;
    assert_eq!(h.cli_in(Some(c), &["create-pane", "-k", "window", "--", plain]).await.0, 0, "grandchild");
    let (code, _, err) = h.cli_in(Some(a), &["create-pane", "-k", "window", "--", plain]).await;
    assert!(code != 0 && err.contains("agent-pane-limit 3"), "{err}");
    // A person is not an agent: no list, no budget, no owner.
    assert_eq!(h.cli(&["create-pane", "-k", "window", "-t", "other", "--", plain]).await.0, 0);
    // Closing what it made frees the budget.
    assert_eq!(h.cli_in(Some(a), &["kill-pane", "-t", "%sh1"]).await.0, 0);
    assert_eq!(h.cli_in(Some(a), &["create-pane", "-k", "window", "--", plain]).await.0, 0);
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_talks_to_keepane_over_mcp_as_its_pane() {
    let h = Harness::start("mcp").await;
    h.cli(&["new", "-d", "-s", "m"]).await;
    h.cli(&["new-window", "-d", "-t", "m"]).await;
    let (a, b) = (pane_id(&h, "m:0.0").await, pane_id(&h, "m:1.0").await);
    h.cli(&["rename-pane", "-t", &format!("%{b}"), "peer"]).await;
    // The agent's pane.
    h.cli(&["set-work-mode", "-t", &format!("%{a}"), "ai"]).await;
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"whoami","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"send_message","arguments":{"to":"%peer","text":"-from mcp"}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"list_messages","arguments":{"pane":"%peer"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"kill_pane","arguments":{"pane":"%peer"}}}"#,
        r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"current_message","arguments":{}}}"#,
    ];
    let socket = h.socket.clone();
    let lines = tokio::task::spawn_blocking(move || {
        use std::io::{BufRead, Write};
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_keepane"))
            .args(["-L", &socket, "mcp"])
            // A pane's program has both: its server's socket and its pane.
            .env("KEEPANE", &socket)
            .env("KEEPANE_PANE", a.to_string())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for r in requests {
            writeln!(stdin, "{r}").unwrap();
        }
        drop(stdin); // the agent is done: the server ends
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        let lines: Vec<serde_json::Value> = out.lines().map(|l| serde_json::from_str(&l.unwrap()).unwrap()).collect();
        assert!(child.wait().unwrap().success());
        lines
    })
    .await
    .unwrap();
    assert_eq!(lines.len(), 6, "a reply for every request, none for the notification: {lines:?}");
    let text = |i: usize| lines[i]["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
    let error = |i: usize| lines[i]["result"]["isError"].as_bool().unwrap_or(false);
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "keepane");
    assert!(text(1).contains("m:0.0") && !error(1), "it is the pane it runs in: {}", text(1));
    assert!(text(2).contains("queued for") && !error(2), "{}", text(2));
    assert!(text(3).contains("-from mcp") && text(3).contains(&format!(".%{a} (ai)")), "sent as its pane: {}", text(3));
    assert!(!error(4), "a pane closed (kept a moment for undo-kill): {}", text(4));
    assert!(text(5).contains("not working on a message"), "{}", text(5));
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_taken_while_its_pane_was_killed_stays_with_the_taker() {
    let h = Harness::start("mail-undo").await;
    h.cli(&["new", "-d", "-s", "u"]).await;
    h.cli(&["split-window", "-t", "u"]).await;
    let (a, b) = (pane_id(&h, "u:0.0").await, pane_id(&h, "u:0.1").await);
    h.cli(&["rename-pane", "-t", &format!("%{b}"), "solo"]).await;
    h.cli(&["kill-pane", "-t", "%solo"]).await;
    // While it is kept for undo-kill, its name looks free, and is taken.
    assert_eq!(h.cli(&["rename-pane", "-t", &format!("%{a}"), "solo"]).await.0, 0);
    let (code, _, err) = h.cli(&["undo-kill"]).await;
    assert_eq!(code, 0, "{err}");
    assert_eq!(ask_pane(&h, b, "[#{pane_name}]").await, "[]", "the pane that came back has none");
    assert_eq!(pane_id(&h, "%solo").await, a, "the name stays with the one that took it");
    let (_, names, _) = h.cli(&["list-panes", "-a", "-F", "#{pane_name}"]).await;
    assert_eq!(names.lines().filter(|n| *n == "solo").count(), 1, "{names}");
    h.cli(&["kill-server"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pane_made_for_an_agent_is_the_one_it_asked_for_whatever_hooks_do() {
    let h = Harness::start("mail-hook").await;
    h.cli(&["new", "-d", "-s", "hk"]).await;
    // A hook that makes one more pane in every new window.
    h.cli(&["set-hook", "-g", "after-new-window", "split-window -d"]).await;
    let (code, out, err) =
        h.cli(&["create-pane", "-k", "window", "-t", "hk", "-n", "mine", "-m", "ai", "--", SH]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("hk:1.0  mine  ai"), "the window's own pane, not the hook's: {out}");
    // (The hook split the window in view, hk:0.)
    assert_eq!(ask_pane(&h, pane_id(&h, "hk:0.1").await, "[#{pane_name}] #{pane_work_mode}").await, "[] normal");
    h.cli(&["kill-server"]).await;
}

/// `show-changes` (docs/design/link.md, decision 17): the server's changes
/// in order, numbered, asked for after a number; a command the shell ran
/// labelled on its bytes; and a copy that starts from the snapshot and is
/// fed the changes after it shows what the pane shows.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_fed_the_changes_after_a_snapshot_shows_what_the_pane_shows() {
    use serde_json::Value;
    let h = Harness::start("changes").await;
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "ch", "-x", "100", "-y", "30"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "ch:0.0").await;
    let id = pane_id(&h, "ch:0.0").await;
    let json = |out: &str| serde_json::from_str::<Value>(out).unwrap_or_else(|e| panic!("{e}: {out}"));
    let bytes = |v: &Value| keepane::link::unb64(v.as_str().unwrap()).unwrap();

    // Where a copy starts: every pane's screen, and the number it is at.
    let (_, out, _) = h.cli(&["show-changes", "-S", "-J"]).await;
    let snap = json(&out);
    let start = snap["seq"].as_u64().unwrap();
    let mine = snap["panes"].as_array().unwrap().iter().find(|p| p["id"].as_u64() == Some(u64::from(id))).unwrap();
    let (cols, rows) = (mine["cols"].as_u64().unwrap() as u16, mine["rows"].as_u64().unwrap() as u16);
    let mut copy = vt100::Parser::new(rows, cols, 0);
    assert!(copy.screen_mut().restore(&bytes(&mine["screen"])), "its terminal model, whole");
    let mut at = mine["at"].as_u64().unwrap();

    // A command, a resize, and a second window.
    h.cli(&["send-keys", "-t", "ch:0.0", "echo journal-ok", "Enter"]).await;
    h.wait_for_cli("the command labelled", &["show-changes", "-J", "-s", &start.to_string()], |_, out| {
        out.contains("\"command_end\":{\"command\":\"echo journal-ok\"")
    })
    .await;
    h.cli(&["resize-window", "-t", "ch", "-x", "90", "-y", "25"]).await;
    h.cli(&["new-window", "-d", "-t", "ch"]).await;
    h.wait_joined("ch:0.0", "the prompt back", |t| t.matches("journal-ok").count() >= 2).await;
    // The changes after the snapshot, fed to the copy.
    let (_, out, _) = h.cli(&["show-changes", "-J", "-s", &start.to_string()]).await;
    let got = json(&out);
    assert_eq!(got["gap"], false);
    let entries = got["entries"].as_array().unwrap();
    assert!(entries.windows(2).all(|w| w[0]["seq"].as_u64() < w[1]["seq"].as_u64()), "in order");
    assert!(entries.iter().all(|e| e["seq"].as_u64().unwrap() > start), "only after the number");
    let shapes: Vec<&Value> = entries.iter().filter_map(|e| e.get("shape")).collect();
    let windows = |s: &Value| s["sessions"][0]["windows"].as_array().unwrap().len();
    assert_eq!(shapes.last().map(|s| windows(s)), Some(2), "the second window in the shape");
    for e in entries.iter().filter(|e| e["pane"].as_u64() == Some(u64::from(id))) {
        if let Some(o) = e.get("output") {
            assert_eq!(o["at"].as_u64(), Some(at), "each output where the one before ended");
            let b = bytes(&o["bytes"]);
            at += b.len() as u64;
            copy.process(&b);
        } else if let Some(s) = e.get("size") {
            copy.screen_mut().set_size(s["rows"].as_u64().unwrap() as u16, s["cols"].as_u64().unwrap() as u16);
        } else if let Some(r) = e.get("reset") {
            copy = vt100::Parser::new(r["rows"].as_u64().unwrap() as u16, r["cols"].as_u64().unwrap() as u16, 0);
            copy.process(&bytes(&r["bytes"]));
        } else if let Some(s) = e.get("screen") {
            assert!(copy.screen_mut().restore(&bytes(&s["snapshot"])));
        }
    }
    let (_, screen, _) = h.cli(&["capture-pane", "-p", "-t", "ch:0.0"]).await;
    let trim = |s: &str| s.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_end().to_string();
    // Row by row, as capture-pane prints them (contents() joins wrapped rows).
    let rows = copy.screen().rows(0, copy.screen().size().1).collect::<Vec<_>>().join("\n");
    assert_eq!(trim(&rows), trim(&screen), "the copy shows what the pane shows");
    assert_eq!(copy.screen().size(), (24, 90), "its size too (the status line takes a row)");
    // One pane's only: no other pane's changes, the shapes still.
    let (_, out, _) = h.cli(&["show-changes", "-J", "-s", &start.to_string(), "-t", "ch:0.0"]).await;
    let one = json(&out);
    assert!(
        one["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e.get("shape").is_some() || e["pane"].as_u64() == Some(u64::from(id)))
    );
    // Read as a list.
    let (_, out, _) = h.cli(&["show-changes", "-s", &start.to_string()]).await;
    assert!(out.contains(&format!("%{id} command ends: echo journal-ok")), "{out}");

    let last = |out: &str| json(out)["last"].as_u64().unwrap().to_string();
    let pane_changes = |out: &str, pane: u32, kind: &str| -> Vec<Value> {
        json(out)["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["pane"].as_u64() == Some(u64::from(pane)))
            .filter_map(|e| e.get(kind).cloned())
            .collect()
    };
    // More than a pane keeps between two looks of the server (1 MiB),
    // printed between two asks: still every byte, since the server looks
    // after every batch of events, not only when asked.
    let (_, out, _) = h.cli(&["show-changes", "-J"]).await;
    let before = last(&out);
    let flood = if cfg!(windows) {
        "1..24000 | % { 'flood-line-' + $_ + ('.' * 60) }; 'flood-done'"
    } else {
        "for i in $(seq 1 24000); do printf 'flood-line-%s%060d\\n' $i 0; done; echo flood-done"
    };
    h.cli(&["send-keys", "-t", "ch:0.0", flood, "Enter"]).await;
    h.wait_joined("ch:0.0", "the flood printed", |t| t.lines().any(|l| l.trim() == "flood-done")).await;
    let (_, out, _) = h.cli(&["show-changes", "-J", "-s", &before, "-t", "ch:0.0"]).await;
    let printed: usize = pane_changes(&out, id, "output").iter().map(|o| bytes(&o["bytes"]).len()).sum();
    assert!(pane_changes(&out, id, "reset").is_empty(), "not its screen in place of what it printed");
    assert!(printed > 1_500_000, "every byte: {printed}");
    // Taken when printed, not when asked: each change carries the time the
    // server took it, and the server takes them after every batch (a
    // command nobody asked about since, then a second's wait).
    let quiet = last(&out);
    h.cli(&["send-keys", "-t", "ch:0.0", "echo taken-when-printed", "Enter"]).await;
    h.wait_joined("ch:0.0", "it printed", |t| t.matches("taken-when-printed").count() >= 2).await;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let asked = chrono::Utc::now().timestamp_millis();
    let (_, out, _) = h.cli(&["show-changes", "-J", "-s", &quiet, "-t", "ch:0.0"]).await;
    let newest = json(&out)["entries"].as_array().unwrap().iter().filter_map(|e| e["at"].as_i64()).max().unwrap();
    assert!(newest <= asked - 800, "taken {} ms before it was asked for", asked - newest);
    // Its history cleared: its model made again, fed its screen.
    let before = last(&out);
    // (It takes no -t: the current pane, ch:0.0.)
    let (code, _, err) = h.cli(&["clear-history"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["show-changes", "-J", "-s", &before]).await;
    let resets = pane_changes(&out, id, "reset");
    assert_eq!(resets.len(), 1, "{out}");
    assert!(String::from_utf8_lossy(&bytes(&resets[0]["bytes"])).contains("flood-done"));
    // A pane killed and brought back: its screen, since a copy lost it.
    h.cli(&["split-window", "-d", "-t", "ch:0"]).await;
    let second = pane_id(&h, "ch:0.1").await;
    h.wait_for_cli("the new pane known", &["show-changes", "-J"], |_, out| {
        out.contains(&format!("\"pane\":{second},"))
    })
    .await;
    h.cli(&["kill-pane", "-t", &format!("%{second}")]).await;
    let (_, out, _) = h.cli(&["show-changes", "-J"]).await;
    let before = last(&out);
    let (code, _, err) = h.cli(&["undo-kill"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["show-changes", "-J", "-s", &before]).await;
    let back = pane_changes(&out, second, "screen");
    assert_eq!(back.len(), 1, "{out}");
    let mut model = vt100::Parser::new(2, 2, 0);
    assert!(model.screen_mut().restore(&bytes(&back[0]["snapshot"])), "its terminal model, whole");
    let (code, _, err) = h.cli(&["show-changes", "-s", "nope"]).await;
    assert!(code != 0 && err.contains("bad number"), "{err}");
    // The biggest number there is: nothing after it, no error.
    let (code, out, err) = h.cli(&["show-changes", "-J", "-s", &u64::MAX.to_string()]).await;
    assert!(code == 0 && json(&out)["entries"].as_array().unwrap().is_empty(), "{out}{err}");
    h.cli(&["kill-server"]).await;
}

/// Whether `list-marks -J` output has a command that is `command` exactly
/// (the prompt not in it).
fn has_command(json: &str, command: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .is_some_and(|marks| marks.iter().any(|m| m["command"].as_str() == Some(command)))
}

/// The last line of a pane's text that is not blank.
fn last_line(screen: &str) -> String {
    screen.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or_default().trim_end().to_string()
}

/// A shell keepane gives its hook to (PowerShell; bash).
#[cfg(windows)]
const HOOKED_SHELL: &[&str] = &["pwsh", "-NoLogo", "-NoProfile"];
#[cfg(unix)]
const HOOKED_SHELL: &[&str] = &["bash"];

/// The history file `HOOKED_SHELL` shares between its sessions.
fn shared_history_file() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .map(|a| std::path::Path::new(&a).join(r"Microsoft\Windows\PowerShell\PSReadLine\ConsoleHost_history.txt"))
    } else {
        std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".bash_history"))
    }
}

/// `set-environment` reaches the shells already running: a shell at its
/// prompt takes a change at its next one, so what it runs then (a program
/// it starts too) has it, and `-u` unsets it there. A change made before a
/// pane started is not made again in it, so its own setting since stays.
#[tokio::test(flavor = "multi_thread")]
async fn set_environment_reaches_the_shells_already_running() {
    let h = Harness::start("envlive").await;
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "env", "-x", "120", "-y", "30"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "env:0.0").await;
    let show = |tag: &str| {
        if cfg!(windows) {
            format!("Write-Output \"[{tag}:$env:KP_LIVE]\"")
        } else {
            format!("echo \"[{tag}:$KP_LIVE]\"")
        }
    };
    h.cli(&["set-environment", "KP_LIVE", "first value"]).await;
    // The prompt it is at was drawn before the change; the next one takes it.
    h.cli(&["send-keys", "-t", "env:0.0", "Enter"]).await;
    h.cli(&["send-keys", "-t", "env:0.0", &show("1"), "Enter"]).await;
    h.wait_joined("env:0.0", "the value", |t| t.contains("[1:first value]")).await;
    // A program it starts from then on has it.
    let child = if cfg!(windows) {
        "pwsh -NoProfile -Command 'Write-Output \"[child:$env:KP_LIVE]\"'"
    } else {
        "sh -c 'echo \"[child:$KP_LIVE]\"'"
    };
    h.cli(&["send-keys", "-t", "env:0.0", child, "Enter"]).await;
    h.wait_joined("env:0.0", "the child's", |t| t.contains("[child:first value]")).await;
    // Changed, then unset.
    h.cli(&["set-environment", "KP_LIVE", "second"]).await;
    h.cli(&["send-keys", "-t", "env:0.0", "Enter"]).await;
    h.cli(&["send-keys", "-t", "env:0.0", &show("2"), "Enter"]).await;
    h.wait_joined("env:0.0", "the new value", |t| t.contains("[2:second]")).await;
    h.cli(&["set-environment", "-u", "KP_LIVE"]).await;
    h.cli(&["send-keys", "-t", "env:0.0", "Enter"]).await;
    h.cli(&["send-keys", "-t", "env:0.0", &show("3"), "Enter"]).await;
    h.wait_joined("env:0.0", "it unset", |t| t.contains("[3:]")).await;

    // A pane started after a change has it from the start, and does not
    // take it again over what it set itself since.
    h.cli(&["set-environment", "KP_LIVE", "at-start"]).await;
    let (code, _, err) = h.cli(&[&["new-window", "-d", "-t", "env"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "env:1.0").await;
    h.cli(&["send-keys", "-t", "env:1.0", &show("4"), "Enter"]).await;
    h.wait_joined("env:1.0", "the value it started with", |t| t.contains("[4:at-start]")).await;
    let own = if cfg!(windows) { "$env:KP_LIVE = 'mine'" } else { "export KP_LIVE=mine" };
    h.cli(&["send-keys", "-t", "env:1.0", own, "Enter"]).await;
    h.cli(&["send-keys", "-t", "env:1.0", "Enter"]).await;
    h.cli(&["send-keys", "-t", "env:1.0", &show("5"), "Enter"]).await;
    h.wait_joined("env:1.0", "its own value kept", |t| t.contains("[5:mine]")).await;
    h.cli(&["kill-server"]).await;
}

/// A WSL pane runs the user's own shell with keepane's hook: it says when
/// it is at its prompt, knows its pane (`KEEPANE_PANE` inside WSL), has
/// `set-environment`'s table from the start and takes a change at its next
/// prompt, marks its commands, and runs a message in `shell` mode.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_wsl_pane_gets_the_hook() {
    // A machine with no WSL distribution (CI's) has nothing to try.
    let usable = std::process::Command::new("wsl.exe").args(["-e", "true"]).output().is_ok_and(|o| o.status.success());
    if !usable {
        eprintln!("no WSL distribution here: skipped");
        return;
    }
    let h = Harness::start("wslhook").await;
    h.cli(&["set-environment", "KP_AT_START", "from the start"]).await;
    let (code, _, err) = h.cli(&["new", "-d", "-s", "w", "-x", "120", "-y", "30", "wsl.exe"]).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "w:0.0").await;
    let id = pane_id(&h, "w:0.0").await;
    h.cli(&["send-keys", "-t", "w:0.0", "echo \"[p:$KEEPANE_PANE][s:$KP_AT_START]\"", "Enter"]).await;
    h.wait_joined("w:0.0", "its pane and the table", |t| t.contains(&format!("[p:{id}][s:from the start]"))).await;
    h.cli(&["set-environment", "KP_WSL", "into wsl"]).await;
    h.cli(&["send-keys", "-t", "w:0.0", "Enter"]).await;
    h.cli(&["send-keys", "-t", "w:0.0", "echo \"[e:$KP_WSL]\"", "Enter"]).await;
    h.wait_joined("w:0.0", "the change", |t| t.contains("[e:into wsl]")).await;
    h.wait_for_cli("its commands marked", &["list-marks", "-J", "-t", "w:0.0"], |_, out| {
        has_command(out, "echo \"[e:$KP_WSL]\"")
    })
    .await;
    let (code, _, err) = h.cli(&["send-message", "--to", &format!("%{id}"), "echo from-a-''message"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_joined("w:0.0", "the message run", |t| t.lines().any(|l| l.trim() == "from-a-message")).await;
    h.cli(&["kill-server"]).await;
}

/// zsh and fish panes (where they are installed) get keepane's hook as
/// bash does: they say when they are at their prompt, take a
/// `set-environment` change at the next one, have their commands marked
/// (fish 4 marks them itself), and run a message in `shell` mode, in their
/// own syntax.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn zsh_and_fish_panes_get_the_hook() {
    let shells: Vec<&str> = ["zsh", "fish"].into_iter().filter(|s| keepane::config::which(s).is_some()).collect();
    if shells.is_empty() {
        eprintln!("neither zsh nor fish here: skipped");
        return;
    }
    let h = Harness::start("zshfish").await;
    for (i, shell) in shells.iter().enumerate() {
        let target = format!("s{i}:0.0");
        let (code, _, err) = h.cli(&["new", "-d", "-s", &format!("s{i}"), "-x", "120", "-y", "30", shell]).await;
        assert_eq!(code, 0, "{shell}: {err}");
        at_hooked_prompt(&h, &target).await;
        let id = pane_id(&h, &target).await;
        h.cli(&["set-environment", "KP_HOOKED", &format!("for {shell}")]).await;
        h.cli(&["send-keys", "-t", &target, "Enter"]).await;
        h.cli(&["send-keys", "-t", &target, "echo \"[e:$KP_HOOKED]\"", "Enter"]).await;
        h.wait_joined(&target, &format!("{shell}: the change"), |t| t.contains(&format!("[e:for {shell}]"))).await;
        // Marked, the command alone (where the prompt ends is known).
        h.wait_for_cli(&format!("{shell}: marked"), &["list-marks", "-J", "-t", &target], |_, out| {
            has_command(out, "echo \"[e:$KP_HOOKED]\"")
        })
        .await;
        let (code, _, err) = h.cli(&["send-message", "--to", &format!("%{id}"), "echo from-a-'message'"]).await;
        assert_eq!(code, 0, "{shell}: {err}");
        h.wait_joined(&target, &format!("{shell}: the message run"), |t| {
            t.lines().any(|l| l.trim() == "from-a-message")
        })
        .await;
        eprintln!("{shell}: hooked");
    }
    h.cli(&["kill-server"]).await;
}

/// What scrolled into the history log is found there: `find-text -H` names
/// its day and line beside the screens' hits; in the history picker `/`
/// looks through every day and Enter opens the viewer at the hit.
#[tokio::test(flavor = "multi_thread")]
async fn the_history_log_is_searched_every_day() {
    let h = Harness::start("hsearch").await;
    let marker = format!("hsearch-marker-{}", std::process::id());
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "hsearch"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    // The marker, then enough lines to push it off the screen into the log.
    h.cli(&["send-keys", "-t", "hsearch:0", &format!("echo {marker}"), "Enter"]).await;
    h.cli(&["send-keys", "-t", "hsearch:0", &count_to(60, "filler-"), "Enter"]).await;
    c.wait_for("filled", |s| s.contents().contains("filler-60")).await;
    // The log's hit says its day and line (the writer is a thread of its own).
    let in_log =
        |out: &str| out.lines().any(|l| l.contains(&marker) && l.split_whitespace().nth(1).is_some_and(is_day_line));
    h.wait_for_cli("the log's hit", &["find-text", "-H", "-t", "hsearch", &marker], |_, out| in_log(out)).await;
    let (code, out, _) = h.cli(&["find-text", "-H", "-t", "hsearch", &marker]).await;
    assert_eq!(code, 0);
    assert!(out.lines().any(|l| l.starts_with("hsearch:0.0") && l.contains(" -")), "the screen's hit too: {out}");
    let (code, _, err) = h.cli(&["find-text", "-H", "-t", "hsearch", "zzz-nowhere-at-all"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("nothing printed has"), "{err}");
    // -t narrows the log as it narrows the screens: down to the pane; not
    // another window, not another session.
    let (code, out, _) = h.cli(&["find-text", "-H", "-t", "hsearch:0.0", &marker]).await;
    assert!(code == 0 && out.lines().any(|l| l.split_whitespace().nth(1).is_some_and(is_day_line)), "{out}");
    h.cli(&["new-window", "-d", "-t", "hsearch"]).await;
    h.cli(&["new", "-d", "-s", "hsearch-other"]).await;
    for elsewhere in ["hsearch:1", "hsearch:1.0", "hsearch-other"] {
        let (code, out, _) = h.cli(&["find-text", "-H", "-t", elsewhere, &marker]).await;
        assert_eq!(code, 1, "{elsewhere}: {out}");
    }
    // The picker: `/`, the text, Enter; the hits; Enter: the viewer there.
    c.prefix('/').await;
    c.wait_for("the history picker", |s| s.contents().contains("/ every day")).await;
    c.type_str("/").await;
    c.wait_for("the search prompt", |s| s.contents().contains("(look through every day)")).await;
    c.type_str(&marker).await;
    c.enter().await;
    // The hint's start: its end gives way to the count beside it, which
    // holds the marker, whose process id can be 6 digits long.
    c.wait_for("the hits", |s| s.contents().contains("j/k move") && s.contents().contains(&marker)).await;
    c.enter().await;
    c.wait_for("the viewer at the hit", |s| {
        let t = s.contents();
        t.contains(".log") && t.contains("q quit") && t.contains(&marker)
    })
    .await;
    c.type_str("q").await;
    c.wait_for("the viewer gone", |s| !s.contents().contains("q quit")).await;
    h.cli(&["kill-server"]).await;
}

/// `prefix Y` lists the commands the panes' shells ran, newest first, a
/// failed one marked: `y` copies what one printed, `r` runs it again, `f`
/// filters, Enter goes to it in copy mode.
#[tokio::test(flavor = "multi_thread")]
async fn prefix_y_picks_a_command_any_pane_ran() {
    let h = Harness::start("marks").await;
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "cm", "-x", "120", "-y", "30"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "cm:0.0").await;
    let (ok, fail) =
        if cfg!(windows) { ("Write-Output picked-ok-one", "cmd /c exit 3") } else { ("echo picked-ok-one", "false") };
    h.cli(&["send-keys", "-t", "cm:0.0", ok, "Enter"]).await;
    h.wait_for_cli("the first marked", &["list-marks", "-J", "-t", "cm:0.0"], |_, out| has_command(out, ok)).await;
    // Enough after it that its line is in the scrollback.
    let after =
        if cfg!(windows) { "1..40 | % { \"after-$_\" }" } else { "for i in $(seq 1 40); do echo after-$i; done" };
    h.cli(&["send-keys", "-t", "cm:0.0", after, "Enter"]).await;
    h.wait_capture("cm:0.0", "the lines after", |s| s.contains("after-40")).await;
    h.cli(&["send-keys", "-t", "cm:0.0", fail, "Enter"]).await;
    h.wait_for_cli("the second marked", &["list-marks", "-J", "-t", "cm:0.0"], |_, out| has_command(out, fail)).await;
    // An empty Enter is no command: not listed.
    h.cli(&["send-keys", "-t", "cm:0.0", "Enter"]).await;
    at_hooked_prompt(&h, "cm:0.0").await;
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "cm"]).await;
    c.prefix('Y').await;
    c.wait_for("the picker", |s| s.contents().contains("y copy output")).await;
    let text = c.text();
    let rows: Vec<&str> = text.lines().filter(|l| l.contains('✓') || l.contains('✗') || l.contains('·')).collect();
    assert!(rows.first().is_some_and(|l| l.contains(fail) && l.contains('✗')), "newest first, failed marked:\n{text}");
    assert!(rows.get(1).is_some_and(|l| l.contains("after-")), "then the loop:\n{text}");
    assert!(rows.get(2).is_some_and(|l| l.contains("picked-ok-one") && l.contains('✓')), "then the oldest:\n{text}");
    assert_eq!(rows.len(), 3, "the empty Enter is no command: {rows:?}");
    // Down to the oldest, `y`: what it printed.
    c.type_str("j").await;
    c.type_str("j").await;
    c.type_str("y").await;
    h.wait_buffer("its output", |b| b.trim() == "picked-ok-one").await;
    // `f` keeps the lines that hold what is typed (the picker covers the pane).
    c.prefix('Y').await;
    c.wait_for("the picker again", |s| s.contents().contains("y copy output")).await;
    c.type_str("f").await;
    c.type_str("picked").await;
    c.enter().await;
    c.wait_for("filtered", |s| s.contents().contains("[filter: picked]") && !s.contents().contains(fail)).await;
    c.key(VK_ESCAPE, '\x1b', 0).await;
    c.wait_for("the picker gone", |s| !s.contents().contains("y copy output")).await;
    // `r` on the older one runs it again; Enter goes to it in copy mode.
    c.prefix('Y').await;
    c.wait_for("the picker once more", |s| s.contents().contains("y copy output")).await;
    c.type_str("j").await;
    c.type_str("j").await;
    c.type_str("r").await;
    // Its first run is in the scrollback by now: on the screen, it ran again.
    h.wait_joined("cm:0.0", "it ran again", |t| t.matches("picked-ok-one").count() >= 2).await;
    // Enter on the older one: copy mode, scrolled back to its line.
    h.wait_for_cli("at its prompt", &["display-message", "-p", "-t", "cm:0.0", "#{pane_state}"], |_, o| {
        o.trim() == "idle"
    })
    .await;
    c.prefix('Y').await;
    c.wait_for("the picker last", |s| s.contents().contains("y copy output")).await;
    // Its first run, older than the one just now and off the screen.
    let older =
        c.text().lines().collect::<Vec<_>>().iter().rposition(|l| l.contains("picked-ok-one") && l.contains('✓'));
    let newest = c.text().lines().position(|l| l.contains('✓') || l.contains('✗'));
    for _ in 0..older.zip(newest).map_or(1, |(o, n)| o - n) {
        c.type_str("j").await;
    }
    c.enter().await;
    let id = pane_id(&h, "cm:0.0").await;
    wait_format(&h, id, "#{pane_in_mode}", "1").await;
    c.wait_for("scrolled back", |s| {
        let top = s.rows(0, COLS).next().unwrap_or_default();
        top.contains('[') && !top.contains("[0/")
    })
    .await;
    c.type_str("q").await;
    // `r` while the shell is at something else: not run.
    let sleep = if cfg!(windows) { "Start-Sleep 3" } else { "sleep 3" };
    h.cli(&["send-keys", "-t", "cm:0.0", sleep, "Enter"]).await;
    c.prefix('Y').await;
    c.wait_for("the picker, busy", |s| s.contents().contains("y copy output")).await;
    c.type_str("r").await;
    c.wait_for("refused", |s| s.contents().contains("is not at its prompt")).await;
    h.cli(&["kill-server"]).await;
}

/// `2026-10-22:17`: a day of the log and a line of it.
fn is_day_line(w: &str) -> bool {
    let Some((day, line)) = w.rsplit_once(':') else { return false };
    chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok() && line.parse::<usize>().is_ok()
}

/// The table `set-environment` left is read back when the server starts,
/// after its config, whose own value wins; and saved again, both in it.
#[tokio::test(flavor = "multi_thread")]
async fn set_environment_outlives_the_server() {
    let dir = std::env::temp_dir().join(format!("keepane-test-envsaved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let saved = dir.join("environment").join(format!("test-envsaved-{}.json", std::process::id()));
    std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
    std::fs::write(&saved, r#"{"vars":[["KP_SAVED","from before"],["KP_BOTH","saved"]]}"#).unwrap();
    let config = format!("set -g sessions-dir '{}'\nset-environment KP_BOTH config\n", dir.display());
    let h = Harness::start_with("envsaved", &config).await;
    let (_, out, _) = h.cli(&["show-environment"]).await;
    assert_eq!(out.trim().lines().collect::<Vec<_>>(), ["KP_BOTH=config", "KP_SAVED=from before"]);
    let again = std::fs::read_to_string(&saved).unwrap();
    assert!(again.contains(r#"["KP_BOTH","config"]"#) && again.contains(r#"["KP_SAVED","from before"]"#), "{again}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// `prefix e` shows the environment: the table and what keepane sets,
/// with this pane's own id; any key puts it away.
#[tokio::test(flavor = "multi_thread")]
async fn prefix_e_shows_the_environment() {
    let h = Harness::start("envshow").await;
    h.cli(&["set-environment", "KP_SHOWN", "yes"]).await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "e"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let id = pane_id(&h, "e:0.0").await;
    c.prefix('e').await;
    c.wait_for("the overlay", |s| {
        let t = s.contents();
        t.contains("KP_SHOWN=yes")
            && t.contains("keepane sets in every pane")
            && t.contains(&format!("KEEPANE_PANE={id}"))
    })
    .await;
    c.type_str("x").await;
    c.wait_for("the overlay gone", |s| !s.contents().contains("keepane sets in every pane")).await;
    // A script still gets the lines.
    let (_, out, _) = h.cli(&["show-environment"]).await;
    assert_eq!(out.trim(), "KP_SHOWN=yes");
    h.cli(&["kill-server"]).await;
}

/// Wait until `HOOKED_SHELL` in `target` is at its prompt, as keepane's
/// prompt marker says. Not by what the screen shows: a resumed pane shows
/// the prompt it was saved at before its new shell has even started.
async fn at_hooked_prompt(h: &Harness, target: &str) {
    h.cli(&["set-work-mode", "-t", target, "shell"]).await;
    wait_format(h, pane_id(h, target).await, "#{pane_idle}", "1").await;
}

/// Every hooked shell pane keeps its own command history, in a file under the
/// sessions directory: a pane split off starts from the one it came from,
/// the two go their own ways, a resumed pane has what it had, and the
/// shell's shared file is not written.
#[tokio::test(flavor = "multi_thread")]
async fn each_shell_pane_keeps_its_own_command_history() {
    let h = Harness::start("shell-history").await;
    // Marks of this run's own: a run that failed half way leaves its marks
    // behind, and those must not fail the next one.
    let (one, two) = (format!("kp-hist-one-{}", std::process::id()), format!("kp-hist-two-{}", std::process::id()));
    h.cli(&["new", "-d", "-s", "keeper"]).await;
    let (code, _, err) = h.cli(&[&["new", "-d", "-s", "hist", "-x", "100", "-y", "30"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "hist:0.0").await;
    h.cli(&["send-keys", "-t", "hist:0.0", &format!("echo {one}"), "Enter"]).await;
    h.wait_capture("hist:0.0", "the command", |t| t.matches(one.as_str()).count() >= 2).await;
    // Its file, under the sessions directory.
    let dir = h.sessions_dir.join("psreadline");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let written =
            std::fs::read_dir(&dir).into_iter().flatten().flatten().any(|e| {
                std::fs::read_to_string(e.path()).is_ok_and(|t| t.lines().any(|l| l == format!("echo {one}")))
            });
        if written {
            break;
        }
        assert!(Instant::now() < deadline, "no history file in {} has the command", dir.display());
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // A pane split off has it too.
    let (code, _, err) = h.cli(&[&["split-window", "-t", "hist:0.0"], HOOKED_SHELL].concat()).await;
    assert_eq!(code, 0, "{err}");
    at_hooked_prompt(&h, "hist:0.1").await;
    h.cli(&["send-keys", "-t", "hist:0.1", "Up"]).await;
    h.wait_joined("hist:0.1", "the first pane's command", |t| last_line(t).ends_with(&format!("echo {one}"))).await;
    // From here on, each its own.
    h.cli(&["send-keys", "-t", "hist:0.1", "C-c"]).await;
    // The shell takes C-c in its own time: what is typed before its new
    // prompt can be cut into.
    at_hooked_prompt(&h, "hist:0.1").await;
    h.cli(&["send-keys", "-t", "hist:0.1", &format!("echo {two}"), "Enter"]).await;
    h.wait_capture("hist:0.1", "the command", |t| t.matches(two.as_str()).count() >= 2).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    h.cli(&["send-keys", "-t", "hist:0.0", "Up"]).await;
    let first =
        h.wait_joined("hist:0.0", "its own last command", |t| last_line(t).ends_with(&format!("echo {one}"))).await;
    assert!(!first.contains(two.as_str()), "the other pane's command is not in this one's:\n{first}");

    // Started again in place, a pane keeps its file.
    h.cli(&["send-keys", "-t", "hist:0.0", "C-c"]).await;
    let (code, _, err) = h.cli(&["respawn-pane", "-k", "-t", "hist:0.0"]).await;
    assert_eq!(code, 0, "{err}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    at_hooked_prompt(&h, "hist:0.0").await;
    h.cli(&["send-keys", "-t", "hist:0.0", "Up"]).await;
    h.wait_joined("hist:0.0", "its command after respawn", |t| last_line(t).ends_with(&format!("echo {one}"))).await;
    h.cli(&["send-keys", "-t", "hist:0.0", "C-c"]).await;

    // Saved, killed and resumed: each pane has its own history back.
    let (code, _, err) = h.cli(&["save-session", "-t", "hist"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["kill-session", "-t", "hist"]).await;
    let mut c = h.connect().await;
    assert_eq!(c.attach(&["resume", "hist"]).await, "hist");
    at_hooked_prompt(&h, "hist:0.1").await;
    h.cli(&["send-keys", "-t", "hist:0.1", "Up"]).await;
    h.wait_joined("hist:0.1", "its own last command", |t| last_line(t).ends_with(&format!("echo {two}"))).await;
    at_hooked_prompt(&h, "hist:0.0").await;
    h.cli(&["send-keys", "-t", "hist:0.0", "Up"]).await;
    h.wait_joined("hist:0.0", "its own last command", |t| last_line(t).ends_with(&format!("echo {one}"))).await;

    // A saved pane whose file is gone starts over from PowerShell's shared
    // file, under the same name, rather than from nothing.
    let names: Vec<std::path::PathBuf> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(names.len(), 2, "one file per pane: {names:?}");
    let (code, _, err) = h.cli(&["save-session", "-t", "hist"]).await;
    assert_eq!(code, 0, "{err}");
    h.cli(&["kill-session", "-t", "hist"]).await;
    for p in &names {
        std::fs::remove_file(p).unwrap();
    }
    let mut c = h.connect().await;
    assert_eq!(c.attach(&["resume", "hist"]).await, "hist");
    at_hooked_prompt(&h, "hist:0.1").await;
    let shared = shared_history_file();
    if shared.as_ref().is_some_and(|f| f.is_file()) {
        assert!(names.iter().all(|p| p.is_file()), "both files are back: {names:?}");
    }
    // The shell's shared history has none of it.
    if let Some(shared) = shared {
        let text = std::fs::read_to_string(shared).unwrap_or_default();
        assert!(!text.contains(one.as_str()) && !text.contains(two.as_str()), "the shared history file was written");
    }
}

/// A wait Codex's screen shows lasts while the screen shows it, though its
/// transcript moves on meanwhile (a wait its hook said would end then);
/// over once the screen stops showing it. The stand-in is a program named
/// `codex` that shows what it is sent; its transcript is the one its hook
/// names.
#[tokio::test(flavor = "multi_thread")]
async fn a_wait_codexs_screen_shows_outlasts_its_transcript() {
    let root = std::env::temp_dir().join(format!("keepane-codex-screen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    #[cfg(windows)]
    let (argv, say): (Vec<String>, fn(&str) -> String) = {
        let exe = bin.join("codex.exe");
        std::fs::copy(r"C:\Windows\System32\cmd.exe", &exe).unwrap();
        (vec![exe.to_string_lossy().into_owned(), "/q".into(), "/k".into(), "prompt $G".into()], |s| {
            format!("echo {s}")
        })
    };
    #[cfg(target_os = "linux")]
    let (argv, say): (Vec<String>, fn(&str) -> String) = {
        use std::os::unix::fs::PermissionsExt;
        let exe = bin.join("codex");
        std::fs::write(
            &exe,
            "#!/bin/sh\n[ \"$1\" = settle ] && exit 0\nwhile IFS= read -r l; do printf '%s\\n' \"$l\"; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready_to_run(&exe, &["settle"]);
        (vec![exe.to_string_lossy().into_owned()], |s| s.to_string())
    };
    #[cfg(target_os = "macos")]
    let (argv, say): (Vec<String>, fn(&str) -> String) = {
        let exe = bin.join("codex");
        std::fs::copy("/bin/cat", &exe).unwrap();
        ready_to_run(&exe, &["/dev/null"]);
        (vec![exe.to_string_lossy().into_owned()], |s| s.to_string())
    };
    let h = Harness::start("codex-screen").await;
    let (code, _, err) = h.cli(&args(&["new-session", "-d", "-s", "cx"], &argv)).await;
    assert_eq!(code, 0, "{err}");
    let pane = pane_id(&h, "cx:0.0").await;
    h.cli(&["set-work-mode", "-t", "cx", "ai"]).await;
    let transcript = root.join("rollout-x.jsonl");
    std::fs::write(&transcript, "").unwrap();
    h.wait_for_cli("codex found", &["list-agents", "-J"], |_, out| out.contains("\"agent\":\"codex\"")).await;
    let hook = serde_json::json!({"session_id": "x", "transcript_path": transcript.to_string_lossy()});
    assert_eq!(run_hook(&h.socket, Some(pane), &["pane-ready", "-q"], &hook.to_string()).0, 0);
    let send = async |text: &str| {
        h.cli(&["send-keys", "-t", "cx", "-l", &say(text)]).await;
        h.cli(&["send-keys", "-t", "cx", "Enter"]).await;
    };
    let trace = async || -> serde_json::Value {
        let (_, out, _) = h.cli(&["trace-pane", "-J", "-t", "cx"]).await;
        serde_json::from_str::<serde_json::Value>(&out).unwrap_or_default()
    };
    // Its hook says it waits (Codex's PermissionRequest), then its screen
    // shows the question: one wait, told once.
    let waits = async || h.cli(&["list-done"]).await.1.lines().filter(|l| l.contains(" wait ")).count();
    assert_eq!(h.cli(&["pane-wait", "-t", "cx", "approve shell: cargo test"]).await.0, 0);
    send("Allow command? cargo test").await;
    h.wait_capture("cx", "the question", |t| t.contains("Allow command? cargo test")).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(waits().await, 1, "told once: {}", h.cli(&["list-done"]).await.1);
    assert!(trace().await["waiting"]["text"].as_str().is_some_and(|t| t.contains("approve shell")), "the hook's words");
    // Its transcript moves on (a step after the wait began).
    let later =
        (chrono::Utc::now() + chrono::Duration::seconds(2)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let line = serde_json::json!({"timestamp": later, "type": "event_msg", "payload": {"type": "task_started"}});
    std::fs::write(&transcript, format!("{line}\n")).unwrap();
    h.wait_for_cli("the step read", &["trace-pane", "-J", "-t", "cx"], |_, out| {
        serde_json::from_str::<serde_json::Value>(out)
            .is_ok_and(|v| v["spans"].as_array().is_some_and(|s| !s.is_empty()))
    })
    .await;
    assert!(!trace().await["waiting"].is_null(), "still shown: {}", trace().await);
    // The hook again while the screen shows it: not told again.
    assert_eq!(h.cli(&["pane-wait", "-t", "cx", "approve shell: cargo test"]).await.0, 0);
    assert_eq!(waits().await, 1, "told once: {}", h.cli(&["list-done"]).await.1);
    for i in 0..14 {
        send(&format!("line {i}")).await;
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while !trace().await["waiting"].is_null() {
        assert!(Instant::now() < deadline, "still waiting: {}", trace().await);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&root);
}
/// An agent's stop hook that says how its turn ended (Cursor's `status`):
/// `aborted`, the person broke it off, ends the message it worked on
/// unfinished (`abandoned`, not told as finished); `completed`, done.
#[tokio::test(flavor = "multi_thread")]
async fn a_stop_hook_says_a_turn_was_broken_off() {
    let h = Harness::start("stop-status").await;
    h.cli(&["new", "-d", "-s", "st"]).await;
    let pane = pane_id(&h, "st:0.0").await;
    h.cli(&["set-work-mode", "-t", "st", "ai"]).await;
    let ended = async |hook: &str| -> String {
        h.cli(&["pane-ready", "-t", "st"]).await;
        let (_, sent, _) = h.cli(&["send-message", "-t", "st", "a task"]).await;
        let id = msg_id(&sent);
        let deadline = Instant::now() + Duration::from_secs(20);
        while !h.cli(&["trace-message", &id]).await.1.starts_with(&format!("#{id} delivered")) {
            assert!(Instant::now() < deadline, "#{id} never delivered");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(run_hook(&h.socket, Some(pane), &["pane-ready", "-q"], hook).0, 0);
        h.cli(&["trace-message", &id]).await.1
    };
    let t = ended(r#"{"conversation_id":"c","hook_event_name":"stop","status":"aborted"}"#).await;
    assert!(t.lines().next().is_some_and(|l| l.contains(" abandoned")), "{t}");
    let t = ended(r#"{"conversation_id":"c","hook_event_name":"stop","status":"completed"}"#).await;
    assert!(t.lines().next().is_some_and(|l| l.contains(" done")), "{t}");
    h.cli(&["kill-server"]).await;
}
/// What Cursor's screen says (docs/design/agent-accuracy.md, step 2): a
/// question in its last lines is a wait for the person (in the Trace, and
/// told as `done-events` `wait`), over when the screen stops showing it;
/// "ctrl+c to stop" is Cursor at work, and the turn is over a moment after
/// it goes by itself. A turn ended since by its stop hook is not ended
/// again: the message that went in next stays delivered. The stand-in, a
/// program named `cursor-agent`, shows the lines it is sent; sent `go`, it
/// shows "ctrl+c to stop" for three seconds, then clears its screen.
#[tokio::test(flavor = "multi_thread")]
async fn cursors_screen_says_when_it_waits_and_works() {
    let root = std::env::temp_dir().join(format!("keepane-screen-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    #[cfg(windows)]
    let argv = {
        let exe = bin.join("cursor-agent.exe");
        std::fs::copy(r"C:\Windows\System32\cmd.exe", &exe).unwrap();
        let script = bin.join("agent.cmd");
        std::fs::write(
            &script,
            "@echo off\r\n:loop\r\nset l=\r\nset /p l=\r\nif \"%l%\"==\"go\" (\r\n  echo ctrl+c to stop\r\n  ping -n 4 127.0.0.1 >nul\r\n  cls\r\n  echo done\r\n) else (\r\n  echo(%l%\r\n)\r\ngoto loop\r\n",
        )
        .unwrap();
        vec![exe.to_string_lossy().into_owned(), "/q".into(), "/c".into(), script.to_string_lossy().into_owned()]
    };
    #[cfg(unix)]
    const LOOP: &str = "while IFS= read -r l; do if [ \"$l\" = go ]; then echo 'ctrl+c to stop'; sleep 3; printf '\\033[2J\\033[H'; echo done; else printf '%s\\n' \"$l\"; fi; done";
    #[cfg(target_os = "linux")]
    let argv = {
        use std::os::unix::fs::PermissionsExt;
        let exe = bin.join("cursor-agent");
        std::fs::write(&exe, format!("#!/bin/sh\n[ \"$1\" = settle ] && exit 0\n{LOOP}\n")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready_to_run(&exe, &["settle"]);
        vec![exe.to_string_lossy().into_owned()]
    };
    #[cfg(target_os = "macos")]
    let argv = {
        let exe = bin.join("cursor-agent");
        std::fs::copy("/bin/bash", &exe).unwrap();
        ready_to_run(&exe, &["-c", "true"]);
        vec![exe.to_string_lossy().into_owned(), "-c".into(), LOOP.into()]
    };
    let h = Harness::start("screen").await;
    let (code, _, err) = h.cli(&args(&["new-session", "-d", "-s", "cu"], &argv)).await;
    assert_eq!(code, 0, "{err}");
    let pane = pane_id(&h, "cu:0.0").await;
    h.cli(&["set-work-mode", "-t", "cu", "ai"]).await;
    h.wait_for_cli("cursor found", &["list-agents", "-J"], |_, out| out.contains("\"agent\":\"cursor\"")).await;
    let send = async |text: &str| {
        h.cli(&["send-keys", "-t", "cu", "-l", text]).await;
        h.cli(&["send-keys", "-t", "cu", "Enter"]).await;
    };
    let waiting = async || -> serde_json::Value {
        let (_, out, _) = h.cli(&["trace-pane", "-J", "-t", "cu"]).await;
        serde_json::from_str::<serde_json::Value>(&out).unwrap_or_default()["waiting"].clone()
    };
    // It asks: a wait, told once.
    send("Run this command?").await;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !waiting().await["text"].as_str().is_some_and(|t| t.contains("Run this command?")) {
        assert!(Instant::now() < deadline, "the wait: {}", waiting().await);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (_, done, _) = h.cli(&["list-done"]).await;
    assert_eq!(done.lines().filter(|l| l.contains("wait") && l.contains("Run this command?")).count(), 1, "{done}");
    // Answered: off its last lines, the wait is over.
    for i in 0..14 {
        send(&format!("line {i}")).await;
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while !waiting().await.is_null() {
        assert!(Instant::now() < deadline, "still waiting: {}", waiting().await);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // At work: "ctrl+c to stop" for three seconds, then gone by itself; the
    // turn over two looks later.
    let state = async || h.cli(&["display-message", "-p", "-t", "cu", "#{pane_state}"]).await.1.trim().to_string();
    send("go").await;
    h.wait_capture("cu", "at work", |t| t.lines().any(|l| l.trim() == "ctrl+c to stop")).await;
    assert_eq!(state().await, "busy");
    let deadline = Instant::now() + Duration::from_secs(15);
    while state().await != "idle" {
        assert!(Instant::now() < deadline, "free again: {}", state().await);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // The turn over as its line goes, and its stop hook says so at once;
    // the next message goes in before Cursor draws anything for it. The
    // screen's misses come after: they do not end that message.
    send("go").await;
    h.wait_capture("cu", "at work again", |t| t.lines().any(|l| l.trim() == "ctrl+c to stop")).await;
    h.wait_capture("cu", "its line gone", |t| !t.lines().any(|l| l.trim() == "ctrl+c to stop")).await;
    assert_eq!(run_hook(&h.socket, Some(pane), &["pane-ready", "-q"], "{}").0, 0);
    let (_, sent, _) = h.cli(&["send-message", "-t", "cu", "next task"]).await;
    let id = msg_id(&sent);
    tokio::time::sleep(Duration::from_millis(3000)).await;
    let (_, trace, _) = h.cli(&["trace-message", &id]).await;
    assert!(trace.starts_with(&format!("#{id} delivered")), "the next message is not ended: {trace}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&root);
}
/// The session an agent's hook names (`pane-ready` with the hook's JSON on
/// standard input, as a `SessionStart` hook runs it) is that pane's agent's:
/// its transcript is read even where the guess would not look (outside the
/// day folders), a newer one in its directory is not taken for it, and the
/// hook's model shows until the transcript says one. Codex here.
#[tokio::test(flavor = "multi_thread")]
async fn the_hook_names_its_agents_transcript() {
    let _codex_home = CODEX_HOME_LOCK.lock().await;
    let root = std::env::temp_dir().join(format!("keepane-bind-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (bin, work, home) = (root.join("bin"), root.join("work"), root.join("codex"));
    for d in [&bin, &work, &home] {
        std::fs::create_dir_all(d).unwrap();
    }
    #[cfg(windows)]
    let argv = {
        let exe = bin.join("codex.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        vec![exe.to_string_lossy().into_owned(), "-n".into(), "600".into(), "127.0.0.1".into()]
    };
    #[cfg(target_os = "linux")]
    let argv = {
        use std::os::unix::fs::PermissionsExt;
        let exe = bin.join("codex");
        std::fs::write(&exe, "#!/bin/sh\n[ \"$1\" = settle ] && exit 0\nsleep 600\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready_to_run(&exe, &["settle"]);
        vec![exe.to_string_lossy().into_owned()]
    };
    #[cfg(target_os = "macos")]
    let argv = {
        let exe = bin.join("codex");
        std::fs::copy("/bin/sleep", &exe).unwrap();
        ready_to_run(&exe, &["0"]);
        vec![exe.to_string_lossy().into_owned(), "600".into()]
    };
    unsafe {
        std::env::set_var("CODEX_HOME", &home);
    }
    let h = Harness::start("bind").await;
    let w = work.to_string_lossy().into_owned();
    let (code, _, err) = h.cli(&args(&["new-session", "-d", "-s", "cx", "-c", &w], &argv)).await;
    assert_eq!(code, 0, "{err}");
    let pane = pane_id(&h, "cx:0.0").await;
    #[cfg(unix)]
    let w = work.canonicalize().unwrap().to_string_lossy().into_owned();
    let line = |v: serde_json::Value| format!("{v}\n");
    let meta = |id: &str| line(serde_json::json!({"type": "session_meta", "payload": {"id": id, "cwd": w}}));
    let tokens = |total: u64| {
        line(serde_json::json!({"type": "event_msg", "payload": {"type": "token_count", "info": {
            "total_token_usage": {"input_tokens": total, "output_tokens": 0, "total_tokens": total},
            "last_token_usage": {"input_tokens": total, "output_tokens": 0, "total_tokens": total}}}}))
    };
    // A session another program left in today's folder, same directory:
    // the guess would take it.
    let day = chrono::Local::now();
    let today = home
        .join("sessions")
        .join(day.format("%Y").to_string())
        .join(day.format("%m").to_string())
        .join(day.format("%d").to_string());
    std::fs::create_dir_all(&today).unwrap();
    std::fs::write(today.join("rollout-other.jsonl"), meta("other") + &tokens(999)).unwrap();
    // The pane's own, resumed from long ago: not in today's folder.
    let old = home.join("sessions").join("2020").join("01").join("01");
    std::fs::create_dir_all(&old).unwrap();
    let mine = old.join("rollout-mine.jsonl");
    std::fs::write(&mine, meta("mine") + &tokens(1234)).unwrap();
    let hook = serde_json::json!({"session_id": "mine", "transcript_path": mine.to_string_lossy(),
        "model": "gpt-5.5", "hook_event_name": "SessionStart", "cwd": w});
    let (code, err) = run_hook(&h.socket, Some(pane), &["pane-ready", "-q"], &hook.to_string());
    assert_eq!(code, 0, "{err}");
    let deadline = Instant::now() + Duration::from_secs(20);
    let a = loop {
        let (_, out, _) = h.cli(&["list-agents", "-J"]).await;
        let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
        if v[0]["tokens"]["total"] == 1234 {
            break v[0].clone();
        }
        if Instant::now() >= deadline {
            // What the pane runs, and under it, to see why no agent is found.
            let (_, what, _) =
                h.cli(&["display-message", "-p", "-t", "cx", "#{pane_pid} #{pane_current_command} #{pane_dead}"]).await;
            #[cfg(unix)]
            let tree = std::process::Command::new("ps")
                .args(["-e", "-o", "pid=,ppid=,comm=,args="])
                .output()
                .map(|o| {
                    let pid = what.split_whitespace().next().unwrap_or("").to_string();
                    String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .filter(|l| l.split_whitespace().take(2).any(|f| f == pid) || l.contains("codex"))
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            #[cfg(not(unix))]
            let tree = String::new();
            panic!("its own transcript: {out}\npane: {what}\n{tree}");
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!(
        (a["agent"].as_str(), a["model"].as_str(), a["transcripts"].as_u64()),
        (Some("codex"), Some("gpt-5.5"), Some(1))
    );
    // Codex's plan limits, as its next running totals say them.
    let limits = serde_json::json!({"type": "event_msg", "payload": {"type": "token_count", "info": null,
        "rate_limits": {"primary": {"used_percent": 34.0, "window_minutes": 300, "resets_at": 1763400000},
                        "secondary": {"used_percent": 12.4, "window_minutes": 10080, "resets_at": 1763900000}}}});
    std::fs::OpenOptions::new()
        .append(true)
        .open(&mine)
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{limits}\n").as_bytes()))
        .unwrap();
    h.wait_for_cli("its limits", &["display-message", "-p", "-t", "cx", "#{agent_limit}"], |_, out| {
        out.trim() == "34%/12%"
    })
    .await;
    assert!(h.cli(&["list-agents"]).await.1.trim_end().ends_with(" limit 34%/12%"));
    // By hand (a console, or nothing on standard input): nothing bound, no
    // waiting either.
    let started = Instant::now();
    let (code, _) = run_hook(&h.socket, Some(pane), &["pane-ready", "-q"], "");
    assert!(code == 0 && started.elapsed() < Duration::from_secs(5));
    // Not for another pane (-t is unsticking it), nor a word too many.
    let (code, _, err) = h.cli(&["pane-ready", "-t", "cx", "--model", "x"]).await;
    assert!(code != 0 && err.contains("no -t"), "{err}");
    h.cli(&["kill-server"]).await;
    unsafe {
        std::env::remove_var("CODEX_HOME");
    }
    let _ = std::fs::remove_dir_all(&root);
}
/// A process that becomes an agent later (on Unix a program can `exec`
/// another under the same pid: a wrapper, or a shell between `fork` and
/// `exec`) is found once it is one, though it was seen before as not one.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_process_that_execs_an_agent_is_found() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("keepane-exec-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let codex = root.join("codex");
    #[cfg(target_os = "linux")]
    std::fs::write(&codex, "#!/bin/sh\n[ \"$1\" = settle ] && exit 0\nsleep 600\n").unwrap();
    #[cfg(target_os = "macos")]
    std::fs::copy("/bin/sleep", &codex).unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    #[cfg(target_os = "linux")]
    ready_to_run(&codex, &["settle"]);
    #[cfg(target_os = "macos")]
    ready_to_run(&codex, &["0"]);
    // Not an agent for three seconds (the agents are looked for each
    // second), then the same process is the agent.
    let wrapper = root.join("wrapper");
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\n[ \"$1\" = settle ] && exit 0\nsleep 3\nexec '{}' 600\n", codex.display()),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    ready_to_run(&wrapper, &["settle"]);
    let h = Harness::start("execagent").await;
    let w = wrapper.to_string_lossy().into_owned();
    let (code, _, err) = h.cli(&["new-session", "-d", "-s", "x", &w]).await;
    assert_eq!(code, 0, "{err}");
    let (_, pid, _) = h.cli(&["display-message", "-p", "-t", "x", "#{pane_pid}"]).await;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let (_, out, _) = h.cli(&["list-agents", "-J"]).await;
        let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
        if v[0]["agent"] == "codex" {
            assert_eq!(v[0]["pid"].as_u64().map(|p| p.to_string()), Some(pid.trim().to_string()), "the same process");
            break;
        }
        assert!(Instant::now() < deadline, "not found after its exec: {out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    // The other way: an agent that becomes another program is no longer
    // one. (Linux: its stand-in is a script, which can `exec`.)
    #[cfg(target_os = "linux")]
    {
        let go = root.join("go");
        let leaving = root.join("leaving").join("codex");
        std::fs::create_dir_all(leaving.parent().unwrap()).unwrap();
        let script = format!(
            "#!/bin/sh\n[ \"$1\" = settle ] && exit 0\nwhile [ ! -e '{}' ]; do sleep 0.1; done\nexec sleep 600\n",
            go.display()
        );
        std::fs::write(&leaving, script).unwrap();
        std::fs::set_permissions(&leaving, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready_to_run(&leaving, &["settle"]);
        let l = leaving.to_string_lossy().into_owned();
        // Made before the first goes: a server with no sessions ends.
        let (code, _, err) = h.cli(&["new-session", "-d", "-s", "y", &l]).await;
        assert_eq!(code, 0, "{err}");
        h.cli(&["kill-session", "-t", "x"]).await;
        let (_, y, _) = h.cli(&["display-message", "-p", "-t", "y", "#{pane_pid}"]).await;
        let y: u64 = y.trim().parse().unwrap();
        let agents = || async {
            let (_, out, _) = h.cli(&["list-agents", "-J"]).await;
            (serde_json::from_str::<serde_json::Value>(&out).unwrap_or_default(), out)
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let (v, out) = agents().await;
            // This pane's process, found as the agent before it changes.
            if v.as_array().is_some_and(|a| a.iter().any(|x| x["pid"] == y && x["agent"] == "codex")) {
                break;
            }
            assert!(Instant::now() < deadline, "the agent not found: {out}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        std::fs::write(&go, "").unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let (v, out) = agents().await;
            if v.as_array().is_some_and(|a| !a.iter().any(|x| x["pid"] == y)) {
                break;
            }
            assert!(Instant::now() < deadline, "still an agent after its exec: {out}");
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&root);
}
/// `list-agents` and the `agent_*` formats: a pane running an agent (here a
/// stand-in program named `claude`) is read from the transcript it writes,
/// as the transcript grows; its tokens priced by the list given; `agent-cost
/// off` leaves cost out; a pane whose agent has gone has none.
#[tokio::test(flavor = "multi_thread")]
async fn a_panes_agent_is_read_from_its_transcript() {
    let root = std::env::temp_dir().join(format!("keepane-agent-e2e-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (bin, work, cfg) = (root.join("bin"), root.join("work"), root.join("cfg"));
    for d in [&bin, &work, &cfg] {
        std::fs::create_dir_all(d).unwrap();
    }
    // A program that waits, under the agent's name.
    #[cfg(windows)]
    let argv = {
        let exe = bin.join("claude.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        vec![exe.to_string_lossy().into_owned(), "-n".into(), "600".into(), "127.0.0.1".into()]
    };
    // Linux: a script (its process is named after it; a copy of `sleep` may
    // be one program for all of coreutils, which goes by the name it is run as).
    #[cfg(target_os = "linux")]
    let argv = {
        use std::os::unix::fs::PermissionsExt;
        let exe = bin.join("claude");
        std::fs::write(&exe, "#!/bin/sh\n[ \"$1\" = settle ] && exit 0\nsleep 600\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        ready_to_run(&exe, &["settle"]);
        vec![exe.to_string_lossy().into_owned()]
    };
    #[cfg(target_os = "macos")]
    let argv = {
        let exe = bin.join("claude");
        std::fs::copy("/bin/sleep", &exe).unwrap();
        ready_to_run(&exe, &["0"]);
        vec![exe.to_string_lossy().into_owned(), "600".into()]
    };
    let prices = root.join("prices.json");
    std::fs::write(
        &prices,
        r#"{"claude-opus-5-5": {"input_cost_per_token": 4e-06, "output_cost_per_token": 2e-05,
            "cache_read_input_token_cost": 2e-07, "max_input_tokens": 100000}}"#,
    )
    .unwrap();
    unsafe {
        std::env::set_var("CLAUDE_CONFIG_DIR", &cfg);
        std::env::set_var("KEEPANE_PRICE_LIST", &prices);
    }
    let h = Harness::start("agents").await;
    let w = work.to_string_lossy().into_owned();
    let (code, _, err) = h.cli(&args(&["new-session", "-d", "-s", "ag", "-c", &w], &argv)).await;
    assert_eq!(code, 0, "{err}");
    // Claude Code's folder for the directory, as the system names it.
    #[cfg(unix)]
    let w = work.canonicalize().unwrap().to_string_lossy().into_owned();
    let folder: String = w.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let project = cfg.join("projects").join(folder);
    std::fs::create_dir_all(&project).unwrap();
    let reply = |id: &str, input: u64, output: u64, cached: u64| {
        format!(
            "{}\n",
            serde_json::json!({"type": "assistant", "message": {"id": id, "model": "claude-opus-5-5",
                "content": [{"type": "tool_use"}],
                "usage": {"input_tokens": input, "output_tokens": output, "cache_read_input_tokens": cached}}})
        )
    };
    let transcript = project.join("s.jsonl");
    std::fs::write(&transcript, reply("m1", 1000, 2000, 10000)).unwrap();
    let agents = || h.cli(&["list-agents", "-J"]);
    let deadline = Instant::now() + Duration::from_secs(20);
    let first = loop {
        let (_, out, _) = agents().await;
        let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_default();
        if v[0]["turns"] == 1 && v[0]["cost"].is_number() {
            break v;
        }
        assert!(Instant::now() < deadline, "the agent and its cost: {out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let a = &first[0];
    assert_eq!(
        (a["agent"].as_str(), a["model"].as_str(), a["target"].as_str()),
        (Some("claude"), Some("claude-opus-5-5"), Some("ag:0.0"))
    );
    assert_eq!(
        (a["tokens"]["total"].as_u64(), a["context_pct"].as_u64(), a["tools"].as_u64()),
        (Some(13000), Some(11), Some(1))
    );
    let cost = a["cost"].as_f64().unwrap();
    assert!((cost - 0.046).abs() < 1e-9, "1000 in, 2000 out, 10000 read from the cache: {cost}");
    let (_, out, _) = h
        .cli(&[
            "display-message",
            "-p",
            "-t",
            "ag",
            "#{agent} #{agent_cost} #{agent_tokens} #{agent_context} #{agent_turns}",
        ])
        .await;
    assert_eq!(out.trim(), "claude $0.05 13k 11% 1");
    let (_, plain, _) = h.cli(&["list-agents"]).await;
    assert!(
        plain.starts_with("%") && plain.contains(" ag:0.0 claude claude-opus-5-5 cost $0.05 tokens 13k context 11%"),
        "{plain}"
    );

    // It grows: only what is new is read, and counted once.
    std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .and_then(|mut f| std::io::Write::write_all(&mut f, reply("m2", 500, 100, 40000).as_bytes()))
        .unwrap();
    h.wait_for_cli(
        "the second reply",
        &["display-message", "-p", "-t", "ag", "#{agent_turns} #{agent_context}"],
        |_, out| out.trim() == "2 40%",
    )
    .await;

    // Cost off: none said; the context still a share of the window.
    h.cli(&["set", "-g", "agent-cost", "off"]).await;
    h.wait_for_cli(
        "no cost",
        &["display-message", "-p", "-t", "ag", "[#{agent_cost}]#{agent} #{agent_context}"],
        |_, out| out.trim() == "[]claude 40%",
    )
    .await;

    // Step by step (`trace-pane`): a turn, the model's call up to its tool,
    // the command that failed, and the model at work since its answer.
    let at = |s: u32| format!("2026-10-23T10:00:{s:02}.000Z");
    let steps = [
        serde_json::json!({"type": "user", "timestamp": at(0), "message": {"role": "user", "content": "run the tests"}}),
        serde_json::json!({"type": "assistant", "timestamp": at(3), "message": {"id": "m3", "model": "claude-opus-5-5",
            "content": [{"type": "tool_use", "id": "t1", "name": "Bash", "input": {"command": "cargo test"}}],
            "usage": {"output_tokens": 50}}}),
        serde_json::json!({"type": "user", "timestamp": at(9), "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "t1", "is_error": true, "content": "1 failed"}]}}),
    ];
    let text: String = steps.iter().map(|s| format!("{s}\n")).collect();
    std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let trace = loop {
        let (code, out, err) = h.cli(&["trace-pane", "-J", "-t", "ag"]).await;
        assert_eq!(code, 0, "{err}");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        if v["spans"].as_array().is_some_and(|s| s.iter().any(|x| x["failed"] == true)) {
            break v;
        }
        assert!(Instant::now() < deadline, "the steps: {out}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert_eq!((trace["agent"].as_str(), trace["model"].as_str()), (Some("claude"), Some("claude-opus-5-5")));
    let ms = |s: u32| chrono::DateTime::parse_from_rfc3339(&at(s)).unwrap().timestamp_millis();
    type Row<'a> = (&'a str, &'a str, &'a str, i64, Option<i64>, bool);
    let spans: Vec<Row> = trace["spans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["kind"].as_str().unwrap(),
                s["name"].as_str().unwrap(),
                s["detail"].as_str().unwrap(),
                s["start"].as_i64().unwrap(),
                s["end"].as_i64(),
                s["failed"] == true,
            )
        })
        .collect();
    assert_eq!(
        spans,
        [
            ("turn", "run the tests", "", ms(0), None, false),
            ("model", "claude-opus-5-5", "", ms(0), Some(ms(3)), false),
            ("run", "Bash", "cargo test", ms(3), Some(ms(9)), true),
            ("model", "", "", ms(9), None, false),
        ]
    );
    let (_, tree, _) = h.cli(&["trace-pane", "-t", "ag"]).await;
    let tree: Vec<&str> = tree.lines().collect();
    assert!(tree[0].starts_with("turn run the tests ") && tree[0].ends_with(" running"), "{tree:?}");
    assert_eq!(&tree[1..3], ["  model claude-opus-5-5 3.0s", "  run Bash cargo test 6.0s failed"]);

    // It waits on the person (its permission hook runs `pane-wait`): said
    // with the steps, until something newer happens.
    let (code, _, err) = h.cli(&["pane-wait", "-t", "ag", "Claude needs your permission to use Bash"]).await;
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = h.cli(&["trace-pane", "-J", "-t", "ag"]).await;
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["waiting"]["text"], "waits for you: Claude needs your permission to use Bash", "{out}");
    let (_, tree, _) = h.cli(&["trace-pane", "-t", "ag"]).await;
    assert_eq!(tree.lines().last(), Some("waits for you: Claude needs your permission to use Bash"), "{tree}");
    // Under a clock, first after the date: the agent waits.
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "ag"]).await;
    c.prefix('t').await;
    c.wait_for("the agent waits, under the clock", |s| s.contents().contains("needs you: ag:0.0 claude waits")).await;
    let later =
        (chrono::Utc::now() + chrono::Duration::seconds(2)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let next = serde_json::json!({"type": "assistant", "timestamp": later, "message": {"id": "m4", "model": "claude-opus-5-5",
        "content": [{"type": "text", "text": "allowed, going on"}], "usage": {"output_tokens": 5}}});
    std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{next}\n").as_bytes()))
        .unwrap();
    h.wait_for_cli("waiting no more", &["trace-pane", "-J", "-t", "ag"], |_, out| {
        serde_json::from_str::<serde_json::Value>(out).is_ok_and(|v| v["waiting"].is_null())
    })
    .await;
    c.wait_for("nothing waits under the clock", |s| {
        let t = s.contents();
        !t.contains("needs you:") && t.contains("keepane: 1 session")
    })
    .await;
    c.type_str("q").await;
    drop(c);

    // The agent gone: no agent.
    let shell: Vec<String> = PROMPT_SHELL.split(' ').map(String::from).collect();
    let (code, _, err) = h.cli(&args(&["respawn-pane", "-k", "-t", "ag"], &shell)).await;
    assert_eq!(code, 0, "{err}");
    h.wait_for_cli("no agent", &["list-agents", "-J"], |_, out| out.trim() == "[]").await;
    let (_, out, _) = h.cli(&["trace-pane", "-J", "-t", "ag"]).await;
    assert!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["agent"].is_null(), "{out}");
    let (code, _, err) = h.cli(&["trace-pane", "-t", "ag"]).await;
    assert!(code != 0 && err.contains("runs no agent keepane reads"), "{err}");
    unsafe {
        std::env::remove_var("CLAUDE_CONFIG_DIR");
        std::env::remove_var("KEEPANE_PRICE_LIST");
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// After an update into a folder of its own (Scoop with `no_junction`), the
/// logon command still runs the old keepane, and nothing once that folder
/// is cleaned up. keepane itself, run as it is installed (a copy out of
/// cargo's folder), takes it over at its next start, says so once, and
/// leaves it alone after; run under a test's own directories, or from
/// cargo's target folder, it touches nothing. (The Run key, under a
/// throwaway socket name.)
#[cfg(windows)]
#[test]
fn a_logon_command_of_a_gone_keepane_is_taken_over_by_the_installed_one() {
    let sock = format!("e2e-refresh-{}", std::process::id());
    // Removed however the test ends: a value left in the Run key would run
    // at the next logon.
    struct Throwaway(String);
    impl Drop for Throwaway {
        fn drop(&mut self) {
            let _ = keepane::startup::remove(&self.0);
        }
    }
    let _gone_after = Throwaway(sock.clone());
    let value = format!("keepane-{sock}");
    let run_key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    let root = std::env::temp_dir().join(format!("keepane-e2e-refresh-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let installed = root.join("keepane.exe");
    copy_keepane(&installed);
    let gone = r"C:\keepane-e2e-gone\0.1.0\keepane.exe";
    let plant = || {
        let data = format!(r#"conhost.exe --headless "{gone}" -L {sock} __server --restore"#);
        let o = std::process::Command::new("reg")
            .args(["add", run_key, "/v", &value, "/t", "REG_SZ", "/d", &data, "/f"])
            .output()
            .unwrap();
        assert!(o.status.success(), "reg add: {}", String::from_utf8_lossy(&o.stderr));
    };
    let real_dirs = ["KEEPANE_LOG_DIR", "KEEPANE_SESSIONS_DIR", "KEEPANE_HISTORY_DIR", "KEEPANE_CONFIG"];
    // A command that needs no server: the registrations are settled first.
    let start = |exe: &std::path::Path, test_dirs: bool| {
        let mut c = std::process::Command::new(exe);
        c.args(["-L", &sock, "list-sessions"]).env("KEEPANE_NO_UPDATE_CHECK", "1").env_remove("KEEPANE");
        if test_dirs {
            c.env("KEEPANE_SESSIONS_DIR", &root);
        } else {
            for v in real_dirs {
                c.env_remove(v);
            }
        }
        let o = c.output().unwrap();
        String::from_utf8_lossy(&o.stderr).into_owned()
    };
    let registered = || keepane::startup::status(&sock).unwrap();

    // Under a test's own directories: untouched.
    plant();
    let err = start(&installed, true);
    assert!(registered().unwrap().contains(gone), "test dirs touched it: {err}");
    // From cargo's target folder: untouched.
    let err = start(std::path::Path::new(env!("CARGO_BIN_EXE_keepane")), false);
    assert!(registered().unwrap().contains(gone), "a cargo build took it: {err}");
    // As installed, with the real places: taken over, and said once.
    let err = start(&installed, false);
    let now = registered().unwrap();
    assert!(now.contains(&format!("\"{}\"", installed.display())), "{now}\n{err}");
    assert!(now.ends_with(&format!("-L {sock} __server --restore")), "{now}");
    assert!(err.contains("keepane: start at logon now runs") && err.contains("which is gone"), "{err}");
    let err = start(&installed, false);
    assert!(!err.contains("start at logon"), "said again: {err}");
    // And the copy answers -V as this build does, which is how a newer
    // keepane tells an older one.
    let v = std::process::Command::new(&installed).arg("-V").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&v.stdout).trim(), format!("keepane {}", env!("CARGO_PKG_VERSION")));

    let _ = keepane::startup::remove(&sock);
    assert!(registered().is_none());
    let _ = std::fs::remove_dir_all(&root);
}

/// `pane-frames on`: each pane in a rounded frame of its own, its program a
/// column and a row smaller on each side for it (the line that parted two
/// panes now one pane's frame); the panes' own text on each frame's top;
/// a zoomed pane framed too; off again, the lines and sizes as they were.
#[tokio::test(flavor = "multi_thread")]
async fn panes_in_frames_of_their_own() {
    let h = Harness::start("frames").await;
    let mut c = h.connect().await;
    c.attach(&["new-session", "-s", "fr"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    h.cli(&["split-window", "-h", "-t", "fr"]).await;
    c.wait_for("split", |s| s.cell(0, COLS / 2).is_some_and(|c| c.contents() == "│")).await;
    let sizes = || h.cli(&["list-panes", "-t", "fr", "-F", "#{pane_width}x#{pane_height}"]);
    let (_, lines, _) = sizes().await;
    assert_eq!(lines.trim(), "40x23\n39x23");
    h.cli(&["set", "-g", "pane-border-format", " #{pane_index} "]).await;
    h.cli(&["set", "-g", "pane-frames", "on"]).await;
    c.wait_for("frames", |s| {
        s.cell(0, 0).is_some_and(|c| c.contents() == "╭")
            && s.cell(ROWS - 2, 39).is_some_and(|c| c.contents() == "╯")
            && s.cell(0, 40).is_some_and(|c| c.contents() == "╭")
            && s.cell(ROWS - 2, COLS - 1).is_some_and(|c| c.contents() == "╯")
    })
    .await;
    let (_, framed, _) = sizes().await;
    assert_eq!(framed.trim(), "38x21\n38x21", "40-2 and 39+1-2 across, 23-2 down: the halves the same");
    let top = c.row(0);
    assert!(top.starts_with("╭─ 0 ─") && top.contains("╮╭─ 1 ─"), "{top:?}");
    // Zoomed: one frame round the window.
    c.prefix('z').await;
    // One frame across the top (unzoomed, column 39 is the left frame's
    // corner).
    c.wait_for("zoomed in its frame", |s| {
        s.cell(0, 0).is_some_and(|c| c.contents() == "╭")
            && s.cell(0, 39).is_some_and(|c| c.contents() == "─")
            && s.cell(0, COLS - 1).is_some_and(|c| c.contents() == "╮")
    })
    .await;
    let (_, zoomed, _) = h.cli(&["display-message", "-p", "-t", "fr", "#{pane_width}x#{pane_height}"]).await;
    assert_eq!(zoomed.trim(), "78x21");
    c.prefix('z').await;
    // A bare `set` flips it back off: the line between, the sizes before.
    h.cli(&["set", "-g", "pane-frames"]).await;
    c.wait_for("lines again", |s| {
        s.cell(0, COLS / 2).is_some_and(|c| c.contents() == "│") && !s.contents().contains('╭')
    })
    .await;
    let (_, back, _) = sizes().await;
    assert_eq!(back.trim(), "40x23\n39x23");
}

/// `keepane update` from Scoop (Windows). Scoop skips an update while any
/// program of keepane's runs from its folder ("Running process detected,
/// skip updating."), and the server always does. The copy `update` hands
/// the rest to (`__update-scoop`, run from outside that folder) saves the
/// sessions, stops the server, runs Scoop (here a stand-in that looks and
/// installs as Scoop does) once nothing runs from there, and starts the
/// server again from the new folder with the sessions and their panes.
/// With another keepane still running from there Scoop is not run, and the
/// server comes back from the old program.
#[cfg(windows)]
#[test]
fn a_scoop_update_runs_once_keepane_has_stepped_aside() {
    let pid = std::process::id();
    let (sock, other) = (format!("e2e-scoop-{pid}"), format!("e2e-scoop-other-{pid}"));
    let root = std::env::temp_dir().join(format!("keepane-e2e-scoop-{pid}"));
    let _ = std::fs::remove_dir_all(&root);
    let app = root.join(r"scoop\apps\keepane");
    let old = app.join(r"0.0.1\keepane.exe");
    let new = app.join(r"9.9.9\keepane.exe");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::create_dir_all(root.join("helper")).unwrap();
    copy_keepane(&old);
    let helper = root.join(r"helper\keepane.exe");
    copy_keepane(&helper);
    let sessions = root.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    // Scoop's own test (scoop-update.ps1, test_running_process), then the
    // version's folder.
    let stand_in = root.join("scoop-update.cmd");
    std::fs::write(
        &stand_in,
        format!(
            "@powershell -NoProfile -NonInteractive -Command \"if (Get-Process | Where-Object {{ $_.Path -like '{app}\\*' }}) \
             {{ 'Running process detected, skip updating.'; exit 0 }}; New-Item -ItemType Directory -Force '{app}\\9.9.9' | Out-Null; \
             Copy-Item '{old}' '{app}\\9.9.9\\keepane.exe'; 'installed 9.9.9'\"\r\n",
            app = app.display(),
            old = old.display()
        ),
    )
    .unwrap();
    let run = |exe: &std::path::Path, sock: &str, args: &[&str]| {
        let o = std::process::Command::new(exe)
            .arg("-L")
            .arg(sock)
            .args(args)
            .env("KEEPANE_SESSIONS_DIR", &sessions)
            .env("KEEPANE_LOG_DIR", &sessions)
            .env("KEEPANE_NO_UPDATE_CHECK", "1")
            .env("KEEPANE_SCOOP_UPDATE", &stand_in)
            .env_remove("KEEPANE")
            .env_remove("KEEPANE_PANE")
            .output()
            .unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    struct Stop<'a>(Vec<(std::path::PathBuf, String)>, &'a std::path::Path);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            for (exe, sock) in &self.0 {
                let _ = std::process::Command::new(exe)
                    .args(["-L", sock, "kill-server"])
                    .env("KEEPANE_SESSIONS_DIR", self.1)
                    .env("KEEPANE_LOG_DIR", self.1)
                    .output();
            }
        }
    }
    let _stop = Stop(vec![(helper.clone(), sock.clone()), (helper.clone(), other.clone())], &sessions);
    // The programs running from the Scoop folder, by path.
    let running = || {
        let o = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!(
                "Get-Process keepane | Where-Object {{ $_.Path -like '{}\\*' }} | ForEach-Object Path",
                app.display()
            ))
            .output()
            .unwrap();
        let mut v: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().to_lowercase()).collect();
        v.sort();
        v.dedup();
        v
    };
    let lower = |p: &std::path::Path| p.display().to_string().to_lowercase();

    // A session of two panes, its server the old program.
    assert_eq!(run(&old, &sock, &["new", "-d", "-s", "up"]).0, Some(0));
    assert_eq!(run(&old, &sock, &["split-window", "-d", "-t", "up"]).0, Some(0));
    assert_eq!(running(), vec![lower(&old)]);

    let (code, out, err) = run(&helper, &sock, &["__update-scoop", "9.9.9", "0", &old.display().to_string()]);
    let log = std::fs::read_to_string(sessions.join("update.log")).unwrap_or_default();
    assert_eq!(code, Some(0), "{out}{err}\n{log}");
    for want in [
        "server: 1 session(s) saved, stopped",
        "scoop: installed 9.9.9",
        "installed keepane 9.9.9",
        "server: 1 of 1 session(s) restored by",
    ] {
        assert!(log.contains(want), "{want}:\n{log}");
    }
    assert!(!log.contains("Running process detected"), "{log}");
    assert_eq!(running(), vec![lower(&new)], "the server is the new program");
    let (_, panes, _) = run(&new, &sock, &["list-panes", "-t", "up"]);
    assert_eq!(panes.lines().count(), 2, "{panes}");

    // Another keepane running from the folder (a server of another
    // socket): Scoop is not run, and the server comes back as it was.
    assert_eq!(run(&new, &other, &["new", "-d", "-s", "keep"]).0, Some(0));
    let (code, out, err) = run(&helper, &sock, &["__update-scoop", "9.9.10", "0", &new.display().to_string()]);
    let log = std::fs::read_to_string(sessions.join("update.log")).unwrap_or_default();
    assert_eq!(code, Some(1), "{out}{err}\n{log}");
    for want in [
        "server: 1 session(s) saved, stopped",
        "still running from Scoop's folder: process ",
        "Scoop would skip the update while these run",
        &format!("not updated: keepane {} stays", env!("CARGO_PKG_VERSION")),
        &format!("server: 1 of 1 session(s) restored by {}", new.display()),
    ] {
        assert!(log.contains(want), "{want}:\n{log}");
    }
    assert!(!log.contains("scoop:"), "Scoop was not run:\n{log}");
    assert!(!app.join("9.9.10").exists());
    let (_, panes, _) = run(&new, &sock, &["list-panes", "-t", "up"]);
    assert_eq!(panes.lines().count(), 2, "{panes}");
    drop(_stop);
    let _ = std::fs::remove_dir_all(&root);
}

/// `keepane startup` on macOS (a launchd agent) and Linux (a systemd user
/// unit), in a home of the test's own: `on` registers the name on the PATH
/// (Homebrew's `bin/keepane` link), not the versioned Cellar file it was
/// run as, with the PATH it was run with; a registration of a keepane that
/// is gone is taken over by the installed one at its next start, said once,
/// and not by one under test directories or in cargo's target folder;
/// `off` removes it.
#[cfg(unix)]
#[test]
fn startup_registers_the_stable_name_and_follows_the_installed_keepane() {
    let sock = format!("e2e-startup-{}", std::process::id());
    let root = std::env::temp_dir().join(format!("keepane-e2e-startup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let home = root.join("home");
    let cellar = root.join("Cellar/keepane/9.9.9/bin");
    std::fs::create_dir_all(&cellar).unwrap();
    std::fs::create_dir_all(root.join("bin")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let installed = cellar.join("keepane");
    copy_keepane(&installed);
    let stable = root.join("bin/keepane");
    std::os::unix::fs::symlink(&installed, &stable).unwrap();
    let run = root.join("run");
    std::fs::create_dir_all(&run).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(root.join("bin")).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())),
    )
    .unwrap();
    let file = if cfg!(target_os = "macos") {
        home.join(format!("Library/LaunchAgents/tech.dfine.keepane.{sock}.plist"))
    } else {
        home.join(format!(".config/systemd/user/keepane-{sock}.service"))
    };
    let keepane = |exe: &std::path::Path, args: &[&str], test_dirs: bool| {
        let mut c = std::process::Command::new(exe);
        c.arg("-L").arg(&sock).args(args);
        c.env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_RUNTIME_DIR", &run)
            .env("PATH", &path)
            .env("KEEPANE_NO_UPDATE_CHECK", "1");
        for v in ["KEEPANE", "KEEPANE_TMPDIR", "DBUS_SESSION_BUS_ADDRESS"] {
            c.env_remove(v);
        }
        for v in ["KEEPANE_LOG_DIR", "KEEPANE_SESSIONS_DIR", "KEEPANE_HISTORY_DIR", "KEEPANE_CONFIG"] {
            c.env_remove(v);
        }
        if test_dirs {
            c.env("KEEPANE_SESSIONS_DIR", root.join("sessions"));
        }
        let o = c.output().unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };

    let (code, out, err) = keepane(&installed, &["startup", "on"], false);
    if cfg!(target_os = "linux") && !std::path::Path::new("/run/systemd/system").is_dir() {
        assert_eq!(code, Some(1), "{out}{err}");
        assert!(err.contains("systemd does not run here"), "{err}");
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&root);
        return;
    }
    assert_eq!(code, Some(0), "{out}{err}");
    let text = std::fs::read_to_string(&file).unwrap();
    let stable_s = stable.to_string_lossy().into_owned();
    assert!(text.contains(&stable_s), "the name on the PATH:\n{text}");
    assert!(!text.contains("Cellar"), "not the versioned file:\n{text}");
    assert!(text.contains(&*path.to_string_lossy()), "the PATH it was run with:\n{text}");
    let pinned = if cfg!(target_os = "macos") {
        format!("<key>KEEPANE_TMPDIR</key>\n\t\t<string>{}</string>", run.display())
    } else {
        format!("Environment=\"KEEPANE_TMPDIR={}\"", run.display())
    };
    assert!(text.contains(&pinned), "the sockets' folder this client uses:\n{text}");
    assert!(out.contains(&format!("runs:  {stable_s} -L {sock} __server --restore")), "{out}");
    let (code, out, _) = keepane(&installed, &["startup", "status"], false);
    assert_eq!(code, Some(0));
    assert!(out.contains("installed, runs at login") && out.contains(&stable_s), "{out}");

    // Now it runs a keepane that is gone.
    let gone = "/keepane-e2e-gone/0.1.0/keepane";
    std::fs::write(&file, text.replace(&stable_s, gone)).unwrap();
    let registered = || std::fs::read_to_string(&file).unwrap();
    let (_, _, err) = keepane(&installed, &["list-sessions"], true);
    assert!(registered().contains(gone), "test dirs touched it: {err}");
    let (_, _, err) = keepane(std::path::Path::new(env!("CARGO_BIN_EXE_keepane")), &["list-sessions"], false);
    assert!(registered().contains(gone), "a cargo build took it: {err}");
    let (_, _, err) = keepane(&installed, &["list-sessions"], false);
    assert_eq!(registered(), text, "back to the name on the PATH, the rest as it was\n{err}");
    assert!(
        err.contains(&format!("keepane: start at login now runs {stable_s} (it ran {gone}, which is gone)")),
        "{err}"
    );
    let (_, _, err) = keepane(&installed, &["list-sessions"], false);
    assert!(!err.contains("start at login"), "said again: {err}");
    // Several started at once after an update: each may take it over, and
    // none fails at it (each writes through a temp file of its own).
    for round in 0..5 {
        std::fs::write(&file, text.replace(&stable_s, gone)).unwrap();
        let errs: Vec<String> = std::thread::scope(|s| {
            let runs: Vec<_> = (0..8).map(|_| s.spawn(|| keepane(&installed, &["list-sessions"], false).2)).collect();
            runs.into_iter().map(|r| r.join().unwrap()).collect()
        });
        assert!(errs.iter().all(|e| !e.contains("still runs")), "round {round}: {errs:#?}");
        assert!(errs.iter().any(|e| e.contains("start at login now runs")), "round {round}: {errs:#?}");
        assert_eq!(registered(), text, "round {round}");
    }
    let leftovers = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);

    let (code, out, _) = keepane(&installed, &["startup", "off"], false);
    assert_eq!(code, Some(0));
    assert!(out.contains("removed"), "{out}");
    assert!(!file.exists());
    let (code, out, _) = keepane(&installed, &["startup", "status"], false);
    assert_eq!(code, Some(1));
    assert!(out.contains("not installed"), "{out}");
    let _ = std::fs::remove_dir_all(&root);
}

/// The number of the last message that came from Feishu.
async fn last_feishu_message(h: &Harness) -> String {
    let (_, out, _) = h.cli(&["list-messages", "-a"]).await;
    let line = out.lines().rfind(|l| l.contains("feishu/user")).unwrap_or_else(|| panic!("none: {out}"));
    line.split_whitespace().find_map(|w| w.strip_prefix('#')).unwrap_or_else(|| panic!("no number: {line}")).to_string()
}

/// `pane-wait` in pane `p`, as an agent's hook runs it, until the page is
/// told of it. A pane is told of once in 3 seconds (`done.rs`'s gate), and on
/// a busy machine the telling before may have been taken in later than it
/// was sent: a wait 3.2 s after it can still fall within the gate.
async fn wait_told(h: &Harness, p: u32, hook_input: &'static str) {
    let count = |s: String| s.lines().filter(|l| l.contains("waits for you")).count();
    let before = count(h.cli(&["list-done"]).await.1);
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_millis(3200)).await;
        let socket = h.socket.clone();
        let (code, err) =
            tokio::task::spawn_blocking(move || run_hook(&socket, Some(p), &["pane-wait", "-q"], hook_input))
                .await
                .unwrap();
        assert_eq!(code, 0, "{err}");
        if count(h.cli(&["list-done"]).await.1) > before {
            return;
        }
    }
    panic!("pane-wait in %{p} was never told");
}

/// What the fake Feishu was asked over HTTP: the path, the Authorization
/// header, the JSON body, and the id it gave a message it was asked to send.
struct FeishuCall {
    path: String,
    auth: String,
    body: serde_json::Value,
    id: String,
}

impl FeishuCall {
    /// The text of a message keepane sent.
    fn text(&self) -> String {
        let content: serde_json::Value =
            serde_json::from_str(self.body["content"].as_str().unwrap_or("{}")).unwrap_or_default();
        content["text"].as_str().unwrap_or_default().to_string()
    }
}

/// A fake of Feishu's open platform for an app's long connection: HTTP for
/// the endpoint, the token and the messages sent (each call handed to the
/// test), and the WebSocket the endpoint points at (its frames both ways).
struct FakeFeishu {
    base: String,
    calls: tokio::sync::mpsc::UnboundedReceiver<FeishuCall>,
    /// The calls `call` passed over, by path.
    skipped: Vec<String>,
    to_keepane: tokio::sync::mpsc::UnboundedSender<keepane::feishu::Frame>,
    from_keepane: tokio::sync::mpsc::UnboundedReceiver<keepane::feishu::Frame>,
}

/// An HTTP request off a connection: its head (lower case) and body. A
/// `100-continue` curl asks for is given.
async fn read_http(s: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let body_at = loop {
        let n = s.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..body_at]).to_string();
    let lower = head.to_lowercase();
    if lower.contains("expect: 100-continue") {
        s.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").await.ok()?;
    }
    let len: usize =
        lower.lines().find_map(|l| l.strip_prefix("content-length:")).map(|v| v.trim().parse().unwrap()).unwrap_or(0);
    while buf.len() < body_at + len {
        let n = s.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Some((head, buf[body_at..body_at + len].to_vec()))
}

impl FakeFeishu {
    async fn start() -> FakeFeishu {
        use futures_util::{SinkExt, StreamExt};
        use tokio::io::AsyncWriteExt;
        use tokio_tungstenite::tungstenite::Message as Ws;
        let http = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", http.local_addr().unwrap().port());
        let ws_url = format!("ws://127.0.0.1:{}/ws/v2?device_id=1&service_id=7", ws.local_addr().unwrap().port());
        let (calls_tx, calls) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut sent = 0;
            loop {
                let Ok((mut s, _)) = http.accept().await else { return };
                let Some((head, body)) = read_http(&mut s).await else { continue };
                let path = head.split_whitespace().nth(1).unwrap_or_default().to_string();
                let auth = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Authorization: ").or_else(|| l.strip_prefix("authorization: ")))
                    .unwrap_or_default()
                    .to_string();
                let mut id = String::new();
                let answer = if path == "/callback/ws/endpoint" {
                    serde_json::json!({"code": 0, "msg": "ok", "data": {"URL": ws_url, "ClientConfig":
                        {"ReconnectCount": -1, "ReconnectInterval": 120, "ReconnectNonce": 30, "PingInterval": 120}}})
                } else if path == "/open-apis/auth/v3/tenant_access_token/internal" {
                    serde_json::json!({"code": 0, "msg": "ok", "tenant_access_token": "t-1", "expire": 7200})
                } else if path.starts_with("/open-apis/im/v1/messages") {
                    sent += 1;
                    id = format!("om_k{sent}");
                    serde_json::json!({"code": 0, "msg": "success", "data": {"message_id": id}})
                } else {
                    serde_json::json!({"code": 404, "msg": "no such path"})
                }
                .to_string();
                let reply =
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
                let _ = s.write_all(reply.as_bytes()).await;
                let body = serde_json::from_slice(&body).unwrap_or_default();
                let _ = calls_tx.send(FeishuCall { path, auth, body, id });
            }
        });
        let (to_keepane, mut to_rx) = tokio::sync::mpsc::unbounded_channel::<keepane::feishu::Frame>();
        let (from_tx, from_keepane) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            let Ok((s, _)) = ws.accept().await else { return };
            let mut w = tokio_tungstenite::accept_async(s).await.unwrap();
            loop {
                tokio::select! {
                    f = to_rx.recv() => match f {
                        Some(f) => {
                            if w.send(Ws::Binary(f.encode().into())).await.is_err() {
                                return;
                            }
                        }
                        None => return,
                    },
                    m = w.next() => match m {
                        Some(Ok(Ws::Binary(b))) => {
                            let _ = from_tx.send(keepane::feishu::Frame::decode(&b).unwrap());
                        }
                        Some(Ok(_)) => {}
                        _ => return,
                    },
                }
            }
        });
        FakeFeishu { base, calls, skipped: Vec::new(), to_keepane, from_keepane }
    }

    /// The next HTTP call whose path starts with `prefix`; the others
    /// before it are kept in `skipped`.
    async fn call(&mut self, prefix: &str) -> FeishuCall {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let c = tokio::time::timeout(left, self.calls.recv())
                .await
                .unwrap_or_else(|_| panic!("no call to {prefix}; others: {:?}", self.skipped))
                .expect("the fake is gone");
            if c.path.starts_with(prefix) {
                return c;
            }
            self.skipped.push(c.path);
        }
    }

    /// The next reply keepane sent, to whichever message.
    async fn reply(&mut self) -> FeishuCall {
        loop {
            let c = self.call("/open-apis/im/v1/messages/").await;
            if c.path.ends_with("/reply") {
                return c;
            }
            self.skipped.push(c.path);
        }
    }

    /// The next frame keepane wrote with header `type` = `kind`.
    async fn frame(&mut self, kind: &str) -> keepane::feishu::Frame {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let f = tokio::time::timeout(left, self.from_keepane.recv())
                .await
                .unwrap_or_else(|_| panic!("no {kind} frame from keepane"))
                .expect("the connection is gone");
            if f.header("type") == Some(kind) {
                return f;
            }
        }
    }

    /// A message event, as Feishu pushes one: from `user`, answering
    /// `parent` (none: ""), sent `age_ms` ago.
    #[allow(clippy::too_many_arguments)]
    fn push(&self, seq: u64, id: &str, user: &str, parent: &str, text: &str, chat: &str, kind: &str, age_ms: i64) {
        let content = serde_json::json!({ "text": text }).to_string();
        let sent = chrono::Utc::now().timestamp_millis() - age_ms;
        let payload = serde_json::json!({
            "schema": "2.0",
            "header": {"event_id": format!("ev-{seq}"), "event_type": "im.message.receive_v1"},
            "event": {
                "sender": {"sender_id": {"open_id": user}, "sender_type": "user"},
                "message": {"message_id": id, "parent_id": parent, "root_id": parent, "create_time": sent.to_string(),
                    "chat_id": "oc_1", "chat_type": chat, "message_type": kind, "content": content}
            }
        });
        let f = keepane::feishu::Frame {
            seq_id: seq,
            service: 7,
            method: keepane::feishu::METHOD_DATA,
            headers: [("type", "event"), ("message_id", &format!("f-{seq}")), ("sum", "1"), ("seq", "0")]
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .to_vec(),
            payload: payload.to_string().into_bytes(),
            ..Default::default()
        };
        self.to_keepane.send(f).unwrap();
    }

    /// A text in the chat with the bot alone, sent now.
    fn say(&self, seq: u64, id: &str, user: &str, parent: &str, text: &str) {
        self.push(seq, id, user, parent, text, "p2p", "text", 0);
    }
}

/// Other machines' panes here (those of a machine that gave this one
/// `--full`, docs/design/link.md decision 21) are not for everyone let in
/// to the bot: that machine trusted this one's owner, not the bot's people.
/// `/panes` leaves them out and `/to` refuses them, until the person is let
/// in to them (`feishu allow --remote`).
#[tokio::test(flavor = "multi_thread")]
async fn feishu_reaches_other_machines_panes_only_when_let_in_to_them() {
    let _dir = link_test_dir();
    let a = Harness::start("fsra").await;
    let b = Harness::start("fsrb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    assert_eq!(a.cli(&["link-mirror", &addr_b]).await.0, 0);
    a.wait_for_cli("b's session here", &["list-panes", "-a", "-F", "#{session_name}"], |_, out| {
        out.lines().any(|l| l.starts_with("wb@"))
    })
    .await;
    let (_, rows, _) = a.cli(&["list-panes", "-a", "-F", "#{pane_id} #{session_name}"]).await;
    let theirs = rows.lines().find(|l| l.contains(" wb@")).unwrap().split(' ').next().unwrap().to_string();

    let mut f = FakeFeishu::start().await;
    let me = "ou_me1";
    for (k, v) in [("feishu-domain", f.base.as_str()), ("feishu-app-id", "cli_test"), ("feishu-app-secret", "s3cret")] {
        assert_eq!(a.cli(&["set", "-g", k, v]).await.0, 0);
    }
    f.call("/callback/ws/endpoint").await;
    f.frame("ping").await;
    a.wait_for_cli("connected", &["feishu-status"], |_, out| out.contains("connected since")).await;
    let (_, out, _) = a.cli(&["feishu-allow", me]).await;
    assert!(out.contains("may not reach other machines' panes"), "{out}");
    assert!(a.cli(&["feishu-status"]).await.1.contains("remote: no"));

    // Not let in to them: not listed, not reached.
    f.say(1, "om_1", me, "", "/panes");
    f.frame("event").await;
    let listed = f.reply().await.text();
    assert!(listed.contains("wa:") && !listed.contains("wb@"), "{listed}");
    f.say(2, "om_2", me, "", &format!("/to {theirs} hello"));
    f.frame("event").await;
    let refused = f.reply().await.text();
    assert!(refused.contains("another machine's pane") && refused.contains("--remote"), "{refused}");

    // Let in to them: listed.
    let (code, out, _) = a.cli(&["feishu-allow", me, "--remote"]).await;
    assert!(code == 0 && out.contains("may reach other machines' panes"), "{out}");
    f.say(3, "om_3", me, "", "/panes");
    f.frame("event").await;
    let listed = f.reply().await.text();
    assert!(listed.contains("wb@") && listed.contains(&theirs), "{listed}");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}
/// A Feishu app of one's own (docs/design/feishu.md), against a fake of
/// Feishu: the long connection made with the app's id and secret (the
/// secret not shown), each event answered within the frame, a stranger told
/// how to be let in, letting in refused from a pane; a pane that waits told
/// to the person, and their answer typed there at once; a key for a
/// question already answered pressing nothing; an event sent twice acted on
/// once; `/panes`; a message refused to a shell pane without `--shell`,
/// delivered to an agent, and the agent's answer back under it; `/screen`
/// only with `--screen`; a group chat, a message from long ago and a
/// picture not acted on; everything in the event log; the connection gone
/// with the secret.
#[tokio::test(flavor = "multi_thread")]
async fn a_feishu_app_tells_the_panes_and_takes_answers() {
    let h = Harness::start("feishu").await;
    let mut f = FakeFeishu::start().await;
    let me = "ou_me1";
    assert!(h.cli(&["feishu-status"]).await.1.starts_with("feishu: off"));
    h.cli(&[&["new", "-d", "-s", "fs"], HOOKED_SHELL].concat()).await;
    let p = pane_id(&h, "fs:0.0").await;
    let pt = format!("%{p}");
    for (k, v) in [
        ("feishu-domain", f.base.as_str()),
        ("feishu-app-id", "cli_test"),
        ("feishu-app-secret", "s3cret"),
        ("done-events", "wait"),
        ("done-panes", "all"),
    ] {
        let (code, _, err) = h.cli(&["set", "-g", k, v]).await;
        assert_eq!(code, 0, "{k}: {err}");
    }
    assert_eq!(h.cli(&["show", "-gv", "feishu-app-secret"]).await.1.trim(), "(set)");
    let c = f.call("/callback/ws/endpoint").await;
    assert_eq!((c.body["AppID"].as_str(), c.body["AppSecret"].as_str()), (Some("cli_test"), Some("s3cret")));
    assert_eq!(f.frame("ping").await.service, 7, "the service in the address");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !h.cli(&["feishu-status"]).await.1.contains("connected since") {
        assert!(Instant::now() < deadline, "not connected: {}", h.cli(&["feishu-status"]).await.1);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // A stranger: the event answered in its frame, then told how to be let in.
    f.say(1, "om_u1", "ou_stranger9", "", "hello");
    let ack = f.frame("event").await;
    assert_eq!(ack.seq_id, 1);
    assert!(ack.header("biz_rt").is_some());
    let answer: serde_json::Value = serde_json::from_slice(&ack.payload).unwrap();
    assert_eq!(answer["code"], 200);
    let c = f.call("/open-apis/im/v1/messages/om_u1/reply").await;
    assert!(c.text().contains("keepane feishu allow ou_stranger9"), "{}", c.text());
    assert_eq!(c.auth, "Bearer t-1");
    assert!(f.skipped.iter().any(|s| s == "/open-apis/auth/v3/tenant_access_token/internal"), "{:?}", f.skipped);

    // Let in only from outside the panes.
    let (code, _, err) = h.cli_in(Some(p), &["feishu-allow", me]).await;
    assert_ne!(code, 0);
    assert!(err.contains("not run from inside a pane"), "{err}");
    // The same as typed, `keepane feishu allow`, by the real binary in it.
    let socket = h.socket.clone();
    let (code, err) =
        tokio::task::spawn_blocking(move || run_hook(&socket, Some(p), &["feishu", "allow", "ou_me1"], ""))
            .await
            .unwrap();
    assert!(code != 0 && err.contains("not run from inside a pane"), "keepane feishu allow from a pane: {err}");
    let (code, out, _) = h.cli(&["feishu-allow", me]).await;
    assert_eq!(code, 0);
    assert!(out.contains("may not run commands") && out.contains("may not read"), "{out}");

    // A pane waits: told to the person, by the app.
    h.cli(&["send-keys", "-t", &pt, "echo the-question", "Enter"]).await;
    h.wait_capture("fs:0.0", "the question", |s| s.lines().any(|l| l.trim() == "the-question")).await;
    let claude = r#"{"hook_event_name":"Notification","message":"Claude needs your permission to use Bash"}"#;
    let socket = h.socket.clone();
    let (code, err) =
        tokio::task::spawn_blocking(move || run_hook(&socket, Some(p), &["pane-wait", "-q"], claude)).await.unwrap();
    assert_eq!(code, 0, "{err}");
    let told = f.call("/open-apis/im/v1/messages?receive_id_type=open_id").await;
    assert_eq!(told.body["receive_id"], me);
    assert!(told.text().contains("waits for you: Claude needs your permission"), "{}", told.text());
    assert!(told.text().contains("Reply to answer it"), "{}", told.text());
    // Kept as about the pane once sent (a person answers later than that).
    let deadline = Instant::now() + Duration::from_secs(20);
    while !h.cli(&["list-events", "-n", "200"]).await.1.contains(&format!("\"message\":\"{}\"", told.id)) {
        assert!(Instant::now() < deadline, "{} not kept", told.id);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // No agent runs there (a shell at its prompt plays the waiting one):
    // keys would run commands, so they need --shell.
    f.say(20, "om_u20", me, "", &format!("/key {pt} 1"));
    let c = f.reply().await;
    assert!(c.text().starts_with("No agent runs in") && c.text().contains("--shell"), "{}", c.text());
    assert_eq!(h.cli(&["feishu-allow", me, "--shell"]).await.0, 0);
    // The answer to it goes in now: text typed, then Enter (the shell runs it).
    f.say(2, "om_u2", me, &told.id, "echo from-feishu-ok");
    let c = f.reply().await;
    assert!(c.path.contains("om_u2") && c.text().starts_with("Typed into"), "{} {}", c.path, c.text());
    h.wait_capture("fs:0.0", "the answer run", |s| s.lines().any(|l| l.trim() == "from-feishu-ok")).await;
    // Answered: a key for it presses nothing.
    f.say(3, "om_u3", me, &told.id, "1");
    let c = f.reply().await;
    assert!(c.text().contains("no longer waits") && c.text().contains("nothing was pressed"), "{}", c.text());
    // The same message again (Feishu sends again what it thinks unanswered):
    // acted on once; the next reply is to the next message.
    f.say(4, "om_u3", me, &told.id, "1");
    f.say(5, "om_u4", me, "", "/help");
    let c = f.reply().await;
    assert!(c.path.contains("om_u4") && c.text().contains("/panes"), "{} {}", c.path, c.text());

    // A mention alone (nothing once it is taken out): nothing is typed,
    // not even the Enter that would take a question's first choice.
    f.say(17, "om_u17", me, &told.id, "@_user_1");
    let c = f.reply().await;
    assert!(c.text().starts_with("Nothing to send"), "{}", c.text());
    // Keys as big as a message may be, at most.
    f.say(18, "om_u18", me, "", &format!("/key {pt} {}", "x".repeat(70 * 1024)));
    let c = f.reply().await;
    assert!(c.text().contains("message-max-size"), "{}", c.text());
    // Two questions: an answer to the older one presses nothing; someone
    // typing at the computer answers the newer, and then an answer to it
    // presses nothing either.
    let mut asked = Vec::new();
    for _ in 0..2 {
        wait_told(&h, p, claude).await;
        let t = f.call("/open-apis/im/v1/messages?receive_id_type=open_id").await;
        let deadline = Instant::now() + Duration::from_secs(20);
        while !h.cli(&["list-events", "-n", "200"]).await.1.contains(&format!("\"message\":\"{}\"", t.id)) {
            assert!(Instant::now() < deadline, "{} not kept", t.id);
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        asked.push(t.id);
    }
    f.say(15, "om_u15", me, &asked[0], "1");
    let c = f.reply().await;
    assert!(c.text().contains("waits on a newer question") && c.text().contains("Nothing was pressed"), "{}", c.text());
    h.cli(&["send-keys", "-t", &pt, "echo typed-here", "Enter"]).await;
    h.wait_capture("fs:0.0", "the typing", |s| s.lines().any(|l| l.trim() == "typed-here")).await;
    f.say(16, "om_u16", me, &asked[1], "1");
    let c = f.reply().await;
    assert!(c.text().contains("no longer waits") && c.text().contains("nothing was pressed"), "{}", c.text());

    // The panes.
    f.say(6, "om_u5", me, "", "/panes");
    let c = f.reply().await;
    assert!(c.text().lines().any(|l| l.starts_with(&format!("{pt} fs:0.0 "))), "{}", c.text());

    // A message to a shell pane runs there: refused without --shell.
    assert_eq!(h.cli(&["feishu-allow", me, "--no-shell"]).await.0, 0);
    h.cli(&["set-work-mode", "-t", &pt, "shell"]).await;
    f.say(7, "om_u6", me, "", &format!("/to {pt} ls"));
    let c = f.reply().await;
    assert!(c.text().contains(&format!("keepane feishu allow {me} --shell")), "{}", c.text());
    h.cli(&["set-work-mode", "-t", &pt, "normal"]).await;
    // To an agent's pane: delivered, and the agent's answer comes back under it.
    h.cli(&["new-window", "-d", "-t", "fs"]).await;
    let a = pane_id(&h, "fs:1.0").await;
    h.cli(&["set-work-mode", "-t", &format!("%{a}"), "ai"]).await;
    assert_eq!(h.cli_in(Some(a), &["pane-ready"]).await.0, 0);
    f.say(8, "om_u7", me, "", &format!("/to %{a} check the build"));
    let c = f.reply().await;
    assert!(c.path.contains("om_u7") && c.text().contains("delivered"), "{}", c.text());
    let (code, out, err) = h.cli_in(Some(a), &["send-message", "-r", "the build is green"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("sent to Feishu"), "{out}");
    let c = f.reply().await;
    assert!(c.path.contains("om_u7") && c.text().ends_with(": the build is green"), "{} {}", c.path, c.text());

    // The screen only with --screen.
    f.say(9, "om_u8", me, "", &format!("/screen {pt}"));
    assert!(f.reply().await.text().contains("Reading the panes is off"));
    assert_eq!(h.cli(&["feishu-allow", me, "--screen"]).await.0, 0);
    f.say(10, "om_u9", me, "", &format!("/screen {pt}"));
    let c = f.reply().await;
    assert!(c.text().contains("from-feishu-ok"), "{}", c.text());

    // Not acted on: a group chat, a message from an hour ago; a picture is
    // answered that only text goes.
    f.push(11, "om_g1", me, "", "/panes", "group", "text", 0);
    f.push(12, "om_old", me, "", "/panes", "p2p", "text", 3_600_000);
    f.push(13, "om_pic", me, "", "", "p2p", "image", 0);
    let c = f.reply().await;
    assert!(c.path.contains("om_pic") && c.text().starts_with("Only text"), "{} {}", c.path, c.text());

    // feishu-notify off: a pane that waits is not told by the app (the
    // reply to the next message is all that is sent).
    h.cli(&["set", "-g", "feishu-notify", "off"]).await;
    wait_told(&h, p, claude).await;
    let waits = h.cli(&["list-done"]).await.1.lines().filter(|l| l.contains("waits for you")).count();
    assert_eq!(waits, 4, "told to the page all the same");
    // One sender, in order: a telling would go out before this reply.
    let before = f.skipped.len();
    f.say(14, "om_u14", me, "", "/help");
    let c = f.reply().await;
    assert!(c.path.contains("om_u14"), "{}", c.path);
    let told: Vec<&String> = f.skipped[before..].iter().filter(|s| s.contains("receive_id_type")).collect();
    assert!(told.is_empty(), "told with feishu-notify off: {told:?}");

    // Who is let in, and what came through, in the event log.
    let st = h.cli(&["feishu-status"]).await.1;
    assert!(st.contains("connected since") && st.contains(&format!("{me}  shell: no  screen: yes")), "{st}");
    let (_, log, _) = h.cli(&["list-events", "-n", "500"]).await;
    for what in [
        "\"refused\"",
        "\"allowed\"",
        "\"keys\"",
        "\"not-pressed\"",
        "\"message\"",
        "\"answer\"",
        "\"screen\"",
        "\"group\"",
        "\"stale\"",
    ] {
        assert!(log.lines().any(|l| l.contains("\"feishu\"") && l.contains(what)), "{what}: {log}");
    }
    // Let in no more: an agent's answer to what they sent does not go.
    f.say(19, "om_u19", me, "", &format!("/to %{a} one more"));
    assert!(f.reply().await.text().contains("#"));
    assert_eq!(h.cli(&["feishu-remove", me]).await.0, 0);
    let (code, _, err) = h.cli_in(Some(a), &["send-message", "--re", &last_feishu_message(&h).await, "late"]).await;
    assert_ne!(code, 0);
    assert!(err.contains("no longer let in"), "{err}");
    // The event log's own fields (`at`, `ev`, `what`) are not given twice.
    let started = log.lines().find(|l| l.contains("\"feishu\"") && l.contains("\"started\"")).expect("started");
    assert_eq!(started.matches("\"at\":").count(), 1, "{started}");
    assert!(started.contains(&format!("\"domain\":\"{}\"", f.base)), "{started}");
    // The secret cleared: the connection stops.
    h.cli(&["set", "-g", "feishu-app-secret", ""]).await;
    assert!(h.cli(&["feishu-status"]).await.1.starts_with("feishu: off"));
    h.cli(&["kill-server"]).await;
}

/// A file sent from the phone page (`POST /api/upload`) for a pane: written
/// under its directory's `keepane-uploads` (`web-upload-dir`), which keepane
/// makes with a `.gitignore`, byte for byte, read as it comes; a name taken
/// gets ` (1)`; a path in the name keeps only its last part; past
/// `web-upload-max` refused before a byte is read; cut short, nothing left;
/// a read-only page refuses; an absolute folder is used as it is, one there
/// already left without a `.gitignore`; the status line says each one.
#[tokio::test(flavor = "multi_thread")]
async fn files_sent_from_the_page_go_under_the_panes_folder() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let h = Harness::start("upload").await;
    let dir = h.sessions_dir.with_extension("up");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (code, _, err) = h.cli(&["new", "-d", "-s", "up", "-c", &dir.to_string_lossy()]).await;
    assert_eq!(code, 0, "{err}");
    let pane = h.cli(&["display", "-p", "-t", "up", "#{pane_id}"]).await.1.trim().to_string();
    let q = pane.replace('%', "%25");
    let socket = h.socket.clone();
    let serve = |read_only: bool| {
        let socket = socket.clone();
        async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let state = std::sync::Arc::new(keepane::web::State::new(&socket, "k", read_only));
            tokio::spawn(keepane::web::serve(listener, state));
            addr
        }
    };
    let addr = serve(false).await;
    // Sent: the head, then `sent` of the body (all of it unless cut short),
    // for a body said to be `length` long.
    let send = |addr: std::net::SocketAddr, key: &str, name: &str, body: Vec<u8>, length: usize| {
        let head = format!(
            "POST /api/upload?pane={q}&name={name} HTTP/1.1\r\nHost: phone\r\nX-Keepane-Key: {key}\r\nContent-Length: {length}\r\n\r\n"
        );
        async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            s.write_all(head.as_bytes()).await.unwrap();
            for chunk in body.chunks(7000) {
                if s.write_all(chunk).await.is_err() {
                    break;
                }
            }
            let _ = s.shutdown().await;
            let mut out = Vec::new();
            let _ = s.read_to_end(&mut out).await;
            let text = String::from_utf8_lossy(&out).into_owned();
            let status: u16 = text.get(9..12).and_then(|s| s.parse().ok()).unwrap_or(0);
            (status, text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default())
        }
    };
    let up = dir.join("keepane-uploads");
    // Where it would go, asked first.
    let (code, body) = http(addr, "GET", &format!("/api/upload-info?pane={q}"), "k", "").await;
    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    assert_eq!((code, v["max"].as_u64()), (200, Some(2 << 30)), "{body}");
    // The same place, however written: macOS's temp folder is under /var,
    // a link to /private/var, and the pane's directory comes resolved.
    let same = |got: &str, want: &std::path::Path| {
        let got = std::path::Path::new(got);
        let real = |p: &std::path::Path| p.parent().and_then(|d| std::fs::canonicalize(d).ok());
        got.file_name() == want.file_name() && real(got).is_some() && real(got) == real(want)
    };
    assert!(same(v["dir"].as_str().unwrap_or_default(), &up), "{body}");
    // Byte for byte, more than one read's worth.
    let data: Vec<u8> = (0..300_000u32).map(|i| (i * 31 % 251) as u8).collect();
    let (code, body) = send(addr, "k", "report.pdf", data.clone(), data.len()).await;
    assert_eq!(code, 200, "{body}");
    let v: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!((v["name"].as_str(), v["bytes"].as_u64()), (Some("report.pdf"), Some(300_000)));
    assert!(same(v["path"].as_str().unwrap(), &up.join("report.pdf")), "{body}");
    assert!(std::fs::read(up.join("report.pdf")).unwrap() == data, "the same bytes");
    // The folder keepane made: left out of git, the pane's directory not.
    let ignore = std::fs::read_to_string(up.join(".gitignore")).unwrap_or_default();
    assert!(ignore.lines().any(|l| l == "*"), "{ignore}");
    assert!(!dir.join(".gitignore").exists());
    // The name taken: the next free one, the first left as it was.
    let (code, body) = send(addr, "k", "report.pdf", b"second".to_vec(), 6).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(std::fs::read(up.join("report (1).pdf")).unwrap(), b"second");
    assert_eq!(std::fs::read(up.join("report.pdf")).unwrap().len(), 300_000);
    // A path in the name: its last part, in the folder, not above it.
    let (code, body) = send(addr, "k", "..%2F..%2Fevil.txt", b"x".to_vec(), 1).await;
    assert_eq!(code, 200, "{body}");
    assert!(
        up.join("evil.txt").exists()
            && !dir.join("evil.txt").exists()
            && !dir.parent().unwrap().join("evil.txt").exists()
    );
    // Too big: refused before it is read, nothing written.
    h.cli(&["set", "-g", "web-upload-max", "1K"]).await;
    let (code, body) = send(addr, "k", "big.bin", vec![1u8; 2000], 2000).await;
    assert!(code == 413 && body.contains("web-upload-max"), "{code} {body}");
    assert!(!up.join("big.bin").exists());
    h.cli(&["set", "-g", "web-upload-max", "2G"]).await;
    // Cut short: what came is not kept.
    let (code, body) = send(addr, "k", "cut.bin", vec![2u8; 100], 10_000).await;
    assert!(code == 400 && body.contains("cut short"), "{code} {body}");
    assert!(!up.join("cut.bin").exists(), "nothing left of it");
    // No name, a wrong key, a pane there is not. Refused with a body still
    // coming (half a megabyte): the answer gets through all the same (its
    // body read first, else the connection is reset and no answer comes).
    assert_eq!(send(addr, "k", "..", b"x".to_vec(), 1).await.0, 400);
    assert!(matches!(send(addr, "nope", "a.txt", b"x".to_vec(), 1).await.0, 401 | 403));
    for _ in 0..3 {
        let (code, body) = send(addr, "nope", "a.txt", vec![3u8; 500_000], 500_000).await;
        assert!(matches!(code, 401 | 403), "a wrong key, a big body: {code} {body}");
    }
    // No length said (a body sent in chunks): refused, no empty file
    // standing for it.
    {
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let head = format!(
            "POST /api/upload?pane={q}&name=chunked.txt HTTP/1.1\r\nHost: phone\r\nX-Keepane-Key: k\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"
        );
        s.write_all(head.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out).await;
        let text = String::from_utf8_lossy(&out);
        assert!(text.starts_with("HTTP/1.1 411"), "{text}");
        assert!(!up.join("chunked.txt").exists());
    }
    let (code, _) = http(addr, "GET", "/api/upload-info?pane=%25999", "k", "").await;
    assert_eq!(code, 404);
    // A read-only page writes nothing.
    let ro = serve(true).await;
    assert_eq!(send(ro, "k", "ro.txt", b"x".to_vec(), 1).await.0, 403);
    assert_eq!(http(ro, "GET", &format!("/api/upload-info?pane={q}"), "k", "").await.0, 403);
    assert!(!up.join("ro.txt").exists());
    // An absolute folder: there, whatever the pane's directory.
    let elsewhere = dir.with_extension("elsewhere");
    let _ = std::fs::remove_dir_all(&elsewhere);
    h.cli(&["set", "-g", "web-upload-dir", &elsewhere.to_string_lossy()]).await;
    let (code, body) = send(addr, "k", "abs.txt", b"abs".to_vec(), 3).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(std::fs::read(elsewhere.join("abs.txt")).unwrap(), b"abs");
    assert!(elsewhere.join(".gitignore").exists(), "made by keepane");
    // A folder there already (the pane's own directory): used, nothing
    // added to it but the file.
    h.cli(&["set", "-g", "web-upload-dir", &dir.to_string_lossy()]).await;
    let (code, body) = send(addr, "k", "own.txt", b"own".to_vec(), 3).await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(std::fs::read(dir.join("own.txt")).unwrap(), b"own");
    assert!(!dir.join(".gitignore").exists(), "a folder there already is left as it is");
    // Each one said.
    let (_, said, _) = h.cli(&["show-messages"]).await;
    assert!(said.contains(&format!("{pane}: received report.pdf (")) && said.contains("from 127.0.0.1"), "{said}");
    assert!(said.contains("received report (1).pdf") && said.contains("received abs.txt"), "{said}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&elsewhere);
}

/// A held key the console merged into one record (`wRepeatCount`) moves the
/// board's pick as many rows as it stands for. The board runs in a pane; j is
/// written to it as the server writes a client's key, a win32-input-mode
/// record: one record of 5, then 6 records in one write (which the pane's
/// console merges as a held key's are). The pick was moved a row a record.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_held_key_merged_by_the_console_moves_the_board_that_many_rows() {
    let h = Harness::start("holdj").await;
    h.cli(&["new", "-d", "-s", "work"]).await;
    for _ in 0..19 {
        h.cli(&["new-window", "-d", "-t", "work"]).await;
    }
    let exe = env!("CARGO_BIN_EXE_keepane");
    let (code, _, err) = h.cli(&["new", "-d", "-s", "board", "-x", "160", "-y", "50", exe, "dashboard"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("board:0", "the board", |t| t.contains("[1] Panes")).await;
    // The row picked: where the pane [4] shows stands in [1]'s list.
    let row = |t: &str| -> Option<usize> {
        let picked = t.split("[4] %").nth(1)?.split(|c: char| !c.is_ascii_digit()).next()?.to_string();
        let ids: Vec<String> = t
            .lines()
            .filter_map(|l| {
                let at = l.find(" %")?;
                let before = l[..at].trim_end();
                before
                    .rsplit(' ')
                    .next()
                    .filter(|p| p.contains('.') && p.chars().all(|c| c.is_ascii_digit() || c == '.'))?;
                Some(l[at + 2..].split(|c: char| !c.is_ascii_digit()).next()?.to_string())
            })
            .collect();
        ids.iter().position(|id| *id == picked)
    };
    let down = |n: u16| format!("\x1b[74;36;106;1;0;{n}_");
    let up = "\x1b[74;36;106;0;0;1_";
    h.cli(&["send-keys", "-t", "board:0", "g"]).await;
    let top = h.wait_capture("board:0", "the first row picked", |t| row(t) == Some(0)).await;
    assert_eq!(row(&top), Some(0));
    h.cli(&["send-keys", "-t", "board:0", "-l", &format!("{}{up}", down(5))]).await;
    h.wait_capture("board:0", "five rows down for a record of five", |t| row(t) == Some(5)).await;
    h.cli(&["send-keys", "-t", "board:0", "-l", &format!("{}{up}", down(1).repeat(6))]).await;
    h.wait_capture("board:0", "six more for six records in one write", |t| row(t) == Some(11)).await;
    // And no more than that: it stays.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (_, t, _) = h.cli(&["capture-pane", "-p", "-t", "board:0"]).await;
    assert_eq!(row(&t), Some(11), "{t}");
    h.cli(&["kill-server"]).await;
}
/// A held key the client's console merged into one record is as many presses
/// for what keepane does with keys itself, not one: the key list (prefix ?)
/// scrolled by j, five rows for a record of five.
#[tokio::test(flavor = "multi_thread")]
async fn a_merged_record_is_as_many_presses_for_keepanes_own_keys() {
    let h = Harness::start("mergedkeys").await;
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "mk"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let bare = |ch: u16| KeyRecord { down: true, repeat: 1, vk: 0, sc: 0, ch, ctrl: 0 };
    for ch in [0x02, u16::from(b'?')] {
        c.send(ClientMsg::Key(bare(ch))).await;
        c.send(ClientMsg::Key(KeyRecord { down: false, ..bare(ch) })).await;
    }
    c.wait_for("the key list", |s| s.contents().contains("bind-key")).await;
    // From the top (it opens at the end): "[1-…", then a record of five j.
    let at = |s: &vt100::Screen, from: &str| s.contents().contains(&format!("[{from}-"));
    c.send(ClientMsg::Key(bare(u16::from(b'g')))).await;
    c.send(ClientMsg::Key(KeyRecord { down: false, ..bare(u16::from(b'g')) })).await;
    c.wait_for("the top", |s| at(s, "1")).await;
    let j = KeyRecord { down: true, repeat: 5, vk: 0x4A, sc: 0x24, ch: u16::from(b'j'), ctrl: 0 };
    c.send(ClientMsg::Key(j)).await;
    c.send(ClientMsg::Key(KeyRecord { down: false, repeat: 1, ..j })).await;
    c.wait_for("five rows on", |s| at(s, "6")).await;
    h.cli(&["kill-server"]).await;
}

/// A pane of another machine in a channel here (docs/design/chat.md §10):
/// not shared, the channel is not there for it; shared (`link share MACHINE
/// #channel`), it lists it, joins it under its machine's stamp, says things
/// in it, reads it, is told when named in its inbox there, and leaves; taken
/// back, the channel is gone for it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_pane_of_another_machine_joins_a_channel_over_link() {
    let _dir = link_test_dir();
    let a = Harness::start("chata").await;
    let b = Harness::start("chatb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    let pa = pane_id(&a, "wa:0.0").await;
    a.cli(&["rename-pane", "-t", &format!("%{pa}"), "blog"]).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["chat-new", "review", "--topic", "the release"]).await.0, 0);
    let there = format!("{addr_b}/#review");
    let json = |s: &str| -> serde_json::Value { serde_json::from_str(s).unwrap_or_else(|e| panic!("{e}: {s}")) };

    // Not shared: not there for it.
    let (code, _, err) = a.cli_in(Some(pa), &["chat-join", &there, "--as", "blog"]).await;
    assert!(code != 0 && err.contains("no channel #review"), "{err}");
    assert!(!a.cli(&["chat-list", &addr_b]).await.1.contains("review"));

    // Shared: listed, joined, its machine's stamp kept.
    let (code, out, err) = b.cli(&["link-share", &addr_a, "#review"]).await;
    assert!(code == 0 && out.contains("#review shared with"), "{out}{err}");
    assert!(b.cli(&["link-list"]).await.1.contains("#review"), "link list says what is shared");
    let (code, out, err) = a.cli(&["chat-list", &addr_b, "-J"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(json(&out).as_array().unwrap().iter().any(|c| c["name"] == "review"), "{out}");
    // By its name as well, once this machine heard it (asked at a tick).
    let name = keepane::sysinfo::hostname();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (code, out, err) = a.cli(&["chat-list", &name]).await;
        if code == 0 && out.contains("#review") {
            break;
        }
        assert!(Instant::now() < deadline, "never by its name {name}: {out}{err}");
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let (code, out, err) = a.cli_in(Some(pa), &["chat-join", &there, "--as", "blog", "--role", "writer"]).await;
    assert!(code == 0 && out.contains("blog (writer)"), "{out}{err}");
    let who = json(&b.cli(&["chat-who", "review", "-J"]).await.1);
    let blog = who.as_array().unwrap().iter().find(|m| m["handle"] == "blog").expect("a member").clone();
    assert_eq!(blog["ident"]["addr"], addr_a.as_str(), "where it is, as this machine knows it");
    assert_eq!(blog["ident"]["pane"], pa, "its pane there");
    assert_eq!(blog["online"], true);

    // Shared is to read: a line of its would reach the agents in the
    // channel, which takes all of that machine (docs/design/permissions.md).
    let (code, _, err) = a.cli_in(Some(pa), &["chat-say", &there, "not yet"]).await;
    assert!(code != 0 && err.contains("may not say anything in a channel") && err.contains("--full"), "{err}");
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    // It says something: a line of the channel, its stamp on it.
    let (code, out, err) = a.cli_in(Some(pa), &["chat-say", &there, "hello from the other machine"]).await;
    assert!(code == 0 && out.starts_with("#review #"), "{out}{err}");
    let read = json(&b.cli(&["chat-read", "review", "--all", "-J"]).await.1);
    let said = read["lines"].as_array().unwrap().iter().find(|l| l["text"] == "hello from the other machine").unwrap();
    assert_eq!(
        (said["from"]["handle"].as_str(), said["from"]["ident"]["addr"].as_str()),
        (Some("blog"), Some(addr_a.as_str()))
    );

    // The board's list: this machine's channels, then the other's as last
    // heard (asked behind the first look), by MACHINE/ID with its machine's
    // name; its lines as last heard.
    let deadline = Instant::now() + Duration::from_secs(10);
    let remote = loop {
        let all = json(&a.cli(&["chat-list", "--machines", "-J"]).await.1);
        if let Some(c) = all.as_array().unwrap().iter().find(|c| c["name"] == "review") {
            break c.clone();
        }
        assert!(Instant::now() < deadline, "never listed: {all}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let rid = remote["id"].as_str().unwrap().to_string();
    assert!(
        rid.starts_with(&format!("{addr_b}/")) && !remote["machine"].as_str().unwrap_or_default().is_empty(),
        "{remote}"
    );
    let (code, out, err) = a.cli(&["chat-read", &rid, "--all", "-J", "--cached"]).await;
    assert!(code == 0 && out.contains("hello from the other machine"), "{out}{err}");
    // And the board itself, on page 2: the other machine's channel, its
    // machine's name after it.
    let exe = env!("CARGO_BIN_EXE_keepane");
    let (code, _, err) = a.cli(&["new", "-d", "-s", "board", "-x", "160", "-y", "40", exe, "dashboard"]).await;
    assert_eq!(code, 0, "{err}");
    a.wait_capture("board:0", "the board", |t| t.contains("[1] Panes")).await;
    a.cli(&["send-keys", "-t", "board:0", ">"]).await;
    a.wait_capture("board:0", "the other machine's channel on page 2", |t| t.contains("#review@")).await;
    a.cli(&["kill-session", "-t", "board"]).await;

    // Named here: told in its inbox there, with the channel (a message into
    // a pane there, which takes all of that machine).
    assert_eq!(a.cli(&["link-allow", &addr_b, "--full"]).await.0, 0);
    let (code, out, err) = b.cli(&["chat-say", "review", "@blog how is it going"]).await;
    assert!(code == 0 && !out.contains("not told"), "{out}{err}");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, inbox, _) = a.cli(&["list-messages", "-t", &format!("%{pa}")]).await;
        if inbox.contains("[chat #review]") && inbox.contains("how is it going") {
            break;
        }
        assert!(Instant::now() < deadline, "never told: {inbox}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    // It reads the channel from there: what came since it last read.
    let (code, out, err) = a.cli_in(Some(pa), &["chat-read", &there, "--all"]).await;
    assert!(code == 0 && out.contains("how is it going") && out.contains("hello from the other machine"), "{out}{err}");
    // Waiting from there: answered when something comes.
    let wait_argv = ["chat-read", there.as_str(), "--wait", "10"];
    let waiting = a.cli_in(Some(pa), &wait_argv);
    let saying = async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        b.cli(&["chat-say", "review", "a line while it waits"]).await
    };
    let ((code, out, err), _) = tokio::join!(waiting, saying);
    assert!(code == 0 && out.contains("a line while it waits"), "{out}{err}");
    // The person there looks without joining; a change is not theirs to make.
    let (code, out, _) = a.cli(&["chat-who", &there]).await;
    assert!(code == 0 && out.contains("blog"), "{out}");
    let (code, _, err) = a.cli(&["chat-topic", &there, "mine"]).await;
    assert!(code != 0 && err.contains("is changed at"), "{err}");

    // A reply from here, over link: in that line's thread there, and the
    // thread read from here.
    let (_, out, _) = b.cli(&["chat-say", "review", "which branch?"]).await;
    let asked = out.lines().next().unwrap_or_default().rsplit('#').next().unwrap().trim().to_string();
    let (code, out, err) = a.cli_in(Some(pa), &["chat-say", &there, "--re", &asked, "the release one"]).await;
    assert_eq!(code, 0, "{out}{err}");
    let (_, thread, _) = b.cli(&["chat-read", "review", "--thread", &asked]).await;
    assert!(thread.contains(&format!("↩ #{asked} the release one")), "{thread}");
    let (code, far, err) = a.cli_in(Some(pa), &["chat-read", &there, "--thread", &asked]).await;
    assert!(code == 0 && far.contains("which branch?") && far.contains("the release one"), "{far}{err}");
    assert_eq!(far.lines().count(), 2, "{far}");
    // A file sent there with @: its member here is told its group file's
    // link (chat.md §13), not that machine's path (no use here), and the
    // link gives the file; a read from here the same link; the share is
    // listed there for the group file, and ends when the file is deleted.
    let rel = format!("chat-far-file-{}.txt", std::process::id());
    std::fs::write(std::env::temp_dir().join(&rel), "far").unwrap();
    let (code, out, err) = b.cli(&["chat-say", "review", "--file", &rel, "@blog the log"]).await;
    let _ = std::fs::remove_file(std::env::temp_dir().join(&rel));
    assert!(code == 0 && !out.contains("not told"), "{out}{err}");
    let b_dir = b.cli(&["chat-dir", "review"]).await.1.trim().to_string();
    assert!(!b_dir.is_empty());
    let deadline = Instant::now() + Duration::from_secs(10);
    let told = loop {
        let (_, got, _) = a.cli_in(Some(pa), &["read-message"]).await;
        if got.contains("the log") {
            break got;
        }
        assert!(Instant::now() < deadline, "never told of the file");
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    assert!(!told.contains(&b_dir), "no path of that machine: {told}");
    let url = told
        .split_whitespace()
        .find(|w| w.starts_with("http://") && w.contains("/s/"))
        .unwrap_or_else(|| panic!("a link for the file: {told}"))
        .to_string();
    let (host, path) = url.trim_start_matches("http://").split_once('/').unwrap();
    let get = async |path: &str| {
        let addr: std::net::SocketAddr = tokio::net::lookup_host(host).await.unwrap().next().unwrap();
        http(addr, "GET", &format!("/{path}"), "", "").await
    };
    let (code, body) = get(path).await;
    assert!(code == 200 && body.ends_with("far"), "{code}: {body}");
    let (_, read, _) = a.cli_in(Some(pa), &["chat-read", &there, "--all", "-n", "3"]).await;
    assert!(read.contains(&url) && !read.contains(&b_dir), "the same link: {read}");
    let (_, files, _) = a.cli_in(Some(pa), &["chat-group-files", &there, "-J"]).await;
    let files = json(&files);
    assert_eq!(files["group_files"][0]["url"].as_str(), Some(url.as_str()), "{files}");
    let (_, shares, _) = b.cli(&["share", "-l"]).await;
    assert!(shares.contains("for group file #review #"), "{shares}");
    // The board here, on that channel (picked last): [0] lists the file,
    // and 0 shows it in [4], fetched by its link.
    assert_eq!(a.cli(&["chat-pick", &rid]).await.0, 0);
    let (code, _, err) = a.cli(&["new", "-d", "-s", "board", "-x", "160", "-y", "40", exe, "dashboard"]).await;
    assert_eq!(code, 0, "{err}");
    // (It opens on the page the last board was left on: the chat's.)
    let open = a.wait_capture("board:0", "the board", |t| t.contains("[1] Panes") || t.contains("[1] Channels")).await;
    if open.contains("[1] Panes") {
        a.cli(&["send-keys", "-t", "board:0", ">"]).await;
    }
    a.wait_capture("board:0", "the other machine's group file", |t| {
        t.contains("[0] Group files 1") && t.contains("chat-far-file-")
    })
    .await;
    a.cli(&["send-keys", "-t", "board:0", "0"]).await;
    a.wait_capture("board:0", "it fetched and shown", |t| t.contains("from http://") && t.contains("1 far")).await;
    a.cli(&["kill-session", "-t", "board"]).await;
    // The board's copy goes with the test (its link's own folder).
    let cache = std::env::temp_dir().join("keepane-board-files");
    for d in std::fs::read_dir(&cache).into_iter().flatten().flatten() {
        if d.path().join(&rel).is_file() {
            let _ = std::fs::remove_dir_all(d.path());
        }
    }
    // Only the pane that sent it or the person deletes it: this pane here
    // did not send it.
    let (code, _, err) = a.cli_in(Some(pa), &["chat-group-file-rm", &there, &rel]).await;
    assert!(code != 0 && err.contains("only"), "{err}");
    let (code, out, err) = b.cli(&["chat-group-file-rm", "review", &rel]).await;
    assert_eq!(code, 0, "{out}{err}");
    let (code, _) = get(path).await;
    assert_ne!(code, 200, "its link ended with it");
    // Stopped, not just missing its file: ended there, for the group file.
    let shares = json(&b.cli(&["share", "-l", "-J"]).await.1);
    let ours: Vec<&serde_json::Value> = shares["shares"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|s| s["origin"].as_str().is_some_and(|o| o.starts_with("group file #review #")))
        .collect();
    assert!(!ours.is_empty() && ours.iter().all(|s| s["state"] == "stopped"), "{shares}");
    let _ = std::fs::remove_dir_all(&b_dir);
    // It leaves: kept there, marked left.
    let (code, _, err) = a.cli_in(Some(pa), &["chat-leave", &there]).await;
    assert_eq!(code, 0, "{err}");
    let who = json(&b.cli(&["chat-who", "review", "-J"]).await.1);
    let blog = who.as_array().unwrap().iter().find(|m| m["handle"] == "blog").unwrap().clone();
    assert_eq!((blog["left"].as_bool(), blog["online"].as_bool()), (Some(true), Some(false)));

    // Back to seeing only (`--none` takes the shares too), shared to read,
    // taken back: not there for it again.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    assert_eq!(b.cli(&["link-share", &addr_a, "#review"]).await.0, 0);
    assert_eq!(a.cli(&["chat-read", &there]).await.0, 0, "read, shared");
    assert_eq!(b.cli(&["link-unshare", &addr_a, "#review"]).await.0, 0);
    let (code, _, err) = a.cli(&["chat-read", &there]).await;
    assert!(code != 0 && err.contains("no channel #review"), "{err}");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// The machine a channel is on gone (docs/design/chat.md §10): a command
/// about its channel says so within seconds; the board's list (`chat-list
/// --machines`, `--cached`) answers at once with what was last heard, never
/// waiting for the network.
#[tokio::test(flavor = "multi_thread")]
async fn a_channels_machine_gone_is_said_and_the_board_does_not_wait() {
    let _dir = link_test_dir();
    let a = Harness::start("gonea").await;
    let b = Harness::start("goneb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["chat-new", "review"]).await.0, 0);
    assert_eq!(b.cli(&["link-share", &addr_a, "#review"]).await.0, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !a.cli(&["chat-list", "--machines"]).await.1.contains("#review") {
        assert!(Instant::now() < deadline, "never listed");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    b.cli(&["kill-server"]).await;
    // The board's list: at once, with what was last heard.
    let started = Instant::now();
    let (code, out, err) = a.cli(&["chat-list", "--machines"]).await;
    assert!(code == 0 && out.contains("#review"), "{out}{err}");
    assert!(started.elapsed() < Duration::from_secs(2), "it waited {:?}", started.elapsed());
    // A command about the channel: said, within seconds.
    let started = Instant::now();
    let (code, _, err) = a.cli(&["chat-read", &format!("{addr_b}/#review")]).await;
    assert!(code != 0 && !err.trim().is_empty(), "{err}");
    assert!(started.elapsed() < Duration::from_secs(8), "it took {:?}", started.elapsed());
    // A machine not paired, by name or address: said at once.
    let (code, _, err) = a.cli(&["chat-read", "nosuch/#review"]).await;
    assert!(code != 0 && err.contains("no paired machine"), "{err}");
    a.cli(&["kill-server"]).await;
}

/// keepane.exe brings its own C runtime: it names neither the Visual C++
/// runtime (VCRUNTIME140.dll, which Windows has only when something installed
/// the redistributable) nor the Universal CRT's api-ms-win-crt-* forwarders,
/// so it starts on a fresh Windows (`.cargo/config.toml`, `+crt-static`).
#[cfg(windows)]
#[test]
fn keepane_exe_needs_no_visual_cpp_runtime() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_keepane")).unwrap();
    let lower: Vec<u8> = exe.iter().map(u8::to_ascii_lowercase).collect();
    for dll in ["vcruntime140", "msvcp140", "api-ms-win-crt-"] {
        assert!(!lower.windows(dll.len()).any(|w| w == dll.as_bytes()), "keepane.exe still names {dll}");
    }
}

/// Files sent with a chat line, end to end: `chat say --file` with a path
/// relative to where it is run copies it into the channel; the member named
/// is told where the copy is, a read says it too, `chat dir` gives the
/// folder, the copy is the same bytes; a channel of another machine is told
/// files go to this machine's channels only.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_sent_in_the_chat_is_copied_and_its_place_told() {
    let h = Harness::start("chatfile").await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    let tester = pane_id(&h, "s:0.0").await;
    let (code, _, err) = h.cli(&["chat-new", "review"]).await;
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = h.cli_in(Some(tester), &["chat-join", "review", "--as", "tester"]).await;
    assert_eq!(code, 0, "{err}");
    // A file in the directory the command is run in (the harness runs them
    // in the temp directory; the server's own is elsewhere), named by a
    // relative path.
    let rel = format!("chat-file-e2e-{}.md", std::process::id());
    let body = "# notes\n\nwith a second line\n";
    let source = std::env::temp_dir().join(&rel);
    std::fs::write(&source, body).unwrap();
    let (code, out, err) = h.cli(&["chat-say", "review", "--file", &rel, "@tester have a look"]).await;
    let _ = std::fs::remove_file(&source);
    assert!(code == 0 && out.starts_with("#review #"), "{out}{err}");
    let name = std::path::Path::new(&rel).file_name().unwrap().to_string_lossy().into_owned();
    let dir = h.cli(&["chat-dir", "review"]).await.1.trim().to_string();
    assert!(!dir.is_empty(), "chat-dir gives the folder");
    // The member named is told the text and where the copy is.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let inbox = h.cli(&["list-messages", "-t", &format!("%{tester}")]).await.1;
        if inbox.contains("have a look") {
            break;
        }
        assert!(Instant::now() < deadline, "told: {inbox}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let told = h.cli_in(Some(tester), &["read-message"]).await.1;
    assert!(told.contains(&format!("📎 {name}")), "{told}");
    // A read: the line by name and size, the copy's place under it.
    let (_, read, _) = h.cli_in(Some(tester), &["chat-read", "review", "--all"]).await;
    assert!(read.contains(&format!("have a look 📎 {name} ({}B)", body.len())), "{read}");
    let copy = read
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with(&dir) && l.ends_with(&name))
        .unwrap_or_else(|| panic!("where the copy is: {read}"))
        .to_string();
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), body, "the same bytes");
    assert!(told.contains(&copy), "the one told is told the same place: {told}");
    // JSON: the line's file under the channel's dir.
    let json: serde_json::Value =
        serde_json::from_str(&h.cli(&["chat-read", "review", "--all", "-J"]).await.1).unwrap();
    let file = json["lines"].as_array().unwrap().iter().rev().find_map(|l| l["files"][0]["file"].as_str()).unwrap();
    assert_eq!(std::path::Path::new(json["channel"]["dir"].as_str().unwrap()).join(file), std::path::Path::new(&copy));
    // Not a file there: nothing said.
    let (code, _, err) = h.cli(&["chat-say", "review", "--file", "target/no-such-file.md", "x"]).await;
    assert!(code != 0 && err.contains("no-such-file.md"), "{err}");
    // A channel of another machine: not yet.
    let (code, _, err) = h.cli(&["chat-say", "elsewhere/#review", "--file", "Cargo.toml"]).await;
    assert!(code != 0 && err.contains("this machine's channels only"), "{err}");
    // The board's chat page: [0] is the channel's group files; 0 picks the
    // file and [4] shows it (its lines, or `ut md`'s where UnifyTerm is).
    let exe = env!("CARGO_BIN_EXE_keepane");
    let (code, _, err) = h.cli(&["new", "-d", "-s", "board", "-x", "160", "-y", "40", exe, "dashboard"]).await;
    assert_eq!(code, 0, "{err}");
    h.wait_capture("board:0", "the board", |t| t.contains("[1] Panes")).await;
    h.cli(&["send-keys", "-t", "board:0", ">"]).await;
    // (Page 1's inbox names #review too: the channels' own line.)
    h.wait_capture("board:0", "the channels", |t| t.contains("[1] Channels") && t.contains("#review 👥")).await;
    // #general is the first: j picks #review.
    h.cli(&["send-keys", "-t", "board:0", "j"]).await;
    let stem = &name[..12];
    h.wait_capture("board:0", "the group files on the chat page", |t| {
        t.contains("[0] Group files 1") && t.contains(stem)
    })
    .await;
    h.cli(&["send-keys", "-t", "board:0", "0"]).await;
    h.wait_capture("board:0", "the group file shown in [4]", |t| {
        t.contains(&format!("[4] {stem}")) && t.contains("with a second line")
    })
    .await;
    // On [0] still, d: asked first; y: gone from the group files.
    h.cli(&["send-keys", "-t", "board:0", "d"]).await;
    h.wait_capture("board:0", "the question", |t| t.contains("delete group file")).await;
    h.cli(&["send-keys", "-t", "board:0", "y"]).await;
    h.wait_capture("board:0", "no group files left", |t| t.contains("none yet")).await;
    let left: serde_json::Value = serde_json::from_str(&h.cli(&["chat-group-files", "review", "-J"]).await.1).unwrap();
    assert_eq!(left["group_files"].as_array().map(Vec::len), Some(0), "{left}");
    h.cli(&["kill-session", "-t", "board"]).await;
    let _ = std::fs::remove_dir_all(&dir);
    h.cli(&["kill-server"]).await;
}

/// Replies, end to end: a pane replies to another's line with `--re`; the
/// one that said it is told, the line it answers quoted first; a reply to
/// that reply is in the first line's thread and tells both; `--thread`
/// reads the thread whole, by any of its lines; a line that is not there
/// is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_reply_tells_who_said_the_line_and_the_thread_reads_whole() {
    let h = Harness::start("chatreply").await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    h.cli(&["split-window", "-d", "-t", "s:0"]).await;
    let (lead, tester) = (pane_id(&h, "s:0.0").await, pane_id(&h, "s:0.1").await);
    h.cli(&["chat-new", "review"]).await;
    h.cli_in(Some(lead), &["chat-join", "review", "--as", "lead"]).await;
    h.cli_in(Some(tester), &["chat-join", "review", "--as", "tester"]).await;
    let seq =
        |out: &str| -> String { out.lines().next().unwrap_or_default().rsplit('#').next().unwrap().trim().to_string() };
    let (_, out, _) = h.cli_in(Some(lead), &["chat-say", "review", "the plan is ready"]).await;
    let root = seq(&out);
    let (code, out, err) = h.cli_in(Some(tester), &["chat-say", "review", "--re", &root, "looks good"]).await;
    assert!(code == 0 && !out.contains("not told"), "{out}{err}");
    let first = seq(&out);
    // Told: lead, with the line it answers first.
    let told = async |p: u32, what: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let (_, got, _) = h.cli_in(Some(p), &["read-message"]).await;
            if got.contains(what) {
                return got;
            }
            assert!(Instant::now() < deadline, "never told {what}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let got = told(lead, "looks good").await;
    assert!(got.contains(&format!("↩ #{root} lead: the plan is ready")), "{got}");
    // A reply to the reply: in the first line's thread; both told.
    let (code, out, err) = h.cli(&["chat-say", "review", "--re", &first, "agreed"]).await;
    assert!(code == 0 && !out.contains("not told"), "{out}{err}");
    for p in [lead, tester] {
        let got = told(p, "agreed").await;
        assert!(got.contains(&format!("↩ #{root} lead: the plan is ready (via #{first})")), "{got}");
    }
    h.cli(&["chat-say", "review", "something else"]).await;
    // The thread, whole, by its first line or a reply.
    let (_, by_root, _) = h.cli(&["chat-read", "review", "--thread", &root]).await;
    let (_, by_reply, _) = h.cli(&["chat-read", "review", "--thread", &first]).await;
    assert_eq!(by_root, by_reply);
    assert_eq!(by_root.lines().count(), 3, "{by_root}");
    assert!(by_root.contains(&format!("↩ #{root} agreed")) && !by_root.contains("something else"), "{by_root}");
    // No such line.
    let (code, _, err) = h.cli(&["chat-say", "review", "--re", "999", "x"]).await;
    assert!(code != 0 && err.contains("has no line #999"), "{err}");
    h.cli(&["kill-server"]).await;
}

/// A scheduled message, end to end: made now (its number, who sends it),
/// listed under the pane it is for, sent to it when due (its trace says it
/// was scheduled, then sent); cancelled with drop-message; and when the pane
/// it names is gone by then, the sender pane is told it was not sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_message_goes_when_due_or_its_sender_is_told() {
    let h = Harness::start("schedule").await;
    h.cli(&["new", "-d", "-s", "s"]).await;
    h.cli(&["split-window", "-d", "-t", "s:0"]).await;
    h.cli(&["split-window", "-d", "-t", "s:0"]).await;
    let (lead, builder, ghost) = (pane_id(&h, "s:0.0").await, pane_id(&h, "s:0.1").await, pane_id(&h, "s:0.2").await);
    for (p, name) in [(lead, "lead"), (builder, "builder"), (ghost, "ghost")] {
        h.cli(&["rename-pane", "-t", &format!("%{p}"), name]).await;
    }
    let (code, out, err) =
        h.cli_in(Some(lead), &["send-message", "--to", "%builder", "--in", "2s", "check the build"]).await;
    assert!(code == 0 && out.contains("scheduled for %builder at") && out.contains("(in 2s)"), "{out}{err}");
    let id = out.trim_start_matches('#').split_whitespace().next().unwrap().to_string();
    // A pane not there now: said at once, not when due.
    let (code, _, err) = h.cli(&["send-message", "--to", "%nobody", "--in", "5m", "x"]).await;
    assert!(code != 0 && err.contains("can't find pane"), "{err}");
    // Listed under it, not queued yet.
    let (_, list, _) = h.cli(&["list-messages", "-t", "%builder"]).await;
    assert!(
        list.contains("0 queued") && list.contains(&format!("#{id}  from ")) && list.contains("scheduled for"),
        "{list}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&h.cli(&["list-messages", "-t", "%builder", "-J"]).await.1).unwrap();
    assert_eq!(json[0]["scheduled"][0]["text"], "check the build", "{json}");
    // When due: in its inbox, from the pane that scheduled it.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, list, _) = h.cli(&["list-messages", "-t", "%builder"]).await;
        if list.contains("1 queued") {
            assert!(list.contains(&format!("#{id}  from ")) && list.contains("check the build"), "{list}");
            break;
        }
        assert!(Instant::now() < deadline, "never sent: {list}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (_, trace, _) = h.cli(&["trace-message", &id]).await;
    assert!(trace.contains("scheduled") && trace.contains("for %builder at") && trace.contains("  sent "), "{trace}");
    // Cancelled before its time.
    let (_, out, _) = h.cli_in(Some(lead), &["send-message", "--to", "%builder", "--in", "1h", "never"]).await;
    let later = out.trim_start_matches('#').split_whitespace().next().unwrap().to_string();
    let (code, out, err) = h.cli(&["drop-message", &later]).await;
    assert!(code == 0 && out.contains("cancelled"), "{out}{err}");
    assert!(!h.cli(&["list-messages", "-t", "%builder"]).await.1.contains("never"));
    assert!(h.cli(&["trace-message", &later]).await.1.contains("cancelled by user"));
    // Its pane gone by the time it is due: the sender is told.
    let (code, out, err) =
        h.cli_in(Some(lead), &["send-message", "--to", "%ghost", "--in", "2s", "are you there"]).await;
    assert_eq!(code, 0, "{out}{err}");
    h.cli(&["kill-pane", "-t", &format!("%{ghost}")]).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, list, _) = h.cli(&["list-messages", "-t", "%lead"]).await;
        if list.contains("was not sent") {
            assert!(list.contains("no pane %ghost when it was due"), "{list}");
            break;
        }
        assert!(Instant::now() < deadline, "sender never told: {list}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    h.cli(&["kill-server"]).await;
}

/// A scheduled message is kept over a restart: the server stopped, its time
/// passing meanwhile (the file says it was due two hours ago), the next
/// server sends it to the pane its address names now (brought back with the
/// session), first saying how late it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_message_is_kept_over_a_restart_and_sent_late() {
    let dir = std::env::temp_dir().join(format!("keepane-sched-restart-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let place = dir.to_string_lossy().replace('\\', "/");
    let conf = format!("set -g sessions-dir \"{place}\"\n");
    let h = Harness::start_with("schedrestart", &conf).await;
    // The harness points sessions-dir at its own, which the next start empties.
    assert_eq!(h.cli(&["set", "-g", "sessions-dir", &place]).await.0, 0);
    h.cli(&["new", "-d", "-s", "keep"]).await;
    let builder = pane_id(&h, "keep:0.0").await;
    h.cli(&["rename-pane", "-t", &format!("%{builder}"), "builder"]).await;
    let (code, out, err) = h.cli(&["send-message", "--to", "%builder", "--in", "1h", "after the restart"]).await;
    assert_eq!(code, 0, "{out}{err}");
    let id = out.trim_start_matches('#').split_whitespace().next().unwrap().to_string();
    assert_eq!(h.cli(&["save-session", "-a"]).await.0, 0);
    h.cli(&["kill-server"]).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    // Its time passes while no server runs.
    let file = dir.join("scheduled").join(format!("{}.json", keepane::histlog::safe_name(&h.socket)));
    let mut kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    kept[0]["due"] = (chrono::Local::now() - chrono::Duration::hours(2)).to_rfc3339().into();
    std::fs::write(&file, kept.to_string()).unwrap();
    let h = Harness::start_with("schedrestart", &format!("{conf}set -g restore-on-start on\n")).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, list, _) = h.cli(&["list-messages", "-t", "%builder"]).await;
        if list.contains("1 queued") {
            assert!(list.contains(&format!("#{id}  from user")), "{list}");
            break;
        }
        assert!(Instant::now() < deadline, "never sent after the restart: {list}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (_, json, _) = h.cli(&["list-messages", "-t", "%builder", "-J"]).await;
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let text = v[0]["queued"][0]["text"].as_str().unwrap_or_default();
    assert!(
        text.starts_with("(scheduled for ") && text.contains("2h late") && text.ends_with("\nafter the restart"),
        "{text}"
    );
    assert!(!file.exists(), "sent: nothing left to keep");
    // Scheduled is not "dropped by the restart" in the event log: only sent.
    let (_, events, _) = h.cli(&["list-events", "-n", "200"]).await;
    let mine: Vec<&str> = events
        .lines()
        .filter(|l| l.contains(&format!("\"id\":{id},")) || l.contains(&format!("\"id\":{id}}}")))
        .collect();
    assert!(mine.iter().any(|l| l.contains("\"ev\":\"sent\"")), "its sending is there to be read: {events}");
    assert!(mine.iter().all(|l| !l.contains("\"ev\":\"dropped\"")), "{mine:?}");
    h.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&dir);
}

/// A member named is told even when the lines keepane adds before what
/// was said (the ones since it last read) would make the message longer
/// than message-max-size: those are cut, the line itself never; once it
/// was refused, and the member not told.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_named_is_told_with_keepanes_lines_cut_to_fit() {
    let h = Harness::start("chatfit").await;
    assert_eq!(h.cli(&["set", "-g", "message-max-size", "1K"]).await.0, 0);
    h.cli(&["new", "-d", "-s", "s"]).await;
    let p = pane_id(&h, "s:0.0").await;
    h.cli(&["chat-new", "review"]).await;
    h.cli_in(Some(p), &["chat-join", "review", "--as", "tester"]).await;
    let long = "a long line of context ".repeat(7);
    for i in 0..20 {
        h.cli(&["chat-say", "review", &format!("{i} {long}")]).await;
    }
    let (code, out, err) = h.cli(&["chat-say", "review", "@tester the line itself"]).await;
    assert!(code == 0 && !out.contains("not told"), "{out}{err}");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (_, got, _) = h.cli_in(Some(p), &["read-message"]).await;
        if got.contains("the line itself") {
            assert!(got.contains("(cut: longer than message-max-size)"), "{got}");
            break;
        }
        assert!(Instant::now() < deadline, "never told");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    h.cli(&["kill-server"]).await;
}

/// A shutdown that ends the panes' programs before it tells keepane (the
/// order went that way on 2026-11-23, by 80 ms; the other way the night
/// before): a pane whose program the system ended (DBG_TERMINATE_PROCESS)
/// stays in its window, so the save made when the shutdown is told still
/// has it. With no shutdown, it goes after a while; a program that ends by
/// itself goes at once, as ever.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn panes_the_system_ends_before_a_shutdown_is_told_are_saved() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_QUERYENDSESSION};
    let h = Harness::start("systemend").await;
    h.cli(&["new", "-d", "-s", "late"]).await;
    h.wait_capture("late:0", "prompt", |t| t.contains("keepane>")).await;
    let windows = async || h.cli(&["list-windows", "-t", "late"]).await.1.lines().count();
    let ends = |code: &str| format!("Start-Sleep -Milliseconds 300; exit {code}");
    // Its own end: gone at once.
    h.cli(&["new-window", "-d", "-t", "late", "pwsh", "-NoProfile", "-Command", &ends("3")]).await;
    h.wait_for_cli("its own end: gone", &["list-windows", "-t", "late"], |_, out| out.lines().count() == 1).await;
    // Ended by the system, no shutdown after: kept a while, then gone.
    h.cli(&["new-window", "-d", "-t", "late", "pwsh", "-NoProfile", "-Command", &ends("1073807364")]).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(windows().await, 2, "kept for a shutdown to be told");
    h.wait_for_cli("no shutdown came: gone", &["list-windows", "-t", "late"], |_, out| out.lines().count() == 1).await;
    // Ended by the system, then the shutdown told: the save has it.
    h.cli(&["new-window", "-d", "-t", "late", "pwsh", "-NoProfile", "-Command", &ends("1073807364")]).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    let hwnd = loop {
        if let Some(w) = keepane::shutdown::window(&h.socket) {
            break w as usize;
        }
        assert!(Instant::now() < deadline, "the server's shutdown window never came up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let allowed = tokio::task::spawn_blocking(move || unsafe { SendMessageW(hwnd as _, WM_QUERYENDSESSION, 0, 0) })
        .await
        .unwrap();
    assert_eq!(allowed, 1);
    let saved = std::fs::read_dir(&h.sessions_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
        .find(|t| t.contains("\"name\": \"late\""))
        .expect("late saved");
    let v: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(v["session"]["windows"].as_array().unwrap().len(), 2, "both windows saved: {saved}");
    // The shutdown under way: it stays past its while (the server ends with it).
    tokio::time::sleep(Duration::from_secs(11)).await;
    assert_eq!(windows().await, 2, "kept while the shutdown goes on");
    h.cli(&["kill-server"]).await;
}

/// The save before the last change of its windows or panes is kept, and
/// `resume --prev` brings it back: two windows saved, one closed (the save
/// now has one); the session closed; resumed from before, both windows. Not
/// while it runs; none kept, said so.
#[tokio::test(flavor = "multi_thread")]
async fn resume_prev_brings_back_the_save_before_a_window_went() {
    let h = Harness::start("resumeprev").await;
    // Another session, so the server stays when `two` is closed.
    h.cli(&["new", "-d", "-s", "stay"]).await;
    h.cli(&["new", "-d", "-s", "two"]).await;
    h.cli(&["new-window", "-d", "-t", "two", "-n", "second"]).await;
    h.cli(&["save-session", "-t", "two"]).await;
    let saved_windows = || {
        let p = std::fs::read_dir(&h.sessions_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
            p.extension().is_some_and(|x| x == "json")
                && std::fs::read_to_string(p).unwrap_or_default().contains("\"name\": \"two\"")
        });
        p.map(|p| {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
            v["session"]["windows"].as_array().map_or(0, |w| w.len())
        })
    };
    assert_eq!(saved_windows(), Some(2));
    h.cli(&["kill-window", "-t", "two:second"]).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while saved_windows() != Some(1) {
        assert!(Instant::now() < deadline, "the closed window never reached the save");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (code, _, err) = h.cli(&["resume", "--prev", "two"]).await;
    assert!(code != 0 && err.contains("is running"), "{err}");
    h.cli(&["kill-session", "-t", "two"]).await;
    let (code, out, err) = h.cli(&["restore-session", "--prev", "two"]).await;
    assert_eq!(code, 0, "{out}{err}");
    let (_, windows, _) = h.cli(&["list-windows", "-t", "two"]).await;
    assert_eq!(windows.lines().count(), 2, "both windows back: {windows}");
    let (code, _, err) = h.cli(&["resume", "--prev", "nosuch"]).await;
    assert!(code != 0 && err.contains("no earlier save of nosuch"), "{err}");
    h.cli(&["kill-server"]).await;
}

/// Forgetting a session (`delete-saved`, `D` in choose-tree) forgets the
/// save before it too: `resume --prev` does not bring it back. Its earlier
/// save stays where it was when the session is killed, the save put aside.
#[tokio::test(flavor = "multi_thread")]
async fn forgetting_a_session_forgets_its_earlier_save() {
    let h = Harness::start("forgetprev").await;
    h.cli(&["new", "-d", "-s", "stay"]).await;
    let files = |name: &str| {
        let list = |d: &std::path::Path| {
            std::fs::read_dir(d)
                .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>())
                .unwrap_or_default()
        };
        let mut all = list(&h.sessions_dir);
        all.extend(list(&h.sessions_dir.join("killed")).into_iter().map(|f| format!("killed/{f}")));
        all.retain(|f| f.trim_start_matches("killed/").starts_with(&format!("{name}-")));
        all.sort();
        all
    };
    let ext = |fs: &[String]| {
        fs.iter().map(|f| f.rsplit_once('-').unwrap().1.split_once('.').unwrap().1.to_string()).collect::<Vec<_>>()
    };
    // One window saved, then two: the one-window save is kept as `.prev`.
    h.cli(&["new", "-d", "-s", "two"]).await;
    h.cli(&["save-session", "-t", "two"]).await;
    h.cli(&["new-window", "-d", "-t", "two"]).await;
    h.cli(&["save-session", "-t", "two"]).await;
    assert_eq!(ext(&files("two")), ["json", "json.prev"], "{:?}", files("two"));
    // Killed by hand: the save put aside, the earlier one where it was.
    h.cli(&["kill-session", "-t", "two"]).await;
    let killed = files("two");
    assert!(killed.iter().any(|f| f.starts_with("killed/") && f.ends_with(".json")), "{killed:?}");
    assert!(killed.iter().any(|f| !f.starts_with("killed/") && f.ends_with(".json.prev")), "{killed:?}");
    // Forgotten: all of it, and resume --prev says there is none.
    let (code, _, err) = h.cli(&["delete-saved", "two"]).await;
    assert_eq!(code, 0, "{err}");
    assert!(files("two").is_empty(), "{:?}", files("two"));
    let (code, _, err) = h.cli(&["resume", "--prev", "two"]).await;
    assert!(code != 0 && err.contains("no earlier save of two"), "{err}");
    h.cli(&["kill-server"]).await;
}

/// `link-fit`: a window of another machine that is one pane takes the
/// size of the terminal looking at it here, as `window-size latest` there
/// would for a client of its own; a client there used next takes it back,
/// and it stays back (the two never pull in turn) until the client here is
/// used again. A split window keeps its size there; looking away gives the
/// size back; `link-fit off` leaves it as it is there.
#[tokio::test(flavor = "multi_thread")]
async fn a_one_pane_window_of_another_machine_takes_this_terminals_size() {
    let _dir = link_test_dir();
    let a = Harness::start("fita").await;
    let b = Harness::start("fitb").await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    b.cli(&["new", "-d", "-s", "split"]).await;
    b.cli(&["split-window", "-d", "-t", "split"]).await;
    // A client there on wb, 60x20.
    let mut there_client = b.connect().await;
    there_client.attach(&["attach", "-t", "wb"]).await;
    there_client.wait_for("prompt there", |s| s.contents().contains("keepane>")).await;
    there_client.send(ClientMsg::Resize { cols: 60, rows: 20 }).await;
    there_client.screen = vt100::Parser::new(20, 60, 0);
    let size_there = async |name: &str| {
        let (_, out, _) = b.cli(&["ls"]).await;
        out.lines()
            .find(|l| l.starts_with(&format!("{name}:")))
            .and_then(|l| l.split('[').nth(1))
            .and_then(|r| r.split(']').next())
            .unwrap_or_default()
            .to_string()
    };
    let wait_size = async |name: &str, want: &str, why: &str| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let now = size_there(name).await;
            if now == want {
                return;
            }
            if Instant::now() >= deadline {
                let mirror = a.cli(&["show-mirror"]).await.1;
                panic!("{why}: {name} is {now}, not {want}; here: {mirror}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    wait_size("wb", "60x20", "the client there").await;
    let split_before = size_there("split").await;
    // Paired, and copied here.
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    a.cli(&["link-mirror", &addr_b]).await;
    let there = |name: &str| format!("{addr_b}/{name}");
    a.wait_for_cli("its sessions here", &["has-session", "-t", &there("split")], |code, _| code == 0).await;
    // A client here, 100x30, looking at wb there: wb takes 100x30.
    let mut c = a.connect().await;
    c.attach(&["new", "-s", "wa"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    c.send(ClientMsg::Resize { cols: 100, rows: 30 }).await;
    c.screen = vt100::Parser::new(30, 100, 0);
    let switch = async |c: &mut Conn, to: &str| {
        c.prefix(':').await;
        c.wait_for("the command prompt", |s| s.contents().contains(':')).await;
        c.type_str(&format!("switch-client -t {to}")).await;
        c.enter().await;
    };
    switch(&mut c, &there("wb")).await;
    wait_size("wb", "100x30", "looked at here, one pane").await;
    // Used there: back to 60x20, and it stays so while nothing is done here.
    there_client.type_str("x").await;
    wait_size("wb", "60x20", "the client there used").await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(size_there("wb").await, "60x20", "not pulled back by itself");
    // Used here: 100x30 again.
    c.type_str("y").await;
    wait_size("wb", "100x30", "the client here used").await;
    // A split window there: not resized; wb given back.
    switch(&mut c, &there("split")).await;
    wait_size("wb", "60x20", "looked away: given back").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(size_there("split").await, split_before, "a split window keeps its size there");
    // link-fit off: shown at its size there.
    a.cli(&["set", "-g", "link-fit", "off"]).await;
    switch(&mut c, &there("wb")).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(size_there("wb").await, "60x20", "link-fit off");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// A save an older keepane wrote here of another machine's session (named
/// `work@host:port`, as a mirror names it) is put aside once, to `killed`,
/// not warned of as a bad name at every start.
#[tokio::test(flavor = "multi_thread")]
async fn another_machines_old_save_is_put_aside_not_warned_of() {
    let h = Harness::start("remotesave").await;
    h.cli(&["new", "-d", "-s", "stay"]).await;
    h.cli(&["save-session", "-t", "stay"]).await;
    let mine = std::fs::read_dir(&h.sessions_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| std::fs::read_to_string(p).unwrap_or_default().contains("\"name\": \"stay\""))
        .expect("stay saved");
    let theirs = h.sessions_dir.join("work_10.0.0.2_7681-12345678.json");
    let text =
        std::fs::read_to_string(&mine).unwrap().replace("\"name\": \"stay\"", "\"name\": \"work@10.0.0.2:7681\"");
    std::fs::write(&theirs, text).unwrap();
    let (_, out, err) = h.cli(&["resume"]).await;
    assert!(!format!("{out}{err}").contains("bad session name"), "{out}{err}");
    assert!(!theirs.exists(), "not where a start reads saves");
    assert!(h.sessions_dir.join("killed").join("work_10.0.0.2_7681-12345678.json").exists(), "put aside");
    assert!(!h.cli(&["list-sessions"]).await.1.contains("work@"), "and not made a session here");
    h.cli(&["kill-server"]).await;
}

/// kitty's pictures (docs/design/kitty-graphics.md), with the real server on
/// every system: a program prints one; the server keeps it on disk once by
/// its hash; as text it is blank; a client that says its terminal shows
/// pictures is sent it, before its cells.
#[tokio::test]
async fn a_kitty_picture_is_kept_and_sent_to_a_terminal_that_shows_them() {
    let h = Harness::start("kitty_picture").await;
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08".to_vec();
    png.extend_from_slice(b"\x08\x06\0\0\0rest-of-the-file");
    let file = std::env::temp_dir().join(format!("keepane-kitty-picture-{}.txt", std::process::id()));
    let data = keepane::server::kitty::base64_encode(&png);
    std::fs::write(&file, format!("before\r\n\x1b_Ga=T,f=100,i=7,c=4,q=2;{data}\x1b\\after\r\n")).unwrap();
    let shown = file.to_string_lossy().into_owned();
    #[cfg(windows)]
    let argv = ["cmd.exe".to_string(), "/q".into(), "/k".into(), "type".into(), shown];
    #[cfg(unix)]
    let argv = ["/bin/sh".to_string(), "-c".into(), format!("cat '{shown}'; exec /bin/sh")];
    let (code, _, err) = h.cli(&args(&["new", "-d", "-s", "k"], &argv)).await;
    assert_eq!(code, 0, "{err}");
    let text = h.wait_capture("k", "the text after the picture", |t| t.contains("after")).await;
    assert!(text.contains("before") && !text.contains('\u{10EEEE}'), "blank as text: {text:?}");
    let (_, coloured, _) = h.cli(&["capture-pane", "-p", "-e", "-t", "k"]).await;
    assert!(coloured.contains("after") && !coloured.contains('\u{10EEEE}'), "blank with -e too: {coloured:?}");
    // On disk once it has lasted two seconds, once.
    let images = h.sessions_dir.join("images");
    let deadline = Instant::now() + Duration::from_secs(15);
    let kept = loop {
        let kept: Vec<_> =
            std::fs::read_dir(&images).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
        if !kept.is_empty() || Instant::now() > deadline {
            break kept;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(kept.len(), 1, "kept once: {kept:?}");
    let mut c = h.connect().await;
    c.attach(&["attach", "-t", "k"]).await;
    c.send(ClientMsg::Terminal { kitty: true }).await;
    let mut raw = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let s = String::from_utf8_lossy(&raw);
        if let (Some(picture), Some(cell)) = (s.find("\x1b_Ga=t,t=d,f=100,i="), s.find('\u{10EEEE}')) {
            assert!(picture < cell, "the picture before its cells");
            assert!(s.contains(",c=4,r=2,q=2\x1b\\"), "its virtual placement");
            break;
        }
        assert!(Instant::now() < deadline, "no picture sent: {s:?}");
        if let Ok(Ok(Some(ServerMsg::Output(b)))) =
            tokio::time::timeout(Duration::from_millis(500), read_frame::<_, ServerMsg>(&mut c.rd)).await
        {
            raw.extend(b);
        }
    }
    let _ = std::fs::remove_file(&file);
}

/// A view on a window larger than the client (another machine's), then the
/// window becomes the client's size (a fit there, as it arrives late over a
/// network): what was the view is gone, and a drag selects the line under
/// the mouse, not one as many rows below as the view was down.
#[tokio::test(flavor = "multi_thread")]
async fn a_drag_after_a_view_went_selects_under_the_mouse() {
    for split in [false, true] {
        let _dir = link_test_dir();
        let a = Harness::start(&format!("vwgna{}", u8::from(split))).await;
        let b = Harness::start(&format!("vwgnb{}", u8::from(split))).await;
        let mut c = a.connect().await;
        c.attach(&["new", "-s", "wa"]).await;
        c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
        b.cli(&["new", "-d", "-s", "wb", "-x", "80", "-y", "60"]).await;
        b.cli(&["set", "-t", "wb", "window-size", "manual"]).await;
        b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
        if split {
            b.cli(&["split-window", "-v", "-d", "-t", "wb"]).await;
        }
        b.cli(&["send-keys", "-t", "wb:0.0", &numbered_lines(70), "Enter"]).await;
        b.wait_capture("wb:0.0", "the rows", |t| t.contains("row-70")).await;
        let web = async |h: &Harness| {
            let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
            assert_eq!(code, 0, "{err}");
            let url = keepane::web::status_url(&status).expect(&status).to_string();
            let addr = url["http://".len()..].split('/').next().unwrap().to_string();
            (url, addr)
        };
        let (_, addr_a) = web(&a).await;
        let (ub, addr_b) = web(&b).await;
        assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
        assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
        a.cli(&["link-mirror", &addr_b]).await;
        let there = format!("{addr_b}/wb");
        a.wait_for_cli("its session here", &["has-session", "-t", &there], |code, _| code == 0).await;
        c.prefix(':').await;
        c.type_str(&format!("switch-client -t {there}")).await;
        c.enter().await;
        // The view goes down to the cursor at the bottom (row-70 shows).
        c.wait_for("the view at the bottom", |s| s.contents().contains("row-70")).await;
        // That machine's window to this client's size: no view any more.
        b.cli(&["resize-window", "-t", "wb", "-x", "80", "-y", "24"]).await;
        a.wait_for_cli("the copy at this size", &["display", "-p", "-t", &there, "#{window_height}"], |_, out| {
            out.trim() == "24"
        })
        .await;
        let settled = Instant::now() + Duration::from_millis(1000);
        c.wait_for("drawn at this size", |_| Instant::now() > settled).await;
        let rows: Vec<String> = c.screen.screen().rows(0, COLS).collect();
        let (row, word, col) = rows
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(i, r)| {
                let at = r.find("row-")?;
                Some((i as u16, r[at..].split_whitespace().next()?.to_string(), at as u16))
            })
            .unwrap_or_else(|| panic!("a row on screen: {rows:#?}"));
        let m = |x: u16, buttons: u32, flags: u32| MouseRecord { x: x as i16, y: row as i16, buttons, ctrl: 0, flags };
        c.send(ClientMsg::Mouse(m(col, 1, 0))).await;
        c.send(ClientMsg::Mouse(m(col + 5, 1, 1))).await;
        let lit_row =
            |s: &vt100::Screen| (0..ROWS - 1).find(|y| (0..COLS).any(|x| s.cell(*y, x).is_some_and(|c| c.inverse())));
        c.wait_for("the drag lit", |s| lit_row(s).is_some()).await;
        assert_eq!(lit_row(c.screen.screen()), Some(row), "split={split}: lit where the mouse is");
        c.send(ClientMsg::Mouse(m(col + 5, 0, 0))).await;
        let want = word[..6.min(word.len())].to_string();
        a.wait_for_cli("copied", &["show-buffer"], |code, out| code == 0 && out.trim().starts_with(&want)).await;
        a.cli(&["kill-server"]).await;
        b.cli(&["kill-server"]).await;
    }
}

/// A shell line that prints `row-1` … `row-N`, one a line.
fn numbered_lines(n: u32) -> String {
    if cfg!(windows) {
        format!("for /L %i in (1,1,{n}) do @echo row-%i")
    } else {
        format!("for i in $(seq 1 {n}); do echo row-$i; done")
    }
}

/// What the board reads of another machine's pane is read on that machine,
/// asked over the copy's connection (it gave this one `--full`): its events
/// and its agent's trace (that machine's, by its ids), its directory, a
/// file, its repository; and that machine keeps none of these looks in its
/// event log (the board asks every second).
#[tokio::test(flavor = "multi_thread")]
async fn the_board_reads_another_machines_pane_there() {
    let _dir = link_test_dir();
    let a = Harness::start("looka").await;
    let b = Harness::start("lookb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    let there_dir = std::env::temp_dir().join(format!("keepane-look-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&there_dir);
    std::fs::create_dir_all(there_dir.join("sub")).unwrap();
    std::fs::write(there_dir.join("note.txt"), "hello from b\nline two\n").unwrap();
    b.cli(&["new", "-d", "-s", "wb", "-c", &there_dir.to_string_lossy()]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    b.cli(&["rename-pane", "-t", "wb:0", "worker"]).await;
    let pane_there = b.cli(&["display", "-p", "-t", "wb:0", "#{pane_id}"]).await.1.trim().to_string();
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    a.cli(&["link-mirror", &addr_b]).await;
    a.wait_for_cli("its session here", &["has-session", "-t", &format!("{addr_b}/wb")], |code, _| code == 0).await;
    let id = a.cli(&["display", "-p", "-t", &format!("{addr_b}/wb"), "#{pane_id}"]).await.1.trim().to_string();
    assert_ne!(id, pane_there, "the copy has its own number here");
    let dir = there_dir.to_string_lossy().to_string();
    let file = there_dir.join("note.txt").to_string_lossy().to_string();
    let looked = b.cli(&["list-events", "-n", "300"]).await.1;
    let ask = async |argv: &[&str]| {
        let (code, out, err) = a.cli(argv).await;
        assert_eq!(code, 0, "{argv:?}: {err}");
        out
    };
    // Its events, as that machine logged them for its pane.
    let events = ask(&["list-events", "-t", &id, "-n", "50"]).await;
    assert!(events.contains("\"what\":\"name\"") && events.contains("worker"), "{events}");
    // Its agent's trace: of the pane by that machine's number.
    let trace = ask(&["trace-pane", "-J", "-t", &id]).await;
    assert!(trace.contains(&format!("\"pane\":\"{pane_there}\"")), "{trace}");
    // Its directory, a file there, its repository (none: the files).
    let listed: serde_json::Value = serde_json::from_str(&ask(&["list-dir", "-t", &id, &dir]).await).unwrap();
    let names: Vec<&str> = listed["entries"].as_array().unwrap().iter().filter_map(|e| e["name"].as_str()).collect();
    assert_eq!(names, ["sub", "note.txt"], "directories first: {listed}");
    let shown = ask(&["preview-file", "-w", "60", "-t", &id, &file]).await;
    assert!(shown.contains("hello from b") && shown.contains("line two"), "{shown}");
    let git = ask(&["git-view", "-w", "60", "-t", &id, &dir]).await;
    assert!(git.contains("note.txt"), "{git}");
    // A path there that is not: said, not an empty answer.
    let (code, _, err) = a.cli(&["list-dir", "-t", &id, &format!("{dir}-gone")]).await;
    assert!(code != 0 && err.contains("cannot read"), "{err}");
    // None of these kept there.
    let after = b.cli(&["list-events", "-n", "300"]).await.1;
    assert_eq!(after.lines().count(), looked.lines().count(), "nothing new in its event log:\n{after}");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
    let _ = std::fs::remove_dir_all(&there_dir);
}

/// Another machine's pane's inbox and tasks go by that machine's numbers,
/// so they are read and changed there, over the copy's connection: its
/// queue as it is there (`list-messages -t`), moved, deleted and brought
/// back there (`-t` the pane), a message's record and its task asked there;
/// its work mode, inbox count and numbers there shown here as that machine
/// says them. Cut off, it says why instead of an empty inbox.
#[tokio::test(flavor = "multi_thread")]
async fn another_machines_inbox_is_read_and_changed_there() {
    let _dir = link_test_dir();
    let a = Harness::start("inboxa").await;
    let b = Harness::start("inboxb").await;
    a.cli(&["new", "-d", "-s", "wa"]).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    // On b, a second window first: its numbers differ from the copy's here.
    b.cli(&["new-window", "-d", "-t", "wb"]).await;
    let pb = pane_id(&b, "wb:1.0").await;
    let tb = format!("%{pb}");
    b.cli(&["set-work-mode", "-t", &tb, "ai"]).await;
    assert_eq!(b.cli_in(Some(pb), &["pane-status", "compiling"]).await.0, 0);
    let mut ids = Vec::new();
    for text in ["one", "two", "three"] {
        let (_, out, _) = b.cli(&["send-message", "-t", &tb, text]).await;
        ids.push(msg_id(&out));
    }
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    a.cli(&["link-mirror", &addr_b]).await;
    let there = format!("{addr_b}/{tb}");
    a.wait_for_cli("its pane here", &["display", "-p", "-t", &there, "#{pane_id}"], |code, _| code == 0).await;
    let id = a.cli(&["display", "-p", "-t", &there, "#{pane_id}"]).await.1.trim().to_string();
    assert_ne!(id, tb, "the copy has its own number here");
    // What b says of it, shown here: its mode, its queue, its numbers there.
    let facts = "#{pane_work_mode} #{pane_inbox} #{pane_there_id} #{pane_there_place} #{pane_unheard} #{pane_status}";
    a.wait_for_cli("b's word on it", &["display", "-p", "-t", &id, facts], |_, out| {
        out.trim() == format!("ai 3 {tb} 1.0 1 compiling")
    })
    .await;
    assert_eq!(a.cli(&["display", "-p", "-t", "wa", "#{pane_there_id}"]).await.1.trim(), "", "this machine's: none");
    let ask = async |argv: &[&str]| {
        let (code, out, err) = a.cli(argv).await;
        assert_eq!(code, 0, "{argv:?}: {err}");
        out
    };
    let order = |list: &str| -> Vec<String> {
        list.lines()
            .filter_map(|l| l.trim().strip_prefix('#'))
            .map(|l| l.split_whitespace().next().unwrap().to_string())
            .collect()
    };
    // Its queue, as b has it, by b's numbers.
    let list = ask(&["list-messages", "-t", &id]).await;
    assert_eq!(order(&list), ids, "{list}");
    assert!(list.contains("three"), "{list}");
    // Moved, deleted, brought back: there.
    ask(&["move-message", "-t", &id, &ids[2], "top"]).await;
    let on_b = || async { b.cli(&["list-messages", "-t", &tb]).await.1 };
    assert_eq!(order(&on_b().await), [ids[2].clone(), ids[0].clone(), ids[1].clone()]);
    ask(&["drop-message", "-t", &id, &ids[0]]).await;
    assert_eq!(order(&on_b().await), [ids[2].clone(), ids[1].clone()]);
    a.wait_for_cli("its count here", &["display", "-p", "-t", &id, "#{pane_inbox}"], |_, out| out.trim() == "2").await;
    ask(&["drop-message", "-t", &id, "-u"]).await;
    assert_eq!(order(&on_b().await), [ids[2].clone(), ids[0].clone(), ids[1].clone()]);
    // A message's record and its task, asked there: looks, kept in no
    // event log there (the board asks every second).
    let logged = async || b.cli(&["list-events", "-n", "300"]).await.1.lines().count();
    let before = logged().await;
    let record: serde_json::Value =
        serde_json::from_str(&ask(&["trace-message", &ids[1], "-t", &id, "-J"]).await).unwrap();
    assert_eq!(record["text"], "two", "{record}");
    let task = ask(&["show-task", &ids[1], "-t", &id, "-J"]).await;
    assert!(task.contains("two"), "{task}");
    let tasks = ask(&["list-tasks", "-t", &id]).await;
    assert!(tasks.contains(&format!("#{}", ids[1])), "{tasks}");
    ask(&["list-messages", "-t", &id]).await;
    assert_eq!(logged().await, before, "nothing new in its event log");
    // Waiting here for another machine's message: refused, never this
    // machine's message of that number.
    let (code, _, err) = a.cli(&["trace-message", &ids[1], "-w", "1", "-t", &id]).await;
    assert!(code != 0 && err.contains("-w waits for this machine's messages only"), "{err}");
    // Here, -t names a pane that is.
    let (code, _, err) = b.cli(&["trace-message", &ids[1], "-t", "%999"]).await;
    assert!(code != 0 && err.contains("can't find pane"), "{err}");
    // Cut off: why, not an empty inbox.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    a.wait_for_cli("said why", &["list-messages", "-t", &id], |code, out| code != 0 && out.is_empty()).await;
    let (_, _, err) = a.cli(&["list-messages", "-t", &id]).await;
    assert!(err.contains("no connection") || err.contains("not copied"), "{err}");
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}
/// A connection to another machine lost (that machine stops answering, as
/// a network that goes away) keeps its copy, as last seen, to come back to:
/// a client in its session is told at once, and after `link-lost-after`
/// seconds goes to this machine's session, told why (once a drop: one that
/// goes back in stays); an attach meanwhile does not go back into it, and
/// once it is back an attach does.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_tells_and_then_moves_the_client_here() {
    let _dir = link_test_dir();
    let a = Harness::start("losta").await;
    let b = Harness::start("lostb").await;
    let mut c = a.connect().await;
    c.attach(&["new", "-s", "wa"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    b.cli(&["new", "-d", "-s", "wb"]).await;
    b.wait_capture("wb:0", "shell prompt", |t| t.contains("keepane>")).await;
    let web = async |h: &Harness| {
        let (code, status, err) = h.cli(&["web-start", "-p", "0", "-b", "127.0.0.1"]).await;
        assert_eq!(code, 0, "{err}");
        let url = keepane::web::status_url(&status).expect(&status).to_string();
        let addr = url["http://".len()..].split('/').next().unwrap().to_string();
        (url, addr)
    };
    let (_, addr_a) = web(&a).await;
    let (ub, addr_b) = web(&b).await;
    assert_eq!(a.cli(&["link-add", &ub]).await.0, 0);
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    assert_eq!(a.cli(&["set", "-g", "link-lost-after", "1"]).await.0, 0);
    a.cli(&["link-mirror", &addr_b]).await;
    let there = format!("{addr_b}/wb");
    a.wait_for_cli("its session here", &["has-session", "-t", &there], |code, _| code == 0).await;
    let status = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap();
    let in_wb = |s: &vt100::Screen| status(s).contains(&format!("wb@{addr_b}"));
    let switch_there = async |c: &mut Conn| {
        c.prefix(':').await;
        c.type_str(&format!("switch-client -t {there}")).await;
        c.enter().await;
        c.wait_for("in that machine's session", in_wb).await;
    };
    switch_there(&mut c).await;

    // That machine stops answering this one (all of it taken back there: the
    // connection ends, and is refused when tried again): its copy stays, as
    // last seen.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    c.wait_for("told at once", |s| s.contents().contains("the connection is lost")).await;
    assert_eq!(a.cli(&["has-session", "-t", &there]).await.0, 0, "kept to come back to");
    // A second later: here, told why; a key puts that away.
    c.wait_for("moved here, told why", |s| {
        let t = s.contents();
        t.contains(&format!("wb@{addr_b} is not connected (1 s)")) && t.contains("This is wa")
    })
    .await;
    c.type_str("x").await;
    c.wait_for("put away, here", |s| !s.contents().contains("is not connected") && status(s).contains("wa")).await;
    // Back in by hand: left there (once a drop).
    switch_there(&mut c).await;
    let settled = Instant::now() + Duration::from_millis(2500);
    c.wait_for("a while", |_| Instant::now() > settled).await;
    assert!(in_wb(c.screen.screen()), "not moved again: {}", c.screen.screen().contents());
    // An attach meanwhile: here, told why, not into the copy as last seen.
    c.prefix('d').await;
    assert_eq!(c.wait_detached().await, "detached");
    let mut c = a.connect().await;
    c.attach(&["attach"]).await;
    c.wait_for("here, told why", |s| {
        let t = s.contents();
        t.contains(&format!("wb@{addr_b} is not here now")) && t.contains("This is wa")
    })
    .await;
    c.type_str("x").await;
    c.wait_for("put away", |s| !s.contents().contains("is not here now")).await;
    // Back where it was, once the connection is back.
    switch_there(&mut c).await;
    // (A refused connection is tried again only now and then: asked at once.)
    assert_eq!(b.cli(&["link-allow", &addr_a, "--full"]).await.0, 0);
    a.cli(&["link-mirror", &addr_b]).await;
    a.wait_for_cli("live again", &["show-mirror"], |_, out| out.contains("live")).await;
    c.prefix('d').await;
    assert_eq!(c.wait_detached().await, "detached");
    let mut c = a.connect().await;
    c.attach(&["attach"]).await;
    c.wait_for("back there", in_wb).await;
    assert!(!c.screen.screen().contents().contains("not here now"));
    // Lost again, a second drop: told and moved again.
    assert_eq!(b.cli(&["link-allow", &addr_a, "--none"]).await.0, 0);
    c.wait_for("moved again", |s| s.contents().contains(&format!("wb@{addr_b} is not connected (1 s)"))).await;
    a.cli(&["kill-server"]).await;
    b.cli(&["kill-server"]).await;
}

/// A stand-in for CrispASR's server, answered here: the program
/// `web-asr-bin` names only writes down the arguments it was started with
/// and waits; this answers on the port they name, `/health` and
/// `/v1/audio/transcriptions` ("heard N s in LANG"), and keeps what each
/// request sent (its language field, the WAV's rate, channels, bits and
/// seconds). Nothing but this process and a shell: no other program needed.
struct FakeAsr {
    bin: std::path::PathBuf,
    heard: std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
    /// How long it takes to answer a recording, in ms (a slow one).
    delay: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl FakeAsr {
    fn start(dir: &std::path::Path) -> FakeAsr {
        let args = dir.join("asr-args.txt");
        #[cfg(windows)]
        let bin = {
            let b = dir.join("crispasr.cmd");
            let body = format!("@echo %* > \"{}\"\r\n@ping -n 600 127.0.0.1 > nul\r\n", args.display());
            std::fs::write(&b, body).unwrap();
            b
        };
        #[cfg(unix)]
        let bin = {
            use std::os::unix::fs::PermissionsExt;
            let b = dir.join("crispasr");
            std::fs::write(&b, format!("#!/bin/sh\necho \"$@\" > '{}'\nexec sleep 600\n", args.display())).unwrap();
            std::fs::set_permissions(&b, std::fs::Permissions::from_mode(0o755)).unwrap();
            b
        };
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = heard.clone();
        let delay = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let slow = delay.clone();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let port = loop {
                let line = std::fs::read_to_string(&args).unwrap_or_default();
                let words: Vec<&str> = line.split_whitespace().collect();
                if let Some(p) = words.iter().position(|w| *w == "--port").and_then(|i| words.get(i + 1)) {
                    break p.parse::<u16>().unwrap();
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            };
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 65536];
                let (head_end, length) = loop {
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break (0, 0);
                    }
                    req.extend_from_slice(&buf[..n]);
                    if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&req[..end]).to_ascii_lowercase();
                        let length = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .map_or(0, |v| v.trim().parse::<usize>().unwrap());
                        break (end + 4, length);
                    }
                };
                while req.len() < head_end + length {
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                }
                let body = if req.starts_with(b"GET /health") {
                    "{\"status\":\"ok\"}".to_string()
                } else {
                    let b = &req[head_end.min(req.len())..];
                    let text = String::from_utf8_lossy(b);
                    let language = text
                        .split("name=\"language\"\r\n\r\n")
                        .nth(1)
                        .and_then(|t| t.split("\r\n").next())
                        .map(str::to_string);
                    let at = b.windows(4).position(|w| w == b"RIFF").unwrap();
                    let w = &b[at..];
                    let u16_at = |i: usize| u16::from_le_bytes([w[i], w[i + 1]]);
                    let u32_at = |i: usize| u32::from_le_bytes([w[i], w[i + 1], w[i + 2], w[i + 3]]);
                    let (channels, rate, bits, data) = (u16_at(22), u32_at(24), u16_at(34), u32_at(40));
                    let seconds = f64::from(data) / f64::from(rate * u32::from(channels) * u32::from(bits / 8));
                    // A line break in it, as a long recording may bring:
                    // typed into a pane, it must not be Enter.
                    let said = format!(" heard {seconds:.1} s\nin {} ", language.as_deref().unwrap_or("auto"));
                    kept.lock().unwrap().push(serde_json::json!({
                        "language": language, "rate": rate, "channels": channels, "bits": bits, "seconds": seconds,
                    }));
                    let ms = slow.load(std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                    serde_json::json!({ "text": said }).to_string()
                };
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(answer.as_bytes()).await;
                let _ = s.shutdown().await;
            }
        });
        FakeAsr { bin, heard, delay }
    }

    fn heard(&self) -> Vec<serde_json::Value> {
        self.heard.lock().unwrap().clone()
    }
}

/// Speaking into a pane (docs/design/voice-terminal.md), with a recording
/// for the microphone (`KEEPANE_MIC_FILE`) and a stand-in for CrispASR
/// (`FakeAsr`): Right Ctrl held records into the pane
/// that had the keys, let go the words are typed there without Enter; a
/// chord (Right Ctrl+C) sends nothing and says nothing; let go at once is a
/// tap that records until the next; held a moment only is a slip; Esc
/// cancels and never reaches the pane; not installed, it says how.
#[tokio::test(flavor = "multi_thread")]
async fn right_ctrl_held_speaks_into_the_pane() {
    const VK_CONTROL: u16 = 0x11;
    // Right Ctrl: Ctrl marked as the enhanced key, and down.
    const RIGHT_CTRL: u32 = 0x0100 | 0x0004;
    let h = Harness::start("voice").await;
    let dir = std::env::temp_dir().join(format!("keepane-voice-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The microphone: a tone, then silence (as long as it is held).
    let tone: Vec<i16> = (0..16_000 * 4).map(|i| ((i as f32 / 8.0).sin() * 12_000.0) as i16).collect();
    std::fs::write(dir.join("mic.wav"), keepane::mic::wav_of(&tone)).unwrap();
    unsafe { std::env::set_var("KEEPANE_MIC_FILE", dir.join("mic.wav")) };
    let model = dir.join("model.gguf");
    std::fs::write(&model, "not a model").unwrap();
    let asr = FakeAsr::start(&dir);
    let bin = asr.bin.clone();
    let heard = || asr.heard();
    let set = |name: &'static str, value: String| {
        let h = &h;
        async move { assert_eq!(h.cli(&["set", "-g", name, &value]).await.0, 0) }
    };
    set("web-asr-bin", bin.display().to_string()).await;
    set("web-asr-model", model.display().to_string()).await;
    set("display-time", "60000".into()).await;

    let mut c = h.connect().await;
    c.attach(&["new", "-s", "v"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let (_, pane, _) = h.cli(&["display-message", "-p", "-t", "v", "#{pane_id}"]).await;
    let pane = pane.trim().to_string();
    let rctrl = |down: bool| KeyRecord { down, repeat: 1, vk: VK_CONTROL, sc: 0x1D, ch: 0, ctrl: RIGHT_CTRL };
    let last = |s: &vt100::Screen| s.rows(0, COLS).nth(ROWS as usize - 1).unwrap();

    // Held: the box and the status line say it records into this pane.
    c.send(ClientMsg::Key(rctrl(true))).await;
    c.wait_for("recording a second", |s| {
        let t = s.contents();
        t.contains("● recording 0:01") && t.contains(&format!("→ {pane}")) && t.contains("let go: to text")
    })
    .await;
    assert!(last(c.screen.screen()).contains(&format!("→ {pane}")), "the status line says where");

    c.send(ClientMsg::Key(rctrl(false))).await;
    c.wait_for("typed, not sent", |s| s.contents().contains("keepane>heard 1.")).await;
    c.wait_for("told where", |s| last(s).contains(&format!("✓ into {pane} (Enter sends it)"))).await;
    let t = c.text();
    assert!(!t.contains("recording"), "the box is gone: {t}");
    assert_eq!(t.matches("keepane>").count(), 1, "no Enter: {t}");
    let first = heard();
    assert_eq!(first.len(), 1, "{first:?}");
    let r = &first[0];
    assert_eq!((r["rate"].as_u64(), r["channels"].as_u64(), r["bits"].as_u64()), (Some(16_000), Some(1), Some(16)));
    assert!(r["language"].is_null(), "CrispASR guesses the language: {r}");
    let secs = r["seconds"].as_f64().unwrap();
    assert!((1.0..6.0).contains(&secs), "about as long as held: {secs}");
    assert!(t.contains(&format!("heard {secs:.1} s in auto")), "its words, as said: {t}");

    // Esc while recording: cancelled, and the pane never had it (cmd would
    // clear the line, sh would show it).
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("tapped on", |s| s.contents().contains("Right Ctrl again: to text")).await;
    c.key(VK_ESCAPE, '\x1b', 0).await;
    c.wait_for("cancelled", |s| last(s).contains("cancelled")).await;
    assert!(c.text().contains("keepane>heard 1."), "Esc stayed with keepane: {}", c.text());
    assert!(!c.text().contains("^["));

    // A chord: Right Ctrl+C is not speech; nothing sent, nothing said, and
    // the shell gets its Ctrl+C (a new prompt). (Not Ctrl+X: bash, macOS's
    // sh, waits for a second key after it and would eat the next letter.)
    c.send(ClientMsg::Key(rctrl(true))).await;
    c.key(b'C' as u16, '\x03', RIGHT_CTRL).await;
    c.wait_for("the shell had Ctrl+C", |s| s.contents().matches("keepane>").count() == 2).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    c.send(ClientMsg::Key(rctrl(false))).await;
    c.pump_for(Duration::from_millis(800)).await;
    assert!(!c.text().contains("● recording"), "the chord dropped it: {}", c.text());
    let cancelled = |log: &str| log.lines().filter(|l| l.ends_with("cancelled")).count();
    assert_eq!(cancelled(&h.cli(&["show-messages"]).await.1), 1, "the chord said nothing");

    // Esc with Right Ctrl still held: cancelled, as the box says (not a
    // chord); letting go then sends nothing.
    c.send(ClientMsg::Key(rctrl(true))).await;
    c.wait_for("held again", |s| s.contents().contains("let go: to text")).await;
    c.key(VK_ESCAPE, '\x1b', RIGHT_CTRL).await;
    c.wait_for("the box gone", |s| !s.contents().contains("let go: to text")).await;
    c.send(ClientMsg::Key(rctrl(false))).await;
    assert_eq!(cancelled(&h.cli(&["show-messages"]).await.1), 2, "Esc said so");

    // Held a moment only: a slip (longer than a tap's 300 ms, shorter than
    // the 500 ms a recording needs: the middle, so a busy machine's delay
    // either way still lands in it).
    c.send(ClientMsg::Key(rctrl(true))).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    c.send(ClientMsg::Key(rctrl(false))).await;
    c.wait_for("too short", |s| last(s).contains("too short: hold Right Ctrl")).await;

    // Tapped on, tapped off: sent.
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("a second tapped", |s| s.contents().contains("● recording 0:01")).await;
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("the second words", |s| s.contents().matches("heard ").count() == 2).await;
    assert_eq!(heard().len(), 2, "the chord, the slip and Esc sent nothing: {:?}", heard());

    // Two clients: Right Ctrl on the other one while this one holds it
    // changes nothing of this one's (each its own press).
    let mut other = h.connect().await;
    other.attach(&["attach", "-t", "v"]).await;
    c.send(ClientMsg::Key(rctrl(true))).await;
    c.wait_for("held, the other attached", |s| s.contents().contains("● recording 0:01")).await;
    other.send(ClientMsg::Key(rctrl(true))).await;
    other.send(ClientMsg::Key(rctrl(false))).await;
    c.send(ClientMsg::Key(rctrl(false))).await;
    c.wait_for("this one's words", |s| s.contents().matches("heard ").count() == 3).await;
    assert_eq!(heard().len(), 3);
    drop(other);

    // A slow answer: Esc while it is turned into text drops it; what comes
    // back after is not typed (the recording it was is gone).
    asr.delay.store(1500, std::sync::atomic::Ordering::SeqCst);
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("tapped, slow", |s| s.contents().contains("● recording 0:01")).await;
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("being heard", |s| s.contents().contains("turning into text") && last(s).contains("to text…")).await;
    c.key(VK_ESCAPE, '\x1b', 0).await;
    c.wait_for("dropped", |s| !s.contents().contains("turning into text")).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    while heard().len() < 4 {
        assert!(Instant::now() < deadline, "the recording was sent");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // A new one begun before the dropped one's words come: they neither
    // end it nor are typed (each recording its own number).
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("a new one", |s| s.contents().contains("Right Ctrl again: to text")).await;
    c.pump_for(Duration::from_millis(2500)).await;
    let t = c.text();
    assert!(t.contains("Right Ctrl again: to text"), "the new one goes on: {t}");
    assert_eq!(t.matches("heard ").count(), 3, "nothing typed: {t}");
    c.key(VK_ESCAPE, '\x1b', 0).await;
    c.wait_for("the new one dropped", |s| !s.contents().contains("Right Ctrl again")).await;

    // Its pane gone before the words come: they wait in the paste buffer.
    assert_eq!(h.cli(&["split-window", "-t", "v"]).await.0, 0);
    let (_, split, _) = h.cli(&["display-message", "-p", "-t", "v", "#{pane_id}"]).await;
    let split = split.trim().to_string();
    assert_ne!(split, pane);
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("into the split", |s| s.contents().contains(&format!("→ {split}"))).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("being heard again", |s| s.contents().contains("turning into text")).await;
    assert_eq!(h.cli(&["kill-pane", "-t", &split]).await.0, 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let log = h.cli(&["show-messages"]).await.1;
        if log.contains("the words are in the paste buffer") {
            break;
        }
        assert!(Instant::now() < deadline, "not told: {log}\n{}", c.text());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (_, buffer, _) = h.cli(&["show-buffer"]).await;
    // Its words as one line (how long it was depends on how busy the machine is).
    let words = buffer.trim_end();
    assert!(words.starts_with("heard ") && words.ends_with(" s in auto"), "its words: {buffer:?}");
    assert!(!words.contains('\n'), "one line, no break: {buffer:?}");
    asr.delay.store(0, std::sync::atomic::Ordering::SeqCst);

    // From a shell: there is no screen to speak into.
    let (code, _, err) = h.cli(&["voice"]).await;
    assert!(code != 0 && err.contains("bind it to a key"), "{err}");
    // The command, as a key would run it: tapped on.
    assert_eq!(h.cli(&["bind", "-n", "F8", "voice"]).await.0, 0);
    c.key(0x77, '\0', 0).await;
    c.wait_for("voice from F8", |s| s.contents().contains("Right Ctrl again: to text")).await;
    c.key(VK_ESCAPE, '\x1b', 0).await;
    c.wait_for("cancelled again", |s| !s.contents().contains("Right Ctrl again")).await;

    // A microphone that fails (here a recording it cannot read): says why.
    unsafe { std::env::set_var("KEEPANE_MIC_FILE", &model) };
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("cannot record", |s| last(s).contains("cannot record:")).await;
    assert!(!c.text().contains("recording"));
    let log = h.cli(&["show-messages"]).await.1;
    assert!(log.lines().any(|l| l.contains("cannot record:") && l.ends_with("not a 16-bit PCM WAV")), "{log}");
    unsafe { std::env::set_var("KEEPANE_MIC_FILE", dir.join("mic.wav")) };

    // Not installed: says how, records nothing.
    set("web-asr-bin", dir.join("missing").display().to_string()).await;
    c.key(VK_CONTROL, '\0', RIGHT_CTRL).await;
    c.wait_for("how to install", |s| last(s).contains("keepane web voice")).await;
    assert!(!c.text().contains("recording"));

    h.cli(&["kill-server"]).await;
    unsafe { std::env::remove_var("KEEPANE_MIC_FILE") };
    // The stand-in's waiting program goes with CrispASR's handle.
    keepane::asr::stop();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The real CrispASR (`keepane web voice`'s) on a real recording of speech,
/// by hand: `KEEPANE_TEST_SPEECH` names a 16-bit WAV, `KEEPANE_TEST_SAYS`
/// what it says (a part of it is enough). Right Ctrl is held as long as the
/// recording and a moment more; what it says is typed into the pane.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn right_ctrl_held_with_the_real_speech_to_text() {
    let speech = std::env::var("KEEPANE_TEST_SPEECH").expect("KEEPANE_TEST_SPEECH: a WAV of speech");
    let says = std::env::var("KEEPANE_TEST_SAYS").expect("KEEPANE_TEST_SAYS: what it says");
    assert!(keepane::asr::paths("", "").is_some(), "run `keepane web voice` first");
    let seconds = (std::fs::metadata(&speech).unwrap().len() as f64 / 32_000.0).ceil() as u64;
    let h = Harness::start("voicereal").await;
    unsafe { std::env::set_var("KEEPANE_MIC_FILE", &speech) };
    let mut c = h.connect().await;
    c.attach(&["new", "-s", "v"]).await;
    c.wait_for("prompt", |s| s.contents().contains("keepane>")).await;
    let rctrl = |down: bool| KeyRecord { down, repeat: 1, vk: 0x11, sc: 0x1D, ch: 0, ctrl: 0x0104 };
    c.send(ClientMsg::Key(rctrl(true))).await;
    c.wait_for("recording", |s| s.contents().contains("● recording")).await;
    tokio::time::sleep(Duration::from_millis(seconds * 1000 + 500)).await;
    let began = Instant::now();
    c.send(ClientMsg::Key(rctrl(false))).await;
    c.wait_for("what it says", |s| s.contents().contains(&says)).await;
    eprintln!("heard in {} ms:\n{}", began.elapsed().as_millis(), c.text().lines().next().unwrap_or(""));
    h.cli(&["kill-server"]).await;
    unsafe { std::env::remove_var("KEEPANE_MIC_FILE") };
    keepane::asr::stop();
}
