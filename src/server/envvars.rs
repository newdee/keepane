//! The environment `set-environment` gives every pane. A new pane gets the
//! table when it starts. A shell already at its prompt takes each change at
//! its next prompt, through keepane's prompt hook reading a script written
//! here, so what it runs from then on has it; a program already running
//! keeps the environment it started with, as no process can change
//! another's. The table outlives the server: it is saved beside the
//! sessions, and read back at start after the config (which wins).

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::render::Style;
use super::{Outcome, PaneId, Server};
use crate::format::Segment;
use vt100::Color;

/// What the scripts tell the shells: the last change to each name.
pub(super) struct EnvState {
    /// The number of the last change. A pane starts knowing the changes up
    /// to it (`KEEPANE_ENV_SEQ`). It starts at the server's start time in
    /// milliseconds, so what a script left by an earlier server says is
    /// older than any pane of this one.
    seq: u64,
    /// Each name's last change, the table's (no pane) and each pane's own
    /// (`set-environment -t`): its number, and the value (none: unset).
    changes: Vec<(Option<PaneId>, String, u64, Option<String>)>,
    /// Where the scripts go: every place a pane was told of (the sessions
    /// directory can change while panes run).
    stems: RefCell<Vec<PathBuf>>,
    /// The saved table has been read back. Until then (the config at
    /// start) nothing is saved over it.
    loaded: bool,
    /// The names `set-environment -u` took away: no new pane gets them,
    /// even one the server itself was started with (its own environment
    /// is what a new process starts from).
    pub(super) unset: Vec<String>,
}

impl Default for EnvState {
    fn default() -> Self {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        EnvState {
            seq: now.as_millis() as u64,
            changes: Vec::new(),
            stems: RefCell::new(Vec::new()),
            loaded: false,
            unset: Vec::new(),
        }
    }
}

/// Which shells take a change: every pane's but those with a value of their
/// own for the name (which wins), or one pane's (its own value).
#[derive(Clone, Debug, PartialEq)]
enum Who {
    Every { but: Vec<PaneId> },
    Pane(PaneId),
}

/// One change as the scripts say it: who takes it, the name, its number,
/// and the value (none: unset).
#[derive(Clone, Debug, PartialEq)]
struct Line {
    who: Who,
    name: String,
    n: u64,
    value: Option<String>,
}

/// Whether a variable looks like a secret: a word of its name says so (a
/// word: `KEYBOARD` is none), or its value starts as a service's key does,
/// or is an address with a password in it. A guess, for a warning and for
/// what is written down of a command: a name it misses is kept as any is.
pub(crate) fn looks_secret(name: &str, value: &str) -> bool {
    const WORDS: &[&str] =
        &["KEY", "KEYS", "APIKEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASS", "CREDENTIAL", "CREDENTIALS"];
    // A key's start, and the shortest a key that starts so is.
    const STARTS: &[&str] = &[
        "sk-",
        "sk_live_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "github_pat_",
        "glpat-",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "AIza",
        "hf_",
    ];
    const KEY_LEN: usize = 16;
    let upper = name.to_ascii_uppercase();
    if upper.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| WORDS.contains(&w)) {
        return true;
    }
    if value.len() >= KEY_LEN && STARTS.iter().any(|s| value.starts_with(s)) {
        return true;
    }
    // `scheme://user:password@host/...`
    value.split_once("://").is_some_and(|(_, rest)| {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        authority.rsplit_once('@').is_some_and(|(user, _)| user.contains(':'))
    })
}

/// What a command that set `name` to a secret-looking value says: it is
/// kept, as plain text, where.
pub(super) fn secret_warning(name: &str, file: &Path) -> String {
    format!(
        "{name} looks like a secret: it is kept as plain text in {}; \
         to keep it out of files, set it in your shell's startup file or a password manager instead",
        file.display()
    )
}

/// `-e`'s `NAME=value`s as a pane's own environment: each name once, with
/// its last value.
pub(super) fn own_env(pairs: &[(String, String)]) -> Vec<super::pane::EnvVar> {
    let mut env: Vec<super::pane::EnvVar> = Vec::new();
    for (k, v) in pairs {
        env.retain(|(n, _)| !same_name(n, k));
        env.push((k.clone(), Some(v.clone())));
    }
    env
}

/// Write `text` to `path` so that only its owner may read it: on Unix the
/// file is 0600; on Windows it takes its folder's permissions, which under
/// the user's own profile (where keepane keeps its files) are the user's.
pub(crate) fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
        // A file left from before (`mode` is for a new one only).
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        f.write_all(text.as_bytes())
    }
    #[cfg(not(unix))]
    std::fs::write(path, text)
}

/// Whether two names are one variable: on Windows any case is.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) { a.eq_ignore_ascii_case(b) } else { a == b }
}

/// `WSLENV` for a pane: what it held, then each of `names` not in it yet,
/// so that a `wsl.exe` the pane runs passes them into WSL: keepane's own
/// (its paths translated, `/p`) and `set-environment`'s. `PATH` is WSL's to
/// make; `WSLENV` itself, and a name `WSLENV` cannot hold, stay out.
#[cfg(windows)]
pub(super) fn wslenv(base: &str, names: &[String]) -> String {
    let mut out: Vec<String> = base.split(':').filter(|s| !s.is_empty()).map(String::from).collect();
    for n in names {
        let listed = out.iter().any(|e| e.split('/').next().is_some_and(|k| k.eq_ignore_ascii_case(n)));
        if listed || n.eq_ignore_ascii_case("PATH") || n.eq_ignore_ascii_case("WSLENV") || n.contains([':', '/']) {
            continue;
        }
        let path = matches!(n.as_str(), "KEEPANE_ENV_FILE" | "KEEPANE_WSL_START");
        out.push(if path { format!("{n}/p") } else { n.clone() });
    }
    out.join(":")
}

/// `stem` and an extension after it (a socket name may have dots of its own).
fn with_ext(stem: &Path, ext: &str) -> PathBuf {
    let mut s = OsString::from(stem.as_os_str());
    s.push(ext);
    PathBuf::from(s)
}

/// The PowerShell script: each change a shell has not had yet, that is
/// its pane's to take.
fn ps_script(changes: &[Line], seq: u64) -> String {
    // In single quotes PowerShell ends a string at any of these, so each is
    // doubled.
    let quote = |s: &str| {
        let mut q = String::from("'");
        for c in s.chars() {
            if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                q.push(c);
            }
            q.push(c);
        }
        q.push('\'');
        q
    };
    let mut out = String::from(
        "# keepane: set-environment's changes, read by the prompt hook. Do not edit.\n\
         $__keepane_s = [int64]0; [void][int64]::TryParse(\"$env:KEEPANE_ENV_SEQ\", [ref]$__keepane_s)\n",
    );
    for Line { who, name, n, value } in changes {
        let what = match value {
            Some(v) => {
                let name: String = name
                    .chars()
                    .flat_map(|c| if matches!(c, '{' | '}' | '`') { vec!['`', c] } else { vec![c] })
                    .collect();
                format!("${{env:{name}}} = {}", quote(v))
            }
            None => format!("Remove-Item -LiteralPath {} -ErrorAction Ignore", quote(&format!("Env:{name}"))),
        };
        let whose = match who {
            Who::Pane(p) => format!(" -and $env:KEEPANE_PANE -eq '{p}'"),
            Who::Every { but } if but.is_empty() => String::new(),
            Who::Every { but } => {
                let but: Vec<String> = but.iter().map(|p| format!("'{p}'")).collect();
                format!(" -and @({}) -notcontains $env:KEEPANE_PANE", but.join(","))
            }
        };
        out.push_str(&format!("if ($__keepane_s -lt {n}{whose}) {{ {what} }}\n"));
    }
    out.push_str(&format!("if ($__keepane_s -lt {seq}) {{ $env:KEEPANE_ENV_SEQ = '{seq}' }}\n"));
    out.push_str("Remove-Variable __keepane_s\n");
    out
}

/// The POSIX shell script (bash, zsh): the same. A name a shell cannot
/// export is left out.
fn sh_script(changes: &[Line], seq: u64) -> String {
    let mut out = String::from(
        "# keepane: set-environment's changes, read by the prompt hook. Do not edit.\n\
         __keepane_s=${KEEPANE_ENV_SEQ:-0}\n\
         case $__keepane_s in ''|*[!0-9]*) __keepane_s=0 ;; esac\n",
    );
    for Line { who, name, n, value } in changes {
        if !sh_name(name) {
            out.push_str(&format!("# {}: not a name a shell can export\n", name.replace('\n', " ")));
            continue;
        }
        let what = match value {
            Some(v) => format!("export {name}='{}'", v.replace('\'', "'\\''")),
            None => format!("unset {name}"),
        };
        let whose: String = match who {
            Who::Pane(p) => format!(" && [ \"$KEEPANE_PANE\" = {p} ]"),
            Who::Every { but } => but.iter().map(|p| format!(" && [ \"$KEEPANE_PANE\" != {p} ]")).collect(),
        };
        out.push_str(&format!("if [ \"$__keepane_s\" -lt {n} ]{whose}; then {what}; fi\n"));
    }
    out.push_str(&format!("if [ \"$__keepane_s\" -lt {seq} ]; then export KEEPANE_ENV_SEQ={seq}; fi\n"));
    out.push_str("unset __keepane_s\n");
    out
}

/// fish's script: the same, in fish.
fn fish_script(changes: &[Line], seq: u64) -> String {
    let mut out = String::from(
        "# keepane: set-environment's changes, read by the prompt hook. Do not edit.\n\
         set -l __keepane_s 0\n\
         string match -qr '^[0-9]+$' -- \"$KEEPANE_ENV_SEQ\"; and set __keepane_s $KEEPANE_ENV_SEQ\n",
    );
    for Line { who, name, n, value } in changes {
        if !sh_name(name) {
            out.push_str(&format!("# {}: not a name a shell can export\n", name.replace('\n', " ")));
            continue;
        }
        let what = match value {
            Some(v) => format!("set -gx {name} {}", super::actor::fish_quote(v)),
            None => format!("set -e -g {name}"),
        };
        let whose: String = match who {
            Who::Pane(p) => format!("; and test \"$KEEPANE_PANE\" = {p}"),
            Who::Every { but } => but.iter().map(|p| format!("; and test \"$KEEPANE_PANE\" != {p}")).collect(),
        };
        out.push_str(&format!("if test $__keepane_s -lt {n}{whose}; {what}; end\n"));
    }
    out.push_str(&format!("if test $__keepane_s -lt {seq}; set -gx KEEPANE_ENV_SEQ {seq}; end\n"));
    out
}

/// A name a POSIX shell (and fish) can export.
fn sh_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Write `text` to `path` whole: through a file beside it, renamed over
/// it, so a shell never reads half of it; straight in when the rename is
/// refused (a shell holding the old one open). Only its owner reads it:
/// the values are in it.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let tmp = with_ext(path, ".tmp");
    write_private(&tmp, text)?;
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        write_private(path, text)?;
    }
    Ok(())
}

impl Server {
    /// A command's outcome with a warning (`set-environment`'s, `-e`'s)
    /// said too: in the log and `show-messages` (a session attached at once
    /// has no reply to say it in), and the reply when there was none.
    pub(super) fn with_warning(&mut self, out: Outcome, warning: Option<String>) -> Outcome {
        let Some(w) = warning else { return out };
        log::warn!("{w}");
        self.note_message(&w);
        match out {
            Outcome::Ok => Outcome::Text(w),
            other => other,
        }
    }

    /// `set-environment`: `value` none unsets the name.
    /// What it says back: a warning when the value looks like a secret.
    pub(super) fn set_environment(&mut self, name: String, value: Option<String>) -> Option<String> {
        self.env.retain(|(k, _)| !same_name(k, &name));
        self.env_state.unset.retain(|k| !same_name(k, &name));
        match &value {
            Some(v) => self.env.push((name.clone(), v.clone())),
            None => self.env_state.unset.push(name.clone()),
        }
        let secret = value.as_deref().is_some_and(|v| looks_secret(&name, v));
        let warning = secret.then(|| secret_warning(&name, &with_ext(&self.env_stem(), ".json")));
        self.note_change(None, name, value);
        self.save_environment();
        warning
    }

    /// `set-environment -t` (and `-e` where a pane was made): pane `pid`'s
    /// own value of `name`, or the name taken away in it. Its shell takes
    /// it at its next prompt, as it does the table's; it is saved with the
    /// pane. What it says back: a warning when the value looks like a secret.
    pub(super) fn set_pane_environment(
        &mut self,
        pid: PaneId,
        name: String,
        value: Option<String>,
    ) -> Result<Option<String>, String> {
        let p = self.find_pane_mut(pid).ok_or("no such pane")?;
        if p.remote.is_some() {
            return Err(format!("%{pid} is a pane of another machine: only that machine can set its environment"));
        }
        p.own_env.retain(|(k, _)| !same_name(k, &name));
        p.own_env.push((name.clone(), value.clone()));
        let pair = value.clone().map(|v| [(name.clone(), v)]);
        let warning = pair.and_then(|pair| self.own_env_warning(pid, &pair));
        self.note_change(Some(pid), name, value);
        self.autosave_changed();
        Ok(warning)
    }

    /// What pane `pid` having `env` as its own says: a warning for each
    /// value that looks like a secret (saved with the pane), none for none.
    pub(super) fn own_env_warning(&self, pid: PaneId, env: &[(String, String)]) -> Option<String> {
        let file = self
            .session_of_pane(pid)
            .and_then(|sid| self.session(sid))
            .map_or_else(|| self.sessions_dir(), |s| crate::resurrect::file_for(&self.sessions_dir(), &s.name));
        let said: Vec<String> =
            env.iter().filter(|(k, v)| looks_secret(k, v)).map(|(k, _)| secret_warning(k, &file)).collect();
        (!said.is_empty()).then(|| said.join("\n"))
    }

    /// A change to the table (`pane` none) or to a pane's own: numbered,
    /// each name's (and pane's) last one only, the scripts written again.
    /// A pane gone takes its changes with it.
    fn note_change(&mut self, pane: Option<PaneId>, name: String, value: Option<String>) {
        let live = self.panes_own_env().into_iter().map(|(p, _)| p).collect::<Vec<_>>();
        let st = &mut self.env_state;
        st.seq += 1;
        st.changes.retain(|(p, k, ..)| !(*p == pane && same_name(k, &name)) && p.is_none_or(|p| live.contains(&p)));
        st.changes.push((pane, name, st.seq, value));
        self.write_env_scripts();
    }

    /// Each pane here and its own environment's names: in a window, or
    /// killed and kept for `undo-kill` (its shell still reads the scripts).
    fn panes_own_env(&self) -> Vec<(PaneId, Vec<String>)> {
        let windows = self.sessions.iter().flat_map(|s| s.windows.iter()).flat_map(|w| w.panes.iter());
        let killed = self.killed.iter().flat_map(|k| k.panes());
        windows.chain(killed).map(|p| (p.id, p.own_env.iter().map(|(k, _)| k.clone()).collect())).collect()
    }

    /// The changes as the scripts say them: one of the table's is not for
    /// a pane with a value of its own for the name.
    fn script_lines(&self) -> Vec<Line> {
        let own = self.panes_own_env();
        let lines = self.env_state.changes.iter().map(|(pane, name, n, value)| {
            let who = match pane {
                Some(p) => Who::Pane(*p),
                None => Who::Every {
                    but: own.iter().filter(|(_, ks)| ks.iter().any(|k| same_name(k, name))).map(|(p, _)| *p).collect(),
                },
            };
            Line { who, name: name.clone(), n: *n, value: value.clone() }
        });
        lines.collect()
    }

    /// What a pane is told besides the table: where its shell's hook reads
    /// the changes, and the last one it has had.
    pub(super) fn env_hook_vars(&self) -> [(String, String); 2] {
        let stem = self.env_stem();
        {
            let mut stems = self.env_state.stems.borrow_mut();
            if !stems.contains(&stem) {
                stems.push(stem.clone());
            }
        }
        [
            ("KEEPANE_ENV_FILE".into(), stem.to_string_lossy().into_owned()),
            ("KEEPANE_ENV_SEQ".into(), self.env_state.seq.to_string()),
        ]
    }

    /// This server's environment files, without their extensions: a name a
    /// socket, in the sessions directory, so servers side by side (`-L`)
    /// keep their own.
    fn env_stem(&self) -> PathBuf {
        self.sessions_dir().join("environment").join(crate::histlog::safe_name(&self.socket))
    }

    fn write_env_scripts(&self) {
        let st = &self.env_state;
        let lines = self.script_lines();
        let (ps, sh, fish) = (ps_script(&lines, st.seq), sh_script(&lines, st.seq), fish_script(&lines, st.seq));
        for stem in st.stems.borrow().iter() {
            if let Some(dir) = stem.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            for (ext, text) in [(".ps1", &ps), (".sh", &sh), (".fish", &fish)] {
                if let Err(e) = write_whole(&with_ext(stem, ext), text) {
                    log::warn!("set-environment: {}: {e}", with_ext(stem, ext).display());
                }
            }
        }
    }

    /// Save the table (once it has been read back at start).
    fn save_environment(&self) {
        if !self.env_state.loaded {
            return;
        }
        let path = with_ext(&self.env_stem(), ".json");
        let json = serde_json::json!({ "vars": self.env, "unset": self.env_state.unset });
        let saved =
            path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| write_whole(&path, &json.to_string()));
        if let Err(e) = saved {
            log::warn!("set-environment: saving {}: {e}", path.display());
        }
    }

    /// At start, after the config: the saved table, each name the config
    /// did not set itself. The scripts an earlier server left go: their
    /// changes are older than any pane to come, but only while the clock
    /// never went back.
    pub(super) fn load_environment(&mut self) {
        for ext in [".ps1", ".sh", ".fish"] {
            let _ = std::fs::remove_file(with_ext(&self.env_stem(), ext));
        }
        let path = with_ext(&self.env_stem(), ".json");
        let file: serde_json::Value =
            std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let saved: Vec<(String, String)> = serde_json::from_value(file["vars"].clone()).unwrap_or_default();
        // (A file of an older keepane has no "unset".)
        let gone: Vec<String> = serde_json::from_value(file["unset"].clone()).unwrap_or_default();
        // What the config said of a name, set or taken away, wins.
        let config: Vec<String> =
            self.env.iter().map(|(k, _)| k.clone()).chain(self.env_state.unset.iter().cloned()).collect();
        let said = |k: &str| config.iter().any(|n| same_name(n, k));
        for (k, v) in saved {
            if !said(&k) {
                self.env.push((k, v));
            }
        }
        for k in gone {
            if !said(&k) && !self.env_state.unset.iter().any(|n| same_name(n, &k)) {
                self.env_state.unset.push(k);
            }
        }
        self.env_state.loaded = true;
        self.save_environment();
    }

    /// `show-environment` for an attached client: the table and what
    /// keepane sets in every pane besides, with the values pane `pid` gets,
    /// coloured, as an overlay.
    pub(super) fn environment_overlay(&self, pid: PaneId) -> (Vec<String>, Vec<Vec<Segment>>) {
        let head = Style { bold: true, ..Style::colors(Color::Idx(3), Color::Default) };
        let name = Style { bold: true, ..Style::colors(Color::Idx(6), Color::Default) };
        let faint = Style::colors(Color::Idx(8), Color::Default);
        let plain = Style::default();
        let mut lines: Vec<Vec<Segment>> = Vec::new();
        let seg = |text: &str, style: Style| Segment { text: text.to_string(), style };
        let var = |k: &str, v: &str, note: &str| {
            let mut l = vec![seg("  ", plain), seg(k, name), seg("=", faint), seg(v, plain)];
            if !note.is_empty() {
                l.push(seg(&format!("   {note}"), faint));
            }
            l
        };
        lines.push(vec![seg("set-environment", head)]);
        lines.push(vec![seg(
            "  every new pane gets these; a shell at its prompt takes a change at its next one",
            faint,
        )]);
        if self.env.is_empty() && self.env_state.unset.is_empty() {
            lines.push(vec![seg("  (none: set-environment NAME value adds one)", faint)]);
        }
        let own = self.find_pane(pid).map(|p| p.own_env.clone()).unwrap_or_default();
        let owns = |k: &str| own.iter().any(|(n, _)| same_name(n, k));
        for (k, v) in &self.env {
            lines.push(var(k, v, if owns(k) { "(this pane's own wins here)" } else { "" }));
        }
        for k in &self.env_state.unset {
            lines.push(vec![seg("  -", faint), seg(k, name), seg("   taken away (-u): no new pane gets it", faint)]);
        }
        if !own.is_empty() {
            lines.push(Vec::new());
            lines.push(vec![seg(&format!("this pane's own (set-environment -t %{pid})"), head)]);
            lines.push(vec![seg("  over the table; kept with the pane, gone with it", faint)]);
            for (k, v) in &own {
                match v {
                    Some(v) => lines.push(var(k, v, "")),
                    None => {
                        lines.push(vec![seg("  -", faint), seg(k, name), seg("   taken away (-u) in this pane", faint)])
                    }
                }
            }
        }
        lines.push(Vec::new());
        lines.push(vec![seg("keepane sets in every pane", head)]);
        for (k, v) in self.keepane_env(pid) {
            let note = match k.as_str() {
                "KEEPANE" => "this server (its -L name)",
                "KEEPANE_PANE" => "the pane's own id",
                "PATH" => "keepane's folder in it",
                "TERM" => "default-terminal",
                "TERM_PROGRAM" | "TERM_PROGRAM_VERSION" => "keepane, which its programs draw on",
                "COLORTERM" => "keepane keeps 24-bit colour",
                "KEEPANE_GRAPHICS" => "kitty's pictures are kept (kitty-graphics)",
                "KEEPANE_ENV_FILE" => "where its shell reads set-environment's changes",
                "KEEPANE_ENV_SEQ" => "the last change its shell has had",
                _ => "",
            };
            let overridden = self.env.iter().any(|(n, _)| same_name(n, &k)) || owns(&k);
            lines.push(var(&k, &v, if overridden { "(set-environment's value wins)" } else { note }));
        }
        lines.push(vec![
            seg("  -", faint),
            seg(&super::OUTER_TERMINAL_VARS.join(" "), name),
            seg("   taken away: the terminal outside is not what panes draw on", faint),
        ]);
        let text = lines.iter().map(|l| l.iter().map(|s| s.text.as_str()).collect::<String>()).collect();
        (text, lines)
    }

    /// `show-environment -t`: pane `pid`'s own environment as `NAME=value`
    /// lines (`-NAME` for one taken away in it), or one name's.
    pub(super) fn show_pane_environment(&self, pid: PaneId, name: Option<&str>) -> Outcome {
        let Some(p) = self.find_pane(pid) else { return Outcome::Error("no such pane".into()) };
        let line = |(k, v): &super::pane::EnvVar| match v {
            Some(v) => format!("{k}={v}"),
            None => format!("-{k}"),
        };
        let lines: Vec<String> = match name {
            Some(n) => match p.own_env.iter().find(|(k, _)| same_name(k, n)) {
                Some(e) => vec![line(e)],
                None => return Outcome::Error(format!("unknown variable in %{pid}: {n}")),
            },
            None => p.own_env.iter().map(line).collect(),
        };
        if lines.is_empty() {
            return Outcome::Text(format!("no variables set in %{pid}"));
        }
        Outcome::Text(lines.join("\n"))
    }

    /// `show-environment`: the table as `NAME=value` lines, or one name.
    pub(super) fn show_environment(&self, name: Option<&str>) -> Outcome {
        let lines: Vec<String> = match name {
            Some(n) => match self.env.iter().find(|(k, _)| same_name(k, n)) {
                Some((k, v)) => vec![format!("{k}={v}")],
                None => return Outcome::Error(format!("unknown variable: {n}")),
            },
            None => self.env.iter().map(|(k, v)| format!("{k}={v}")).collect(),
        };
        if lines.is_empty() {
            return Outcome::Text("no variables set".into());
        }
        Outcome::Text(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(list: &[(&str, u64, Option<&str>)]) -> Vec<Line> {
        let every = || Who::Every { but: Vec::new() };
        list.iter()
            .map(|(k, n, v)| Line { who: every(), name: k.to_string(), n: *n, value: v.map(String::from) })
            .collect()
    }

    /// Each change goes in guarded by its number, the values quoted so the
    /// shell takes them as they are; the last number goes to the shell.
    #[test]
    fn the_scripts_quote_and_number_each_change() {
        let c = changes(&[("FOO", 5, Some("it's $HOME `x`")), ("GONE", 7, None), ("weird name", 8, Some("v"))]);
        let sh = sh_script(&c, 9);
        assert!(sh.contains("if [ \"$__keepane_s\" -lt 5 ]; then export FOO='it'\\''s $HOME `x`'; fi\n"), "{sh}");
        assert!(sh.contains("if [ \"$__keepane_s\" -lt 7 ]; then unset GONE; fi\n"), "{sh}");
        assert!(sh.contains("# weird name: not a name a shell can export\n"), "{sh}");
        assert!(sh.contains("then export KEEPANE_ENV_SEQ=9; fi\n"), "{sh}");
        let ps = ps_script(&c, 9);
        assert!(ps.contains("if ($__keepane_s -lt 5) { ${env:FOO} = 'it''s $HOME `x`' }\n"), "{ps}");
        assert!(
            ps.contains("if ($__keepane_s -lt 7) { Remove-Item -LiteralPath 'Env:GONE' -ErrorAction Ignore }\n"),
            "{ps}"
        );
        assert!(ps.contains("${env:weird name} = 'v'"), "{ps}");
        assert!(ps.contains("{ $env:KEEPANE_ENV_SEQ = '9' }\n"), "{ps}");
        let fish = fish_script(&c, 9);
        assert!(fish.contains(r"if test $__keepane_s -lt 5; set -gx FOO 'it\'s $HOME `x`'; end"), "{fish}");
        assert!(fish.contains("if test $__keepane_s -lt 7; set -e -g GONE; end\n"), "{fish}");
        assert!(fish.contains("# weird name: not a name a shell can export\n"), "{fish}");
        assert!(fish.contains("set -gx KEEPANE_ENV_SEQ 9; end\n"), "{fish}");
        // PowerShell's other single quotes are doubled too; braces in a name escaped.
        let ps = ps_script(&changes(&[("A}B", 1, Some("x\u{2019}y"))]), 1);
        assert!(ps.contains("${env:A`}B} = 'x\u{2019}\u{2019}y'"), "{ps}");
    }

    /// A secret is told by a word of its name (not a part of a word) or by
    /// how its value starts or what it holds; anything else is not one.
    #[test]
    fn secrets_are_told_by_name_or_value() {
        for (name, value) in [
            ("OPENAI_API_KEY", "x"),
            ("GITHUB_TOKEN", "x"),
            ("db-password", "x"),
            ("AWS_SECRET_ACCESS_KEY", "x"),
            ("MY_PASS", "x"),
            ("GOOGLE_APPLICATION_CREDENTIALS", "x"),
            ("Anthropic_ApiKey", "x"),
            ("HELPER", "sk-ant-0123456789abcdef"),
            ("HELPER", "ghp_0123456789abcdefABCD"),
            ("HELPER", "AKIA0123456789ABCDEF"),
            ("DATABASE_URL", "postgres://me:hunter2@db.local:5432/app"),
            ("PROXY", "http://u:p@proxy:8080"),
        ] {
            assert!(looks_secret(name, value), "{name}={value}");
        }
        for (name, value) in [
            ("KEYBOARD_LAYOUT", "us"),
            ("PASSAGE", "x"),
            ("EDITOR", "vim"),
            ("PATH", "/usr/bin"),
            ("PWD", "/home/me"),
            ("SSH_AUTH_SOCK", "/tmp/agent.1"),
            ("HELPER", "sk-short"),
            ("HOME_URL", "https://example.com/a:b@c"),
            ("MIRROR", "https://user@host/path"),
            ("EMPTY", ""),
        ] {
            assert!(!looks_secret(name, value), "{name}={value}");
        }
        let w = secret_warning("GITHUB_TOKEN", Path::new("/x/s.json"));
        assert!(w.starts_with("GITHUB_TOKEN looks like a secret") && w.contains("/x/s.json"), "{w}");
        assert!(!w.contains("ghp_"), "the value is never said: {w}");
    }

    /// `-e`'s pairs: each name once, its last value, in the order first
    /// given (on Windows any case is one name).
    #[test]
    fn own_env_keeps_each_names_last_value() {
        let pairs = |v: &[(&str, &str)]| v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        assert_eq!(own_env(&[]), Vec::new());
        let got = own_env(&pairs(&[("A", "1"), ("B", "2"), ("A", "3")]));
        assert_eq!(got, [("B".to_string(), Some("2".to_string())), ("A".to_string(), Some("3".to_string()))]);
        assert_eq!(own_env(&pairs(&[("Path", "x"), ("PATH", "y")])).len(), if cfg!(windows) { 1 } else { 2 });
        // A warning is said after a reply that had nothing; an error or an
        // attach stays; each is in show-messages.
        let mut s = server("warn", &std::env::temp_dir().join(format!("keepane-envwarn-{}", std::process::id())));
        assert!(matches!(s.with_warning(Outcome::Ok, Some("w1".into())), Outcome::Text(t) if t == "w1"));
        assert!(matches!(s.with_warning(Outcome::Ok, None), Outcome::Ok));
        assert!(matches!(s.with_warning(Outcome::Error("e".into()), Some("w2".into())), Outcome::Error(e) if e == "e"));
        assert!(matches!(s.with_warning(Outcome::Attach(4), Some("w3".into())), Outcome::Attach(4)));
        let said: Vec<&str> = s.messages.iter().filter_map(|m| m.split_once(' ').map(|(_, t)| t)).collect();
        assert_eq!(said, ["w1", "w2", "w3"]);
    }

    /// One pane's change is guarded by its id; one of the table's skips the
    /// panes with a value of their own for the name; with none, no guard.
    #[test]
    fn a_panes_change_is_guarded_by_its_id() {
        let c = vec![
            Line { who: Who::Pane(5), name: "KP_A".into(), n: 3, value: Some("own".into()) },
            Line { who: Who::Every { but: vec![5, 9] }, name: "KP_A".into(), n: 4, value: Some("table".into()) },
            Line { who: Who::Pane(5), name: "KP_B".into(), n: 6, value: None },
        ];
        let ps = ps_script(&c, 6);
        assert!(ps.contains("if ($__keepane_s -lt 3 -and $env:KEEPANE_PANE -eq '5') { ${env:KP_A} = 'own' }"), "{ps}");
        assert!(ps.contains("if ($__keepane_s -lt 4 -and @('5','9') -notcontains $env:KEEPANE_PANE) {"), "{ps}");
        let sh = sh_script(&c, 6);
        assert!(
            sh.contains("if [ \"$__keepane_s\" -lt 3 ] && [ \"$KEEPANE_PANE\" = 5 ]; then export KP_A='own'; fi"),
            "{sh}"
        );
        assert!(
            sh.contains(
                "-lt 4 ] && [ \"$KEEPANE_PANE\" != 5 ] && [ \"$KEEPANE_PANE\" != 9 ]; then export KP_A='table'"
            ),
            "{sh}"
        );
        assert!(sh.contains("[ \"$KEEPANE_PANE\" = 5 ]; then unset KP_B; fi"), "{sh}");
        let fish = fish_script(&c, 6);
        assert!(
            fish.contains("if test $__keepane_s -lt 3; and test \"$KEEPANE_PANE\" = 5; set -gx KP_A 'own'; end"),
            "{fish}"
        );
        assert!(
            fish.contains("; and test \"$KEEPANE_PANE\" != 5; and test \"$KEEPANE_PANE\" != 9; set -gx KP_A"),
            "{fish}"
        );
    }

    /// Run by a real shell, as three panes: 5 has its own value and takes
    /// it, not the table's; 9 has its own too (set at its start); 7 takes
    /// the table's. 5's taking away is 5's alone.
    #[test]
    fn each_pane_takes_its_own_and_the_rest_the_tables() {
        let c = vec![
            Line { who: Who::Pane(5), name: "KP_A".into(), n: 3, value: Some("own".into()) },
            Line { who: Who::Every { but: vec![5, 9] }, name: "KP_A".into(), n: 4, value: Some("table".into()) },
            Line { who: Who::Pane(5), name: "KP_B".into(), n: 6, value: None },
        ];
        let dir = std::env::temp_dir().join(format!("keepane-env-panes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (pane, want) in [(5, "[own][]"), (7, "[table][b]"), (9, "[start][b]")] {
            let (out, code) = if cfg!(windows) {
                let script = dir.join("env.ps1");
                std::fs::write(&script, ps_script(&c, 6)).unwrap();
                let run = format!(
                    "$env:KEEPANE_ENV_SEQ='1'; $env:KEEPANE_PANE='{pane}'; $env:KP_A='start'; $env:KP_B='b'; \
                     . ([ScriptBlock]::Create([IO.File]::ReadAllText('{}'))); \"[$env:KP_A][$env:KP_B]\"",
                    script.display()
                );
                super::super::run_shell_blocking(&run, &[], None)
            } else {
                let script = dir.join("env.sh");
                std::fs::write(&script, sh_script(&c, 6)).unwrap();
                let run = format!(
                    "KEEPANE_ENV_SEQ=1; KEEPANE_PANE={pane}; KP_A=start; KP_B=b; export KP_A KP_B; . '{}'; \
                     printf '[%s][%s]' \"$KP_A\" \"$KP_B\"",
                    script.display()
                );
                super::super::run_shell_blocking(&run, &[], None)
            };
            assert_eq!(code, 0, "{out}");
            assert_eq!(out.trim(), want, "pane {pane}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What holds the values is its owner's alone to read (Unix), even a
    /// file that was there before.
    #[cfg(unix)]
    #[test]
    fn the_files_with_values_are_the_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("keepane-env-private-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("old.json");
        std::fs::write(&f, "before").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&f, "after").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "after");
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        write_whole(&dir.join("new.sh"), "x").unwrap();
        assert_eq!(std::fs::metadata(dir.join("new.sh")).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Run by a real shell: a shell that knows change 5 takes 6 and 7 only.
    #[test]
    fn a_shell_takes_only_the_changes_it_has_not_had() {
        let c = changes(&[("KP_OLD", 5, Some("old")), ("KP_NEW", 6, Some("a b'c")), ("KP_GONE", 7, None)]);
        let dir = std::env::temp_dir().join(format!("keepane-env-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (out, code) = if cfg!(windows) {
            let script = dir.join("env.ps1");
            std::fs::write(&script, ps_script(&c, 7)).unwrap();
            let run = format!(
                "$env:KEEPANE_ENV_SEQ='5'; $env:KP_GONE='here'; . ([ScriptBlock]::Create([IO.File]::ReadAllText('{}'))); \
                 \"[$env:KP_OLD][$env:KP_NEW][$env:KP_GONE][$env:KEEPANE_ENV_SEQ]\"",
                script.display()
            );
            super::super::run_shell_blocking(&run, &[], None)
        } else {
            let script = dir.join("env.sh");
            std::fs::write(&script, sh_script(&c, 7)).unwrap();
            let run = format!(
                "KEEPANE_ENV_SEQ=5; KP_GONE=here; export KP_GONE; . '{}'; printf '[%s][%s][%s][%s]' \"$KP_OLD\" \"$KP_NEW\" \"$KP_GONE\" \"$KEEPANE_ENV_SEQ\"",
                script.display()
            );
            super::super::run_shell_blocking(&run, &[], None)
        };
        assert_eq!(code, 0, "{out}");
        assert_eq!(out.trim(), "[][a b'c][][7]");
        // fish, where there is one.
        #[cfg(unix)]
        if crate::platform::shell::which("fish").is_some() {
            let script = dir.join("env.fish");
            std::fs::write(&script, fish_script(&c, 7)).unwrap();
            let run = format!(
                "set -gx KEEPANE_ENV_SEQ 5; set -gx KP_GONE here; source '{}'; printf '[%s][%s][%s][%s]' \"$KP_OLD\" \"$KP_NEW\" \"$KP_GONE\" \"$KEEPANE_ENV_SEQ\"",
                script.display()
            );
            let out = std::process::Command::new("fish").args(["--no-config", "-c", &run]).output().unwrap();
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                "[][a b'c][][7]",
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn server(name: &str, dir: &Path) -> Server {
        let (pane_tx, _p) = std::sync::mpsc::channel::<super::super::PaneEvent>();
        let (events, _e) = tokio::sync::mpsc::unbounded_channel::<super::super::Event>();
        let mut s = Server::new(pane_tx, name.into(), events);
        s.opts.sessions_dir = dir.to_string_lossy().into_owned();
        s
    }

    fn set(s: &mut Server, line: &str) {
        let cmd = crate::command::parse_line(line).unwrap().unwrap();
        assert!(matches!(s.exec(cmd, None), Outcome::Ok), "{line}");
    }

    /// The table is saved as it changes, and a new server reads it back
    /// after its config, the config's value winning; nothing the config
    /// sets at start is saved over the table before that. A pane told of
    /// the scripts finds each change in them, numbered after its own.
    #[test]
    fn the_table_is_saved_and_read_back_after_the_config() {
        let dir = std::env::temp_dir().join(format!("keepane-envsave-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = server("env.sock", &dir);
        s.load_environment();
        let told = s.keepane_env(5);
        let seq: u64 = told.iter().find(|(k, _)| k == "KEEPANE_ENV_SEQ").unwrap().1.parse().unwrap();
        let file = told.iter().find(|(k, _)| k == "KEEPANE_ENV_FILE").unwrap().1.clone();
        assert_eq!(PathBuf::from(&file), dir.join("environment").join("env.sock"));
        set(&mut s, "set-environment A one");
        set(&mut s, "set-environment B two");
        set(&mut s, "set-environment -u B");
        set(&mut s, "set-environment C three");
        let sh = std::fs::read_to_string(format!("{file}.sh")).unwrap();
        assert!(sh.contains(&format!("-lt {} ]; then export A='one'", seq + 1)), "{sh}");
        assert!(sh.contains(&format!("-lt {} ]; then unset B", seq + 3)), "{sh}");
        assert!(!sh.contains("two"), "only each name's last change: {sh}");
        let ps = std::fs::read_to_string(format!("{file}.ps1")).unwrap();
        assert!(ps.contains("${env:C} = 'three'"), "{ps}");
        let saved = std::fs::read_to_string(dir.join("environment").join("env.sock.json")).unwrap();
        assert_eq!(saved, r#"{"vars":[["A","one"],["C","three"]],"unset":["B"]}"#);

        // The next server: its config sets C, which wins, and adds D. The
        // scripts the last one left are gone once it has read the table.
        let mut t = server("env.sock", &dir);
        assert!(Path::new(&format!("{file}.sh")).exists() && Path::new(&format!("{file}.ps1")).exists());
        set(&mut t, "set-environment C from-config");
        set(&mut t, "set-environment D four");
        let before = std::fs::read_to_string(dir.join("environment").join("env.sock.json")).unwrap();
        assert_eq!(before, saved, "the config at start saves nothing over it");
        t.load_environment();
        assert!(!Path::new(&format!("{file}.sh")).exists() && !Path::new(&format!("{file}.ps1")).exists());
        let got: Vec<String> = t.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(got, ["C=from-config", "D=four", "A=one"]);
        let after = std::fs::read_to_string(dir.join("environment").join("env.sock.json")).unwrap();
        assert!(after.contains(r#"["A","one"]"#) && after.contains(r#"["C","from-config"]"#), "{after}");
        // -u unsets, a value after it or not.
        set(&mut t, "set-environment -u D ignored");
        assert!(!t.env.iter().any(|(k, _)| k == "D"), "{:?}", t.env);
        // A server of another name keeps its own.
        let mut u = server("other", &dir);
        u.load_environment();
        assert!(u.env.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A pane says it draws on keepane (as tmux says tmux), with 24-bit
    /// colour, and not on the terminal the server was started from: what
    /// says that one is Windows Terminal, kitty or iTerm2 is taken away,
    /// so that `ut view` and its like draw what keepane shows. A
    /// `set-environment` of one of them still wins; the overlay says both.
    #[test]
    fn a_pane_draws_on_keepane_not_on_the_terminal_outside() {
        let dir = std::env::temp_dir().join(format!("keepane-envterm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = server("term.sock", &dir);
        s.load_environment();
        let last = |env: &[crate::server::pane::EnvVar], k: &str| {
            env.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.clone())
        };
        let env = s.pane_env(4);
        assert_eq!(last(&env, "TERM_PROGRAM"), Some(Some("keepane".into())));
        assert_eq!(last(&env, "TERM_PROGRAM_VERSION"), Some(Some(env!("CARGO_PKG_VERSION").into())));
        assert_eq!(last(&env, "COLORTERM"), Some(Some("truecolor".into())));
        assert_eq!(last(&env, "KEEPANE_GRAPHICS"), Some(Some("kitty".into())), "kitty-graphics is on by default");
        set(&mut s, "set -g kitty-graphics off");
        assert_eq!(last(&s.pane_env(4), "KEEPANE_GRAPHICS"), None, "off: not said");
        set(&mut s, "set -g kitty-graphics on");
        for k in super::super::OUTER_TERMINAL_VARS {
            assert_eq!(last(&env, k), Some(None), "{k} taken away");
        }
        set(&mut s, "set-environment WT_SESSION mine");
        set(&mut s, "set-environment TERM_PROGRAM other");
        let env = s.pane_env(4);
        assert_eq!(last(&env, "WT_SESSION"), Some(Some("mine".into())), "set-environment wins");
        assert_eq!(last(&env, "TERM_PROGRAM"), Some(Some("other".into())));
        let (shown, _) = s.environment_overlay(4);
        assert!(
            shown.iter().any(|l| l.contains("TERM_PROGRAM") && l.contains("set-environment's value wins")),
            "{shown:?}"
        );
        assert!(
            shown.iter().any(|l| l.contains("WT_SESSION KITTY") || l.contains("WT_SESSION WT_PROFILE_ID")),
            "{shown:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A name taken away (`-u`, as for `NO_COLOR` a server inherited from
    /// an agent's shell) is a removal in every new pane's environment,
    /// shown as `-NAME`, kept across servers unless the config says
    /// otherwise; set again, it is a value again. A table saved by an
    /// older keepane (no "unset") reads as before.
    #[test]
    fn a_name_taken_away_stays_away_in_new_panes_and_servers() {
        let dir = std::env::temp_dir().join(format!("keepane-envunset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = server("unset.sock", &dir);
        s.load_environment();
        set(&mut s, "set-environment -u NO_COLOR");
        set(&mut s, "set-environment KEPT yes");
        let env = s.pane_env(3);
        assert!(env.contains(&("NO_COLOR".into(), None)), "{env:?}");
        assert!(env.contains(&("KEPT".into(), Some("yes".into()))), "{env:?}");
        #[cfg(windows)]
        {
            let wslenv = env.iter().find(|(k, _)| k == "WSLENV").and_then(|(_, v)| v.clone()).unwrap();
            assert!(wslenv.contains("KEPT") && !wslenv.contains("NO_COLOR"), "{wslenv}");
        }
        // A script's show-environment lists the table only, as before; the
        // overlay (a person's) says what was taken away.
        let text = |o: Outcome| match o {
            Outcome::Text(t) => t,
            _ => panic!("not text"),
        };
        assert_eq!(text(s.show_environment(None)), "KEPT=yes");
        let (shown, _) = s.environment_overlay(3);
        assert!(shown.iter().any(|l| l.contains("-NO_COLOR") && l.contains("taken away")), "{shown:?}");
        // The next server keeps it away; its config may say otherwise.
        let mut t = server("unset.sock", &dir);
        t.load_environment();
        assert_eq!(t.env_state.unset, ["NO_COLOR"]);
        let mut c = server("unset.sock", &dir);
        set(&mut c, "set-environment NO_COLOR 1");
        c.load_environment();
        assert!(c.env_state.unset.is_empty() && c.env.contains(&("NO_COLOR".into(), "1".into())), "the config wins");
        // Set again: a value, no longer taken away.
        set(&mut t, "set-environment NO_COLOR 0");
        assert!(t.env_state.unset.is_empty() && t.pane_env(1).contains(&("NO_COLOR".into(), Some("0".into()))));
        // An older keepane's table: no "unset", read as it was.
        let old = server("old.sock", &dir);
        std::fs::create_dir_all(dir.join("environment")).unwrap();
        std::fs::write(dir.join("environment").join("old.sock.json"), r#"{"vars":[["A","1"]]}"#).unwrap();
        let mut old = old;
        old.load_environment();
        assert!(old.env == [("A".to_string(), "1".to_string())] && old.env_state.unset.is_empty());
        // A broken table, or one whose fields are not what they should be:
        // read as empty, nothing kept from it, no panic.
        for broken in ["not json at all", r#"{"vars":5,"unset":"NO_COLOR"}"#, r#"{"unset":[1,2]}"#, ""] {
            std::fs::write(dir.join("environment").join("broken.sock.json"), broken).unwrap();
            let mut b = server("broken.sock", &dir);
            b.load_environment();
            assert!(b.env.is_empty() && b.env_state.unset.is_empty(), "{broken}: {:?}", b.env_state.unset);
        }
        // One of keepane's own taken away goes too (the last word wins);
        // taken away twice is once; set and taken away again, taken away.
        let mut k = server("own.sock", &dir);
        k.load_environment();
        set(&mut k, "set-environment -u KEEPANE_PANE");
        set(&mut k, "set-environment -u KEEPANE_PANE");
        let env = k.pane_env(9);
        let last = env.iter().rev().find(|(n, _)| n == "KEEPANE_PANE").unwrap();
        assert_eq!(last.1, None, "{env:?}");
        assert_eq!(k.env_state.unset, ["KEEPANE_PANE"]);
        set(&mut k, "set-environment X 1");
        set(&mut k, "set-environment -u X");
        assert!(k.env.is_empty() && k.env_state.unset == ["KEEPANE_PANE", "X"], "{:?}", k.env_state.unset);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What `prefix e` shows: the table, then what keepane sets, each name
    /// in its colour; a name the table sets over keepane's says so.
    #[test]
    fn the_overlay_shows_both_in_colour() {
        let dir = std::env::temp_dir().join(format!("keepane-envshow-{}", std::process::id()));
        let mut s = server("show", &dir);
        let (lines, styles) = s.environment_overlay(3);
        assert!(lines.contains(&"  (none: set-environment NAME value adds one)".to_string()), "{lines:?}");
        set(&mut s, "set-environment EDITOR vim");
        set(&mut s, "set-environment PATH /only/here");
        let (lines, styles2) = s.environment_overlay(3);
        assert_eq!(lines.len(), styles2.len());
        assert!(styles.len() < styles2.len());
        let at = |l: &str| lines.iter().position(|x| x.starts_with(l)).unwrap_or_else(|| panic!("{l}: {lines:?}"));
        assert!(at("set-environment") < at("  EDITOR=vim") && at("  EDITOR=vim") < at("keepane sets in every pane"));
        assert_eq!(lines[at("  KEEPANE_PANE=")], "  KEEPANE_PANE=3   the pane's own id");
        let keepanes_path = lines.iter().rposition(|x| x.starts_with("  PATH=")).unwrap();
        assert!(keepanes_path > at("keepane sets in every pane"));
        assert!(lines[keepanes_path].ends_with("(set-environment's value wins)"), "{lines:?}");
        assert_eq!(lines[at("  PATH=")], "  PATH=/only/here", "the table's own, first");
        let editor = &styles2[at("  EDITOR=vim")];
        assert_eq!(editor[1].text, "EDITOR");
        assert_eq!(editor[1].style.fg, Color::Idx(6));
        assert!(styles2[at("set-environment")][0].style.bold);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What a pane passes into WSL: what `WSLENV` held first, keepane's
    /// paths translated, no `PATH`, nothing twice, nothing it cannot hold.
    #[cfg(windows)]
    #[test]
    fn wslenv_passes_keepanes_and_the_tables_names() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let names = n(&[
            "KEEPANE",
            "KEEPANE_PANE",
            "PATH",
            "KEEPANE_ENV_FILE",
            "KEEPANE_ENV_SEQ",
            "KEEPANE_WSL_START",
            "GOPROXY",
        ]);
        assert_eq!(
            wslenv("", &names),
            "KEEPANE:KEEPANE_PANE:KEEPANE_ENV_FILE/p:KEEPANE_ENV_SEQ:KEEPANE_WSL_START/p:GOPROXY"
        );
        assert_eq!(
            wslenv("USERPROFILE/p:goproxy/u", &n(&["GOPROXY", "A:B", "C/D", "WSLENV", "X"])),
            "USERPROFILE/p:goproxy/u:X"
        );
    }

    #[test]
    fn names_are_one_variable_in_any_case_on_windows_only() {
        assert!(same_name("PATH", "PATH"));
        assert_eq!(same_name("Path", "PATH"), cfg!(windows));
        assert!(!same_name("PATH", "PATHS"));
        assert_eq!(with_ext(Path::new("a/sock.v1"), ".ps1"), PathBuf::from("a/sock.v1.ps1"));
    }
}
