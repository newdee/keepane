//! Saving and restoring sessions across server restarts and reboots (what
//! tmux-resurrect + tmux-continuum do for tmux), one file per session so a
//! single session can be resumed by name.
//!
//! Saved: window names, the pane layout tree with sizes, each pane's start
//! command and directory, the active window/pane and zoom, and the last
//! `save-history` lines each pane had on screen. Not saved: what the programs
//! themselves were doing, which no multiplexer can bring back.

use crate::server::layout::Node;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct SavedPane {
    pub argv: Vec<String>,
    pub cwd: Option<String>,
    /// What the pane had on screen and in its scrollback, so `resume` brings
    /// the output back and not just the command (`save-history` lines).
    /// Files written before this existed simply have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<String>,
    /// Its `rename-pane` name and work mode (docs/design/mailbox.md), so
    /// `%name` still finds it after a resume. Its inbox is not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_mode: Option<String>,
    /// Its PowerShell history file (`Pane::shell_history`), so a resumed
    /// pane takes up the history it had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell_history: Option<String>,
    /// The paired machines it is shared with (`link-share`), by key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
    // `made_by` (who made it, up to 1.0.5) is no longer written; an older
    // save's is left unread (docs/design/permissions.md).
    /// Its id (`%N`), taken back on resume when this server has not used
    /// it yet, so a pane keeps its number across a reboot. Older files
    /// have none: a new number then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u32>,
    /// The pictures its saved output shows (kitty.rs), each with its number
    /// in the pane: the placeholders come back with the output, and these
    /// say which file on disk each is. Older files have none. A list of
    /// pairs, not a map: a map's keys are strings in JSON, and a pane is read
    /// inside a tagged `SavedNode`, where a string is never read as a number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<(u32, crate::server::kitty::Image)>,
    /// Its own environment (`Pane::own_env`): a value, or none for a name
    /// taken away in it. Older files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<(String, Option<String>)>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SavedNode {
    Pane { pane: SavedPane },
    Split { horizontal: bool, sizes: Vec<u16>, children: Vec<SavedNode> },
}

impl SavedNode {
    pub fn panes(&self) -> Vec<&SavedPane> {
        match self {
            SavedNode::Pane { pane } => vec![pane],
            SavedNode::Split { children, .. } => children.iter().flat_map(|c| c.panes()).collect(),
        }
    }

    /// Build a layout `Node` by assigning `ids` to the leaves in order.
    pub fn to_layout(&self, ids: &mut impl Iterator<Item = u32>) -> Option<Node> {
        Some(match self {
            SavedNode::Pane { .. } => Node::Leaf(ids.next()?),
            SavedNode::Split { horizontal, sizes, children } => {
                let mut nodes = Vec::with_capacity(children.len());
                for c in children {
                    nodes.push(c.to_layout(ids)?);
                }
                let sizes = if sizes.len() == nodes.len() { sizes.clone() } else { vec![1; nodes.len()] };
                Node::Split { horizontal: *horizontal, children: nodes, sizes }
            }
        })
    }

    /// Mirror of `to_layout`: describe a live layout with a pane lookup.
    pub fn from_layout(node: &Node, pane: &impl Fn(u32) -> Option<SavedPane>) -> Option<SavedNode> {
        Some(match node {
            Node::Leaf(id) => SavedNode::Pane { pane: pane(*id)? },
            Node::Split { horizontal, children, sizes } => SavedNode::Split {
                horizontal: *horizontal,
                sizes: sizes.clone(),
                children: children.iter().map(|c| SavedNode::from_layout(c, pane)).collect::<Option<Vec<_>>>()?,
            },
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavedWindow {
    pub name: String,
    pub layout: SavedNode,
    /// Index of the active pane in leaf order.
    pub active: usize,
    pub zoomed: bool,
    /// The paired machines it is shared with (`link-share`), by key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
    /// Its id (`@N`), as `SavedPane::id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavedSession {
    pub name: String,
    pub windows: Vec<SavedWindow>,
    pub current: usize,
    /// (columns, rows) the session had, used when nothing attaches to size
    /// the restored one. Older files have none: 80x24 then.
    #[serde(default)]
    pub size: Option<(u16, u16)>,
    /// The paired machines it is shared with (`link-share`), by key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<String>,
    /// Its id (`$N`), as `SavedPane::id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u32>,
}

impl SavedSession {
    /// Every id the file holds (session, windows, panes).
    pub fn ids(&self) -> Vec<u32> {
        let mut out: Vec<u32> = self.id.into_iter().collect();
        for w in &self.windows {
            out.extend(w.id);
            out.extend(w.layout.panes().iter().filter_map(|p| p.id));
        }
        out
    }

    /// Its windows and the panes in each (a pane by its number; one of an
    /// older file, which has none, by its command and directory): what
    /// changes when a window or a pane comes or goes, not when a pane's
    /// directory, size or output does.
    pub fn shape(&self) -> Vec<(Option<u32>, Vec<String>)> {
        self.windows
            .iter()
            .map(|w| {
                let panes = w.layout.panes().into_iter().map(|p| match p.id {
                    Some(id) => format!("%{id}"),
                    None => format!("{:?} {:?}", p.argv, p.cwd),
                });
                (w.id, panes.collect())
            })
            .collect()
    }
}

/// Where the save before the last change of its windows or panes is kept,
/// beside the save (`name-hash.json.prev`; not a `.json`, so never read as
/// a session of its own).
pub fn prev_for(path: &Path) -> PathBuf {
    path.with_extension("json.prev")
}

/// Before `path` is written over with a session of the shape `next`: the
/// save there kept as `prev_for` when its windows or panes were other ones
/// (a pane or a window came or went since). A save of the same shape is no
/// step back, and the one kept stays: so it is the save before the last
/// change, whatever was saved since.
pub fn keep_prev(path: &Path, next: &SavedSession) {
    let Ok(was) = SavedFile::load(path) else { return };
    if was.session.shape() != next.shape() {
        // Not kept, said: `resume --prev` would otherwise find none, or an
        // older one, with nothing to tell why.
        if let Err(e) = std::fs::copy(path, prev_for(path)) {
            log::warn!("keep the save before as {}: {e}", prev_for(path).display());
        }
    }
}

/// One file: one session.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SavedFile {
    pub version: u32,
    pub saved_at: String,
    pub session: SavedSession,
}

impl SavedFile {
    pub fn new(session: SavedSession) -> SavedFile {
        SavedFile { version: FORMAT_VERSION, saved_at: chrono::Local::now().to_rfc3339(), session }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn from_json(s: &str) -> Result<SavedFile, String> {
        let f: SavedFile = serde_json::from_str(s).map_err(|e| format!("saved session: {e}"))?;
        if f.version != FORMAT_VERSION {
            return Err(format!("saved session: version {} (this keepane writes {FORMAT_VERSION})", f.version));
        }
        Ok(f)
    }

    /// Write atomically (temp file + rename) so a crash mid-write never
    /// leaves a truncated file behind; a write or rename that fails takes
    /// the temp file away with it.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        // Only its owner reads it: a pane's own environment is in it.
        let written = crate::server::write_private(&tmp, &self.to_json())
            .map_err(|e| format!("{}: {e}", tmp.display()))
            .and_then(|()| std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display())));
        if written.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        written
    }

    pub fn load(path: &Path) -> Result<SavedFile, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        SavedFile::from_json(&text)
    }
}

/// Default directory of the auto-saved sessions of the server on `socket`
/// (`KEEPANE_SESSIONS_DIR` wins, which is how the tests keep their servers
/// out of the real one). Each server its own: the default one `sessions`,
/// one started with `-L NAME` `sessions-NAME` beside it, so that a server
/// that starts never brings back (and runs a second time) another one's
/// sessions, nor serves its shares.
pub fn default_dir(socket: &str) -> PathBuf {
    if let Some(d) = std::env::var("KEEPANE_SESSIONS_DIR").ok()
        && !d.is_empty()
    {
        return PathBuf::from(d);
    }
    crate::logger::log_dir().join(dir_name(socket))
}

/// The name of that directory in the data directory (a socket's name may
/// hold what a file name may not).
fn dir_name(socket: &str) -> String {
    if socket == "default" { "sessions".into() } else { format!("sessions-{}", crate::histlog::safe_name(socket)) }
}

/// File for a session name (names are free-form; the file name is not).
pub fn file_for(dir: &Path, session: &str) -> PathBuf {
    let safe: String = session
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == '.' { c } else { '_' })
        .collect();
    // Two different names could sanitize alike; a short hash keeps them apart.
    let mut h: u32 = 2166136261;
    for b in session.bytes() {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    dir.join(format!("{safe}-{h:08x}.json"))
}

/// Every saved session in `dir`, newest first: (name, saved_at, path).
pub fn list(dir: &Path) -> Vec<(String, String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "json")
            && let Ok(f) = SavedFile::load(&p)
        {
            out.push((f.session.name, f.saved_at, p));
        }
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out
}

/// The saved file for a session name, if any.
pub fn find(dir: &Path, session: &str) -> Option<PathBuf> {
    let p = file_for(dir, session);
    if p.is_file() {
        return Some(p);
    }
    // Files written by hand or renamed: fall back to scanning.
    list(dir).into_iter().find(|(n, _, _)| n == session).map(|(_, _, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SavedFile {
        let pane = |c: &str| SavedPane { argv: vec![c.into()], cwd: Some("C:\\src".into()), ..Default::default() };
        SavedFile::new(SavedSession {
            name: "main".into(),
            current: 1,
            size: Some((120, 40)),
            shared: vec![],
            id: Some(3),
            windows: vec![
                SavedWindow {
                    name: "shell".into(),
                    layout: SavedNode::Split {
                        horizontal: true,
                        sizes: vec![40, 39],
                        children: vec![
                            SavedNode::Pane { pane: pane("pwsh.exe") },
                            SavedNode::Split {
                                horizontal: false,
                                sizes: vec![10, 12],
                                children: vec![
                                    SavedNode::Pane { pane: pane("wsl.exe") },
                                    SavedNode::Pane { pane: pane("cmd.exe") },
                                ],
                            },
                        ],
                    },
                    active: 2,
                    zoomed: false,
                    shared: vec!["k1".into()],
                    id: Some(4),
                },
                SavedWindow {
                    name: "logs".into(),
                    layout: SavedNode::Pane { pane: pane("pwsh.exe") },
                    active: 0,
                    zoomed: true,
                    shared: vec![],
                    id: None,
                },
            ],
        })
    }

    /// The save before the last change of windows or panes is kept: written
    /// over with one of the same shape (a directory changed, more output),
    /// nothing is kept; with one a window less, the one before is kept as
    /// `.prev`, and stays through saves of the new shape after.
    #[test]
    fn a_pane_saved_with_who_made_it_reads_without_it() {
        // Up to 1.0.5 a pane saved the machine that made it (`made_by`).
        let old = r#"{"argv":["pwsh"],"cwd":null,"made_by":"-b6A66F81OrqPD0x1keq9DajjnN-LJ1RiUD4gF1eG_U","id":7}"#;
        let p: SavedPane = serde_json::from_str(old).unwrap();
        assert_eq!((p.argv, p.id), (vec!["pwsh".to_string()], Some(7)));
        assert!(!serde_json::to_string(&SavedPane::default()).unwrap().contains("made_by"));
    }

    #[test]
    fn the_save_before_a_window_went_is_kept() {
        let dir = std::env::temp_dir().join(format!("keepane-prev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = file_for(&dir, "main");
        // As a save is written now: every pane by its number.
        fn number(n: &mut SavedNode, next: &mut u32) {
            match n {
                SavedNode::Pane { pane } => {
                    pane.id = Some(*next);
                    *next += 1;
                }
                SavedNode::Split { children, .. } => children.iter_mut().for_each(|c| number(c, next)),
            }
        }
        let mut full = sample();
        let mut next = 10;
        for w in &mut full.session.windows {
            number(&mut w.layout, &mut next);
        }
        full.save(&path).unwrap();
        let mut moved = full.session.clone();
        if let SavedNode::Split { children, .. } = &mut moved.windows[0].layout
            && let SavedNode::Pane { pane } = &mut children[0]
        {
            pane.cwd = Some("D:\\elsewhere".into());
            pane.history = vec!["more output".into()];
        }
        keep_prev(&path, &moved);
        assert!(!prev_for(&path).exists(), "the same windows and panes: nothing kept");
        let mut less = full.session.clone();
        less.windows.pop();
        keep_prev(&path, &less);
        SavedFile::new(less.clone()).save(&path).unwrap();
        let kept = SavedFile::load(&prev_for(&path)).unwrap();
        assert_eq!(kept.session.windows.len(), 2, "the one before, both windows");
        keep_prev(&path, &less);
        SavedFile::new(less).save(&path).unwrap();
        assert_eq!(SavedFile::load(&prev_for(&path)).unwrap().session.windows.len(), 2, "kept through the same shape");
        assert_eq!(list(&dir).len(), 1, "the kept one is no session of its own");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Each server keeps its own saves: the default one where they always
    /// were, a named one (`-L`) beside it, its name made fit for a path.
    #[test]
    fn each_server_saves_in_a_directory_of_its_own() {
        assert_eq!(dir_name("default"), "sessions");
        assert_eq!(dir_name("lab"), "sessions-lab");
        assert_eq!(dir_name("a/b:c"), "sessions-a_b_c");
        assert_eq!(dir_name("..."), "sessions-_", "never the data directory's parent");
    }

    #[test]
    fn ids_are_every_id_the_file_holds_and_older_files_have_none() {
        let mut f = sample();
        if let SavedNode::Split { children, .. } = &mut f.session.windows[0].layout
            && let SavedNode::Pane { pane } = &mut children[0]
        {
            pane.id = Some(7);
        }
        assert_eq!(f.session.ids(), vec![3, 4, 7]);
        let back = SavedFile::from_json(&f.to_json()).unwrap();
        assert_eq!(back.session.ids(), vec![3, 4, 7]);
        // A file written before ids were saved reads as having none.
        fn strip(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(m) => {
                    m.remove("id");
                    m.values_mut().for_each(strip);
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(strip),
                _ => {}
            }
        }
        let mut v: serde_json::Value = serde_json::from_str(&f.to_json()).unwrap();
        strip(&mut v);
        assert!(!v.to_string().contains("\"id\""));
        let old = SavedFile::from_json(&v.to_string()).unwrap();
        assert!(old.session.ids().is_empty());
    }

    #[test]
    fn a_panes_pictures_are_saved_and_read_back_deep_in_its_layout() {
        let mut f = sample();
        let image = crate::server::kitty::Image {
            hash: "e".repeat(64),
            format: crate::server::kitty::Format::Png,
            width: 640,
            height: 480,
            cells: Some((30, 11)),
        };
        // A pane two splits deep: read inside the tagged `SavedNode`.
        if let SavedNode::Split { children, .. } = &mut f.session.windows[0].layout
            && let SavedNode::Split { children, .. } = &mut children[1]
            && let SavedNode::Pane { pane } = &mut children[0]
        {
            pane.images = vec![(7, image.clone()), (0x00F0_0001, image)];
        }
        let back = SavedFile::from_json(&f.to_json()).expect("a pane with pictures reads back");
        assert_eq!(back, f);
    }

    #[test]
    fn json_roundtrip_and_layout_mapping() {
        let f = sample();
        assert_eq!(SavedFile::from_json(&f.to_json()).unwrap(), f);
        let w = &f.session.windows[0];
        assert_eq!(
            w.layout.panes().iter().map(|p| p.argv[0].as_str()).collect::<Vec<_>>(),
            ["pwsh.exe", "wsl.exe", "cmd.exe"]
        );
        let node = w.layout.to_layout(&mut (10..)).unwrap();
        assert_eq!(node.panes(), vec![10, 11, 12]);
        let lookup = |id: u32| w.layout.panes().get((id - 10) as usize).map(|p| (*p).clone());
        assert_eq!(SavedNode::from_layout(&node, &lookup).unwrap(), w.layout);
        assert!(w.layout.to_layout(&mut (0..2)).is_none(), "too few ids must not yield a partial tree");
    }

    #[test]
    fn per_session_files() {
        let dir = std::env::temp_dir().join(format!("keepane-resurrect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = sample();
        let path = file_for(&dir, "main");
        f.save(&path).unwrap();
        assert!(!path.with_extension("json.tmp").exists(), "temp file must be renamed away");
        assert_eq!(SavedFile::load(&path).unwrap(), f);
        // Odd names get a safe file name that still maps back.
        let odd = "会话 name/with:stuff";
        let mut g = sample();
        g.session.name = odd.into();
        g.save(&file_for(&dir, odd)).unwrap();
        assert_eq!(find(&dir, odd).unwrap(), file_for(&dir, odd));
        assert_ne!(file_for(&dir, "a b"), file_for(&dir, "a_b"), "distinct names never collide");
        let names: Vec<String> = list(&dir).into_iter().map(|(n, _, _)| n).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"main".to_string()) && names.contains(&odd.to_string()));
        // Bad files are skipped by list() and reported by load().
        std::fs::write(dir.join("junk.json"), "{ not json").unwrap();
        assert_eq!(list(&dir).len(), 2);
        assert!(SavedFile::load(&dir.join("junk.json")).unwrap_err().contains("saved session"));
        std::fs::write(
            dir.join("old.json"),
            r#"{"version":99,"saved_at":"","session":{"name":"x","windows":[],"current":0}}"#,
        )
        .unwrap();
        assert!(SavedFile::load(&dir.join("old.json")).unwrap_err().contains("version 99"));
        assert!(find(&dir, "nope").is_none());
        // A save that cannot land (a folder in its place) says so and leaves
        // no temp file behind.
        let blocked = dir.join("blocked.json");
        std::fs::create_dir_all(&blocked).unwrap();
        assert!(f.save(&blocked).is_err());
        assert!(!blocked.with_extension("json.tmp").exists(), "temp file left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn size_mismatch_is_repaired() {
        let n = SavedNode::Split {
            horizontal: true,
            sizes: vec![1],
            children: vec![SavedNode::Pane { pane: SavedPane::default() }; 3],
        };
        match n.to_layout(&mut (1..)).unwrap() {
            Node::Split { sizes, .. } => assert_eq!(sizes, vec![1, 1, 1]),
            _ => panic!(),
        }
    }
}
