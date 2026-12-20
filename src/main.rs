//! keepane: persistent terminal panes, each with its own inbox (a terminal multiplexer).

use anyhow::Result;
use keepane::{client, logger, server};

const USAGE: &str = "\
usage: keepane [-L socket-name] [command [flags]]
  (no command: back where you were last, else the saved ones back, else a new one)

Sessions:
  new-session   (new)     [-A] [-s name] [-n window] [-c dir] [-d [-x cols] [-y rows]] [command...]
  attach-session (attach) [-t target] [-d]
  list-sessions (ls)
  kill-session  [-t target]      kill-server      has-session -t target
  rename-session [-t target] name
Windows / panes (from inside a session, or with -t):
  new-window (neww) [-n name] [-c dir] [command...]   kill-window   rename-window name
  select-window -t N   next-window   previous-window   last-window   list-windows
  swap-window -s A -t B   move-window -s A -t B   select-layout [-n|-p] [name]
  split-window (splitw) [-h|-v] [-c dir] [command...]  kill-pane   select-pane -L|-R|-U|-D
  resize-pane -L|-R|-U|-D [n] | -Z   swap-pane -U|-D   break-pane   list-panes
  send-keys [-t target] keys... | -X copy-command   capture-pane -p [-e] [-S -N]   copy-mode
  join-pane [-h|-v] -s A -t B   rotate-window   respawn-pane [-k]   display-panes   list-keys
  choose-tree [-s|-w]  (prefix s / w: pick a session / window with j k g G Enter q)
  pipe-pane [-o] [-t target] [command]   (no command stops the pipe)
Paste buffers:  set-buffer   list-buffers   show-buffer   delete-buffer   choose-buffer
  load-buffer file   save-buffer file   paste-buffer [-b name]
Other:  clock-mode   show-messages   list-clients   list-commands   if-shell   find-window
  show-prompt-history [-T command|search]   clear-prompt-history [-T command|search]   (what : and / took)
  set-environment [-u] name [value]   (every pane: new ones, and open shells at their next prompt)
  show-environment   (prefix e: in colour, with what keepane sets)   refresh-client   select-layout [-n|-p|-E]
  choose-client (prefix D)   display-menu [-T title] name key command ...   (prefix > / <)
  display-popup [-E] [-C] [-w W] [-h H] [-d dir] [command...]   wait-for [-L|-U|-S] channel
  find-text [-C] [-H] [-n hits] [-t target] pattern   (search what every pane printed; -H every day of the log too)
  wait-output [-t pane] [-a] [-i] [-w time] text...   (block until the pane prints a line holding a text; print it)
  jobs [-t session] [-F format]   (every pane: running or exited, up for how long, idle since when)
  choose-jobs   (prefix B: the same board as a picker; Enter goes there, x kills, r restarts)
  record [-t target] [out.cast]   (write the pane's output as asciinema v2; no path stops)
  notify [-T title] message   (a desktop notification; `set -g notify on` for alerts; on Windows with a Go-to-pane button)
  focus-pane %N   (every attached client switches to that pane and comes to the front)
Resume after a reboot (sessions autosave to the data directory's sessions folder):
  resume [--prev] [name]   list-saved   save-session [-t target|-a]   restore-session [-a] [--prev] [name]   delete-saved name
  set-cwd [-t target] [dir]   (record the directory a pane resumes in; default: caller's cwd)
  startup on|off|status   (start the server at logon and restore every saved session, and the phone page if it was on;
  Windows: a Run value, macOS: a launchd agent, Linux: a systemd user unit)
  windows-terminal install|remove|status   (Windows: a keepane profile in the Windows Terminal dropdown)
Upgrading:  version (this keepane and the server's)   update [--check]   restart-server (sessions move to this version)
On a phone:  web [--port N] [--bind IP[,IP...]] [--read-only] [--keep-key]   (prints a QR code; scan it on the same network;
  served again when the sessions are restored, until `web stop`)
  web voice [--from huggingface|hf-mirror]   (speech to text for the page's microphone, on this machine: CrispASR and a 481 MB model, checked by SHA-256; the model from hf-mirror.com first with --from hf-mirror or web-asr-source)
  web ca [--forget]   (keepane's local CA for the page's HTTPS: its fingerprint and a code to install it on a phone; or forgotten)
  share PATH [--for 2h] [--once]   (a file or a folder by a link and a QR code; 24h unless --for; kept, back on the same link at the next start)   share [-l [-J]]   share stop ID|--all   share extend ID [--for 7d]   share again ID
History (what panes printed, a file a day, 30 days):  choose-history [-s text] (prefix /; -s or / there: every day's lines that hold it)
  view [-n LINE] [-s TEXT] FILE   (the log's pager: at a line, a search set)
  list-marks [-J] [-t pane]   (the commands a pane ran, with their times; prefix C-t shows them on the lines; -J as JSON, with each one's lines)
  show-changes [-J] [-S] [-s N] [-t pane]   (this server's changes, numbered: shapes, what panes printed, the commands and full-screen programs in it; -S every pane's screen now)
  choose-marks   (prefix Y: every pane's commands, newest first; Enter goes there, y copies the output, r runs it again)
  copy-output [-p] [-t pane]   (what the last command printed, to a buffer and the clipboard; -p prints it; prefix y)
  hints   (prefix F: label paths, addresses and hashes on screen; a label copies, in capitals opens; hint-open)
  shell-history [-t pane] [-c | -m] [-n count]   (a pane's own shell history, messages marked; -c commands only, -m every message sent to it)
  undo-kill   (prefix u: the pane or window killed in the last 10 seconds comes back; undo-kill-time)
Panes that talk (a name, a work mode, an inbox; docs/design/mailbox.md):
  rename-pane [-t pane] name   (then -t %name finds it; a full address $1:@3.%7 works too)   whoami
  set-work-mode [-t pane] normal|shell|ai   (shell: runs what it gets; ai: its agent says pane-ready; from a pane, only that pane)
  send-message [--to pane] [-r | --re id] [--task id] [-w secs | --in 30m | --at 14:30] text   read-message [-w secs]   list-messages [-t pane] [-a]
  trace-message id [-w secs] [-J] [-t pane]   drop-message [-t pane] id | -u   move-message [-t pane] id up|down|top   pane-status [text]
  pane-wait [-q] [-t pane] [text]   (the pane waits for you: done-events wait; an agent's hook gives it on standard input)
  list-tasks [-t session]   show-task id [-J] [-t pane]   list-events [-t target] [-S 1h] [-n lines]   (the event log, 30 days)
  create-pane   (what agents use: agent-commands, agent-pane-limit)   mcp   (MCP for an agent)
  list-agents [-J]   (the panes' Claude Code, Codex, pi and Cursor CLI: model, cost, tokens, context, CPU, memory; agent-cost)
  trace-pane [-J] [-t pane]   (what the pane's agent did, step by step; the dashboard's Trace tab)
  ssh-hosts [-J]   choose-ssh   (prefix @: the machines ssh reached from the panes, ~/.ssh/config and known_hosts; Enter connects or goes there, s splits, d removes)
  status-line [-J] [-t session|pane]   (the status line as drawn, for a script; -J its parts and colours, as the phone page draws it; a pane: its window drawn as the current one)
  dashboard (prefix v: panes, inboxes, tasks, the chosen pane's screen and directory; act on them; ? keys)   setup [claude|codex|gemini|cursor|opencode|pi] [--install]
Panes on other machines (both run `keepane web`; docs/design/link.md):
  link add <its keepane web address>   (pair, like SSH keys, once, both ways)   link list   link panes host:port
  send-message --to host:port/%name text   trace-message id (asks there too)   link info host:port
  link share host:port session|session:window|%pane...|--all   link unshare host:port ...|--all   (it sees those, to see only; prefix w then s)
  link allow host:port --full [--lan]   (all of this machine, over Tailscale; --lan any network)   link allow host:port --none   link capture [-S lines] host:port/%name
  link watch host:port/%name   (that pane live here; typed into with --full there, else read-only; prefix w then Enter on it)
  link attach host:port [session]   (a session there, as if attached there: every key goes to it, F12 back here; takes --full there)
  link mirror host:port [--stop]   (copy its sessions again now, or stop: every paired machine that gave --full shows its sessions here as name@host:port; splits, kills, resizes of them are done there)
  show-mirror [host:port] [-t pane] [-J]   (the copies kept, one's sessions, or a pane's screen in it)
  clone host:port [path] [--tell pane]   push [host:port [path]] [--tell pane]   push -l   (commits of this repository there; docs/design/link-push.md)
  send-agents [host:port] [dir] [-s chat-id]... [-n]   send-agents -l   (this project and its agents' chats there; docs/design/agent-sync.md)
  link start host:port [-s session] [-n name] [-m mode] [-c dir] [-- program args]   link kill host:port/%pane
Group chat (docs/design/chat.md; from a pane, as that pane; outside every pane, as you@machine):
  chat new NAME [--topic TEXT] [--tag T]...   chat list [MACHINE] [--tag T]... [-J]   chat who CHAN [-J]
  chat join CHAN [--as HANDLE] [--role ROLE] [--hear all|mentions]   chat leave CHAN [HANDLE]   chat say CHAN [--file PATH]... [--re N] TEXT   (@handle tells that member, @you the person; files copied into the channel's group files; --re replies in line N's thread)   chat dir CHAN   chat group-files CHAN [-J]   chat group-file-rm CHAN FILE
  chat read CHAN [-n N] [--all] [--peek] [--wait SECS] [--thread N] [-J]   chat topic CHAN TEXT   chat tag CHAN +T -T   chat rename CHAN NEW   chat delete CHAN
  link disconnect host:port   (stop asking it; it still has what it was given, --none takes that)   link connect host:port   link remove host:port   (unpair: `link add` again to come back)
  link id   link trust host:port key [--full [--lan]]   link rekey
Panes from a Feishu (Lark) app of your own (set -g feishu-app-id / feishu-app-secret; docs/design/feishu.md):
  feishu   (connection and who is let in)   feishu allow ou_... [--shell|--no-shell] [--screen|--no-screen]   feishu remove ou_...
Keys not arriving?  show-keys   (prints each key as the console hands it over and as keepane reads it; q quits)
Plugins / scripting:
  run-shell [-b] command   set-hook -g hook command   show-hooks   load-plugin name   list-plugins
  show-options [-gqv] [name]
Config: ~/.keepane.conf (tmux syntax: set -g prefix C-a, bind h select-pane -L, set -g @plugin name).
  settings   (prefix g: every option in nine boxes; pick or type a value, w writes ~/.keepane/settings.conf, run after the config)
  show-settings [-J]   (each option's value, default and who set it)   save-settings [-k] name...   reload-settings   set -gu name
  rebind-key [-s] from to   (a prefix key moved; -s swaps with the one there)   show-bindings [-J]   (the prefix keys, and where each was)
  show-format [-J] [-t pane] format   (a format as it comes out, #() not run: the settings board's preview)
  list-themes   pick-theme   (the themes, built-in and ~/.keepane/themes/NAME.conf; the picker shows each as you move, Esc puts back)
  import-config [-n] [-o file] [file]   (bring what keepane can use from ~/.tmux.conf or any config into it;
  the rest goes in commented out, with why; -n shows it and writes nothing; tmux.conf is never read on its own)
Tab completion:  completion powershell|bash|zsh|fish   (prints the completer to load; see README)
  opencli [--install]   (the commands, their flags and what each does as OpenCLI JSON; --install gives them to UnifyTerm's ut)
The manual:  man   (every command, key, option and file, as Markdown; man --roff gives it to man(1))
Any unambiguous prefix of a command name works: `keepane att`, `keepane lsp`, `keepane splitw -h`.
Option names too (`set sync`, `set mon-act on`); an on/off option with no value flips it.
Default prefix: C-b.  Prefix ? lists key bindings, prefix q shows pane numbers.";

fn main() {
    // args() panics on non-UTF-8 (unpaired surrogates in a path); be lossy instead.
    let mut args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // Inside a pane, talk to the server that owns it (tmux does the same with
    // $TMUX), so `keepane ls` from a script or a plugin means "this server".
    let mut socket = std::env::var("KEEPANE").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "default".into());
    // Global flags.
    loop {
        match args.first().map(String::as_str) {
            Some("-L") => {
                args.remove(0);
                if args.is_empty() {
                    eprintln!("-L: missing socket name");
                    std::process::exit(1);
                }
                socket = args.remove(0);
            }
            Some(s) if s.starts_with("-L") => {
                socket = args.remove(0)[2..].to_string();
            }
            // These answer locally, so they take nothing else: a typo must not
            // look like it worked.
            Some("-h" | "--help" | "help") => {
                if args.len() > 1 {
                    eprintln!("{}: takes no arguments", args[0]);
                    std::process::exit(1);
                }
                println!("{USAGE}");
                return;
            }
            // tmux's -V: this program's version and nothing else.
            Some("-V" | "--version") => {
                if args.len() > 1 {
                    eprintln!("{}: takes no arguments", args[0]);
                    std::process::exit(1);
                }
                println!("keepane {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            _ => break,
        }
    }
    // `keepane __replay file`: the helper a resumed pane runs first. It prints
    // the pane's saved output into the console it was started in (the
    // pane's ConPTY) and removes the file, so the text is in the console's
    // own buffer before the shell starts.
    if args.first().map(String::as_str) == Some("__replay") {
        let Some(path) = args.get(1) else {
            eprintln!("__replay: file required");
            std::process::exit(2);
        };
        let code = match std::fs::read_to_string(path) {
            Ok(text) => match keepane::console::write_to_console(&text)
                .and_then(|()| keepane::console::write_to_console(keepane::server::pane::REPLAY_MARKER))
            {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("__replay: {e:#}");
                    1
                }
            },
            Err(e) => {
                eprintln!("__replay: {path}: {e}");
                1
            }
        };
        // The console lives as long as its first process: stay until the
        // server has started the pane's program in it, which it signals by
        // removing the file. A server that never does is not waited on
        // forever.
        if code == 0 && std::env::var_os("KEEPANE_REPLAY_NO_WAIT").is_none() {
            let started = std::time::Instant::now();
            while std::path::Path::new(path).exists() && started.elapsed() < std::time::Duration::from_secs(60) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let _ = std::fs::remove_file(path);
        std::process::exit(code);
    }
    // `keepane __shell-hook`: the prompt hook keepane gives an interactive
    // shell (PowerShell on Windows, bash elsewhere), for a shell started
    // with a script of its own (which gets none): `Invoke-Expression
    // (keepane __shell-hook)` or `eval "$(keepane __shell-hook)"` in that
    // script. The picture scripts in tools/ use it.
    if args.first().map(String::as_str) == Some("__shell-hook") {
        println!("{}", keepane::config::PROMPT_HOOK);
        return;
    }
    // A notification's "Go to pane" button opens a keepane:// URL, which the
    // protocol registration hands to us as the one argument.
    if let Some(url) = args.first().filter(|a| a.starts_with("keepane://")).cloned() {
        match keepane::notify::parse_go_url(&url) {
            Some((sock, pane)) => {
                socket = sock;
                args = vec!["focus-pane".into(), format!("%{pane}")];
            }
            None => {
                eprintln!("keepane: not a keepane://go/<socket>/<pane> link: {url}");
                std::process::exit(1);
            }
        }
    }
    // Bare: back where a person was last, else the saved ones back, else a
    // new one (`new -A` with no name); `keepane new` always makes one.
    if args.is_empty() {
        args = keepane::command::bare_start();
    }
    // `update`'s copy outside Scoop's folder, finishing it (Windows only):
    // the registrations are not its to take over.
    #[cfg(windows)]
    if args[0] == "__update-scoop" {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
        let code = rt.block_on(keepane::update::finish_scoop(&socket, &args[1..])).unwrap_or_else(|e| {
            eprintln!("keepane: {e:#}");
            1
        });
        std::process::exit(code);
    }
    // The logon command and the Windows Terminal profile run keepane by its
    // full path: after an update into a folder of its own, this newer one
    // takes them over (keepane::takeover). Not in the server,
    // not on every Tab, not in the commands that set these themselves.
    if !matches!(args[0].as_str(), "__server" | "__complete" | "opencli" | "startup" | "windows-terminal" | "wt") {
        for line in keepane::startup::refresh_registrations(&socket) {
            eprintln!("keepane: {line}");
        }
    }
    // The hook an agent runs when it waits for the person: in a pane, what
    // it waits for comes on standard input (the hook's JSON) when the
    // command line says nothing.
    if args[0] == "pane-wait" && std::env::var_os("KEEPANE_PANE").is_some() {
        keepane::setup::pane_wait_args(&mut args);
    }
    // The hook an agent runs at its session's start and each turn's end:
    // what its JSON says of the session (which transcript, which model)
    // goes along (docs/design/agent-accuracy.md).
    if args[0] == "pane-ready" && std::env::var_os("KEEPANE_PANE").is_some() {
        keepane::setup::pane_ready_args(&mut args);
    }
    // `keepane feishu [status|allow|remove]`: the server's feishu-* commands.
    if args[0] == "feishu" {
        args = keepane::feishu::command_args(&args[1..]);
    }
    // `keepane chat <what> ...`: the server's chat-<what> (docs/design/chat.md).
    if args[0] == "chat" {
        match args.get(1) {
            Some(what) if !what.starts_with('-') => {
                let what = format!("chat-{what}");
                args.splice(0..2, [what]);
            }
            _ => {
                eprintln!(
                    "usage: keepane chat new|list|join|leave|say|read|who|topic|tag|rename|delete|dir|group-files|group-file-rm|pick ... (docs/design/chat.md)"
                );
                std::process::exit(2);
            }
        }
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().expect("tokio runtime");
    // Starting at logon is about the server, and the Windows Terminal
    // profile is a file of ours: both are settled without a server.
    let local = match args[0].as_str() {
        "startup" => Some(keepane::startup::run(&socket, &args[1..])),
        "windows-terminal" | "wt" => Some(keepane::wt::run(&socket, &args[1..])),
        "completion" => Some(keepane::completion::run(&args[1..])),
        // The manual as Markdown (docs/keepane.1.md), or as roff for `man`.
        "man" => match &args[1..] {
            [] => {
                print!("{}", keepane::man::MARKDOWN);
                Some(Ok(0))
            }
            [f] if f == "--roff" => {
                print!("{}", keepane::man::roff(keepane::man::MARKDOWN));
                Some(Ok(0))
            }
            _ => Some(Err(anyhow::anyhow!("man: takes nothing, or --roff"))),
        },
        // What the bash / zsh / fish completers ask, on every Tab.
        "__complete" => Some(keepane::completion::run_complete(&args[1..])),
        // The commands as OpenCLI JSON, for a terminal that offers them.
        "opencli" => Some(keepane::opencli::run(&args[1..])),
        "setup" => Some(keepane::setup::run(&args[1..])),
        // A file of ours from a file of someone else's: no server needed.
        "import-config" => Some(rt.block_on(async { keepane::server::import::run(&args[1..]) })),
        // The hook every Claude Code session runs: outside a pane there is
        // nothing to tell and no server to ask (or to start).
        "pane-ready" | "pane-wait" if args.iter().any(|a| a == "-q") && std::env::var_os("KEEPANE_PANE").is_none() => {
            Some(Ok(0))
        }
        "version" | "restart-server" | "show-keys" if args.len() > 1 => {
            Some(Err(anyhow::anyhow!("{}: takes no arguments", args[0])))
        }
        "show-keys" => Some(keepane::console::show_keys()),
        "view" => {
            let usage = || anyhow::anyhow!("usage: keepane view [-n LINE] [-s TEXT] FILE");
            let (mut line, mut search, mut file) = (None, None, None);
            let mut it = args[1..].iter();
            let parsed = loop {
                match it.next().map(String::as_str) {
                    None => break file.ok_or_else(usage),
                    Some("-n") => match it.next().and_then(|n| n.parse::<usize>().ok()) {
                        Some(n) => line = Some(n),
                        None => break Err(usage()),
                    },
                    Some("-s") => match it.next() {
                        Some(s) => search = Some(s.clone()),
                        None => break Err(usage()),
                    },
                    Some(f) if file.is_none() => file = Some(f.to_string()),
                    Some(_) => break Err(usage()),
                }
            };
            Some(parsed.and_then(|f| keepane::pager::run(&f, line, search.as_deref())))
        }
        // These talk to the server, but as a client of their own: the
        // version of this program next to the server's, and moving the
        // sessions to a server of this version.
        "version" => Some(rt.block_on(client::version(&socket))),
        "restart-server" => Some(rt.block_on(client::restart_server(&socket))),
        // From wmux (keepane's old name): sessions, data and registrations.
        "update" => Some(rt.block_on(keepane::update::run(&socket, &args[1..]))),
        // The panes on a phone: a client of the server that also answers
        // HTTP on the local network, until Ctrl+C.
        "web" => Some(rt.block_on(keepane::web::run(&socket, &args[1..]))),
        // Panes on other machines (docs/design/link.md): pairing, the
        // machines paired, what each may do.
        "link" => Some(rt.block_on(keepane::link::run(&socket, &args[1..]))),
        // MCP for an agent in a pane: stdin/stdout, until the agent closes it.
        "mcp" if args.len() > 1 => Some(Err(anyhow::anyhow!("mcp: takes no arguments"))),
        "mcp" => Some(rt.block_on(keepane::mcp::run(&socket))),
        // Every pane at a glance, in this terminal (prefix v opens it in a
        // popup, with `--popup`: going to a pane closes it).
        // It opens on the pane it was asked from: the one given by prefix v
        // (`-t %N`), else the one it runs in.
        "dashboard" | "dash" => match &args[1..] {
            [] => Some(keepane::dashboard::run(&socket, &rt, false, keepane::client::own_pane(&socket))),
            // From an older server, which gave no pane.
            [p] if p == "--popup" => Some(keepane::dashboard::run(&socket, &rt, true, None)),
            [p, t, id] if p == "--popup" && t == "-t" => match id.trim_start_matches('%').parse() {
                Ok(n) => Some(keepane::dashboard::run(&socket, &rt, true, Some(n))),
                Err(_) => Some(Err(anyhow::anyhow!("dashboard: bad pane {id}"))),
            },
            _ => Some(Err(anyhow::anyhow!("dashboard: takes no arguments"))),
        },
        // The settings board (docs/design/settings.md), in this terminal;
        // prefix g opens it in a popup (`--popup`).
        "settings" => match &args[1..] {
            [] => Some(keepane::settings::run(&socket, &rt)),
            [p] if p == "--popup" => Some(keepane::settings::run(&socket, &rt)),
            _ => Some(Err(anyhow::anyhow!("settings: takes no arguments"))),
        },
        _ => None,
    };
    if let Some(result) = local {
        let code = match result {
            Ok(c) => c,
            Err(e) => {
                eprintln!("keepane: {e:#}");
                1
            }
        };
        std::process::exit(code);
    }
    let code = if args[0] == "__server" {
        logger::init("server");
        // The server has no console; a panic would otherwise vanish.
        std::panic::set_hook(Box::new(|info| {
            log::error!("panic: {info}");
        }));
        // A Scoop install's server runs from its own copy, which the
        // firewall asks about once (platform::serverexe).
        #[cfg(windows)]
        if keepane::platform::serverexe::relaunched() {
            std::process::exit(0);
        }
        if let Some(at) = args.iter().position(|a| a == keepane::takeover::INSTALLED_ARG)
            && let Some(exe) = args.get(at + 1)
        {
            keepane::takeover::set_installed(exe.into());
        }
        let restore = args.iter().skip(1).any(|a| a == "--restore");
        let options = server::RunOptions { force_restore: restore, config: None };
        let code = match rt.block_on(server::run_with(socket, options)) {
            Ok(()) => 0,
            Err(e) => {
                log::error!("{e:#}");
                1
            }
        };
        // Speech to text, if it was started, ends with the server.
        keepane::asr::stop();
        code
    } else {
        match rt.block_on(run_client(socket, args)) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("keepane: {e:#}");
                1
            }
        }
    };
    // Do not wait for blocked console-input threads.
    std::process::exit(code);
}

async fn run_client(socket: String, args: Vec<String>) -> Result<i32> {
    client::run(socket, args).await
}
