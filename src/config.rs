//! Server options and the config file (`%USERPROFILE%\.keepane.conf`), which is
//! a list of keepane commands, one per line, like `.tmux.conf`.

use crate::keys::Key;
use std::path::PathBuf;
use vt100::Color;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub prefix: Key,
    /// Program used for new panes when no command is given ("pwsh", "wsl", a path...).
    pub default_shell: String,
    /// Full command line overriding `default_shell` when non-empty.
    pub default_command: Vec<String>,
    pub mouse: bool,
    /// `copy-on-release`: a selection dragged with the mouse is copied when
    /// the button goes up (on), or kept for a right click, Enter or `y` to
    /// copy, Shift+click or the copy-mode keys to make it longer (off).
    pub copy_on_release: bool,
    pub history_limit: usize,
    pub status: bool,
    pub status_top: bool,
    pub status_fg: Color,
    pub status_bg: Color,
    /// Keep a pane after its program exits, showing why, so a background job
    /// that died leaves its output and can be restarted (tmux `remain-on-exit`).
    pub remain_on_exit: RemainOnExit,
    /// Lines of each pane's scrollback written into the session file, so
    /// `resume` brings the output back too. 0 saves nothing; `all`
    /// (`usize::MAX`) saves everything the pane still holds.
    pub save_history: usize,
    /// Flag a window in the status line when a background window prints
    /// anything (`#`), rings the bell (`!`), or goes quiet for
    /// `monitor-silence` seconds (`~`). 0 seconds turns silence off.
    pub monitor_activity: bool,
    pub monitor_bell: bool,
    pub monitor_silence: u64,
    /// Say it on the status line instead of ringing the terminal bell.
    pub visual_bell: bool,
    pub visual_activity: bool,
    /// Also raise a desktop notification for an alert, so a job that ends
    /// while keepane is not on screen still reaches you.
    pub notify: bool,
    /// Ask GitHub once a day whether a newer keepane is out; the status
    /// line says so (`#{keepane_update}`).
    pub update_check: bool,
    /// Give each pane's agent its cost in dollars (`#{agent_cost}`), from a
    /// public price list fetched once a day while an agent runs.
    pub agent_cost: bool,
    /// A line of text on every pane's top or bottom border ("off", "top",
    /// "bottom"), from `pane-border-format`.
    pub pane_border_status: String,
    pub pane_border_format: String,
    pub base_index: usize,
    /// First pane number shown to the user (tmux pane-base-index).
    pub pane_base_index: usize,
    pub display_time_ms: u64,
    /// How long after a `bind -r` key another one counts without the prefix
    /// (tmux `repeat-time`); 0 turns repeating off.
    pub repeat_time_ms: u64,
    /// After the prefix, a panel of what the next key does, once the next
    /// key is `prefix_hint_delay_ms` late (0: at once).
    pub prefix_hint: bool,
    pub prefix_hint_delay_ms: u64,
    pub pane_border_active_fg: Color,
    /// `display-panes`: the other panes' numbers, and the active pane's.
    pub display_panes_colour: Color,
    pub display_panes_active_colour: Color,
    /// `clock-mode` (prefix t): the hours as 12 or 24, the big digits'
    /// colour (None: the active pane border's), and the lines under them
    /// (the date, the pane, its last command, its agent, the machine).
    pub clock_mode_style: u8,
    pub clock_mode_colour: Option<Color>,
    pub clock_mode_info: bool,
    /// `clock-mode-zones`: other places' time under the clock's date.
    pub clock_mode_zones: Vec<chrono_tz::Tz>,
    /// What moves under the clock (`clock-mode-animation`): `pulse`,
    /// `matrix`, `bars`, `fire`, `starfield`, `sharks`, `bonsai`, `sea`, `cat`,
    /// `dino`, `penguins`, `synthwave`, `fireworks`, `owl`, `bees`, `train`;
    /// `random` (the default: one of them at random each time a
    /// clock is put on a pane, never the one before; `fireworks` on New
    /// Year's Day and the Spring Festival, snow over it in December), `cycle` (the next of
    /// them each time) or `off`; `animation off` stops it too.
    pub clock_mode_animation: String,
    /// `clock-mode-look`: the characters it is drawn in: `plain` (its
    /// own, the default), `dots`, `blocks`, `binary`, `ascii`, `lines` or
    /// `dither` (each cell the one
    /// of the set with as much ink as the cell had).
    pub clock_mode_look: String,
    /// `clock-mode-face`: how the time is drawn: `blocks` (the default),
    /// `smooth`, `segments` or `analog`.
    pub clock_mode_face: String,
    /// `pane-border-lines`: what the lines between panes are drawn with.
    pub pane_border_lines: String,
    /// `pane-frames`: each pane in a frame of its own, rounded at its
    /// corners, its `pane-border-format` text on the frame's top.
    pub pane_frames: bool,
    /// The panes the keys are not in on a background a shade off the
    /// panes' own (`pane-dim`), so the one in use stands out; nothing when
    /// the panes are in the terminal's own colours.
    pub pane_dim: bool,
    /// keepane's own colours (P2), apart from the 16 a program draws in:
    /// `mode-style` (a picked line, the highlight), `message-style` (a prompt,
    /// a message), `popup-border-style` (a frame; empty: each its own).
    pub mode_style: String,
    pub message_style: String,
    pub popup_border_style: String,
    pub pane_border_fg: Color,
    /// Status line formats (see `format.rs`).
    pub status_left: String,
    pub status_right: String,
    pub status_left_length: usize,
    pub status_right_length: usize,
    /// Where the window list sits on the status line: "left", "centre",
    /// "right" or "absolute-centre" (tmux `status-justify`).
    pub status_justify: String,
    /// Text between window labels (tmux `window-status-separator`).
    pub window_status_separator: String,
    /// Seconds between refreshes of `#(command)` pieces.
    pub status_interval: u64,
    pub window_status_format: String,
    pub window_status_current_format: String,
    /// Directory searched by `@plugin name` / `load-plugin name`.
    pub plugin_path: String,
    /// Where `theme` looks for themes of the user's own, `NAME.conf`
    /// (`theme-path`).
    pub theme_path: String,
    /// `set -g @plugin x` entries not yet loaded.
    pub pending_plugins: Vec<String>,
    /// tmux-style user options (`@name`), readable by plugins via
    /// `show-options -gv @name`.
    pub user: Vec<(String, String)>,
    /// Save the session tree after every structural change and on exit.
    pub autosave: bool,
    /// Restore every saved session when the server starts with no sessions.
    pub restore_on_start: bool,
    /// Directory holding one file per saved session (`sessions-dir`); empty = default.
    pub sessions_dir: String,
    /// Which attached client a session takes its size from (tmux
    /// `window-size`): "latest" (the one used last), "smallest", "largest"
    /// or "manual" (only `resize-window` changes it).
    pub window_size: String,
    /// `TERM` in every pane on Linux and macOS (tmux `default-terminal`):
    /// what the programs there are told they draw on, not what the server
    /// happened to be started from. ConPTY sets up its own on Windows.
    pub default_terminal: String,
    /// Show when each command ran, and how it went, at the right end of
    /// its line (tmux has no such thing): needs a shell that reports its
    /// commands, which keepane's PowerShell hook does.
    pub pane_timestamps: bool,
    /// kitty's graphics protocol in panes (docs/design/kitty-graphics.md):
    /// pictures a program sends are kept and shown in terminals that show
    /// them, a label in the others. Off: the sequences are dropped, as
    /// before.
    pub kitty_graphics: bool,
    /// The most the pictures kept on disk take (`image-disk-limit`): past
    /// it the ones not shown longest go (images.rs).
    pub image_disk_limit: u64,
    /// Keep what panes print on disk, a file per pane position per day,
    /// for choose-history (see histlog.rs).
    pub log_history: bool,
    /// Days the history log keeps; 0 keeps everything.
    pub log_history_days: u32,
    /// Where it goes; empty is `histlog::default_dir()`.
    pub log_history_dir: String,
    /// Seconds a pane or window killed by a command is kept, running, for
    /// `undo-kill`; 0 ends it at once.
    pub undo_kill_time: u64,
    /// A zoomed window stays zoomed when another of its panes is selected
    /// (the zoom moves to it); only `resize-pane -Z` (prefix z) undoes it.
    /// Off: selecting unzooms, as tmux does.
    pub keep_zoom: bool,
    /// A window of another machine that is one pane (alone or zoomed) takes
    /// this terminal's size while it is looked at here, as `window-size`
    /// `latest` there would for a client of its own; used there again, it
    /// is that machine's size again. Off: shown at its size there.
    pub link_fit: bool,
    /// `link-lost-after`: seconds a lost connection to another machine is
    /// waited for while a client here is in its session, before the client is
    /// moved to this machine's (0: waited for as long as it takes).
    pub link_lost_after: u32,
    /// A frame flies to the pane the keys now go to: on selecting a pane,
    /// zooming, and switching windows or sessions. Drawn over content that
    /// is already in place, so nothing waits for it. In a list, the line
    /// the pick left keeps its highlight a moment (`crate::trail`).
    pub animation: bool,
    /// How long it takes, in milliseconds (at most 10000); 0 is the same as off.
    pub animation_time: u64,
    /// Pane messages (docs/design/mailbox.md): the most hops a chain of
    /// messages may take, so two agents cannot answer each other for ever.
    pub message_hop_limit: u32,
    /// How a message's header reads where people and programs see it
    /// (`message-envelope`): `fields` (`[keepane id=… from=…]`) or `json`.
    pub message_envelope: crate::server::actor::EnvelopeStyle,
    /// The most messages one inbox holds.
    pub message_inbox_limit: usize,
    /// The most bytes one message (and a shell command's kept output) holds.
    pub message_max_size: usize,
    /// The longest `-w` waits, in seconds.
    pub message_wait_max: u64,
    /// The most panes one pane and the panes it created may create, and the
    /// most a paired machine may start here (`link start`), each counted
    /// alone. 32 (8 until 0.92.0); `set -g agent-pane-limit N`, 0 to 256.
    pub agent_pane_limit: u32,
    /// The programs a pane may start in a pane it creates.
    pub agent_commands: String,
    /// What counts as a pane being done, for the phone, `notify`, the
    /// `pane-done` hook and the webhook: any of `command` (a command that ran
    /// `done_after` seconds or more ended), `agent` (an agent's turn ended),
    /// `wait` (an agent waits for the person: a permission, a question;
    /// its hook says so with `pane-wait`), `task` (a message's task ended),
    /// `exit` (the pane's program exited), `bell` (a pane with no agent in
    /// it rang the bell).
    pub done_events: String,
    /// The seconds a command must run to count as done.
    pub done_after: u64,
    /// How many of the last lines a pane printed go with the telling.
    pub done_lines: usize,
    /// Which panes: `named` (a name, or work mode `ai` or `shell`) or `all`.
    pub done_panes: String,
    /// An HTTP(S) address told each time, and how its body is written.
    pub done_webhook: String,
    pub done_webhook_format: String,
    /// The secret a Feishu or DingTalk bot checks its messages are signed
    /// with (its "signature" security setting); empty, not signed.
    pub done_webhook_secret: String,
    /// Whether the terminal a client runs in is told of each command that
    /// ends in the pane the client is in (`terminal-command-end`): `auto`
    /// when it is UnifyTerm, `on` whatever it is, `off`.
    pub terminal_command_end: String,
    /// A Feishu (Lark) app of one's own (docs/design/feishu.md): its id and
    /// secret, and which open platform (`feishu`, `lark`, or an address).
    /// With both set, keepane keeps its long connection: messages come in,
    /// and the tellings go out through it (`feishu-notify`).
    pub feishu_app_id: String,
    pub feishu_app_secret: String,
    pub feishu_domain: String,
    pub feishu_notify: bool,
    /// The git to run for the panes' repositories (`crate::git::command`):
    /// a path or a name on the PATH; empty, the one found.
    pub git_command: String,
    /// Where a repository another machine clones here goes when it names
    /// no path, and what a relative path is under (`keepane clone`).
    pub link_clone_dir: String,
    /// The largest bundle of commits sent or taken (`clone`, `push`).
    pub link_push_limit: u64,
    /// The most a `send-agents` pack may be, compressed (sent and taken in).
    pub link_agents_limit: u64,
    /// Where a file sent from the phone page goes (`web-upload-dir`): under
    /// the pane's directory when relative ([`WEB_UPLOAD_DIR`] unless told).
    pub web_upload_dir: String,
    /// The largest file the phone page takes (`web-upload-max`).
    pub web_upload_max: u64,
    /// The speech-to-text program and model the phone page's microphone
    /// uses (`web-asr-bin`, `web-asr-model`): empty, the ones `keepane web
    /// voice` installed (`crate::asr`).
    pub web_asr_bin: String,
    pub web_asr_model: String,
    /// Where `keepane web voice` downloads the model from first
    /// (`web-asr-source`): `huggingface` (or the `HF_ENDPOINT` set) or
    /// `hf-mirror`; then the other, then keepane's own release.
    pub web_asr_source: String,
    /// The phone page on HTTPS too, on the same port (`web-tls`): its
    /// certificate from keepane's own local CA (docs/design/voice-https.md).
    pub web_tls: bool,
    /// HTTPS by the machine's Tailscale name too (`web-tls-tailscale`): its
    /// certificate from `tailscale cert`, which puts the name in public
    /// Certificate Transparency logs, so off until the person turns it on.
    pub web_tls_tailscale: bool,
    /// Keep what happens to messages and panes in a JSON Lines file a day.
    pub event_log: bool,
    /// Days the event log keeps.
    pub event_log_days: u32,
    /// The most bytes one day's event log holds.
    pub event_log_max: u64,
    /// What opens a path picked in `hints` (a keepane command with
    /// `{file}`, `{line}`, `{col}`); empty: VS Code, else `$EDITOR`, else
    /// the desktop.
    pub hint_open: String,
    /// The built-in theme last set (`theme`): its options were set then.
    pub theme: String,
    /// The theme whose look is on (`theme` set by name; empty: none set
    /// since the default): `set -u` of a shape gives that theme's back,
    /// though `theme` reads `custom`.
    pub look_of: String,
    /// The shapes (`THEME_SHAPES`) set some other way than by a theme:
    /// those stay through a change of theme.
    pub own_shapes: Vec<String>,
    /// `window-style`: the colours a pane's default ones are drawn in;
    /// `Default` is the terminal's own.
    pub window_fg: Color,
    pub window_bg: Color,
    /// `pane-colours`: the 16 colours drawn for the palette's first 16 (a
    /// program's red, blue...); empty, the terminal's own.
    pub pane_colours: Vec<Color>,
    /// How `choose-tree` (prefix w, s) shows the sessions at first: `chart`
    /// (rows of blocks under a centred `keepane` root), `tree` (blocks under
    /// a `keepane` root, one a line) or `list` (tmux's lines).
    pub choose_tree_style: String,
    /// What marks each entry of the dashboard's `[0] Files`: `emoji` (the
    /// system's own, the default) or `nerd` (a Nerd Font's icons, for a
    /// terminal drawn in one).
    pub dashboard_icons: String,
    /// How the board's group chat draws what is said (`chat-layout`):
    /// `plain`, a bubble with the name in its top edge; `im`, the name and
    /// time on a line above a filled bubble, the person's on the right, as
    /// a messenger draws it.
    pub chat_layout: String,
    /// Days a group chat line is kept (`chat-days`; 0 keeps them all).
    pub chat_days: u32,
    /// The most bytes one file sent with a chat line holds
    /// (`chat-file-max-size`).
    pub chat_file_max_size: u64,
    /// Where the settings board writes (`settings-file`, read after the
    /// config file); empty: `~/.keepane/settings.conf` when the config was
    /// found where it is looked for, none when one was named
    /// (`KEEPANE_CONFIG`, `-f`). docs/design/settings.md.
    pub settings_file: String,
}

/// What `dashboard-icons` can be.
pub const DASHBOARD_ICONS: &[&str] = &["emoji", "nerd"];

/// What `web-asr-source` can be.
pub const ASR_SOURCES: &[&str] = &["huggingface", "hf-mirror"];

/// What `terminal-command-end` can be.
pub const TERMINAL_COMMAND_ENDS: &[&str] = &["auto", "on", "off"];

/// What `chat-layout` can be.
pub const CHAT_LAYOUTS: &[&str] = &["plain", "im"];

/// What `clock-mode-animation` can be.
pub const CLOCK_ANIMATIONS: &[&str] = &[
    "bars",
    "bees",
    "bonsai",
    "cat",
    "cycle",
    "dino",
    "fire",
    "fireworks",
    "matrix",
    "off",
    "owl",
    "penguins",
    "pulse",
    "random",
    "sea",
    "sharks",
    "starfield",
    "synthwave",
    "train",
];

/// What `clock-mode-look` can be.
pub const CLOCK_LOOKS: &[&str] = &["ascii", "binary", "blocks", "dither", "dots", "lines", "plain"];

/// What `clock-mode-face` can be.
pub const CLOCK_FACES: &[&str] = &["analog", "blocks", "segments", "smooth"];

/// What `pane-border-lines` can be (tmux's, less `number`).
pub const PANE_BORDER_LINES: &[&str] = &["double", "heavy", "simple", "single"];

/// What a pane can be done with (`done-events`).
pub const DONE_EVENTS: &[&str] = &["command", "agent", "wait", "task", "exit", "bell"];

/// The bodies `done-webhook` can be sent: keepane's JSON, plain text (ntfy,
/// Bark), or the shape a chat's incoming webhook takes.
pub const DONE_WEBHOOK_FORMATS: &[&str] = &["json", "text", "feishu", "wecom", "dingtalk", "slack", "discord"];

/// `done-events`: some of `DONE_EVENTS`, by spaces or commas, `all`, or
/// `none`; kept in `DONE_EVENTS`' order.
fn parse_done_events(value: &str) -> Result<String, String> {
    let words: Vec<&str> = value.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    match words.as_slice() {
        ["all"] => return Ok(DONE_EVENTS.join(" ")),
        ["none"] | [] => return Ok("none".into()),
        _ => {}
    }
    if let Some(bad) = words.iter().find(|w| !DONE_EVENTS.contains(w)) {
        return Err(format!("bad done-events word '{bad}' (any of {}, or all, or none)", DONE_EVENTS.join(" ")));
    }
    Ok(DONE_EVENTS.iter().filter(|e| words.contains(e)).copied().collect::<Vec<_>>().join(" "))
}

/// A value that must be one of a few words.
fn one_of(name: &str, value: &str, words: &[&str]) -> Result<String, String> {
    let v = value.trim();
    if words.contains(&v) {
        Ok(v.to_string())
    } else {
        Err(format!("bad {name} '{value}' (one of {})", words.join(", ")))
    }
}

/// The built-in themes (`theme`), each the `set -g` lines of its file in
/// themes/, over paper-dark's, so one replaces another whole. The first is
/// the default look; they are in the order of their groups (`THEME_GROUPS`).
pub const THEMES: &[(&str, &str)] = &[
    ("paper-dark", include_str!("../themes/paper-dark.conf")),
    ("paper", include_str!("../themes/paper.conf")),
    ("terminal", include_str!("../themes/terminal.conf")),
    ("tokyo-night", include_str!("../themes/tokyo-night.conf")),
    ("tokyo-day", include_str!("../themes/tokyo-day.conf")),
    ("nord", include_str!("../themes/nord.conf")),
    ("gruvbox-dark", include_str!("../themes/gruvbox-dark.conf")),
    ("catppuccin-mocha", include_str!("../themes/catppuccin-mocha.conf")),
    ("dracula", include_str!("../themes/dracula.conf")),
    ("prism", include_str!("../themes/prism.conf")),
    ("citrus", include_str!("../themes/citrus.conf")),
    ("aurora", include_str!("../themes/aurora.conf")),
    ("synth-day", include_str!("../themes/synth-day.conf")),
    ("y2k-sky", include_str!("../themes/y2k-sky.conf")),
    ("y2k-candy", include_str!("../themes/y2k-candy.conf")),
    ("y2k-goth", include_str!("../themes/y2k-goth.conf")),
    ("y2k-netcafe", include_str!("../themes/y2k-netcafe.conf")),
];
pub const THEME_NAMES: &[&str] = &[
    "paper-dark",
    "paper",
    "terminal",
    "tokyo-night",
    "tokyo-day",
    "nord",
    "gruvbox-dark",
    "catppuccin-mocha",
    "dracula",
    "prism",
    "citrus",
    "aurora",
    "synth-day",
    "y2k-sky",
    "y2k-candy",
    "y2k-goth",
    "y2k-netcafe",
];

/// The themes in groups, as `pick-theme`, the settings board and the page
/// show them: each group's id (the page's name for it) and title, and its
/// built-in themes, in the order of `THEME_NAMES`. The last has none: it
/// is the user's own (`theme-path`).
pub const THEME_GROUPS: &[(&str, &str, &[&str])] = &[
    ("keepane", "keepane's own", &["paper-dark", "paper", "terminal"]),
    ("classic", "classics", &["tokyo-night", "tokyo-day", "nord", "gruvbox-dark", "catppuccin-mocha", "dracula"]),
    ("two-accents", "two accents", &["prism", "citrus", "aurora", "synth-day"]),
    ("y2k", "Y2K", &["y2k-sky", "y2k-candy", "y2k-goth", "y2k-netcafe"]),
    ("own", "yours (theme-path)", &[]),
];

/// The group a theme is in (`THEME_GROUPS`): its id and title. A name not
/// built in is the user's own.
pub fn theme_group(name: &str) -> (&'static str, &'static str) {
    let (id, title, _) = THEME_GROUPS
        .iter()
        .find(|(_, _, names)| names.contains(&name))
        .unwrap_or(&THEME_GROUPS[THEME_GROUPS.len() - 1]);
    (id, title)
}

/// A name `theme` can take from `theme-path`: not a built-in one, and only
/// letters, digits, `-` and `_` (no way out of the folder).
fn user_theme_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !THEME_NAMES.contains(&name)
}

/// The options of a theme that are shapes, not colours: the panes' lines
/// and the text on their borders, where the window list sits. One of these
/// set some other way (the config, `set`, the settings board) is the
/// person's and stays when a theme is set; `set -u` gives it back to the
/// theme.
pub(crate) const THEME_SHAPES: &[&str] =
    &["pane-border-lines", "pane-border-status", "pane-border-format", "status-justify"];

/// The options a theme sets: paper-dark's, all of them; another theme sets
/// some, and what it leaves out is paper-dark's.
pub(crate) fn theme_options() -> &'static [&'static str] {
    static NAMES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        let names: Vec<String> = theme_settings(THEMES[0].1).unwrap_or_default().into_iter().map(|(n, _)| n).collect();
        names.into_iter().map(|n| &*Box::leak(n.into_boxed_str())).collect()
    })
}

/// How much of the accent a built-in theme's `@pick` holds (the rest its
/// paper), for a user's theme that sets no `@pick` of its own.
const PICK_TINT: f64 = 0.2;

/// A picked line's ground from a theme's accent and paper: the accent
/// `PICK_TINT` into the paper; `default` (reverse video) when either is
/// not an RGB colour.
fn pick_from(accent: &str, paper: &str) -> String {
    match (parse_color(accent.trim()), parse_color(paper.trim())) {
        (Ok(Color::Rgb(ar, ag, ab)), Ok(Color::Rgb(pr, pg, pb))) => {
            let mix = |a: u8, p: u8| (f64::from(a) * PICK_TINT + f64::from(p) * (1.0 - PICK_TINT)).round() as u8;
            format!("#{:02x}{:02x}{:02x}", mix(ar, pr), mix(ag, pg), mix(ab, pb))
        }
        _ => "default".into(),
    }
}

/// The `set -g <option> <value>` lines of a theme file, comments and blank
/// lines left out.
pub fn theme_settings(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        match crate::words::tokenize(line)?.as_slice() {
            [set, g, name, value] if set == "set" && g == "-g" => out.push((name.clone(), value.clone())),
            _ => return Err(format!("a theme line is `set -g <option> <value>`: {line}")),
        }
    }
    Ok(out)
}

/// `pane-colours`: 16 colours (names, `colourN` or `#rrggbb`, apart by
/// blanks or commas), or nothing for the terminal's own.
fn parse_colours(value: &str) -> Result<Vec<Color>, String> {
    let words: Vec<&str> = value.split([',', ' ', '\t']).filter(|w| !w.is_empty()).collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    if words.len() != 16 {
        return Err(format!("pane-colours: 16 colours, or none for the terminal's own; got {}", words.len()));
    }
    words.into_iter().map(parse_color).collect()
}

/// A number option within its bounds; out of them it is an error, never
/// quietly clamped.
fn ranged<T: std::str::FromStr + PartialOrd + std::fmt::Display>(
    name: &str,
    value: &str,
    lo: T,
    hi: T,
    unit: &str,
) -> Result<T, String> {
    match value.trim().parse::<T>() {
        Ok(v) if v >= lo && v <= hi => Ok(v),
        _ => Err(format!("bad {name} '{value}' ({unit}, {lo} to {hi})")),
    }
}

/// `clock-mode-zones`: IANA time zones, commas between them (8 at most);
/// a name in any case, or a city alone when one zone ends with it
/// (`shanghai`, `los angeles`). Empty: none.
pub fn parse_zones(value: &str) -> Result<Vec<chrono_tz::Tz>, String> {
    use chrono_tz::{TZ_VARIANTS, Tz};
    let one = |name: &str| -> Result<Tz, String> {
        if let Ok(z) = name.parse::<Tz>() {
            return Ok(z);
        }
        let want = name.replace(' ', "_").to_ascii_lowercase();
        if let Some(z) = TZ_VARIANTS.iter().find(|z| z.name().to_ascii_lowercase() == want) {
            return Ok(*z);
        }
        let city: Vec<&Tz> = TZ_VARIANTS
            .iter()
            .filter(|z| z.name().rsplit('/').next().is_some_and(|c| c.to_ascii_lowercase() == want))
            .collect();
        match city.as_slice() {
            [z] => Ok(**z),
            [] => Err(format!("clock-mode-zones: no time zone '{name}' (an IANA name, as Asia/Shanghai)")),
            many => Err(format!(
                "clock-mode-zones: '{name}' could be {}",
                many.iter().map(|z| z.name()).collect::<Vec<_>>().join(", ")
            )),
        }
    };
    let zones = value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(one).collect::<Result<Vec<_>, _>>()?;
    if zones.len() > 8 {
        return Err("clock-mode-zones: 8 at most".into());
    }
    Ok(zones)
}

/// A size in bytes, written plainly or with K, M or G.
fn parse_size(name: &str, value: &str, lo: u64, hi: u64) -> Result<u64, String> {
    let v = value.trim();
    let (digits, mult) = match v.chars().last().map(|c| c.to_ascii_uppercase()) {
        Some('K') => (&v[..v.len() - 1], 1024),
        Some('M') => (&v[..v.len() - 1], 1024 * 1024),
        Some('G') => (&v[..v.len() - 1], 1024 * 1024 * 1024),
        _ => (v, 1),
    };
    match digits.parse::<u64>().ok().and_then(|n| n.checked_mul(mult)) {
        Some(n) if (lo..=hi).contains(&n) => Ok(n),
        _ => Err(format!("bad {name} '{value}' (bytes, K, M or G; {} to {})", size_name(lo), size_name(hi))),
    }
}

/// Where files sent from the web page go unless `web-upload-dir` says: this
/// folder under the pane's directory. A name of keepane's own, so that they
/// are not mixed with a project's own `uploads`.
pub const WEB_UPLOAD_DIR: &str = "keepane-uploads";

/// A size as `show-options` gives it (`2G`, `300M`, bytes), in bytes.
pub fn size_bytes(value: &str) -> Option<u64> {
    parse_size("", value, 0, u64::MAX).ok()
}

/// A size the way `parse_size` reads it back, in the largest unit it fits.
fn size_name(n: u64) -> String {
    const G: u64 = 1024 * 1024 * 1024;
    if n >= G && n.is_multiple_of(G) {
        format!("{}G", n / G)
    } else if n >= 1024 * 1024 && n.is_multiple_of(1024 * 1024) {
        format!("{}M", n / (1024 * 1024))
    } else if n >= 1024 && n.is_multiple_of(1024) {
        format!("{}K", n / 1024)
    } else {
        n.to_string()
    }
}

/// What `show-options` prints for a secret that is set (`done-webhook-secret`,
/// `feishu-app-secret`): a program in a pane can ask for every option, and a
/// secret on a screen or in a log is a secret given away.
pub const SECRET_SHOWN: &str = "(set)";

/// The person's options: an agent's pane (`ai` work mode, or one another
/// pane made) may read them, not change them, so an agent does not widen
/// what it may do (how many panes it makes, what programs it starts, how
/// far its messages go) or where what happens is sent (a webhook, a Feishu
/// app). A guard for agents that keep to keepane's commands, not a wall:
/// a program in a pane runs as the person and can write their files.
pub const PERSONS: &[&str] = &[
    "agent-pane-limit",
    "agent-commands",
    "message-hop-limit",
    "done-webhook",
    "done-webhook-format",
    "done-webhook-secret",
    "feishu-app-id",
    "feishu-app-secret",
    "feishu-domain",
    "feishu-notify",
    "settings-file",
    "web-asr-bin",
    "web-asr-model",
    "web-asr-source",
    "web-tls",
    "web-tls-tailscale",
];

/// The options whose value is a secret: shown as `SECRET_SHOWN`, and taken
/// out of any command line kept (a log, the event log, prompt history:
/// `command::redact_secrets`).
pub const SECRETS: &[&str] = &["done-webhook-secret", "feishu-app-secret"];

fn secret_shown(s: &str) -> String {
    if s.is_empty() { String::new() } else { SECRET_SHOWN.into() }
}

/// The options whose value is an address that may carry a token in its
/// path or query (a bot's webhook): shown as `address_shown` gives it,
/// kept whole in the settings file.
pub const ADDRESSES: &[&str] = &["done-webhook"];

/// What stands for the part of an address not shown.
const ADDRESS_HIDDEN: &str = "…";

/// `url` as it may be shown: its scheme and host, `/…` for the rest (the
/// path, the query, a user and password), whole when there is no rest.
/// Anything that does not read as `scheme://host` is not shown at all.
pub fn address_shown(url: &str) -> String {
    let Some((scheme, after)) = url.split_once("://") else {
        return if url.is_empty() { String::new() } else { SECRET_SHOWN.into() };
    };
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (authority, rest) = after.split_at(end);
    let (user, host) = match authority.rsplit_once('@') {
        Some((_, host)) => (true, host),
        None => (false, authority),
    };
    if user || !rest.trim_start_matches('/').is_empty() {
        format!("{scheme}://{host}/{ADDRESS_HIDDEN}")
    } else {
        format!("{scheme}://{host}")
    }
}

/// Options `show-options` can print, in display order.
pub const SHOWABLE: &[&str] = &[
    "prefix",
    "default-shell",
    "default-command",
    "mouse",
    "copy-on-release",
    "history-limit",
    "status",
    "status-position",
    "status-left",
    "status-right",
    "status-left-length",
    "status-right-length",
    "status-justify",
    "status-style",
    "window-status-separator",
    "status-interval",
    "window-status-format",
    "window-status-current-format",
    "pane-border-style",
    "pane-active-border-style",
    "pane-border-lines",
    "pane-frames",
    "pane-dim",
    "mode-style",
    "message-style",
    "popup-border-style",
    "display-panes-colour",
    "display-panes-active-colour",
    "clock-mode-style",
    "clock-mode-colour",
    "clock-mode-info",
    "clock-mode-zones",
    "clock-mode-animation",
    "clock-mode-look",
    "clock-mode-face",
    "base-index",
    "remain-on-exit",
    "save-history",
    "monitor-activity",
    "monitor-bell",
    "monitor-silence",
    "visual-bell",
    "visual-activity",
    "notify",
    "update-check",
    "agent-cost",
    "pane-border-status",
    "pane-border-format",
    "pane-base-index",
    "display-time",
    "repeat-time",
    "prefix-hint",
    "prefix-hint-delay",
    "plugin-path",
    "theme-path",
    "autosave",
    "restore-on-start",
    "sessions-dir",
    "window-size",
    "default-terminal",
    "pane-timestamps",
    "kitty-graphics",
    "image-disk-limit",
    "log-history",
    "log-history-days",
    "log-history-dir",
    "undo-kill-time",
    "keep-zoom",
    "link-fit",
    "link-lost-after",
    "animation",
    "animation-time",
    "message-hop-limit",
    "message-envelope",
    "message-inbox-limit",
    "message-max-size",
    "message-wait-max",
    "agent-pane-limit",
    "agent-commands",
    "done-events",
    "done-after",
    "done-lines",
    "done-panes",
    "done-webhook",
    "done-webhook-format",
    "done-webhook-secret",
    "terminal-command-end",
    "feishu-app-id",
    "feishu-app-secret",
    "feishu-domain",
    "feishu-notify",
    "event-log",
    "event-log-days",
    "event-log-max",
    "git-command",
    "link-clone-dir",
    "link-push-limit",
    "link-agents-limit",
    "web-upload-dir",
    "web-upload-max",
    "web-asr-bin",
    "web-asr-model",
    "web-asr-source",
    "web-tls",
    "web-tls-tailscale",
    "hint-open",
    "theme",
    "window-style",
    "pane-colours",
    "choose-tree-style",
    "dashboard-icons",
    "chat-layout",
    "chat-days",
    "chat-file-max-size",
    "settings-file",
];

impl Default for Options {
    fn default() -> Self {
        Options {
            prefix: Key::ctrl('b'),
            default_shell: crate::platform::shell::default_shell(),
            default_command: Vec::new(),
            mouse: true,
            copy_on_release: true,
            history_limit: 5000,
            status: true,
            status_top: false,
            // The look is Paper Dark (themes/paper-dark.conf); themes/plain.conf
            // is tmux's plain one. A bar a shade darker than the panes
            // (#171716), so it reads as its own strip.
            status_fg: Color::Rgb(0xa5, 0xa2, 0x9a),
            status_bg: Color::Rgb(0x12, 0x12, 0x12),
            remain_on_exit: RemainOnExit::Off,
            save_history: 500,
            monitor_activity: false,
            monitor_bell: true,
            monitor_silence: 0,
            visual_bell: false,
            visual_activity: false,
            notify: false,
            update_check: true,
            agent_cost: true,
            pane_border_status: "off".into(),
            // The pane's number and title, then, for a pane in `ai` or
            // `shell` mode or one whose program has exited, what it is up to
            // (`pane_state`), in the dashboard's colours: busy yellow, free
            // green, exited red, typing cyan, the rest faint.
            pane_border_format: " #{?pane_active,#[bold],}#{pane_index}: #{pane_title}#[default]#{?#{!=:#{pane_state},-}, #{?#{==:#{pane_state},busy},#[fg=yellow]busy,#{?#{==:#{pane_state},idle},#[fg=green]idle,#{?#{==:#{pane_state},exited},#[fg=red]exited,#{?#{==:#{pane_state},typing},#[fg=cyan]typing,#[fg=brightblack]#{pane_state}}}}}#[default],} ".into(),
            base_index: 0,
            pane_base_index: 0,
            display_time_ms: 1500,
            repeat_time_ms: 500,
            prefix_hint: true,
            prefix_hint_delay_ms: 500,
            // Quiet borders, the active pane outlined in cinnabar.
            pane_border_active_fg: Color::Rgb(0xdd, 0x62, 0x5e),
            // tmux's defaults.
            display_panes_colour: Color::Idx(4),
            display_panes_active_colour: Color::Idx(1),
            clock_mode_style: 24,
            clock_mode_colour: None,
            clock_mode_info: true,
            clock_mode_zones: Vec::new(),
            clock_mode_animation: "random".into(),
            clock_mode_look: "plain".into(),
            clock_mode_face: "blocks".into(),
            pane_border_lines: "heavy".into(),
            pane_frames: false,
            pane_dim: true,
            // paper-dark's: ink on a tint of cinnabar (`@pick`).
            mode_style: "fg=#cecabe,bg=#3f2624,bold".into(),
            message_style: "fg=brightwhite,bg=black".into(),
            popup_border_style: String::new(),
            pane_border_fg: Color::Rgb(0x66, 0x66, 0x64),
            // The session name on a cinnabar block, the one block on the bar;
            // after it, while `passthrough` gives the pane every key, a word
            // saying the prefix is not keepane's now.
            status_left: "#[fg=#121212,bg=#dd625e,bold] #S #[default] \
                          #{?pane_passthrough,#[fg=#dd625e,bold]passthrough#[default] ,}"
                .into(),
            // What is useful at a glance and costs nothing to read: a newer
            // keepane when there is one, the phone page's viewers while it
            // is on, the pane's work mode when it is not `normal`, the branch
            // when in a repository (and what git last said is changed there,
            // `●3 ↑2`), where the pane is, the machine's load, the battery
            // when there is one, then the time. On a client narrower than 120
            // columns the load and the battery are left out, under 100 where
            // the pane is too (no client, the phone page: width 0, all kept).
            status_right: "#{?keepane_update,#[fg=#dd625e,bold]⇡ #{keepane_update}#[default]  ,}#{?web_url,#[fg=#cecabe]web #{web_clients}#[default]  ,}#{?#{==:#{pane_work_mode},normal},,#[fg=#dd625e,bold]#{pane_work_mode}#[default]  }#{?git_branch,#[fg=#cecabe]#{git_branch}#{?git_marks, #{git_marks},}  ,}#[fg=#87837b]#{?#{&&:#{client_width},#{<:#{client_width},100}},,#{pane_current_path_short}  }#{?#{&&:#{client_width},#{<:#{client_width},120}},,CPU #{cpu_percentage}  MEM #{ram_percentage}  #{?battery_percentage,BAT #{battery_percentage}  ,}}#[fg=#cecabe,bold]%H:%M ".into(),
            status_left_length: 40,
            status_right_length: 100, // the default right side is a long one; it gives way only to the current window and its marks
            status_justify: "left".into(),
            // Muted tabs, the current one in cinnabar, underlined.
            window_status_separator: "".into(),
            status_interval: 15,
            window_status_format: "#[fg=#87837b] #I:#W#F ".into(),
            window_status_current_format: "#[fg=#dd625e,bold] #[underscore]#I:#W#F#[nounderscore] #[default]".into(),
            plugin_path: "~/.keepane/plugins".into(),
            theme_path: "~/.keepane/themes".into(),
            pending_plugins: Vec::new(),
            // The default look's colours by name (P1): paper-dark's tokens.
            user: theme_settings(THEMES[0].1)
                .unwrap_or_default()
                .into_iter()
                .filter(|(n, _)| n.starts_with('@'))
                .collect(),
            autosave: true,
            restore_on_start: true,
            sessions_dir: String::new(),
            window_size: "latest".into(),
            default_terminal: "xterm-256color".into(),
            pane_timestamps: false,
            kitty_graphics: true,
            image_disk_limit: 1024 * 1024 * 1024,
            log_history: true,
            log_history_days: 30,
            log_history_dir: String::new(),
            undo_kill_time: 10,
            keep_zoom: true,
            link_fit: true,
            link_lost_after: 30,
            animation: true,
            animation_time: 160,
            message_hop_limit: 8,
            message_envelope: Default::default(),
            message_inbox_limit: 100,
            message_max_size: 64 * 1024,
            message_wait_max: 600,
            agent_pane_limit: 32,
            agent_commands: crate::platform::shell::DEFAULT_AGENT_COMMANDS.into(),
            done_events: "command agent wait".into(),
            done_after: 30,
            done_lines: 5,
            done_panes: "named".into(),
            done_webhook: String::new(),
            done_webhook_format: "json".into(),
            done_webhook_secret: String::new(),
            terminal_command_end: "auto".into(),
            feishu_app_id: String::new(),
            feishu_app_secret: String::new(),
            feishu_domain: "feishu".into(),
            feishu_notify: true,
            git_command: String::new(),
            link_clone_dir: "~/keepane".into(),
            link_push_limit: 200 * 1024 * 1024,
            link_agents_limit: 1024 * 1024 * 1024,
            web_upload_dir: WEB_UPLOAD_DIR.into(),
            web_upload_max: 2 * 1024 * 1024 * 1024,
            web_asr_bin: String::new(),
            web_asr_model: String::new(),
            web_asr_source: "huggingface".into(),
            web_tls: true,
            web_tls_tailscale: false,
            event_log: true,
            event_log_days: 30,
            event_log_max: 20 * 1024 * 1024,
            hint_open: String::new(),
            theme: "paper-dark".into(),
            look_of: String::new(),
            own_shapes: Vec::new(),
            // Drawn on the dark paper whatever the terminal's colours are.
            window_fg: Color::Rgb(0xce, 0xca, 0xbe),
            window_bg: Color::Rgb(0x17, 0x17, 0x16),
            // Vitesse Dark's 16 (black, red, green, yellow, blue, magenta,
            // cyan, white, then the bright ones).
            pane_colours: [
                0x393a34, 0xdc696c, 0x2b9870, 0xefca4b, 0x4f95cf, 0xec60a1, 0x38aebe, 0xdbd7ca, 0x818181, 0xdc696c,
                0x2b9870, 0xefca4b, 0x4f95cf, 0xec60a1, 0x38aebe, 0xffffff,
            ]
            .map(|c: u32| Color::Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8))
            .to_vec(),
            choose_tree_style: "chart".into(),
            dashboard_icons: "emoji".into(),
            chat_layout: "plain".into(),
            chat_days: 30,
            chat_file_max_size: 25 * 1024 * 1024,
            settings_file: String::new(),
        }
    }
}

fn parse_bool(v: &str) -> Result<bool, String> {
    match v.trim().to_ascii_lowercase().as_str() {
        "on" | "true" | "yes" | "1" => Ok(true),
        "off" | "false" | "no" | "0" => Ok(false),
        other => Err(format!("bad boolean '{other}'")),
    }
}

/// The sixteen colours by name, in index order (tmux's names).
const COLOR_NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "brightblack",
    "brightred",
    "brightgreen",
    "brightyellow",
    "brightblue",
    "brightmagenta",
    "brightcyan",
    "brightwhite",
];

/// A colour as `show-options` prints it, in a form `parse_color` reads back.
pub fn color_name(c: Color) -> String {
    match c {
        Color::Default => "default".into(),
        Color::Idx(i) if (i as usize) < COLOR_NAMES.len() => COLOR_NAMES[i as usize].into(),
        Color::Idx(i) => format!("colour{i}"),
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
    }
}

pub fn parse_color(v: &str) -> Result<Color, String> {
    let v = v.trim();
    if v.eq_ignore_ascii_case("default") {
        return Ok(Color::Default);
    }
    if let Some(i) = COLOR_NAMES.iter().position(|n| n.eq_ignore_ascii_case(v)) {
        return Ok(Color::Idx(i as u8));
    }
    if let Some(n) = v.strip_prefix("colour").or_else(|| v.strip_prefix("color")) {
        return n.parse::<u8>().map(Color::Idx).map_err(|_| format!("bad colour '{v}'"));
    }
    if let Some(hex) = v.strip_prefix('#')
        && hex.len() == 6
    {
        let p = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| format!("bad colour '{v}'"));
        return Ok(Color::Rgb(p(0)?, p(2)?, p(4)?));
    }
    Err(format!("bad colour '{v}'"))
}

/// Parse "fg=green,bg=black" style values into (fg, bg). As in tmux, the
/// parts are separated by commas or spaces ("bg=#1e1e2e fg=#cdd6f4").
fn parse_style(v: &str) -> Result<(Option<Color>, Option<Color>), String> {
    let mut fg = None;
    let mut bg = None;
    for part in v.split([',', ' ', '\t', '\n']).filter(|p| !p.is_empty()) {
        if let Some(c) = part.strip_prefix("fg=") {
            fg = Some(parse_color(c)?);
        } else if let Some(c) = part.strip_prefix("bg=") {
            bg = Some(parse_color(c)?);
        } else if part == "default" {
            fg = Some(Color::Default);
            bg = Some(Color::Default);
        } else {
            return Err(format!("bad style '{part}'"));
        }
    }
    Ok((fg, bg))
}

/// tmux's style attributes keepane takes but does not draw, so that a
/// `.tmux.conf`'s style loads (each also with `no` before it).
const UNDRAWN_ATTRIBUTES: &[&str] = &[
    "blink",
    "hidden",
    "strikethrough",
    "overline",
    "double-underscore",
    "curly-underscore",
    "dotted-underscore",
    "dashed-underscore",
];

/// A style of keepane's own (`mode-style`, `message-style`,
/// `popup-border-style`), as tmux writes one, parted by commas or spaces:
/// `fg=` and `bg=` colours; `bold`, `dim`, `italics`, `underscore`,
/// `reverse` (each also with `no` before it, `none` for none of them);
/// `default` (both colours the terminal's). tmux's other attributes are
/// taken and not drawn. What is not given is the terminal's own, plain.
pub(crate) fn parse_ui_style(v: &str) -> Result<crate::server::render::Style, String> {
    let mut s = crate::server::render::Style::default();
    for part in v.split([',', ' ', '\t', '\n']).filter(|p| !p.is_empty()) {
        let (on, attr) = match part.strip_prefix("no") {
            Some(rest) if rest != "ne" => (false, rest),
            _ => (true, part),
        };
        if let Some(c) = part.strip_prefix("fg=") {
            s.fg = parse_color(c)?;
        } else if let Some(c) = part.strip_prefix("bg=") {
            s.bg = parse_color(c)?;
        } else if part == "default" {
            s.fg = Color::Default;
            s.bg = Color::Default;
        } else if part == "none" {
            s = crate::server::render::Style { fg: s.fg, bg: s.bg, ..Default::default() };
        } else {
            match attr {
                "bold" | "bright" => s.bold = on,
                "dim" => s.dim = on,
                "italics" => s.italic = on,
                "underscore" => s.underline = on,
                "reverse" => s.inverse = on,
                a if UNDRAWN_ATTRIBUTES.contains(&a) => {}
                _ => {
                    return Err(format!(
                        "bad style '{part}' (fg=, bg=, bold, dim, italics, underscore, reverse, default)"
                    ));
                }
            }
        }
    }
    Ok(s)
}

/// Every option keepane actually does something with, plus `synchronize-panes`
/// (which the server handles itself). Used to expand an abbreviation.
pub const KNOWN: &[&str] = &[
    "agent-commands",
    "agent-cost",
    "agent-pane-limit",
    "animation",
    "animation-time",
    "autosave",
    "base-index",
    "chat-days",
    "chat-file-max-size",
    "chat-layout",
    "choose-tree-style",
    "clock-mode-animation",
    "clock-mode-colour",
    "clock-mode-face",
    "clock-mode-info",
    "clock-mode-look",
    "clock-mode-style",
    "clock-mode-zones",
    "dashboard-icons",
    "default-command",
    "default-shell",
    "default-terminal",
    "display-panes-active-colour",
    "display-panes-colour",
    "display-time",
    "done-after",
    "done-events",
    "done-lines",
    "done-panes",
    "done-webhook",
    "done-webhook-format",
    "done-webhook-secret",
    "event-log",
    "event-log-days",
    "event-log-max",
    "feishu-app-id",
    "feishu-app-secret",
    "feishu-domain",
    "feishu-notify",
    "git-command",
    "hint-open",
    "history-limit",
    "image-disk-limit",
    "keep-zoom",
    "link-fit",
    "link-lost-after",
    "kitty-graphics",
    "link-agents-limit",
    "link-clone-dir",
    "link-push-limit",
    "log-history",
    "log-history-days",
    "log-history-dir",
    "message-envelope",
    "message-hop-limit",
    "message-inbox-limit",
    "message-max-size",
    "message-style",
    "message-wait-max",
    "mode-style",
    "monitor-activity",
    "monitor-bell",
    "monitor-silence",
    "mouse",
    "copy-on-release",
    "notify",
    "pane-active-border-style",
    "pane-base-index",
    "pane-border-format",
    "pane-border-lines",
    "pane-border-status",
    "pane-border-style",
    "pane-colours",
    "pane-dim",
    "pane-frames",
    "pane-timestamps",
    "plugin-path",
    "popup-border-style",
    "prefix",
    "prefix-hint",
    "prefix-hint-delay",
    "remain-on-exit",
    "repeat-time",
    "restore-on-start",
    "save-history",
    "sessions-dir",
    "settings-file",
    "status",
    "status-bg",
    "status-fg",
    "status-interval",
    "status-justify",
    "status-left",
    "status-left-length",
    "status-position",
    "status-right",
    "status-right-length",
    "status-style",
    "synchronize-panes",
    "terminal-command-end",
    "theme",
    "theme-path",
    "undo-kill-time",
    "update-check",
    "visual-activity",
    "visual-bell",
    "web-upload-dir",
    "web-asr-bin",
    "web-asr-model",
    "web-asr-source",
    "web-tls",
    "web-tls-tailscale",
    "web-upload-max",
    "window-size",
    "window-status-current-format",
    "window-status-format",
    "window-status-separator",
    "window-style",
];

/// Names taken only so that a `.tmux.conf` loads; setting them does nothing.
/// They can be spelled out in full, but they never win an abbreviation from
/// an option that has an effect (`hist` is `history-limit`, not
/// `history-file`).
pub const ACCEPTED: &[&str] = &[
    "aggressive-resize",
    "allow-rename",
    "automatic-rename",
    "bell-action",
    "escape-time",
    "focus-events",
    "history-file",
    "mode-keys",
    "renumber-windows",
    "set-clipboard",
    "set-titles",
    "set-titles-string",
    "terminal-overrides",
    "window-status-current-style",
];

/// Options that are on or off, so `set -g mouse` with no value flips them.
const BOOLEAN: &[&str] = &[
    "agent-cost",
    "animation",
    "clock-mode-info",
    "autosave",
    "event-log",
    "feishu-notify",
    "keep-zoom",
    "link-fit",
    "kitty-graphics",
    "log-history",
    "notify",
    "monitor-activity",
    "pane-frames",
    "pane-dim",
    "pane-timestamps",
    "monitor-bell",
    "mouse",
    "copy-on-release",
    "prefix-hint",
    "remain-on-exit",
    "restore-on-start",
    "status",
    "synchronize-panes",
    "update-check",
    "visual-activity",
    "visual-bell",
    "web-tls",
    "web-tls-tailscale",
];

/// Expand an option name the way command names expand: an exact name wins,
/// otherwise an unambiguous prefix (`sync` is `synchronize-panes`). A name
/// that matches nothing is returned as it was, so the caller reports it as
/// unknown; `@user` options are never touched.
pub fn resolve_name(name: &str) -> Result<String, String> {
    // An empty name (or an empty word in one) is a prefix of everything, so
    // it is not an abbreviation of anything: let the caller call it unknown.
    if name.is_empty() || name.starts_with('@') || KNOWN.contains(&name) || ACCEPTED.contains(&name) {
        return Ok(name.to_string());
    }
    match option_candidates(name).as_slice() {
        [] => Ok(name.to_string()),
        [one] => Ok(one.to_string()),
        many => {
            // Enough to see what went wrong, not a wall of text.
            let shown = many.iter().take(4).copied().collect::<Vec<_>>().join(", ");
            let rest = many.len().saturating_sub(4);
            let tail = if rest > 0 { format!(" and {rest} more") } else { String::new() };
            Err(format!("ambiguous option: {name} (could be {shown}{tail})"))
        }
    }
}

/// The option names `name` could stand for, in order: what `resolve_name`
/// picks from and what a Tab offers. A prefix of the whole name (`sync`,
/// `rem`) first, then a prefix of each dash-separated word, which is how
/// these names are read aloud (`mon-act`, `w-s-f`). Options that do
/// something are matched first, so the compatibility names never shadow
/// them. An empty name is a prefix of every option that does something.
pub fn option_candidates(name: &str) -> Vec<&'static str> {
    let want: Vec<&str> = name.split('-').collect();
    let by_words = !want.iter().any(|w| w.is_empty());
    let by_word = |o: &&'static str| {
        let parts: Vec<&str> = o.split('-').collect();
        parts.len() == want.len() && parts.iter().zip(&want).all(|(p, w)| p.starts_with(w))
    };
    for table in [KNOWN, ACCEPTED] {
        let hits: Vec<&'static str> = table.iter().copied().filter(|o| o.starts_with(name)).collect();
        if !hits.is_empty() {
            return hits;
        }
        if by_words {
            let hits: Vec<&'static str> = table.iter().copied().filter(by_word).collect();
            if !hits.is_empty() {
                return hits;
            }
        }
    }
    Vec::new()
}

/// `remain-on-exit`: whether a pane whose program ended stays, its output
/// and why it stopped on it (`respawn-pane` starts it again); as tmux,
/// `failed` keeps only one that ended with an error (a code other than 0),
/// so a program that fails at once is not gone before it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemainOnExit {
    Off,
    On,
    Failed,
}

impl RemainOnExit {
    /// Whether a pane whose program ended with `code` stays.
    pub fn keeps(self, code: u32) -> bool {
        match self {
            RemainOnExit::Off => false,
            RemainOnExit::On => true,
            RemainOnExit::Failed => code != 0,
        }
    }

    /// As `show` reads it.
    pub fn name(self) -> &'static str {
        match self {
            RemainOnExit::Off => "off",
            RemainOnExit::On => "on",
            RemainOnExit::Failed => "failed",
        }
    }
}

/// The values an option takes when they are a fixed few, for a Tab after
/// the option's name; empty when the value is free (a number, a format).
pub fn option_values(name: &str) -> &'static [&'static str] {
    match name {
        "remain-on-exit" => &["failed", "off", "on"],
        n if BOOLEAN.contains(&n) && n != "status" => &["off", "on"],
        "status" => &["bottom", "off", "on", "top"],
        "status-position" => &["bottom", "top"],
        "pane-border-status" => &["bottom", "off", "top"],
        "status-justify" => &["absolute-centre", "centre", "left", "right"],
        "window-size" => &["largest", "latest", "manual", "smallest"],
        "done-panes" => &["all", "named"],
        "terminal-command-end" => TERMINAL_COMMAND_ENDS,
        "message-envelope" => &["fields", "json"],
        "done-webhook-format" => DONE_WEBHOOK_FORMATS,
        "feishu-domain" => &["feishu", "lark"],
        "theme" => THEME_NAMES,
        "choose-tree-style" => &["chart", "list", "tree"],
        "dashboard-icons" => DASHBOARD_ICONS,
        "chat-layout" => CHAT_LAYOUTS,
        "web-asr-source" => ASR_SOURCES,
        "clock-mode-style" => &["12", "24"],
        "clock-mode-animation" => CLOCK_ANIMATIONS,
        "clock-mode-look" => CLOCK_LOOKS,
        "clock-mode-face" => CLOCK_FACES,
        "pane-border-lines" => PANE_BORDER_LINES,
        "done-events" => &["all", "none", "command agent wait"],
        _ => &[],
    }
}

impl Options {
    /// keepane's own colours, from `mode-style`, `message-style` and
    /// `popup-border-style` (each checked when set).
    pub fn ui(&self) -> crate::server::render::Ui {
        let style = |v: &str| parse_ui_style(v).unwrap_or_default();
        crate::server::render::Ui {
            mode: style(&self.mode_style),
            message: style(&self.message_style),
            border: (!self.popup_border_style.is_empty()).then(|| style(&self.popup_border_style)),
            accent: self.pane_border_active_fg,
        }
    }

    /// `value` with each `#{@name}` in it put as that user option is now
    /// (P1: a theme's colours, `@paper` ... `@warn`, set at its top and
    /// used below, so a colour is written once); one not set is left as
    /// written. Done when an option is set: what is kept, shown and saved
    /// is the colour itself.
    fn with_tokens(&self, value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        let mut rest = value;
        while let Some(i) = rest.find("#{@") {
            out.push_str(&rest[..i]);
            let after = &rest[i + 2..];
            let Some(j) = after.find('}') else {
                out.push_str(&rest[i..]);
                return out;
            };
            let name = &after[..j];
            // Read as `show -gv` reads it (the last, for one set more than once).
            match self.get(name) {
                Some(v) => out.push_str(&v),
                None => out.push_str(&rest[i..i + 2 + j + 1]),
            }
            rest = &after[j + 1..];
        }
        out.push_str(rest);
        out
    }

    /// The folder of the user's own themes (`theme-path`, `~` expanded).
    fn theme_dir(&self) -> PathBuf {
        PathBuf::from(crate::server::expand_home(&self.theme_path))
    }

    /// The themes `theme` takes: the built-in ones, then by name the
    /// `NAME.conf` files of `theme-path` (one with a built-in name, a name
    /// `theme` cannot take, or a folder by such a name, is passed over).
    pub fn theme_names(&self) -> Vec<String> {
        let mut own: Vec<String> = std::fs::read_dir(self.theme_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                (p.extension()? == "conf" && p.is_file()).then_some(())?;
                p.file_stem()?.to_str().map(String::from)
            })
            .filter(|n| user_theme_name(n))
            .collect();
        own.sort();
        THEME_NAMES.iter().map(|n| n.to_string()).chain(own).collect()
    }

    /// The text of the user's theme `name` (`theme-path`/`name`.conf);
    /// None for a built-in name, a name with anything but letters, digits,
    /// `-` and `_`, or no such file.
    fn user_theme(&self, name: &str) -> Option<String> {
        user_theme_name(name).then(|| std::fs::read_to_string(self.theme_dir().join(format!("{name}.conf"))).ok())?
    }

    /// Set every option of theme `name`: a built-in one's lines; a user's
    /// own, the default theme's lines and then its own on top (so what it
    /// leaves out is the default's, and one theme still replaces the other
    /// whole), each of them an option a theme sets; its `@` colours before
    /// the default's other lines, which use them. Checked first and set
    /// after, so a theme that does not read leaves the look as it was.
    fn apply_theme(&mut self, name: &str) -> Result<(), String> {
        let settings = self.theme_lines(name)?;
        let mut next = self.clone();
        for (option, value) in &settings {
            // A shape of the person's own stays (THEME_SHAPES).
            if next.own_shapes.iter().any(|o| o == option) {
                continue;
            }
            next.set_one(option, value).map_err(|e| format!("theme {name}: {e}"))?;
        }
        next.look_of = name.to_string();
        *self = next;
        Ok(())
    }

    /// The lines theme `name` sets, by their full names: paper-dark's, then
    /// the theme's own over them (so one theme replaces another whole, a
    /// built-in one or the person's); its `@` colours before paper-dark's
    /// other lines, which use them.
    fn theme_lines(&self, name: &str) -> Result<Vec<(String, String)>, String> {
        let base = theme_settings(THEMES[0].1)?;
        let built_in = THEMES.iter().find(|(n, _)| *n == name).map(|(_, t)| *t);
        let own = match built_in {
            Some(text) => theme_settings(text)?,
            None => {
                let text = self.user_theme(name).ok_or(format!("no theme {name}"))?;
                theme_settings(&text).map_err(|e| format!("theme {name}: {e}"))?
            }
        };
        let mut own_full = Vec::with_capacity(own.len());
        for (option, value) in own {
            let full = resolve_name(&option).map_err(|e| format!("theme {name}: {e}"))?;
            if !theme_options().contains(&full.as_str()) {
                return Err(format!("theme {name}: {option} is not one a theme sets ({})", theme_options().join(", ")));
            }
            own_full.push((full, value));
        }
        // Its colours (`@paper` ...) go before the default theme's other
        // lines, which use them: one that sets only colours is a look.
        let token = |(n, _): &(String, String)| n.starts_with('@');
        let (base_tokens, base_rest): (Vec<_>, Vec<_>) = base.into_iter().partition(token);
        let (mut own_tokens, own_rest): (Vec<_>, Vec<_>) = own_full.into_iter().partition(token);
        // Its own paper or accent but no `@pick`: the picked line's ground
        // made from them, not paper-dark's (dark brown under black ink).
        let has = |n: &str| own_tokens.iter().any(|(k, _)| k == n);
        if !has("@pick") && (has("@paper") || has("@accent")) {
            // Its own (the last it sets), else paper-dark's.
            let value = |n: &str| {
                let find = |list: &[(String, String)]| list.iter().rev().find(|(k, _)| k == n).map(|(_, v)| v.clone());
                find(&own_tokens).or_else(|| find(&base_tokens))
            };
            let pick = pick_from(&value("@accent").unwrap_or_default(), &value("@paper").unwrap_or_default());
            own_tokens.push(("@pick".into(), pick));
        }
        Ok(base_tokens.into_iter().chain(own_tokens).chain(base_rest).chain(own_rest).collect())
    }

    /// A theme at a glance, for a list of themes: its `@paper`, `@bar`,
    /// `@accent` and `@accent2`, each `#rrggbb`, or None where it is the
    /// terminal's own colour or not set. None for a theme that does not read.
    pub fn theme_swatch(&self, name: &str) -> Option<[Option<String>; 4]> {
        let lines = self.theme_lines(name).ok()?;
        let rgb = |v: &String| v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit());
        let of = |t: &str| lines.iter().rev().find(|(o, _)| o == t).map(|(_, v)| v.clone()).filter(rgb);
        Some([of("@paper"), of("@bar"), of("@accent"), of("@accent2")])
    }

    /// `set -u` of a shape (THEME_SHAPES): the theme's again, the one whose
    /// look is on (the default's before any), and no longer the person's.
    pub fn give_shape_back(&mut self, name: &str) -> Result<(), String> {
        let theme = if self.look_of.is_empty() { THEMES[0].0.to_string() } else { self.look_of.clone() };
        let lines = self.theme_lines(&theme).or_else(|_| self.theme_lines(THEMES[0].0))?;
        let value = lines.iter().rev().find(|(n, _)| n == name).map(|(_, v)| v.clone());
        let value = value.ok_or(format!("{name} is not a theme's shape"))?;
        self.set_one(name, &value)?;
        self.own_shapes.retain(|o| o != name);
        Ok(())
    }

    /// Set an option. One a theme sets, set some other way, makes the look
    /// no built-in theme's any more: `theme` says `custom` then. A shape
    /// (THEME_SHAPES) is the person's instead: it stays through themes and
    /// the look is still the theme's.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), String> {
        self.set_one(name, value)?;
        // By its full name: `set status-sty …` is `status-style`.
        let full = resolve_name(name).unwrap_or_else(|_| name.to_string());
        if THEME_SHAPES.contains(&full.as_str()) {
            if !self.own_shapes.contains(&full) {
                self.own_shapes.push(full);
            }
            return Ok(());
        }
        // (A colour by name changes nothing set already: the look is the same.)
        if full != "theme" && !full.starts_with('@') && theme_options().contains(&full.as_str()) {
            self.theme = "custom".into();
        }
        Ok(())
    }

    fn set_one(&mut self, name: &str, value: &str) -> Result<(), String> {
        let name = &resolve_name(name)?;
        // A secret is kept as it is typed, `#{@` and all.
        let tokened = if SECRETS.contains(&name.as_str()) { value.to_string() } else { self.with_tokens(value) };
        let value = tokened.as_str();
        // No value at all flips an on/off option, which is what makes
        // `set mouse` and `set -w sync` worth typing.
        let flipped;
        let value = if value.is_empty() && BOOLEAN.contains(&name.as_str()) {
            flipped = if self.get(name).as_deref() == Some("on") { "off" } else { "on" };
            flipped
        } else {
            value
        };
        match name.as_str() {
            "prefix" => self.prefix = Key::parse(value).ok_or_else(|| format!("bad key '{value}'"))?,
            "default-shell" => self.default_shell = value.to_string(),
            "default-command" => self.default_command = crate::words::tokenize(value)?,
            "mouse" => self.mouse = parse_bool(value)?,
            "copy-on-release" => self.copy_on_release = parse_bool(value)?,
            "history-limit" => self.history_limit = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "status" => {
                self.status = match value {
                    "top" => {
                        self.status_top = true;
                        true
                    }
                    "bottom" => {
                        self.status_top = false;
                        true
                    }
                    v => parse_bool(v)?,
                }
            }
            "status-position" => {
                self.status_top = match value {
                    "top" => true,
                    "bottom" => false,
                    v => return Err(format!("bad status-position '{v}'")),
                }
            }
            "status-style" => {
                let (fg, bg) = parse_style(value)?;
                if let Some(c) = fg {
                    self.status_fg = c;
                }
                if let Some(c) = bg {
                    self.status_bg = c;
                }
            }
            "status-fg" => self.status_fg = parse_color(value)?,
            "status-bg" => self.status_bg = parse_color(value)?,
            "display-panes-colour" => self.display_panes_colour = parse_color(value)?,
            "clock-mode-style" => {
                self.clock_mode_style = match value.trim() {
                    "12" => 12,
                    "24" => 24,
                    _ => return Err(format!("clock-mode-style is 12 or 24, not '{value}'")),
                }
            }
            "clock-mode-colour" => {
                self.clock_mode_colour = match value.trim() {
                    "default" => None,
                    v => Some(parse_color(v)?),
                }
            }
            "clock-mode-info" => self.clock_mode_info = parse_bool(value)?,
            "clock-mode-zones" => self.clock_mode_zones = parse_zones(value)?,

            "clock-mode-animation" => self.clock_mode_animation = one_of(name, value, CLOCK_ANIMATIONS)?,
            "clock-mode-look" => self.clock_mode_look = one_of(name, value, CLOCK_LOOKS)?,
            "clock-mode-face" => self.clock_mode_face = one_of(name, value, CLOCK_FACES)?,
            "pane-border-lines" => self.pane_border_lines = one_of(name, value, PANE_BORDER_LINES)?,
            "pane-frames" => self.pane_frames = parse_bool(value)?,
            "pane-dim" => self.pane_dim = parse_bool(value)?,
            "mode-style" | "message-style" | "popup-border-style" => {
                let v = value.trim();
                if name.as_str() != "popup-border-style" || !v.is_empty() {
                    parse_ui_style(v)?;
                }
                let slot = match name.as_str() {
                    "mode-style" => &mut self.mode_style,
                    "message-style" => &mut self.message_style,
                    _ => &mut self.popup_border_style,
                };
                *slot = v.to_string();
            }
            "display-panes-active-colour" => self.display_panes_active_colour = parse_color(value)?,
            "pane-active-border-style" => {
                if let (Some(c), _) = parse_style(value)? {
                    self.pane_border_active_fg = c;
                }
            }
            "pane-border-style" => {
                if let (Some(c), _) = parse_style(value)? {
                    self.pane_border_fg = c;
                }
            }
            "base-index" => self.base_index = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "remain-on-exit" => {
                self.remain_on_exit = if value.trim().eq_ignore_ascii_case("failed") {
                    RemainOnExit::Failed
                } else {
                    match parse_bool(value) {
                        Ok(true) => RemainOnExit::On,
                        Ok(false) => RemainOnExit::Off,
                        Err(_) => return Err(format!("bad value '{value}' (on, off or failed)")),
                    }
                }
            }
            "save-history" => {
                self.save_history = match value.trim() {
                    v if v.eq_ignore_ascii_case("all") => usize::MAX,
                    v => v.parse().map_err(|_| format!("bad save-history '{v}' (a number of lines, or all)"))?,
                }
            }
            "monitor-activity" => self.monitor_activity = parse_bool(value)?,
            "monitor-bell" => self.monitor_bell = parse_bool(value)?,
            "monitor-silence" => self.monitor_silence = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "visual-bell" => self.visual_bell = parse_bool(value)?,
            "visual-activity" => self.visual_activity = parse_bool(value)?,
            "notify" => self.notify = parse_bool(value)?,
            "update-check" => self.update_check = parse_bool(value)?,
            "agent-cost" => self.agent_cost = parse_bool(value)?,
            "pane-border-status" => {
                self.pane_border_status = match value {
                    "off" | "top" | "bottom" => value.to_string(),
                    v => return Err(format!("bad pane-border-status '{v}' (off, top or bottom)")),
                }
            }
            "pane-border-format" => self.pane_border_format = value.to_string(),
            "pane-base-index" => self.pane_base_index = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "display-time" => self.display_time_ms = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "repeat-time" => self.repeat_time_ms = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "status-left" => self.status_left = value.to_string(),
            "status-right" => self.status_right = value.to_string(),
            "status-left-length" => {
                self.status_left_length = value.parse().map_err(|_| format!("bad number '{value}'"))?
            }
            "status-right-length" => {
                self.status_right_length = value.parse().map_err(|_| format!("bad number '{value}'"))?
            }
            "status-justify" => {
                // Both spellings of centre, stored as tmux spells it.
                self.status_justify = match value.trim() {
                    "left" | "right" | "absolute-centre" => value.trim().to_string(),
                    "centre" | "center" => "centre".to_string(),
                    "absolute-center" => "absolute-centre".to_string(),
                    v => return Err(format!("bad status-justify '{v}' (left, centre, right or absolute-centre)")),
                }
            }
            "window-status-separator" => self.window_status_separator = value.to_string(),
            "status-interval" => self.status_interval = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "window-status-format" => self.window_status_format = value.to_string(),
            "window-status-current-format" => self.window_status_current_format = value.to_string(),
            "plugin-path" => self.plugin_path = value.to_string(),
            "theme-path" => self.theme_path = value.trim().to_string(),
            "autosave" => self.autosave = parse_bool(value)?,
            "restore-on-start" => self.restore_on_start = parse_bool(value)?,
            "sessions-dir" => self.sessions_dir = value.to_string(),
            "pane-timestamps" => self.pane_timestamps = parse_bool(value)?,
            "kitty-graphics" => self.kitty_graphics = parse_bool(value)?,
            "image-disk-limit" => {
                self.image_disk_limit = parse_size(name, value, 1024 * 1024, 1024 * 1024 * 1024 * 1024)?
            }
            "log-history" => self.log_history = parse_bool(value)?,
            "keep-zoom" => self.keep_zoom = parse_bool(value)?,
            "link-fit" => self.link_fit = parse_bool(value)?,
            "link-lost-after" => self.link_lost_after = ranged(name, value, 0, 3600, "seconds")?,
            "animation" => self.animation = parse_bool(value)?,
            "prefix-hint" => self.prefix_hint = parse_bool(value)?,
            "prefix-hint-delay" => {
                self.prefix_hint_delay_ms = match value.trim().parse::<u64>() {
                    Ok(ms) if ms <= 10_000 => ms,
                    _ => return Err(format!("bad prefix-hint-delay '{value}' (milliseconds, 0 to 10000)")),
                }
            }
            // An animation that never ends would redraw for ever.
            "animation-time" => {
                self.animation_time = match value.trim().parse::<u64>() {
                    Ok(ms) if ms <= 10_000 => ms,
                    _ => return Err(format!("bad animation-time '{value}' (milliseconds, 0 to 10000)")),
                }
            }
            "log-history-days" => self.log_history_days = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "log-history-dir" => self.log_history_dir = value.to_string(),
            "undo-kill-time" => self.undo_kill_time = value.parse().map_err(|_| format!("bad number '{value}'"))?,
            "message-hop-limit" => self.message_hop_limit = ranged(name, value, 1, 100, "hops")?,
            "message-envelope" => {
                self.message_envelope = crate::server::actor::EnvelopeStyle::parse(value.trim())
                    .ok_or_else(|| format!("bad message-envelope '{value}' (fields or json)"))?;
            }
            "message-inbox-limit" => self.message_inbox_limit = ranged(name, value, 1, 10_000, "messages")?,
            "message-max-size" => {
                self.message_max_size = parse_size(name, value, 1024, 1024 * 1024)? as usize;
            }
            "message-wait-max" => self.message_wait_max = ranged(name, value, 1, 86_400, "seconds")?,
            "agent-pane-limit" => self.agent_pane_limit = ranged(name, value, 0, 256, "panes")?,
            "agent-commands" => self.agent_commands = value.trim().to_string(),
            "done-events" => self.done_events = parse_done_events(value)?,
            "done-after" => self.done_after = ranged(name, value, 0, 86_400, "seconds")?,
            "done-lines" => self.done_lines = ranged(name, value, 0, 50, "lines")?,
            "done-panes" => {
                self.done_panes = one_of(name, value, &["named", "all"])?;
            }
            "terminal-command-end" => self.terminal_command_end = one_of(name, value, TERMINAL_COMMAND_ENDS)?,
            "git-command" => {
                if value.contains(['\n', '\r', '\0']) {
                    return Err("bad git-command: one line, a path or a program's name".into());
                }
                self.git_command = value.trim().to_string();
            }
            "link-clone-dir" => {
                let v = value.trim();
                if v.is_empty() || v.contains(['\n', '\r', '\0']) {
                    return Err("bad link-clone-dir: one line, a directory (~ for the home directory)".into());
                }
                self.link_clone_dir = v.to_string();
            }
            "link-push-limit" => self.link_push_limit = parse_size(name, value, 1024 * 1024, 4096 * 1024 * 1024)?,
            "link-agents-limit" => {
                self.link_agents_limit = parse_size(name, value, 1024 * 1024, 16 * 1024 * 1024 * 1024)?
            }
            "web-upload-dir" => {
                let v = value.trim();
                if v.is_empty() {
                    return Err(format!("{name}: a folder (relative: under the pane's directory)"));
                }
                self.web_upload_dir = v.to_string();
            }
            "web-upload-max" => self.web_upload_max = parse_size(name, value, 1024, 64 * 1024 * 1024 * 1024)?,
            "web-asr-bin" => self.web_asr_bin = value.trim().to_string(),
            "web-asr-model" => self.web_asr_model = value.trim().to_string(),
            "web-asr-source" => self.web_asr_source = one_of(name, value, ASR_SOURCES)?,
            "web-tls" => self.web_tls = parse_bool(value)?,
            "web-tls-tailscale" => self.web_tls_tailscale = parse_bool(value)?,
            // What `show-options` prints for it, set back, keeps it.
            "done-webhook"
                if value.trim().ends_with(ADDRESS_HIDDEN) && value.trim() == address_shown(&self.done_webhook) => {}
            "done-webhook" => {
                let v = value.trim();
                let ok = v.is_empty()
                    || ((v.starts_with("http://") || v.starts_with("https://"))
                        && !v.contains(|c: char| c.is_whitespace() || c == '"' || c == '\\'));
                if !ok {
                    return Err(format!(
                        "bad done-webhook '{value}' (an http:// or https:// address, or empty for none)"
                    ));
                }
                self.done_webhook = v.to_string();
            }
            "done-webhook-format" => {
                self.done_webhook_format = one_of(name, value, DONE_WEBHOOK_FORMATS)?;
            }
            // What `show-options` prints for a secret that is set, set back,
            // keeps it: the listing still reads back as a config.
            "done-webhook-secret" | "feishu-app-secret" if value.trim() == SECRET_SHOWN => {}
            "done-webhook-secret" => self.done_webhook_secret = value.trim().to_string(),
            "feishu-app-secret" => self.feishu_app_secret = value.trim().to_string(),
            "feishu-app-id" => {
                let v = value.trim();
                if v.contains(|c: char| c.is_whitespace() || c == '"' || c == '\\') {
                    return Err(format!("bad feishu-app-id '{value}' (the app's id, cli_…)"));
                }
                self.feishu_app_id = v.to_string();
            }
            "feishu-domain" => {
                if !crate::feishu::valid_domain(value) {
                    return Err(format!(
                        "bad feishu-domain '{value}' (feishu, lark, or an http:// or https:// address)"
                    ));
                }
                self.feishu_domain = value.trim().to_string();
            }
            "feishu-notify" => self.feishu_notify = parse_bool(value)?,
            "event-log" => self.event_log = parse_bool(value)?,
            "event-log-days" => self.event_log_days = ranged(name, value, 1, 3650, "days")?,
            "event-log-max" => self.event_log_max = parse_size(name, value, 1024 * 1024, 1024 * 1024 * 1024)?,
            "hint-open" => self.hint_open = value.trim().to_string(),
            // `custom` is what `theme` says once a theme's options were set
            // some other way; set back, it leaves the look as it is.
            "theme" if value.trim() == "custom" => self.theme = "custom".into(),
            "theme" => {
                let name = value.trim().to_string();
                if !THEME_NAMES.contains(&name.as_str()) && self.user_theme(&name).is_none() {
                    return Err(format!(
                        "bad theme '{value}' (one of {}; or a NAME.conf in theme-path, {})",
                        self.theme_names().join(", "),
                        self.theme_path
                    ));
                }
                self.apply_theme(&name)?;
                self.theme = name;
            }
            "window-style" => {
                let (fg, bg) = parse_style(value)?;
                if let Some(c) = fg {
                    self.window_fg = c;
                }
                if let Some(c) = bg {
                    self.window_bg = c;
                }
            }
            "pane-colours" => self.pane_colours = parse_colours(value)?,
            "choose-tree-style" => self.choose_tree_style = one_of(name, value, &["chart", "tree", "list"])?,
            "dashboard-icons" => self.dashboard_icons = one_of(name, value, DASHBOARD_ICONS)?,
            "chat-layout" => self.chat_layout = one_of(name, value, CHAT_LAYOUTS)?,
            "chat-days" => {
                self.chat_days =
                    value.trim().parse().map_err(|_| format!("bad chat-days '{value}' (days; 0 keeps every line)"))?
            }
            "chat-file-max-size" => {
                self.chat_file_max_size = parse_size(name, value, 1024, 1024 * 1024 * 1024)?;
            }
            "settings-file" => {
                let v = value.trim();
                if v.contains(['\n', '\r', '\0']) {
                    return Err("bad settings-file: one line, a file (~ for the home directory), or empty".into());
                }
                self.settings_file = v.to_string();
            }
            "default-terminal" => {
                let v = value.trim();
                if v.is_empty() || v.contains(char::is_whitespace) {
                    return Err(format!("bad default-terminal '{value}' (a terminal name, such as xterm-256color)"));
                }
                self.default_terminal = v.to_string();
            }
            "window-size" => {
                self.window_size = match value.trim() {
                    v @ ("latest" | "smallest" | "largest" | "manual") => v.to_string(),
                    v => return Err(format!("bad window-size '{v}' (latest, smallest, largest or manual)")),
                }
            }
            "@plugin" => {
                self.pending_plugins.push(value.to_string());
                self.user.push(("@plugin".into(), value.to_string()));
            }
            n if n.starts_with('@') => {
                self.user.retain(|(k, _)| k != n);
                self.user.push((n.to_string(), value.to_string()));
            }
            // Accepted for .tmux.conf compatibility; no effect on Windows.
            "escape-time"
            | "terminal-overrides"
            | "focus-events"
            | "set-clipboard"
            | "renumber-windows"
            | "allow-rename"
            | "automatic-rename"
            | "window-status-current-style"
            | "mode-keys"
            | "aggressive-resize"
            | "bell-action"
            | "set-titles"
            | "set-titles-string"
            | "history-file" => {}
            other => return Err(format!("unknown option '{other}'")),
        }
        Ok(())
    }

    /// The value to write to a file, `set` reading it back to the same:
    /// what `get` prints, a secret's own text in place of `(set)`. Never
    /// for a screen or a log.
    pub fn get_to_save(&self, name: &str) -> Option<String> {
        match resolve_name(name).ok()?.as_str() {
            "done-webhook-secret" => Some(self.done_webhook_secret.clone()),
            "feishu-app-secret" => Some(self.feishu_app_secret.clone()),
            "done-webhook" => Some(self.done_webhook.clone()),
            _ => self.get(name),
        }
    }

    /// Current value of an option as `show-options` prints it. Takes the
    /// same abbreviations `set` does.
    pub fn get(&self, name: &str) -> Option<String> {
        if name.starts_with('@') {
            return self.user.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.clone());
        }
        let full = resolve_name(name).ok()?;
        let name = full.as_str();
        let onoff = |b: bool| if b { "on" } else { "off" }.to_string();
        Some(match name {
            "prefix" => self.prefix.to_string(),
            "default-shell" => self.default_shell.clone(),
            "default-command" => self.default_command.join(" "),
            "mouse" => onoff(self.mouse),
            "copy-on-release" => onoff(self.copy_on_release),
            "history-limit" => self.history_limit.to_string(),
            "status" => onoff(self.status),
            "status-position" => if self.status_top { "top" } else { "bottom" }.into(),
            "status-left" => self.status_left.clone(),
            "status-right" => self.status_right.clone(),
            "status-left-length" => self.status_left_length.to_string(),
            "status-right-length" => self.status_right_length.to_string(),
            "status-justify" => self.status_justify.clone(),
            "window-status-separator" => self.window_status_separator.clone(),
            "status-interval" => self.status_interval.to_string(),
            "window-status-format" => self.window_status_format.clone(),
            "window-status-current-format" => self.window_status_current_format.clone(),
            "base-index" => self.base_index.to_string(),
            "remain-on-exit" => self.remain_on_exit.name().into(),
            "save-history" => {
                if self.save_history == usize::MAX {
                    "all".to_string()
                } else {
                    self.save_history.to_string()
                }
            }
            "monitor-activity" => onoff(self.monitor_activity),
            "monitor-bell" => onoff(self.monitor_bell),
            "monitor-silence" => self.monitor_silence.to_string(),
            "visual-bell" => onoff(self.visual_bell),
            "visual-activity" => onoff(self.visual_activity),
            "notify" => onoff(self.notify),
            "update-check" => onoff(self.update_check),
            "agent-cost" => onoff(self.agent_cost),
            "pane-border-status" => self.pane_border_status.clone(),
            "pane-border-format" => self.pane_border_format.clone(),
            "pane-base-index" => self.pane_base_index.to_string(),
            "display-time" => self.display_time_ms.to_string(),
            "repeat-time" => self.repeat_time_ms.to_string(),
            "prefix-hint" => onoff(self.prefix_hint),
            "prefix-hint-delay" => self.prefix_hint_delay_ms.to_string(),
            "plugin-path" => self.plugin_path.clone(),
            "theme-path" => self.theme_path.clone(),
            "autosave" => onoff(self.autosave),
            "restore-on-start" => onoff(self.restore_on_start),
            // Empty: the server's own, which depends on its socket
            // (`Server::option_value` shows that).
            "sessions-dir" => self.sessions_dir.clone(),
            "window-size" => self.window_size.clone(),
            "default-terminal" => self.default_terminal.clone(),
            "pane-timestamps" => onoff(self.pane_timestamps),
            "kitty-graphics" => onoff(self.kitty_graphics),
            "image-disk-limit" => size_name(self.image_disk_limit),
            "log-history" => onoff(self.log_history),
            "keep-zoom" => onoff(self.keep_zoom),
            "link-fit" => onoff(self.link_fit),
            "link-lost-after" => self.link_lost_after.to_string(),
            "animation" => onoff(self.animation),
            "animation-time" => self.animation_time.to_string(),
            "log-history-days" => self.log_history_days.to_string(),
            "undo-kill-time" => self.undo_kill_time.to_string(),
            "message-hop-limit" => self.message_hop_limit.to_string(),
            "message-envelope" => self.message_envelope.as_str().to_string(),
            "message-inbox-limit" => self.message_inbox_limit.to_string(),
            "message-max-size" => size_name(self.message_max_size as u64),
            "message-wait-max" => self.message_wait_max.to_string(),
            "agent-pane-limit" => self.agent_pane_limit.to_string(),
            "agent-commands" => self.agent_commands.clone(),
            "done-events" => self.done_events.clone(),
            "done-after" => self.done_after.to_string(),
            "done-lines" => self.done_lines.to_string(),
            "done-panes" => self.done_panes.clone(),
            "terminal-command-end" => self.terminal_command_end.clone(),
            // An address shows its host only: the rest may hold a token.
            "done-webhook" => address_shown(&self.done_webhook),
            "git-command" => self.git_command.clone(),
            "link-clone-dir" => self.link_clone_dir.clone(),
            "link-push-limit" => size_name(self.link_push_limit),
            "link-agents-limit" => size_name(self.link_agents_limit),
            "web-upload-dir" => self.web_upload_dir.clone(),
            "web-upload-max" => size_name(self.web_upload_max),
            "web-asr-bin" => self.web_asr_bin.clone(),
            "web-asr-model" => self.web_asr_model.clone(),
            "web-asr-source" => self.web_asr_source.clone(),
            "web-tls" => onoff(self.web_tls),
            "web-tls-tailscale" => onoff(self.web_tls_tailscale),
            "done-webhook-format" => self.done_webhook_format.clone(),
            // A secret is not shown: only whether it is set.
            "done-webhook-secret" => secret_shown(&self.done_webhook_secret),
            "feishu-app-secret" => secret_shown(&self.feishu_app_secret),
            "feishu-app-id" => self.feishu_app_id.clone(),
            "feishu-domain" => self.feishu_domain.clone(),
            "feishu-notify" => onoff(self.feishu_notify),
            "event-log" => onoff(self.event_log),
            "event-log-days" => self.event_log_days.to_string(),
            "event-log-max" => size_name(self.event_log_max),
            "hint-open" => self.hint_open.clone(),
            "theme" => self.theme.clone(),
            "window-style" => format!("fg={},bg={}", color_name(self.window_fg), color_name(self.window_bg)),
            "pane-colours" => self.pane_colours.iter().map(|c| color_name(*c)).collect::<Vec<_>>().join(" "),
            "choose-tree-style" => self.choose_tree_style.clone(),
            "dashboard-icons" => self.dashboard_icons.clone(),
            "chat-layout" => self.chat_layout.clone(),
            "chat-days" => self.chat_days.to_string(),
            "chat-file-max-size" => size_name(self.chat_file_max_size),
            "settings-file" => self.settings_file.clone(),
            "log-history-dir" => {
                if self.log_history_dir.is_empty() {
                    crate::histlog::default_dir().to_string_lossy().into_owned()
                } else {
                    self.log_history_dir.clone()
                }
            }
            "status-style" => format!("fg={},bg={}", color_name(self.status_fg), color_name(self.status_bg)),
            "status-fg" => color_name(self.status_fg),
            "status-bg" => color_name(self.status_bg),
            "pane-border-style" => format!("fg={}", color_name(self.pane_border_fg)),
            "pane-active-border-style" => format!("fg={}", color_name(self.pane_border_active_fg)),
            "display-panes-colour" => color_name(self.display_panes_colour),
            "clock-mode-style" => self.clock_mode_style.to_string(),
            "clock-mode-colour" => self.clock_mode_colour.map_or("default".into(), color_name),
            "clock-mode-info" => onoff(self.clock_mode_info),
            "clock-mode-zones" => self.clock_mode_zones.iter().map(|z| z.name()).collect::<Vec<_>>().join(","),
            "clock-mode-animation" => self.clock_mode_animation.clone(),
            "clock-mode-look" => self.clock_mode_look.clone(),
            "clock-mode-face" => self.clock_mode_face.clone(),
            "pane-border-lines" => self.pane_border_lines.clone(),
            "pane-frames" => onoff(self.pane_frames),
            "pane-dim" => onoff(self.pane_dim),
            "mode-style" => self.mode_style.clone(),
            "message-style" => self.message_style.clone(),
            "popup-border-style" => self.popup_border_style.clone(),
            "display-panes-active-colour" => color_name(self.display_panes_active_colour),
            _ => return None,
        })
    }
}

/// Candidate config file locations, first existing wins.
pub fn config_paths() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(p) = std::env::var("KEEPANE_CONFIG") {
        v.push(PathBuf::from(p));
    }
    if let Some(home) = dirs::home_dir() {
        v.push(home.join(".keepane.conf"));
        v.push(home.join(".config").join("keepane").join("keepane.conf"));
    }
    if let Some(cfg) = dirs::config_dir() {
        v.push(cfg.join("keepane").join("keepane.conf"));
    }
    // A tmux config does not count: `keepane import-config` brings over
    // what keepane can use from one, when asked.
    v
}

pub fn find_config() -> Option<PathBuf> {
    config_paths().into_iter().find(|p| p.is_file())
}

/// A config written for tmux rather than keepane: lines it cannot use are
/// skipped with a note instead of being reported as errors.
pub fn is_tmux_conf(path: &std::path::Path) -> bool {
    path.file_name().and_then(|f| f.to_str()).is_some_and(|f| f.ends_with("tmux.conf"))
}

/// Resolve the executable to run for a new pane when no command is given.
pub fn resolve_shell(opts: &Options) -> Vec<String> {
    if !opts.default_command.is_empty() {
        return opts.default_command.clone();
    }
    crate::platform::shell::named(&opts.default_shell)
}

// The shell and its hook are the platform's.
pub use crate::platform::shell::{PROMPT_HOOK, which, with_shell_integration};

#[cfg(test)]
mod tests {
    use super::*;

    /// Sizes in bytes, K, M or G (as the docs write them), shown back the
    /// same way; where an upload goes and how big it may be.
    #[test]
    fn sizes_take_k_m_and_g_and_uploads_have_a_folder_and_a_limit() {
        let mut o = Options::default();
        // The docs said `link-agents-limit` (default 1G): G is read and shown.
        assert_eq!(o.get("link-agents-limit").as_deref(), Some("1G"));
        o.set("link-agents-limit", "2g").unwrap();
        assert_eq!(o.link_agents_limit, 2 * 1024 * 1024 * 1024);
        o.set("link-push-limit", "300M").unwrap();
        assert_eq!(o.get("link-push-limit").as_deref(), Some("300M"));
        assert!(o.set("link-agents-limit", "1T").unwrap_err().contains("K, M or G"));
        // Uploads from the phone page: `keepane-uploads` under the pane (a
        // name of its own, not a project's `uploads`), 2G at most.
        assert_eq!(
            (o.get("web-upload-dir").as_deref(), o.get("web-upload-max").as_deref()),
            (Some("keepane-uploads"), Some("2G"))
        );
        o.set("web-upload-dir", r"C:\in").unwrap();
        o.set("web-upload-max", "512K").unwrap();
        assert_eq!((o.web_upload_dir.as_str(), o.web_upload_max), (r"C:\in", 512 * 1024));
        assert!(o.set("web-upload-dir", "  ").is_err());
        assert!(o.set("web-upload-max", "1").is_err(), "below 1K");
    }

    /// A server that starts brings back what the last one had (its saved
    /// sessions, its shares, the phones' page) unless told not to.
    #[test]
    fn a_start_restores_by_default() {
        let mut o = Options::default();
        assert!(o.restore_on_start);
        o.set("restore-on-start", "off").unwrap();
        assert!(!o.restore_on_start);
    }

    /// How many panes an agent (and those it made) may make, and a paired
    /// machine may start here: 32 unless set (8 until 0.92.0), 0 to 256.
    #[test]
    fn agents_and_machines_may_make_32_panes_unless_set() {
        let mut o = Options::default();
        assert_eq!(o.get("agent-pane-limit").as_deref(), Some("32"));
        o.set("agent-pane-limit", "256").unwrap();
        assert_eq!(o.agent_pane_limit, 256);
        o.set("agent-pane-limit", "0").unwrap();
        assert_eq!(o.agent_pane_limit, 0);
        assert!(o.set("agent-pane-limit", "257").is_err());
        // How long a lost connection to another machine is waited for.
        assert_eq!(o.get("link-lost-after").as_deref(), Some("30"));
        o.set("link-lost-after", "0").unwrap();
        assert_eq!(o.link_lost_after, 0);
        o.set("link-lost-after", "3600").unwrap();
        assert!(o.set("link-lost-after", "3601").is_err() && o.set("link-lost-after", "soon").is_err());
    }

    /// Everything `show-options` lists has a value, and that value is
    /// something `set` takes back unchanged: the output is a valid config.
    #[test]
    fn every_shown_option_reads_back() {
        let mut o = Options::default();
        o.set("status-style", "fg=#a9b1d6,bg=colour234").unwrap();
        o.set("pane-active-border-style", "fg=brightblue").unwrap();
        for name in SHOWABLE {
            let v = o.get(name).unwrap_or_else(|| panic!("{name} has no value"));
            let mut again = o.clone();
            again.set(name, &v).unwrap_or_else(|e| panic!("set {name} {v:?}: {e}"));
            assert_eq!(again.get(name).as_deref(), Some(v.as_str()), "{name}");
        }
        assert_eq!(o.get("status-style").unwrap(), "fg=#a9b1d6,bg=colour234");
        assert_eq!(o.get("status-bg").unwrap(), "colour234");
        assert_eq!(o.get("pane-active-border-style").unwrap(), "fg=brightblue");
        assert_eq!(o.get("pane-border-style").unwrap(), "fg=#666664", "Paper Dark's by default");
        // tmux separates a style's parts with spaces as well as commas.
        o.set("status-style", "bg=#1e1e2e fg=#cdd6f4").unwrap();
        assert_eq!(o.get("status-style").unwrap(), "fg=#cdd6f4,bg=#1e1e2e");
        o.set("status-style", " fg=red ,  bg=blue").unwrap();
        assert_eq!(o.get("status-style").unwrap(), "fg=red,bg=blue");
        assert!(o.set("status-style", "fg=red bold").unwrap_err().contains("bad style 'bold'"));
        for c in [Color::Default, Color::Idx(3), Color::Idx(15), Color::Idx(200), Color::Rgb(0, 0x1a, 0xff)] {
            assert_eq!(parse_color(&color_name(c)).unwrap(), c, "{}", color_name(c));
        }
    }

    /// `done-events` keeps its words in one order, takes `all` and `none`,
    /// and refuses a word it does not know; the webhook takes http(s) only.
    #[test]
    fn an_address_shows_its_host_only() {
        for (url, shown) in [
            ("", ""),
            ("https://h.example", "https://h.example"),
            ("https://h.example/", "https://h.example"),
            ("http://h.example:8080", "http://h.example:8080"),
            ("https://h.example/hook/abc", "https://h.example/…"),
            ("https://h.example?token=abc", "https://h.example/…"),
            ("https://h.example#abc", "https://h.example/…"),
            ("https://me:pw@h.example", "https://h.example/…"),
            ("https://me:pw@h.example/x?y", "https://h.example/…"),
            ("no address", SECRET_SHOWN),
        ] {
            assert_eq!(address_shown(url), shown, "{url}");
        }
    }

    #[test]
    fn done_options_take_what_they_can_use() {
        let mut o = Options::default();
        assert_eq!(o.get("done-events").unwrap(), "command agent wait");
        o.set("done-events", "exit, command").unwrap();
        assert_eq!(o.get("done-events").unwrap(), "command exit");
        o.set("done-events", "all").unwrap();
        assert_eq!(o.get("done-events").unwrap(), "command agent wait task exit bell");
        o.set("done-events", "bell wait").unwrap();
        assert_eq!(o.get("done-events").unwrap(), "wait bell");
        o.set("done-events", "none").unwrap();
        assert_eq!(o.get("done-events").unwrap(), "none");
        assert!(o.set("done-events", "command beep").unwrap_err().contains("'beep'"));
        o.set("done-webhook", "https://open.feishu.cn/open-apis/bot/v2/hook/abc").unwrap();
        // Its host is shown, the token in its path is not; saved whole.
        assert_eq!(o.get("done-webhook").unwrap(), "https://open.feishu.cn/…");
        assert_eq!(o.get_to_save("done-webhook").unwrap(), "https://open.feishu.cn/open-apis/bot/v2/hook/abc");
        o.set("done-webhook", "https://open.feishu.cn/…").unwrap();
        assert_eq!(o.done_webhook, "https://open.feishu.cn/open-apis/bot/v2/hook/abc", "what show printed keeps it");
        assert!(o.set("done-webhook", "https://other.example/…").is_ok());
        assert_eq!(o.done_webhook, "https://other.example/…", "another host's is a new address");
        o.set("done-webhook", "").unwrap();
        assert_eq!(o.get("done-webhook").unwrap(), "");
        for bad in ["ftp://x", "https://x y", "https://x\"y", "x"] {
            assert!(o.set("done-webhook", bad).is_err(), "{bad}");
        }
        assert!(o.set("done-after", "86401").is_err());
        assert!(o.set("done-panes", "some").is_err());
        o.set("done-webhook-secret", " SECabc123 ").unwrap();
        assert_eq!(o.done_webhook_secret, "SECabc123");
        assert_eq!(o.get("done-webhook-secret").unwrap(), SECRET_SHOWN, "not shown");
        o.set("done-webhook-secret", SECRET_SHOWN).unwrap();
        assert_eq!(o.done_webhook_secret, "SECabc123", "what show printed, set back, keeps it");
        o.set("done-webhook-secret", "").unwrap();
        assert_eq!(o.get("done-webhook-secret").unwrap(), "", "none: nothing shown");
        o.set("feishu-app-secret", "abc").unwrap();
        assert_eq!((o.feishu_app_secret.as_str(), o.get("feishu-app-secret").unwrap().as_str()), ("abc", SECRET_SHOWN));
        o.set("feishu-app-id", "cli_a1").unwrap();
        assert!(o.set("feishu-app-id", "cli a1").is_err());
        assert_eq!(o.get("feishu-domain").unwrap(), "feishu", "the default");
        o.set("feishu-domain", "lark").unwrap();
        o.set("feishu-domain", "http://127.0.0.1:9000").unwrap();
        assert!(o.set("feishu-domain", "larks").is_err());
        assert_eq!(o.get("feishu-notify").unwrap(), "on");
    }

    /// `theme-path`: a user's `NAME.conf` is a theme `theme` takes, listed
    /// after the built-in ones by name; what it leaves out is paper-dark's,
    /// so it replaces any theme whole; it may set only what a theme sets
    /// (by any abbreviation); a built-in name there, a name that is no file
    /// name, a file that is no `.conf` are passed over.
    #[test]
    fn a_users_own_theme_is_taken_from_theme_path() {
        let dir = std::env::temp_dir().join(format!("keepane-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
        write("mine.conf", "# mine\nset -g window-sty \"fg=#010101,bg=#202020\"\n");
        write("paper.conf", "set -g window-style \"bg=#ff0000\"\n");
        write("evil.conf", "set -g prefix C-a\n");
        write("bad name.conf", "set -g window-style \"bg=#ff0000\"\n");
        write("notes.txt", "set -g window-style \"bg=#ff0000\"\n");
        std::fs::create_dir_all(dir.join("folder.conf")).unwrap();
        let mut o = Options::default();
        o.set("theme-path", &dir.to_string_lossy()).unwrap();
        let names = o.theme_names();
        assert_eq!(&names[..THEME_NAMES.len()], THEME_NAMES);
        assert_eq!(&names[THEME_NAMES.len()..], ["evil", "mine"], "{names:?}");
        // From another theme, whole: its own bg, the rest paper-dark's.
        o.set("theme", "tokyo-night").unwrap();
        o.set("theme", "mine").unwrap();
        let paper_dark = Options::default();
        assert_eq!((o.window_fg, o.window_bg), (Color::Rgb(1, 1, 1), Color::Rgb(0x20, 0x20, 0x20)));
        assert_eq!(o.pane_colours, paper_dark.pane_colours);
        assert_eq!(o.status_right, paper_dark.status_right);
        assert_eq!(o.get("theme").as_deref(), Some("mine"));
        // Only what a theme sets; the look stays as it was.
        let err = o.set("theme", "evil").unwrap_err();
        assert!(err.contains("prefix is not one a theme sets"), "{err}");
        assert_eq!((o.get("theme").as_deref(), o.window_bg), (Some("mine"), Color::Rgb(0x20, 0x20, 0x20)));
        // A built-in name is the built-in theme; no way out of the folder.
        o.set("theme", "paper").unwrap();
        assert_eq!(o.window_bg, Color::Rgb(0xf0, 0xe7, 0xd2), "paper's own, not the file's red");
        for bad in ["../mine", "bad name", "notes", "nothing"] {
            let err = o.set("theme", bad).unwrap_err();
            assert!(err.contains("bad theme") && err.contains("mine") && err.contains("theme-path"), "{bad}: {err}");
        }
        // The file is read each time it is set.
        write("mine.conf", "set -g window-style \"fg=#010101,bg=#303030\"\n");
        o.set("theme", "mine").unwrap();
        assert_eq!(o.window_bg, Color::Rgb(0x30, 0x30, 0x30));
        // Set again while it is the theme in use: read again too.
        write("mine.conf", "set -g window-style \"fg=#010101,bg=#404040\"\n");
        o.set("theme", "mine").unwrap();
        assert_eq!(o.window_bg, Color::Rgb(0x40, 0x40, 0x40));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// P1: `#{@name}` in a value is the `@` option as it is when the value
    /// is set, in a style or a format alike; a name not set, or a `#{@`
    /// not closed, stays as written; later changes to the `@` option leave
    /// it. Every built-in theme names its eight colours; the default look
    /// has paper-dark's. A user's theme that sets only colours is a look:
    /// they go before paper-dark's lines that use them.
    #[test]
    fn a_colour_is_named_once_and_used_where_it_is_set() {
        let mut o = Options::default();
        assert_eq!(o.get("@paper").as_deref(), Some("#171716"), "the default look's");
        o.set("@accent", "#010203").unwrap();
        o.set("window-style", "fg=#{@accent},bg=#{@paper}").unwrap();
        assert_eq!((o.window_fg, o.window_bg), (Color::Rgb(1, 2, 3), Color::Rgb(0x17, 0x17, 0x16)));
        o.set("status-left", "#[fg=#{@accent}]#{@nothing} #{@accent").unwrap();
        assert_eq!(o.status_left, "#[fg=#010203]#{@nothing} #{@accent");
        o.set("@accent", "#ffffff").unwrap();
        assert_eq!(o.window_fg, Color::Rgb(1, 2, 3), "set already: as it was");
        // One set more than once (`@plugin`): the last, as `show -gv` reads it.
        o.set("@plugin", "a").unwrap();
        o.set("@plugin", "b").unwrap();
        o.set("status-right", "#{@plugin}").unwrap();
        assert_eq!((o.status_right.as_str(), o.get("@plugin").as_deref()), ("b", Some("b")));
        // A colour by name alone leaves the theme as it was; a secret is not rewritten.
        o.set("theme", "paper").unwrap();
        o.set("@accent", "#123456").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("paper"));
        o.set("done-webhook-secret", "a#{@accent}b").unwrap();
        assert_eq!(o.done_webhook_secret, "a#{@accent}b");
        for (theme, text) in THEMES {
            let names: Vec<String> =
                theme_settings(text).unwrap().into_iter().map(|(n, _)| n).filter(|n| n.starts_with('@')).collect();
            assert_eq!(
                names,
                ["@paper", "@ink", "@bar", "@soft", "@muted", "@line", "@accent", "@accent2", "@warn", "@pick"],
                "{theme}"
            );
            assert!(
                !text.lines().any(|l| l.starts_with("set -g ") && !l.contains("@") && l.contains("window-style")),
                "{theme} names its paper"
            );
        }
        // Only colours: paper-dark's lines in them.
        let dir = std::env::temp_dir().join(format!("keepane-tokens-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("teal.conf"), "set -g @paper \"#003333\"\nset -g @accent \"#00aaaa\"\n").unwrap();
        o.set("theme-path", &dir.to_string_lossy()).unwrap();
        o.set("theme", "nord").unwrap();
        o.set("theme", "teal").unwrap();
        assert_eq!(o.window_bg, Color::Rgb(0, 0x33, 0x33));
        assert_eq!(o.pane_border_active_fg, Color::Rgb(0, 0xaa, 0xaa));
        assert!(o.status_left.contains("bg=#00aaaa"), "{}", o.status_left);
        assert_eq!(o.status_bg, Options::default().status_bg, "what it leaves: paper-dark's");
        // No `@pick` of its own: the picked line's ground made of its accent
        // in its paper, not paper-dark's dark brown.
        assert_eq!(o.ui().mode.bg, Color::Rgb(0, 0x4b, 0x4b), "#00aaaa a fifth into #003333");
        // Light paper and black ink: a light tint the ink reads on.
        std::fs::write(
            dir.join("light.conf"),
            "set -g @paper \"#ffffff\"\nset -g @ink \"#000000\"\nset -g @accent \"#0055aa\"\n",
        )
        .unwrap();
        o.set("theme", "light").unwrap();
        assert_eq!(
            o.ui().mode,
            crate::server::render::Style {
                bold: true,
                ..crate::server::render::Style::colors(Color::Rgb(0, 0, 0), Color::Rgb(0xcc, 0xdd, 0xee))
            }
        );
        // Its own `@pick` kept; colours not touched: paper-dark's.
        std::fs::write(dir.join("own.conf"), "set -g @accent \"#0055aa\"\nset -g @pick \"#123456\"\n").unwrap();
        o.set("theme", "own").unwrap();
        assert_eq!(o.ui().mode.bg, Color::Rgb(0x12, 0x34, 0x56));
        std::fs::write(dir.join("bar.conf"), "set -g status-left \"[#S] \"\n").unwrap();
        o.set("theme", "bar").unwrap();
        assert_eq!(o.ui().mode.bg, Options::default().ui().mode.bg);
        // Not RGB (the terminal's own): reverse video on the boards.
        assert_eq!(pick_from("green", "default"), "default");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// `mode-style`, `message-style`, `popup-border-style`: `message-style`
    /// and `popup-border-style` default to the look keepane drew before
    /// (`Ui::default()`), `mode-style` to paper-dark's picked line (ink on
    /// `@pick`; tmux's yellow is `plain.conf`'s); a bad one is refused and
    /// the old value stays; `popup-border-style` may be empty (each frame
    /// its own colour) and others give `ui()` what they say.
    #[test]
    fn keepanes_own_colours_are_options() {
        use crate::server::render::{Style, Ui};
        let mut o = Options::default();
        assert_eq!(o.ui().message, Ui::default().message);
        assert_eq!(o.ui().border, Ui::default().border);
        assert_eq!(o.get("mode-style").as_deref(), Some("fg=#cecabe,bg=#3f2624,bold"));
        assert_eq!(
            o.ui().mode,
            Style { bold: true, ..Style::colors(Color::Rgb(0xce, 0xca, 0xbe), Color::Rgb(0x3f, 0x26, 0x24)) }
        );
        assert_eq!(o.get("popup-border-style").as_deref(), Some(""));
        let err = o.set("mode-style", "fg=nocolour").unwrap_err();
        assert!(err.contains("nocolour"), "{err}");
        assert!(o.set("message-style", "underline").unwrap_err().contains("underscore"), "tmux says underscore");
        // A .tmux.conf's styles load: tmux's attributes, the ones not drawn taken too.
        o.set("mode-style", "bg=colour238,fg=white,reverse,blink").unwrap();
        assert_eq!(o.ui().mode, Style { inverse: true, ..Style::colors(Color::Idx(7), Color::Idx(238)) });
        o.set("mode-style", "fg=default bold dim italics underscore nodim").unwrap();
        assert_eq!(o.ui().mode, Style { bold: true, italic: true, underline: true, ..Style::default() });
        o.set("mode-style", "bold,none,fg=red").unwrap();
        assert_eq!(o.ui().mode, Style::colors(Color::Idx(1), Color::Default), "none clears the attributes");
        assert!(o.set("mode-style", "").is_ok(), "empty: the terminal's own, not bold");
        assert_eq!(o.ui().mode, Style::default());
        o.set("mode-style", "fg=#121212 bg=#dd625e bold").unwrap();
        o.set("message-style", "fg=black,bg=yellow").unwrap();
        o.set("popup-border-style", "fg=cyan").unwrap();
        let ui = o.ui();
        assert_eq!(
            ui.mode,
            Style { bold: true, ..Style::colors(Color::Rgb(0x12, 0x12, 0x12), Color::Rgb(0xdd, 0x62, 0x5e)) }
        );
        assert_eq!(ui.block(), Style::colors(Color::Rgb(0xdd, 0x62, 0x5e), Color::Rgb(0x12, 0x12, 0x12)));
        assert_eq!(ui.message, Style::colors(Color::Idx(0), Color::Idx(3)));
        assert_eq!(ui.border, Some(Style::colors(Color::Idx(6), Color::Default)));
        assert_eq!(ui.frame(Color::Idx(3)), Style::colors(Color::Idx(6), Color::Default));
        o.set("popup-border-style", "").unwrap();
        assert_eq!(o.ui().frame(Color::Idx(3)), Style::colors(Color::Idx(3), Color::Default), "each its own");
        assert_eq!(o.get("mode-style").as_deref(), Some("fg=#121212 bg=#dd625e bold"));
    }

    /// What a Tab offers after `set`: the same names `resolve_name` picks
    /// from, and for the few-valued options values the setter takes.
    #[test]
    fn option_candidates_and_values() {
        assert_eq!(option_candidates("sync"), vec!["synchronize-panes"]);
        assert_eq!(
            option_candidates("mo"),
            vec!["mode-style", "monitor-activity", "monitor-bell", "monitor-silence", "mouse"]
        );
        assert_eq!(option_candidates("mon-act"), vec!["monitor-activity"]);
        assert_eq!(option_candidates("w-s-f"), vec!["window-status-format"]);
        // Compatibility names only when nothing that works matches.
        assert_eq!(option_candidates("mode-k"), vec!["mode-keys"]);
        assert!(!option_candidates("hist").contains(&"history-file"));
        assert_eq!(option_candidates(""), KNOWN.to_vec());
        assert!(option_candidates("zzz").is_empty());
        // resolve_name still decides the same way.
        assert_eq!(resolve_name("sync").unwrap(), "synchronize-panes");
        assert!(resolve_name("mo").unwrap_err().contains("could be mode-style, monitor-activity"));
        // Every offered value is one the option takes (synchronize-panes is
        // the server's own, not a stored option).
        for name in KNOWN.iter().filter(|n| **n != "synchronize-panes") {
            for v in option_values(name) {
                let mut o = Options::default();
                assert!(o.set(name, v).is_ok(), "set {name} {v}");
            }
        }
        assert_eq!(option_values("mouse"), ["off", "on"]);
        assert!(option_values("status-left").is_empty());
    }

    /// The abbreviation table has to agree with what `set` actually accepts,
    /// or a short name would expand to something the setter then rejects.
    #[test]
    fn known_option_names_line_up_with_the_setter() {
        for n in SHOWABLE {
            assert!(KNOWN.contains(n), "{n} is showable but cannot be abbreviated");
        }
        for n in BOOLEAN {
            assert!(KNOWN.contains(n), "{n} flips but is not a known name");
        }
        for n in ACCEPTED {
            assert!(!KNOWN.contains(n), "{n} is in both tables");
            assert_eq!(resolve_name(n).unwrap(), *n, "{n} must still be settable in full");
        }
        // A name that does something wins over a compatibility name.
        assert_eq!(resolve_name("hist").unwrap(), "history-limit");
        assert_eq!(resolve_name("esc").unwrap(), "escape-time", "a compatibility name still expands on its own");
        let mut o = Options::default();
        for n in KNOWN {
            // A full name always resolves to itself, whatever else starts
            // with it (`status` must never become `status-style`).
            assert_eq!(resolve_name(n).unwrap(), *n, "{n} does not resolve to itself");
            // And the setter knows it: it may reject the value, but never
            // the name. (synchronize-panes is the server's, not the table's.)
            if *n == "synchronize-panes" {
                continue;
            }
            for v in ["on", "1", "x"] {
                if let Err(e) = o.set(n, v) {
                    assert!(!e.contains("unknown option"), "{n}: {e}");
                }
            }
            assert!(o.get(n).is_some() || !SHOWABLE.contains(n), "{n} is showable but reads back as nothing");
        }
        for n in BOOLEAN {
            if *n == "synchronize-panes" {
                continue;
            }
            assert!(matches!(o.get(n).as_deref(), Some("on" | "off")), "{n} should read back on or off");
        }
    }

    /// `remain-on-exit`: off (the default), on, or tmux's `failed`, which
    /// keeps only a pane whose program ended with an error; no value flips
    /// it between on and off, as before.
    #[test]
    fn remain_on_exit_is_off_on_or_failed() {
        let mut o = Options::default();
        assert_eq!(o.get("remain-on-exit").as_deref(), Some("off"));
        assert!(!o.remain_on_exit.keeps(1));
        o.set("remain-on-exit", "failed").unwrap();
        assert_eq!(o.get("remain-on-exit").as_deref(), Some("failed"));
        assert!(o.remain_on_exit.keeps(3) && o.remain_on_exit.keeps(255) && !o.remain_on_exit.keeps(0));
        o.set("remain-on-exit", "FAILED").unwrap();
        assert_eq!(o.remain_on_exit, RemainOnExit::Failed);
        o.set("remain-on-exit", "on").unwrap();
        assert!(o.remain_on_exit.keeps(0) && o.remain_on_exit.keeps(1));
        assert_eq!(o.set("remain-on-exit", "sometimes"), Err("bad value 'sometimes' (on, off or failed)".into()));
        assert_eq!(o.get("remain-on-exit").as_deref(), Some("on"), "a bad value leaves it");
        o.set("remain-on-exit", "").unwrap();
        assert_eq!(o.get("remain-on-exit").as_deref(), Some("off"), "flipped");
        o.set("remain-on-exit", "failed").unwrap();
        o.set("remain-on-exit", "").unwrap();
        assert_eq!(o.get("remain-on-exit").as_deref(), Some("on"), "from failed, a flip turns it on");
        assert_eq!(option_values("remain-on-exit"), ["failed", "off", "on"]);
    }

    #[test]
    fn set_options() {
        let mut o = Options::default();
        o.set("prefix", "C-a").unwrap();
        assert_eq!(o.prefix, Key::ctrl('a'));
        o.set("mouse", "off").unwrap();
        assert!(!o.mouse);
        o.set("status", "top").unwrap();
        assert!(o.status && o.status_top);
        o.set("status-style", "fg=white,bg=colour234").unwrap();
        assert_eq!(o.status_fg, Color::Idx(7));
        assert_eq!(o.status_bg, Color::Idx(234));
        o.set("status-bg", "#1a2b3c").unwrap();
        assert_eq!(o.status_bg, Color::Rgb(0x1a, 0x2b, 0x3c));
        o.set("default-command", "wsl.exe -d Ubuntu").unwrap();
        assert_eq!(o.default_command, vec!["wsl.exe", "-d", "Ubuntu"]);
        o.set("status-right", "#(uptime) %H:%M").unwrap();
        assert_eq!(o.status_right, "#(uptime) %H:%M");
        o.set("@plugin", "demo").unwrap();
        o.set("@plugin", "other").unwrap();
        o.set("@theme", "dark").unwrap();
        o.set("@theme", "light").unwrap();
        assert_eq!(o.pending_plugins, vec!["demo", "other"]);
        assert_eq!(o.user.iter().filter(|(k, _)| k == "@theme").count(), 1);
        assert!(o.user.iter().any(|(k, v)| k == "@theme" && v == "light"));
        assert_eq!(o.get("@theme").as_deref(), Some("light"));
        assert_eq!(o.get("@missing"), None);
        assert_eq!(o.get("prefix").as_deref(), Some("C-a"));
        assert_eq!(o.get("mouse").as_deref(), Some("off"));
        for name in SHOWABLE {
            assert!(o.get(name).is_some(), "{name} is listed but not showable");
        }
        // Option names take an unambiguous prefix, like command names do.
        assert_eq!(resolve_name("sync").unwrap(), "synchronize-panes");
        assert_eq!(resolve_name("rem").unwrap(), "remain-on-exit");
        assert_eq!(resolve_name("mouse").unwrap(), "mouse", "an exact name wins over any prefix");
        assert_eq!(resolve_name("status").unwrap(), "status");
        assert_eq!(resolve_name("@theme").unwrap(), "@theme", "user options are never expanded");
        assert_eq!(resolve_name("nonsense").unwrap(), "nonsense", "unknown names pass through to the caller");
        let amb = resolve_name("mon").unwrap_err();
        assert!(amb.contains("ambiguous") && amb.contains("monitor-silence"), "{amb}");
        // A name that is a prefix of everything is not an abbreviation, and
        // a long list of candidates is cut short.
        assert_eq!(resolve_name("").unwrap(), "");
        assert_eq!(resolve_name("-").unwrap(), "-");
        assert_eq!(resolve_name("s-").unwrap(), "s-");
        let many = resolve_name("s").unwrap_err();
        assert!(many.contains("and 11 more"), "{many}");
        assert!(many.matches(", ").count() <= 4, "{many}");
        assert!(resolve_name("vis").is_err(), "visual-bell and visual-activity are both there");
        // Each dash-separated word may be abbreviated too.
        assert_eq!(resolve_name("mon-act").unwrap(), "monitor-activity");
        assert_eq!(resolve_name("w-s-f").unwrap(), "window-status-format");
        assert_eq!(resolve_name("s-r").unwrap(), "status-right", "status-right-length has one word more");
        assert_eq!(resolve_name("m-b").unwrap(), "monitor-bell");
        let amb2 = resolve_name("s-p").unwrap_err();
        assert!(amb2.contains("status-position") && amb2.contains("synchronize-panes"), "{amb2}");
        o.set("mon-sil", "30").unwrap();
        assert_eq!(o.monitor_silence, 30);
        assert_eq!(o.get("mon-sil").as_deref(), Some("30"), "show takes the same abbreviation");

        // No value flips an on/off option, and only an on/off option.
        let before = o.mouse;
        o.set("mouse", "").unwrap();
        assert_eq!(o.mouse, !before);
        o.set("mou", "").unwrap();
        assert_eq!(o.mouse, before, "twice is back where it started");
        o.set("monitor-activity", "").unwrap();
        assert!(o.monitor_activity, "off by default, so one flip turns it on");
        assert!(o.set("history-limit", "").is_err(), "a number still needs a value");
        assert!(o.set("nonsense", "1").is_err());
        assert!(o.set("mouse", "maybe").is_err());
        // The prefix's panel: on, half a second; its delay 0 to ten seconds;
        // the new names leave `prefix` itself as it was.
        let d = Options::default();
        assert!(d.prefix_hint);
        assert_eq!(d.get("prefix-hint-delay").as_deref(), Some("500"));
        assert_eq!(resolve_name("prefix").unwrap(), "prefix");
        assert_eq!(resolve_name("prefix-hint").unwrap(), "prefix-hint");
        assert_eq!(resolve_name("pre-h-d").unwrap(), "prefix-hint-delay");
        assert!(o.set("prefix-hint-delay", "0").is_ok() && o.set("prefix-hint-delay", "10000").is_ok());
        for bad in ["10001", "-1", "soon"] {
            assert!(o.set("prefix-hint-delay", bad).unwrap_err().contains("0 to 10000"), "{bad}");
        }
        o.set("prefix-hint", "").unwrap();
        assert_eq!(o.get("prefix-hint").as_deref(), Some("off"), "on/off: no value flips it");
        // An animation has an end: at most ten seconds.
        assert!(o.set("animation-time", "10000").is_ok() && o.set("animation-time", "0").is_ok());
        for bad in ["10001", "18446744073709551615", "-1", "fast"] {
            let e = o.set("animation-time", bad).unwrap_err();
            assert!(e.contains("0 to 10000"), "{bad}: {e}");
        }
        assert_eq!(o.get("animation-time").as_deref(), Some("0"), "a refused value leaves the old one");
        assert!(o.set("history-limit", "x").is_err());
        assert_eq!(o.prefix.to_string(), "C-a");
    }

    /// tmux's `clock-mode-style` and `clock-mode-colour`, and keepane's
    /// `clock-mode-info`: set, shown back, refused when wrong.
    #[test]
    fn the_clock_options_read_back() {
        let mut o = Options::default();
        assert_eq!(
            (
                o.get("clock-mode-style").as_deref(),
                o.get("clock-mode-colour").as_deref(),
                o.get("clock-mode-info").as_deref()
            ),
            (Some("24"), Some("default"), Some("on"))
        );
        o.set("clock-mode-style", "12").unwrap();
        o.set("clock-mode-colour", "red").unwrap();
        o.set("clock-mode-info", "off").unwrap();
        // Other places: by IANA name in any case, or a city alone.
        o.set("clock-mode-zones", "asia/shanghai, Los Angeles,tokyo").unwrap();
        assert_eq!(o.get("clock-mode-zones").as_deref(), Some("Asia/Shanghai,America/Los_Angeles,Asia/Tokyo"));
        for (bad, says) in [
            ("Nowhere/City", "no time zone 'Nowhere/City'"),
            ("Eastern", "could be "),
            ("a,b,c,d,e,f,g,h,i", "no time zone 'a'"),
        ] {
            let e = o.set("clock-mode-zones", bad).unwrap_err();
            assert!(e.contains(says), "{bad}: {e}");
        }
        let nine = "UTC,Asia/Tokyo,Asia/Shanghai,Europe/London,Europe/Paris,America/New_York,America/Chicago,America/Denver,America/Los_Angeles";
        assert_eq!(o.set("clock-mode-zones", nine).unwrap_err(), "clock-mode-zones: 8 at most");
        assert_eq!(o.get("clock-mode-zones").as_deref(), Some("Asia/Shanghai,America/Los_Angeles,Asia/Tokyo"), "kept");
        o.set("clock-mode-zones", "").unwrap();
        assert_eq!(o.get("clock-mode-zones").as_deref(), Some(""));
        assert_eq!((o.clock_mode_style, o.clock_mode_colour, o.clock_mode_info), (12, Some(Color::Idx(1)), false));
        assert_eq!(o.get("clock-mode-colour").as_deref(), Some("red"));
        o.set("clock-mode-colour", "default").unwrap();
        assert_eq!(o.clock_mode_colour, None, "back to the active border's");
        assert!(o.set("clock-mode-style", "13").unwrap_err().contains("12 or 24"));
        assert!(o.set("clock-mode-colour", "nocolour").is_err());
        assert_eq!(option_values("clock-mode-style"), ["12", "24"]);
        // What moves under it: one at random by default, each in turn, one
        // of them, or none; every kind by its name.
        assert_eq!(o.get("clock-mode-animation").as_deref(), Some("random"));
        let kinds = crate::server::clockanim::Kind::ALL.map(|k| k.name());
        for kind in kinds.into_iter().chain(["off", "cycle", "random"]) {
            assert!(CLOCK_ANIMATIONS.contains(&kind), "{kind}");
            o.set("clock-mode-animation", kind).unwrap();
            assert_eq!(o.get("clock-mode-animation").as_deref(), Some(kind));
        }
        assert_eq!(CLOCK_ANIMATIONS.len(), kinds.len() + 3);
        o.set("clock-mode-animation", "dino").unwrap();
        let e = o.set("clock-mode-animation", "unicorns").unwrap_err();
        assert!(
            e.contains("one of bars, bees, bonsai, cat, cycle, dino, fire, fireworks, matrix, off, owl, penguins"),
            "{e}"
        );
        assert_eq!(o.clock_mode_animation, "dino", "a refused value leaves the old one");
        // One keepane had up to 0.45 (read as random until 0.76): refused,
        // as any other value it does not have.
        o.set("clock-mode-animation", "dino").unwrap();
        assert!(o.set("clock-mode-animation", "aquarium").is_err());
        assert_eq!(o.clock_mode_animation, "dino");
        assert_eq!(option_values("clock-mode-animation"), CLOCK_ANIMATIONS);
        assert_eq!(resolve_name("clock-mode-a").as_deref(), Ok("clock-mode-animation"));
        // The characters it is drawn in: its own by default, or a set.
        assert_eq!(o.get("clock-mode-look").as_deref(), Some("plain"));
        for look in crate::server::clockanim::Look::ALL.map(|l| l.name()) {
            assert!(CLOCK_LOOKS.contains(&look), "{look}");
            o.set("clock-mode-look", look).unwrap();
            assert_eq!(o.get("clock-mode-look").as_deref(), Some(look));
        }
        assert_eq!(CLOCK_LOOKS.len(), crate::server::clockanim::Look::ALL.len());
        o.set("clock-mode-look", "dots").unwrap();
        let e = o.set("clock-mode-look", "neon").unwrap_err();
        assert!(e.contains("one of ascii, binary, blocks, dither, dots, lines, plain"), "{e}");
        assert_eq!(o.clock_mode_look, "dots", "a refused value leaves the old one");
        assert_eq!(resolve_name("clock-mode-l").as_deref(), Ok("clock-mode-look"));
        // How the time is drawn: the blocks by default, or another face.
        assert_eq!(o.get("clock-mode-face").as_deref(), Some("blocks"));
        for face in crate::server::clockface::Face::ALL.map(|f| f.name()) {
            assert!(CLOCK_FACES.contains(&face), "{face}");
            o.set("clock-mode-face", face).unwrap();
            assert_eq!(o.get("clock-mode-face").as_deref(), Some(face));
        }
        assert_eq!(CLOCK_FACES.len(), crate::server::clockface::Face::ALL.len());
        let e = o.set("clock-mode-face", "sundial").unwrap_err();
        assert!(e.contains("one of analog, blocks, segments, smooth"), "{e}");
        assert_eq!(o.clock_mode_face, "analog", "a refused value leaves the old one");
        assert_eq!(option_values("clock-mode-face"), CLOCK_FACES);
        assert_eq!(resolve_name("clock-mode-f").as_deref(), Ok("clock-mode-face"));
        // The lines between panes: heavy by default, tmux's names.
        assert_eq!(o.get("pane-border-lines").as_deref(), Some("heavy"));
        for lines in PANE_BORDER_LINES {
            o.set("pane-border-lines", lines).unwrap();
            assert_eq!(o.get("pane-border-lines").as_deref(), Some(*lines));
        }
        let e = o.set("pane-border-lines", "number").unwrap_err();
        assert!(e.contains("one of double, heavy, simple, single"), "{e}");
        assert_eq!(o.pane_border_lines, "single", "a refused value leaves the old one");
        assert_eq!(option_values("pane-border-lines"), PANE_BORDER_LINES);
        // Frames: off by default; on, off, and a bare `set` flips it.
        assert_eq!(o.get("pane-frames").as_deref(), Some("off"));
        o.set("pane-frames", "on").unwrap();
        assert!(o.pane_frames);
        assert!(BOOLEAN.contains(&"pane-frames") && KNOWN.contains(&"pane-frames"));
    }

    #[test]
    fn status_justify_takes_both_spellings_and_the_separator_anything() {
        let mut o = Options::default();
        assert_eq!(o.status_justify, "left");
        assert_eq!(o.window_status_separator, "", "the default tabs carry their own padding");
        for (given, stored) in [
            ("centre", "centre"),
            ("center", "centre"),
            ("absolute-centre", "absolute-centre"),
            ("absolute-center", "absolute-centre"),
            (" right ", "right"),
            ("left", "left"),
        ] {
            o.set("status-justify", given).unwrap();
            assert_eq!(o.get("status-justify").as_deref(), Some(stored), "{given}");
        }
        for bad in ["", "middle", "CENTRE", "left right"] {
            let e = o.set("status-justify", bad).unwrap_err();
            assert!(e.contains("left, centre, right or absolute-centre"), "{bad}: {e}");
        }
        for sep in ["", " | ", "｜", "#[bold]x", "🙂"] {
            o.set("window-status-separator", sep).unwrap();
            assert_eq!(o.get("window-status-separator").as_deref(), Some(sep));
        }
        assert_eq!(o.set("s-j", "right").map(|_| o.status_justify.clone()).unwrap(), "right", "abbreviates");
    }

    #[test]
    fn default_terminal_is_a_name() {
        let mut o = Options::default();
        assert_eq!(o.get("default-terminal").as_deref(), Some("xterm-256color"));
        o.set("default-terminal", "screen-256color").unwrap();
        assert_eq!(o.default_terminal, "screen-256color");
        for bad in ["", "  ", "xterm 256"] {
            assert!(o.set("default-terminal", bad).is_err(), "{bad:?}");
        }
        assert_eq!(o.default_terminal, "screen-256color", "a refused value changes nothing");
        assert!(SHOWABLE.contains(&"default-terminal") && KNOWN.contains(&"default-terminal"));
        assert!(!ACCEPTED.contains(&"default-terminal"), "it has an effect now");
    }

    #[test]
    fn window_size_takes_the_four_tmux_words() {
        let mut o = Options::default();
        assert_eq!(o.get("window-size").as_deref(), Some("latest"));
        for v in ["smallest", "largest", "manual", " latest "] {
            o.set("window-size", v).unwrap();
            assert_eq!(o.get("window-size").as_deref(), Some(v.trim()), "{v}");
        }
        for bad in ["", "Smallest", "biggest", "0"] {
            let e = o.set("window-size", bad).unwrap_err();
            assert!(e.contains("latest, smallest, largest or manual"), "{bad}: {e}");
        }
        assert!(o.set("window-si", "largest").is_ok(), "abbreviates");
        assert!(SHOWABLE.contains(&"window-size") && KNOWN.contains(&"window-size"));
    }

    #[test]
    fn save_history_all_means_everything() {
        let mut o = Options::default();
        o.set("save-history", "all").unwrap();
        assert_eq!(o.save_history, usize::MAX);
        assert_eq!(o.get("save-history").as_deref(), Some("all"), "shown as the word, not a number");
        o.set("save-hist", "20").unwrap();
        assert_eq!(o.get("save-history").as_deref(), Some("20"));
        o.set("save-history", " ALL ").unwrap();
        assert_eq!(o.save_history, usize::MAX, "case and blanks do not matter, as for on/off");
        let err = o.set("save-history", "some").unwrap_err();
        assert!(err.contains("or all"), "{err}");
        assert!(o.set("save-history", "").is_err(), "not an on/off option");
    }

    /// Each built-in theme (every one draws its panes) reads clearly: each
    /// colour text is drawn in (the panes' text, the 15 colours after black,
    /// which a light theme keeps light for what is drawn on colour) at 4.5:1
    /// or more on the panes, dimmed (`pane-dim`) or not, and on the status
    /// bar (WCAG AA), the pane borders at 3:1 on the panes.
    #[test]
    fn the_themes_that_draw_the_panes_read_clearly() {
        fn lum(c: Color) -> f64 {
            let Color::Rgb(r, g, b) = c else { panic!("an RGB colour: {c:?}") };
            let ch = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * ch(r) + 0.7152 * ch(g) + 0.0722 * ch(b)
        }
        let ratio = |a: Color, b: Color| {
            let (x, y) = (lum(a), lum(b));
            (x.max(y) + 0.05) / (x.min(y) + 0.05)
        };
        let mut checked = Vec::new();
        for (theme, _) in THEMES.iter().filter(|(t, _)| *t != "terminal") {
            let mut o = Options::default();
            o.set("theme", theme).unwrap();
            // Every built-in theme but `terminal` draws the panes in colours of its own.
            assert!(
                !o.pane_colours.is_empty() && o.window_bg != Color::Default,
                "{theme} leaves the panes to the terminal"
            );
            let (pane, bar) = (o.window_bg, o.status_bg);
            let text: Vec<(String, Color)> =
                [("text".to_string(), o.window_fg), ("the bar's text".to_string(), o.status_fg)]
                    .into_iter()
                    .chain(o.pane_colours.iter().enumerate().skip(1).map(|(i, c)| (format!("colour {i}"), *c)))
                    .collect();
            // `pane-dim`: the panes the keys are not in, a shade darker.
            let dim = crate::server::render::dimmed(pane).unwrap();
            for (name, c) in text {
                assert!(ratio(c, pane) >= 4.5, "{theme}: {name} on the panes: {:.2}:1", ratio(c, pane));
                assert!(ratio(c, dim) >= 4.5, "{theme}: {name} on a dimmed pane: {:.2}:1", ratio(c, dim));
                assert!(ratio(c, bar) >= 4.5, "{theme}: {name} on the bar: {:.2}:1", ratio(c, bar));
            }
            // The key hint rows (render.rs `HINT_BAR`): their text white,
            // keys yellow and notes bright white, on black.
            let p = &o.pane_colours;
            for (name, c) in [("white", p[7]), ("yellow", p[3]), ("bright white", p[15])] {
                assert!(ratio(c, p[0]) >= 4.5, "{theme}: {name} on black (a hint row): {:.2}:1", ratio(c, p[0]));
            }
            // The picked line (`mode-style`, ink on `@pick`): its text at 4.5:1,
            // its ground a tint the eye finds on the panes; the copy-mode
            // block (its colours swapped) the same.
            let picked = o.ui().mode;
            assert!(
                ratio(picked.fg, picked.bg) >= 4.5,
                "{theme}: the picked line: {:.2}:1",
                ratio(picked.fg, picked.bg)
            );
            assert!(ratio(picked.bg, pane) >= 1.1, "{theme}: the picked line's ground on the panes");
            let border = ratio(o.pane_border_fg, pane);
            assert!(border >= 3.0, "{theme}: the border: {border:.2}:1");
            assert!(ratio(o.pane_border_active_fg, pane) >= 3.0, "{theme}: the active border");
            // The status line's own runs (`#[fg=…,bg=…]`), each on its block or on the bar.
            let on_bar = crate::server::render::Style::colors(o.status_fg, bar);
            // The text on the panes' borders (`pane-border-status`), where a
            // theme shows it: on the panes' ground.
            let on_panes = crate::server::render::Style::colors(o.pane_border_fg, pane);
            let mut formats = vec![
                (&o.status_left, on_bar),
                (&o.window_status_format, on_bar),
                (&o.window_status_current_format, on_bar),
                (&o.status_right, on_bar),
            ];
            if o.pane_border_status != "off" {
                formats.push((&o.pane_border_format, on_panes));
            }
            let mut runs = 0;
            for (f, base) in formats {
                for (spec, after) in f.split("#[").skip(1).filter_map(|s| s.split_once(']')) {
                    if !spec.contains("fg=") {
                        continue;
                    }
                    // A run of shading blocks (`▓▒░`) is a shape, not text.
                    // (Up to the next format, or the end of a branch.)
                    let drawn: String = after.chars().take_while(|c| !matches!(c, '#' | ',' | '}')).collect();
                    let shading = |c: char| ('\u{2580}'..='\u{259f}').contains(&c) || c.is_whitespace();
                    if !drawn.trim().is_empty() && drawn.chars().all(shading) {
                        continue;
                    }
                    let s = crate::format::style_from_spec(spec, base);
                    assert!(
                        ratio(s.fg, s.bg) >= 4.5,
                        "{theme}: #[{spec}] (no bg: the bar's): {:.2}:1",
                        ratio(s.fg, s.bg)
                    );
                    runs += 1;
                }
            }
            checked.push((*theme, runs));
        }
        // Every coloured run of each status line checked.
        assert_eq!(
            checked,
            [
                ("paper-dark", 10),
                ("paper", 10),
                ("tokyo-night", 13),
                ("tokyo-day", 13),
                ("nord", 13),
                ("gruvbox-dark", 13),
                ("catppuccin-mocha", 13),
                ("dracula", 13),
                ("prism", 11),
                ("citrus", 11),
                ("aurora", 11),
                ("synth-day", 11),
                ("y2k-sky", 18),
                ("y2k-candy", 18),
                ("y2k-goth", 18),
                ("y2k-netcafe", 18)
            ]
        );
    }

    /// The built-in themes set the same options, so one replaces another
    /// whole: tokyo-day and back is the default look again.
    #[test]
    fn a_theme_replaces_the_other_whole() {
        let names = |t: &str| theme_settings(t).unwrap().into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        let first = names(THEMES[0].1);
        for (name, text) in THEMES {
            let other: Vec<String> = names(text).into_iter().filter(|n| !first.contains(n)).collect();
            assert!(other.is_empty(), "{name} sets options paper-dark does not: {other:?}");
        }
        // paper-dark sets the shapes too, so every theme puts them back.
        for shape in THEME_SHAPES {
            assert!(first.iter().any(|n| n == shape), "paper-dark sets {shape}");
        }
        assert_eq!(THEMES.iter().map(|(n, _)| *n).collect::<Vec<_>>(), THEME_NAMES);
        let default = Options::default();
        assert_eq!(default.get("theme").as_deref(), Some("paper-dark"));
        let mut o = Options::default();
        o.set("theme", "tokyo-day").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("tokyo-day"));
        assert_eq!((o.window_fg, o.window_bg), (Color::Rgb(0x33, 0x58, 0xb0), Color::Rgb(0xe1, 0xe2, 0xe7)));
        assert_eq!(o.pane_colours.len(), 16);
        assert_ne!(o.get("status-right"), default.get("status-right"));
        // tokyo-night draws the panes too (since 0.97, like every built-in theme).
        o.set("theme", "tokyo-night").unwrap();
        assert_eq!((o.window_bg, o.pane_colours.len()), (Color::Rgb(0x1a, 0x1b, 0x26), 16));
        o.set("theme", "paper").unwrap();
        assert_eq!((o.window_fg, o.window_bg), (Color::Rgb(0x33, 0x30, 0x2a), Color::Rgb(0xf0, 0xe7, 0xd2)));
        o.set("theme", "paper-dark").unwrap();
        for n in first.iter().map(String::as_str).chain(["theme"]) {
            assert_eq!(o.get(n), default.get(n), "{n} after tokyo-day, tokyo-night, paper and back");
        }
        // No such theme: an error, and nothing changed.
        let before = o.get("status-style");
        assert!(o.set("theme", "solarized").unwrap_err().contains("tokyo-day"));
        assert_eq!((o.get("status-style"), o.get("theme").as_deref()), (before, Some("paper-dark")));
        // A theme's option set some other way (a file, by hand, abbreviated):
        // the look is no built-in theme's, and says so.
        o.set("status-sty", "bg=red").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("custom"));
        o.set("theme", "tokyo-day").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("tokyo-day"));
        // An option no theme sets leaves it.
        o.set("mouse", "off").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("tokyo-day"));
        for (name, value) in theme_settings(include_str!("../themes/nord.conf")).unwrap() {
            o.set(&name, &value).unwrap();
        }
        assert_eq!(o.get("theme").as_deref(), Some("custom"));
    }

    /// The shapes: a theme's until set some other way; then the person's,
    /// through every theme, the look still the theme's; `set -u` gives one
    /// back to the theme whose look is on.
    #[test]
    fn a_shape_set_by_hand_stays_through_themes() {
        let shapes = |o: &Options| THEME_SHAPES.iter().map(|n| o.get(n).unwrap()).collect::<Vec<_>>();
        let default = Options::default();
        // A theme that sets none of them: paper-dark's.
        let mut o = Options::default();
        o.set("theme", "nord").unwrap();
        assert_eq!(shapes(&o), shapes(&default));
        // One that does (the person's own), then one that does not: back to
        // paper-dark's.
        let dir = std::env::temp_dir().join(format!("keepane-shapes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("shaped.conf"), "set -g pane-border-lines double\nset -g status-justify centre\n")
            .unwrap();
        o.set("theme-path", &dir.to_string_lossy()).unwrap();
        o.set("theme", "shaped").unwrap();
        assert_eq!(o.get("pane-border-lines").as_deref(), Some("double"));
        assert!(o.own_shapes.is_empty(), "a theme's, not the person's");
        o.set("theme", "nord").unwrap();
        assert_eq!(shapes(&o), shapes(&default), "nord replaces the shaped one whole");
        // By hand: the person's, the look still nord's.
        o.set("pane-border-lines", "simple").unwrap();
        o.set("status-just", "right").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("nord"));
        o.set("theme", "shaped").unwrap();
        assert_eq!(
            (o.get("pane-border-lines").as_deref(), o.get("status-justify").as_deref()),
            (Some("simple"), Some("right"))
        );
        // Given back: the theme's again, and the next theme's after.
        o.give_shape_back("pane-border-lines").unwrap();
        assert_eq!(o.get("pane-border-lines").as_deref(), Some("double"));
        o.set("theme", "nord").unwrap();
        assert_eq!(o.get("pane-border-lines").as_deref(), Some("heavy"));
        assert_eq!(o.get("status-justify").as_deref(), Some("right"), "still the person's");
        // Before any theme: the default's.
        let mut fresh = Options::default();
        fresh.set("pane-border-lines", "double").unwrap();
        fresh.give_shape_back("pane-border-lines").unwrap();
        assert_eq!((fresh.get("pane-border-lines").as_deref(), fresh.own_shapes.len()), (Some("heavy"), 0));
        assert!(fresh.give_shape_back("mouse").is_err());
        // A colour set by hand still makes the look custom.
        o.set("status-style", "bg=red").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("custom"));
        // ... and `set -u` of a shape then still knows whose look it is.
        o.set("pane-border-lines", "simple").unwrap();
        o.give_shape_back("pane-border-lines").unwrap();
        assert_eq!(o.get("pane-border-lines").as_deref(), Some("heavy"), "nord's");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every theme file in themes/ reads and sets, and after tokyo-day each
    /// but the three that draw the panes themselves gives the panes back to
    /// the terminal.
    #[test]
    fn every_theme_file_sets_and_gives_the_panes_back() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let mut seen = 0;
        for f in std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            let text = std::fs::read_to_string(&f).unwrap();
            let mut o = Options::default();
            o.set("theme", "tokyo-day").unwrap();
            for (name, value) in theme_settings(&text).unwrap_or_else(|e| panic!("{}: {e}", f.display())) {
                o.set(&name, &value).unwrap_or_else(|e| panic!("{}: {name}: {e}", f.display()));
            }
            // Every built-in theme but terminal draws the panes; plain.conf
            // (tmux's look) and terminal.conf give them back.
            let own = !f.ends_with("plain.conf") && !f.ends_with("terminal.conf");
            assert_eq!(
                o.window_bg == Color::Default && o.pane_colours.is_empty(),
                !own,
                "{} draws the panes itself or gives them back",
                f.display()
            );
            seen += 1;
        }
        assert_eq!(seen, 18);
    }

    /// `terminal` leaves every colour to the terminal: the panes its default
    /// text and background (a translucent window shows through: a terminal
    /// paints no background where a cell has its default one), its own 16
    /// colours untouched, and only those 16 by name elsewhere.
    #[test]
    fn the_terminal_theme_leaves_every_colour_to_the_terminal() {
        let mut o = Options::default();
        o.set("theme", "terminal").unwrap();
        assert_eq!(o.get("theme").as_deref(), Some("terminal"));
        assert_eq!((o.window_fg, o.window_bg), (Color::Default, Color::Default));
        assert!(o.pane_colours.is_empty(), "the terminal's own palette");
        assert_eq!((o.status_fg, o.status_bg), (Color::Default, Color::Default));
        assert_eq!((o.pane_border_fg, o.pane_border_active_fg), (Color::Idx(8), Color::Idx(2)));
        // The picked line: black on the terminal's green.
        assert_eq!(o.ui().mode.bg, Color::Idx(2));
        // No colour given as RGB anywhere it sets.
        for (name, value) in theme_settings(include_str!("../themes/terminal.conf")).unwrap() {
            let rgb = value.match_indices('#').any(|(i, _)| {
                let after: Vec<char> = value[i + 1..].chars().take(6).collect();
                after.len() == 6 && after.iter().all(char::is_ascii_hexdigit)
            });
            assert!(!rgb, "{name} gives an RGB colour: {value}");
        }
        // And from it, another theme replaces it whole, and back.
        o.set("theme", "paper-dark").unwrap();
        assert_ne!(o.window_bg, Color::Default);
        o.set("theme", "terminal").unwrap();
        assert_eq!(o.window_bg, Color::Default);
    }

    #[test]
    fn pane_colours_are_sixteen_or_none() {
        let mut o = Options::default();
        assert!(o.get("pane-colours").unwrap().starts_with("#393a34 #dc696c "), "paper-dark's");
        let fifteen = vec!["red"; 15].join(" ");
        assert!(o.set("pane-colours", &fifteen).unwrap_err().contains("16"));
        let sixteen = format!("{fifteen},#112233");
        o.set("pane-colours", &sixteen).unwrap();
        assert_eq!(o.pane_colours[0], Color::Idx(1));
        assert_eq!(o.pane_colours[15], Color::Rgb(0x11, 0x22, 0x33));
        assert!(o.get("pane-colours").unwrap().ends_with("#112233"));
        o.set("pane-colours", "").unwrap();
        assert!(o.pane_colours.is_empty());
        assert_eq!(o.get("pane-colours").as_deref(), Some(""));
        // A part given changes that part, the other stays.
        o.set("window-style", "bg=#ffffff").unwrap();
        assert_eq!(o.get("window-style").as_deref(), Some("fg=#cecabe,bg=#ffffff"));
        o.set("window-style", "default").unwrap();
        assert_eq!((o.window_fg, o.window_bg), (Color::Default, Color::Default));
    }

    /// themes/paper-dark.conf is the built-in look written out: every
    /// option it sets comes out the same as the default.
    #[test]
    fn the_paper_dark_theme_is_the_default_look() {
        let theme = include_str!("../themes/paper-dark.conf");
        let mut o = Options::default();
        let mut set = Vec::new();
        for line in theme.lines() {
            if let Ok(Some(crate::command::Cmd::SetOption { name, value, append: false, .. })) =
                crate::command::parse_line(line)
            {
                o.set(&name, &value).unwrap_or_else(|e| panic!("{line}: {e}"));
                set.push(name);
            }
        }
        assert!(set.len() >= 9, "the theme sets the look: {set:?}");
        let default = Options::default();
        for name in &set {
            assert_eq!(o.get(name), default.get(name), "{name} differs from the default");
        }
    }

    /// keepane's own config only: not tmux's (`import-config` brings that
    /// over when asked), nor one under keepane's old name (wmux, up to
    /// 0.13.1; read until 0.76).
    #[test]
    fn only_keepanes_own_config_counts() {
        let paths: Vec<String> = config_paths()
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .filter(|n| n.ends_with(".conf"))
            .collect();
        assert!(paths.iter().any(|p| p == ".keepane.conf"), "{paths:?}");
        assert!(paths.iter().all(|p| p == ".keepane.conf" || p == "keepane.conf"), "{paths:?}");
    }
    /// The groups hold every built-in theme once, in the order of
    /// THEME_NAMES and THEMES; a name not built in is the user's own. A
    /// swatch is the theme's own colours, none for the terminal's.
    #[test]
    fn every_theme_is_in_one_group_in_order() {
        let grouped: Vec<&str> = THEME_GROUPS.iter().flat_map(|(_, _, names)| names.iter().copied()).collect();
        assert_eq!(grouped, THEME_NAMES);
        assert_eq!(THEMES.iter().map(|(n, _)| *n).collect::<Vec<_>>(), THEME_NAMES);
        assert_eq!(THEME_GROUPS.last().map(|g| (g.0, g.2.len())), Some(("own", 0)));
        assert_eq!(theme_group("y2k-goth"), ("y2k", "Y2K"));
        assert_eq!(theme_group("mine").0, "own");
        let o = Options::default();
        let s = |n: &str| o.theme_swatch(n).unwrap();
        assert_eq!(s("paper-dark"), [Some("#171716".into()), Some("#121212".into()), Some("#dd625e".into()), None]);
        assert_eq!(s("terminal")[0], None, "the terminal's own paper");
        assert!(s("prism")[3].is_some(), "two accents");
        assert_eq!(o.theme_swatch("no-such"), None);
    }
}
