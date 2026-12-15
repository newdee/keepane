//! What two machines say over a link stream (docs/design/link.md, decision
//! 17), as protobuf (`prost`): the handshake's payloads (`Hello`, `Answer`),
//! then `ToClient` from the machine copied and `ToServer` back. Field
//! numbers are for good: a field is added with a new number, never reused,
//! so keepane versions on the two sides read each other.
//!
//! A pane's terminal model (`Screen`, a snapshot's screens) goes deflated:
//! most of a screen is blank or repeated.

use prost::Message;

use crate::server::journal;

/// The first handshake message's payload: from the machine that copies.
#[derive(Clone, PartialEq, Message)]
pub struct Hello {
    /// The newest change it has (it wants those after), or none: a snapshot.
    #[prost(uint64, optional, tag = "1")]
    pub since: Option<u64>,
    #[prost(string, tag = "2")]
    pub version: String,
    /// When it was sent (Unix seconds): a first message recorded and sent
    /// again later is refused (and one sent twice, by its ephemeral key).
    #[prost(int64, tag = "3")]
    pub time: i64,
    /// Which run of that server `since` counts in (`Answer::epoch`): the
    /// numbers start again when it restarts.
    #[prost(uint64, optional, tag = "4")]
    pub epoch: Option<u64>,
}

/// The second handshake message's payload: welcome, or why not.
#[derive(Clone, PartialEq, Message)]
pub struct Answer {
    #[prost(string, tag = "1")]
    pub version: String,
    /// Set: refused, and why; the connection then ends.
    #[prost(string, optional, tag = "2")]
    pub refused: Option<String>,
    /// This run of the server: its changes are numbered within it.
    #[prost(uint64, tag = "3")]
    pub epoch: u64,
    /// It runs the commands a copy sends (`ToServer::Command`, keepane
    /// 0.63 on): a split, a kill, a resize of one of its sessions asked for
    /// from the copy. A keepane of 0.62 or before leaves it unset.
    #[prost(bool, tag = "4")]
    pub commands: bool,
    // Tag 5 was `system` (keepane 1.0.1 only), for keys made into bytes by
    // the machine typing; not used again.
    /// Keys as Windows console records (keepane 1.0.2 only). Left unset from
    /// 1.0.3, so a 1.0.2 keepane says to update rather than send them.
    #[prost(bool, tag = "6")]
    pub keys: bool,
    /// It takes the size of a terminal looking at one of its sessions
    /// (`ToServer::View`, keepane 1.0.3 on).
    #[prost(bool, tag = "7")]
    pub views: bool,
    /// It takes keys as keepane's keys (`ToServer::Keys`, 1.0.3 on). One
    /// that leaves it unset cannot be typed into from here: it is said so,
    /// to update it.
    #[prost(bool, tag = "8")]
    pub keepane_keys: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct ToServer {
    #[prost(oneof = "to_server::Kind", tags = "1, 2, 3, 4, 5, 6")]
    pub kind: Option<to_server::Kind>,
}

pub mod to_server {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Ping(super::Ping),
        #[prost(message, tag = "2")]
        Input(super::Input),
        #[prost(message, tag = "3")]
        Command(super::Command),
        #[prost(message, tag = "4")]
        ImageWanted(super::ImageWanted),
        #[prost(message, tag = "5")]
        Keys(super::Keys),
        #[prost(message, tag = "6")]
        View(super::View),
    }
}

/// The size of the terminal a person looks at one of the machine's sessions
/// in, while the window shown there is one pane (alone or zoomed): the
/// session takes it, as `window-size latest` takes the last client used,
/// until someone uses it there again (`link-fit`, keepane 1.0.3 on).
/// No size (`cols` 0): no longer looked at so.
#[derive(Clone, PartialEq, Message)]
pub struct View {
    /// The session, by its id there.
    #[prost(uint32, tag = "1")]
    pub session: u32,
    #[prost(uint32, tag = "2")]
    pub cols: u32,
    #[prost(uint32, tag = "3")]
    pub rows: u32,
}

/// Keys typed into a machine's copy of a pane, as keepane's own keys (1.0.3
/// on): the machine typing reads its terminal (a Windows console's records,
/// a Unix terminal's bytes) into keys once; the machine the pane runs on
/// makes them into what the program reads there (win32-input-mode for
/// ConPTY, VT elsewhere). No system's form goes between machines: 1.0.2
/// sent Windows console records, and a Mac's records, with no key code for
/// a byte such as Enter, reached PSReadLine as `m` (2026-11-29).
#[derive(Clone, PartialEq, Message)]
pub struct Keys {
    #[prost(uint32, tag = "1")]
    pub pane: u32,
    #[prost(message, repeated, tag = "2")]
    pub keys: Vec<Key>,
}

/// One key pressed (`keys::Key`): a character, or a key by keepane's name,
/// and the modifiers held. Tags 1 to 6 were a console record (1.0.2 only),
/// not used again.
#[derive(Clone, PartialEq, Message, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Key {
    /// A character key: its code point (`a`, `A`, `中`); `named` is empty.
    #[prost(uint32, optional, tag = "7")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char: Option<u32>,
    /// Any other key, by keepane's name for it (`Enter`, `Up`, `F5`, `BSpace`).
    #[prost(string, tag = "8")]
    #[serde(skip_serializing_if = "String::is_empty")]
    pub named: String,
    #[prost(bool, tag = "9")]
    pub ctrl: bool,
    #[prost(bool, tag = "10")]
    pub alt: bool,
    /// Shift on a key that is not a character (`S-Up`, `S-Enter`); a
    /// character carries it in itself (`A`).
    #[prost(bool, tag = "11")]
    pub shift: bool,
}

impl From<&crate::keys::Key> for Key {
    fn from(k: &crate::keys::Key) -> Key {
        let (char, named) = match k.code {
            crate::keys::KeyCode::Char(c) => (Some(u32::from(c)), String::new()),
            code => (None, crate::keys::Key { code, ctrl: false, alt: false, shift: false }.to_string()),
        };
        Key { char, named, ctrl: k.ctrl, alt: k.alt, shift: k.shift }
    }
}

impl Key {
    /// The key it stands for; none for a character that is not one, a name
    /// keepane does not know, or both or neither given.
    pub fn key(&self) -> Option<crate::keys::Key> {
        use crate::keys::{Key as K, KeyCode};
        let code = match (self.char, self.named.as_str()) {
            (Some(c), "") => KeyCode::Char(char::from_u32(c)?),
            (None, name) if !name.is_empty() => {
                let k = K::parse(name).filter(|k| !k.ctrl && !k.alt && !k.shift)?;
                if matches!(k.code, KeyCode::Char(_)) {
                    return None;
                }
                k.code
            }
            _ => return None,
        };
        let shift = self.shift && !matches!(code, KeyCode::Char(_));
        Some(K { code, ctrl: self.ctrl, alt: self.alt, shift })
    }
}
#[derive(Clone, PartialEq, Message)]
pub struct ToClient {
    #[prost(oneof = "to_client::Kind", tags = "1, 2, 3, 4, 5")]
    pub kind: Option<to_client::Kind>,
}

pub mod to_client {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "1")]
        Entry(super::Entry),
        #[prost(message, tag = "2")]
        Snapshot(super::Snapshot),
        #[prost(message, tag = "3")]
        Ping(super::Ping),
        #[prost(message, tag = "4")]
        Reply(super::Reply),
        #[prost(message, tag = "5")]
        ImageData(super::ImageData),
    }
}

/// Still there (each side says it when it has said nothing for a while).
#[derive(Clone, PartialEq, Message)]
pub struct Ping {}

/// A command for the machine copied, about one of its sessions (a split, a
/// kill, a resize: what changes its shape), as a keepane command line whose
/// targets name its sessions, windows and panes by its own ids. Only the
/// commands that change a session's shape are run (`mirrored`).
#[derive(Clone, PartialEq, Message)]
pub struct Command {
    /// Its number, which the reply carries.
    #[prost(uint64, tag = "1")]
    pub id: u64,
    #[prost(string, tag = "2")]
    pub line: String,
}

/// What became of a command (`Command`): sent after the changes it made,
/// so the copy has them when it reads this.
#[derive(Clone, PartialEq, Message)]
pub struct Reply {
    #[prost(uint64, tag = "1")]
    pub id: u64,
    #[prost(bool, tag = "2")]
    pub ok: bool,
    /// Its output, or why it failed.
    #[prost(string, tag = "3")]
    pub text: String,
    /// The pane the session it ran on looks at now (its id there): where a
    /// split, a new window or a broken-out pane put the eye.
    #[prost(uint32, optional, tag = "4")]
    pub pane: Option<u32>,
}
/// Bytes put into a pane of the copy, for the pane it copies (by its id
/// there): a paste, the mouse, `send-keys`, a message typed in, as the
/// program reads them on every system (VT). Keys typed go as `Keys`,
/// made into bytes there. A keepane of 0.61 or before reads it as nothing.
#[derive(Clone, PartialEq, Message)]
pub struct Input {
    #[prost(uint32, tag = "1")]
    pub pane: u32,
    #[prost(bytes = "vec", tag = "2")]
    pub bytes: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Entry {
    #[prost(uint64, tag = "1")]
    pub seq: u64,
    #[prost(int64, tag = "2")]
    pub at: i64,
    #[prost(oneof = "entry::Change", tags = "3, 4")]
    pub change: Option<entry::Change>,
}

pub mod entry {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Change {
        #[prost(message, tag = "3")]
        Shape(super::Shape),
        #[prost(message, tag = "4")]
        Pane(super::PaneChange),
    }
}

#[derive(Clone, PartialEq, Message)]
pub struct Shape {
    #[prost(message, repeated, tag = "1")]
    pub sessions: Vec<SessionShape>,
}

#[derive(Clone, PartialEq, Message)]
pub struct SessionShape {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(uint32, tag = "3")]
    pub cols: u32,
    #[prost(uint32, tag = "4")]
    pub rows: u32,
    #[prost(uint64, tag = "5")]
    pub current: u64,
    #[prost(message, repeated, tag = "6")]
    pub windows: Vec<WindowShape>,
}

#[derive(Clone, PartialEq, Message)]
pub struct WindowShape {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(uint64, tag = "2")]
    pub index: u64,
    #[prost(string, tag = "3")]
    pub name: String,
    #[prost(string, tag = "4")]
    pub layout: String,
    #[prost(uint32, tag = "5")]
    pub active: u32,
    #[prost(bool, tag = "6")]
    pub zoomed: bool,
    #[prost(message, repeated, tag = "7")]
    pub panes: Vec<PaneShape>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PaneShape {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(uint32, tag = "2")]
    pub x: u32,
    #[prost(uint32, tag = "3")]
    pub y: u32,
    #[prost(uint32, tag = "4")]
    pub cols: u32,
    #[prost(uint32, tag = "5")]
    pub rows: u32,
    #[prost(string, tag = "6")]
    pub title: String,
    #[prost(string, tag = "7")]
    pub command: String,
    #[prost(string, optional, tag = "8")]
    pub cwd: Option<String>,
    #[prost(string, optional, tag = "9")]
    pub name: Option<String>,
    #[prost(string, tag = "10")]
    pub mode: String,
    #[prost(uint32, optional, tag = "11")]
    pub exited: Option<u32>,
    #[prost(uint32, tag = "12")]
    pub generation: u32,
    /// What the machine copying it shows as this one says it (none from a
    /// keepane before 1.7.0): its `#{pane_index}`, its inbox's messages,
    /// its agent free, its state, the message it works on, its status text,
    /// its agent never said free.
    #[prost(uint32, optional, tag = "13")]
    pub index: Option<u32>,
    #[prost(uint32, optional, tag = "14")]
    pub inbox: Option<u32>,
    #[prost(bool, optional, tag = "15")]
    pub idle: Option<bool>,
    #[prost(string, optional, tag = "16")]
    pub state: Option<String>,
    #[prost(uint64, optional, tag = "17")]
    pub message: Option<u64>,
    #[prost(string, optional, tag = "18")]
    pub status: Option<String>,
    #[prost(bool, optional, tag = "19")]
    pub unheard: Option<bool>,
    /// Its agent's figures as its machine shows them (none from a keepane
    /// before 1.15.0, or for a pane with no agent seen).
    #[prost(message, optional, tag = "20")]
    pub agent: Option<AgentShape>,
}

/// A pane's agent as its machine shows it on the board: `#{agent}`,
/// `#{agent_model}`, `#{agent_cost}`, `#{agent_tokens}`, `#{agent_context}`,
/// `#{agent_limit}`, each the text there (empty: not known).
#[derive(Clone, PartialEq, Eq, Message, serde::Serialize)]
pub struct AgentShape {
    #[prost(string, tag = "1")]
    pub kind: String,
    #[prost(string, tag = "2")]
    pub model: String,
    #[prost(string, tag = "3")]
    pub cost: String,
    #[prost(string, tag = "4")]
    pub tokens: String,
    #[prost(string, tag = "5")]
    pub context: String,
    #[prost(string, tag = "6")]
    pub limit: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct PaneChange {
    #[prost(uint32, tag = "1")]
    pub pane: u32,
    #[prost(oneof = "pane_change::Kind", tags = "2, 3, 4, 5, 6, 7, 8, 9")]
    pub kind: Option<pane_change::Kind>,
}

pub mod pane_change {
    #[derive(Clone, PartialEq, prost::Oneof)]
    pub enum Kind {
        #[prost(message, tag = "2")]
        Output(super::Output),
        #[prost(message, tag = "3")]
        Size(super::Size),
        #[prost(message, tag = "4")]
        Reset(super::Reset),
        #[prost(message, tag = "5")]
        Screen(super::Model),
        #[prost(message, tag = "6")]
        Fullscreen(super::Fullscreen),
        #[prost(message, tag = "7")]
        CommandStart(super::CommandStart),
        #[prost(message, tag = "8")]
        CommandEnd(super::CommandEnd),
        #[prost(message, tag = "9")]
        Image(super::ImageNote),
    }
}

#[derive(Clone, PartialEq, Message)]
pub struct Output {
    #[prost(uint64, tag = "1")]
    pub at: u64,
    #[prost(bytes = "vec", tag = "2")]
    pub bytes: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Size {
    #[prost(uint32, tag = "1")]
    pub cols: u32,
    #[prost(uint32, tag = "2")]
    pub rows: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Reset {
    #[prost(uint32, tag = "1")]
    pub cols: u32,
    #[prost(uint32, tag = "2")]
    pub rows: u32,
    #[prost(bytes = "vec", tag = "3")]
    pub bytes: Vec<u8>,
    /// Where the pane's next output starts.
    #[prost(uint64, tag = "4")]
    pub at: u64,
}

/// A pane's terminal model whole (vt100's `Screen::snapshot`), deflated.
#[derive(Clone, PartialEq, Message)]
pub struct Model {
    #[prost(bytes = "vec", tag = "1")]
    pub deflated: Vec<u8>,
    /// Where the pane's next output starts.
    #[prost(uint64, tag = "2")]
    pub at: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct Fullscreen {
    #[prost(bool, tag = "1")]
    pub on: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct CommandStart {
    #[prost(string, tag = "1")]
    pub command: String,
    #[prost(string, optional, tag = "2")]
    pub cwd: Option<String>,
    #[prost(uint64, tag = "3")]
    pub at: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct CommandEnd {
    #[prost(string, tag = "1")]
    pub command: String,
    #[prost(sint32, optional, tag = "2")]
    pub exit: Option<i32>,
    #[prost(uint64, tag = "3")]
    pub secs: u64,
    #[prost(uint64, tag = "4")]
    pub at: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct Snapshot {
    #[prost(uint64, tag = "1")]
    pub seq: u64,
    #[prost(message, optional, tag = "2")]
    pub shape: Option<Shape>,
    #[prost(message, repeated, tag = "3")]
    pub panes: Vec<PaneScreen>,
}

#[derive(Clone, PartialEq, Message)]
pub struct PaneScreen {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(bool, tag = "2")]
    pub fullscreen: bool,
    /// Its terminal model whole, deflated (`Model`).
    #[prost(bytes = "vec", tag = "3")]
    pub deflated: Vec<u8>,
    #[prost(uint64, tag = "4")]
    pub at: u64,
    /// The pictures it has (`ImageNote`): a keepane before 0.99 sends none.
    #[prost(message, repeated, tag = "5")]
    pub images: Vec<ImageNote>,
}

/// A picture a pane was sent (kitty.rs), by its number in the pane: which
/// file it is (its SHA-256), its kind (the file ending it is kept under),
/// its size in pixels and the cells its placement takes (0: not placed).
/// Not its bytes: the copy asks for those (`ImageWanted`) when it shows it.
#[derive(Clone, PartialEq, Message)]
pub struct ImageNote {
    #[prost(uint32, tag = "1")]
    pub id: u32,
    #[prost(string, tag = "2")]
    pub hash: String,
    #[prost(string, tag = "3")]
    pub format: String,
    #[prost(uint32, tag = "4")]
    pub width: u32,
    #[prost(uint32, tag = "5")]
    pub height: u32,
    #[prost(uint32, tag = "6")]
    pub cols: u32,
    #[prost(uint32, tag = "7")]
    pub rows: u32,
}

/// The copy shows a picture it does not have: its bytes, please.
#[derive(Clone, PartialEq, Message)]
pub struct ImageWanted {
    #[prost(string, tag = "1")]
    pub hash: String,
}

/// A picture's bytes, for an `ImageWanted`; `missing`: this machine no
/// longer has it (the copy shows a label).
#[derive(Clone, PartialEq, Message)]
pub struct ImageData {
    #[prost(string, tag = "1")]
    pub hash: String,
    #[prost(string, tag = "2")]
    pub format: String,
    #[prost(bytes = "vec", tag = "3")]
    pub data: Vec<u8>,
    #[prost(bool, tag = "4")]
    pub missing: bool,
}

impl From<(u32, &crate::server::kitty::Image)> for ImageNote {
    fn from((id, i): (u32, &crate::server::kitty::Image)) -> Self {
        let (cols, rows) = i.cells.map_or((0, 0), |(c, r)| (c.into(), r.into()));
        ImageNote {
            id,
            hash: i.hash.clone(),
            format: i.format.ext().into(),
            width: i.width,
            height: i.height,
            cols,
            rows,
        }
    }
}

impl ImageNote {
    /// The picture it names, or None for a kind this keepane does not know.
    pub fn image(&self) -> Option<crate::server::kitty::Image> {
        let format = crate::server::kitty::Format::from_ext(&self.format)?;
        let cells = (self.cols > 0 && self.rows > 0)
            .then(|| (u16::try_from(self.cols).unwrap_or(u16::MAX), u16::try_from(self.rows).unwrap_or(u16::MAX)));
        Some(crate::server::kitty::Image {
            hash: self.hash.clone(),
            format,
            width: self.width,
            height: self.height,
            cells,
        })
    }
}
pub fn deflate(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = e.write_all(bytes);
    e.finish().unwrap_or_default()
}

/// `deflate` back, at most `max` bytes; None for what it did not write.
pub fn inflate(bytes: &[u8], max: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(bytes).take(max as u64 + 1).read_to_end(&mut out).ok()?;
    (out.len() <= max).then_some(out)
}

impl From<&journal::Shape> for Shape {
    fn from(s: &journal::Shape) -> Self {
        Shape {
            sessions: s
                .sessions
                .iter()
                .map(|s| SessionShape {
                    id: s.id,
                    name: s.name.clone(),
                    cols: s.cols.into(),
                    rows: s.rows.into(),
                    current: s.current as u64,
                    windows: s
                        .windows
                        .iter()
                        .map(|w| WindowShape {
                            id: w.id,
                            index: w.index as u64,
                            name: w.name.clone(),
                            layout: w.layout.clone(),
                            active: w.active,
                            zoomed: w.zoomed,
                            panes: w
                                .panes
                                .iter()
                                .map(|p| PaneShape {
                                    id: p.id,
                                    x: p.x.into(),
                                    y: p.y.into(),
                                    cols: p.cols.into(),
                                    rows: p.rows.into(),
                                    title: p.title.clone(),
                                    command: p.command.clone(),
                                    cwd: p.cwd.clone(),
                                    name: p.name.clone(),
                                    mode: p.mode.to_string(),
                                    exited: p.exited,
                                    generation: p.generation,
                                    index: Some(p.index),
                                    inbox: Some(p.inbox),
                                    idle: Some(p.idle),
                                    state: Some(p.state.to_string()),
                                    message: p.message,
                                    status: Some(p.status.clone()),
                                    unheard: Some(p.unheard),
                                    agent: p.agent.clone(),
                                })
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

impl PaneChange {
    pub fn from_journal(pane: u32, c: &journal::PaneChange) -> Self {
        use pane_change::Kind;
        let kind = match c {
            journal::PaneChange::Output { at, bytes } => Kind::Output(Output { at: *at, bytes: bytes.clone() }),
            journal::PaneChange::Size { cols, rows } => Kind::Size(Size { cols: (*cols).into(), rows: (*rows).into() }),
            journal::PaneChange::Reset { cols, rows, bytes, at } => {
                Kind::Reset(Reset { cols: (*cols).into(), rows: (*rows).into(), bytes: bytes.clone(), at: *at })
            }
            journal::PaneChange::Screen { snapshot, at } => {
                Kind::Screen(Model { deflated: deflate(snapshot), at: *at })
            }
            journal::PaneChange::Fullscreen { on } => Kind::Fullscreen(Fullscreen { on: *on }),
            journal::PaneChange::CommandStart { command, cwd, at } => {
                Kind::CommandStart(CommandStart { command: command.clone(), cwd: cwd.clone(), at: *at })
            }
            journal::PaneChange::CommandEnd { command, exit, secs, at } => {
                Kind::CommandEnd(CommandEnd { command: command.clone(), exit: *exit, secs: *secs, at: *at })
            }
            journal::PaneChange::Image { id, image } => Kind::Image((*id, image).into()),
        };
        PaneChange { pane, kind: Some(kind) }
    }
}

impl From<&journal::Entry> for Entry {
    fn from(e: &journal::Entry) -> Self {
        let change = match &e.change {
            journal::Change::Shape { shape } => entry::Change::Shape(shape.into()),
            journal::Change::Pane { pane, change } => entry::Change::Pane(PaneChange::from_journal(*pane, change)),
        };
        Entry { seq: e.seq, at: e.at, change: Some(change) }
    }
}

impl From<&journal::Snapshot> for Snapshot {
    fn from(s: &journal::Snapshot) -> Self {
        Snapshot {
            seq: s.seq,
            shape: Some((&s.shape).into()),
            panes: s
                .panes
                .iter()
                .map(|p| PaneScreen {
                    id: p.id,
                    fullscreen: p.fullscreen,
                    deflated: deflate(&p.screen),
                    at: p.at,
                    images: p.images.iter().map(|(id, i)| (*id, i).into()).collect(),
                })
                .collect(),
        }
    }
}

/// `msg` as protobuf, its length first (what a stream carries).
pub fn framed(msg: &impl Message) -> Vec<u8> {
    msg.encode_length_delimited_to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The handshake's `keepane_keys` (1.0.3): a keepane before it reads the
    /// answer as before and, its `keys` unset, sends no console records; one
    /// that sends none (1.0.2 said only `keys`) is read as taking no keys.
    #[test]
    fn the_keys_flag_in_the_answer_reads_both_ways() {
        /// `Answer` as keepane 1.0.2 has it.
        #[derive(Clone, PartialEq, Message)]
        struct Before {
            #[prost(string, tag = "1")]
            version: String,
            #[prost(string, optional, tag = "2")]
            refused: Option<String>,
            #[prost(uint64, tag = "3")]
            epoch: u64,
            #[prost(bool, tag = "4")]
            commands: bool,
            #[prost(bool, tag = "6")]
            keys: bool,
        }
        let now = Answer {
            version: "1.0.3".into(),
            refused: None,
            epoch: 5,
            commands: true,
            keys: false,
            views: true,
            keepane_keys: true,
        };
        let old = Before::decode(&now.encode_to_vec()[..]).unwrap();
        assert_eq!((old.version.as_str(), old.epoch, old.commands, old.keys), ("1.0.3", 5, true, false));
        let from_old = Before { version: "1.0.2".into(), refused: None, epoch: 3, commands: true, keys: true };
        let read = Answer::decode(&from_old.encode_to_vec()[..]).unwrap();
        assert_eq!((read.keepane_keys, read.epoch, read.commands), (false, 3, true));
    }

    /// A key goes across as keepane's key and comes back the same: a
    /// character (a capital, a Chinese one), a named key with Shift, Ctrl and
    /// Alt; one that is not a key (both or neither given, an unknown name, a
    /// name with modifiers in it) is none.
    #[test]
    fn a_key_goes_across_as_keepanes_key() {
        use crate::keys::Key as K;
        let keys: Vec<K> = ["a", "A", "中", "😀", "C-c", "M-x", "S-Enter", "Enter", "C-S-Up", "F12", "BSpace", "Space"]
            .iter()
            .map(|n| K::parse(n).unwrap_or_else(|| panic!("{n}")))
            .collect();
        let wire = ToServer {
            kind: Some(to_server::Kind::Keys(Keys { pane: 4, keys: keys.iter().map(Key::from).collect() })),
        };
        let back = ToServer::decode(&wire.encode_to_vec()[..]).unwrap();
        let Some(to_server::Kind::Keys(k)) = back.kind else { panic!("{back:?}") };
        assert_eq!(k.pane, 4);
        assert_eq!(k.keys.iter().filter_map(Key::key).collect::<Vec<_>>(), keys);
        assert_eq!(Key::from(&K::parse("Enter").unwrap()).named, "Enter", "by keepane's name");
        let none = [
            Key { char: Some(97), named: "Enter".into(), ..Default::default() },
            Key::default(),
            Key { named: "Frobnicate".into(), ..Default::default() },
            Key { named: "C-Enter".into(), ..Default::default() },
            Key { named: "a".into(), ..Default::default() },
            Key { char: Some(0xD800), ..Default::default() },
        ];
        for k in none {
            assert_eq!(k.key(), None, "{k:?}");
        }
        // The same over `/link/keys` (JSON).
        let json = serde_json::to_string(&Key::from(&K::parse("S-Enter").unwrap())).unwrap();
        assert_eq!(json, r#"{"named":"Enter","ctrl":false,"alt":false,"shift":true}"#);
        assert_eq!(serde_json::from_str::<Key>(r#"{"char":65}"#).unwrap().key(), K::parse("A"));
    }
    #[test]
    fn a_picture_note_goes_and_comes_back_the_same() {
        let image = crate::server::kitty::Image {
            hash: "c".repeat(64),
            format: crate::server::kitty::Format::Webp,
            width: 640,
            height: 480,
            cells: Some((30, 11)),
        };
        let e = journal::Entry {
            seq: 2,
            at: 0,
            change: journal::Change::Pane {
                pane: 4,
                change: journal::PaneChange::Image { id: 9, image: image.clone() },
            },
        };
        let wire = ToClient { kind: Some(to_client::Kind::Entry((&e).into())) };
        let back = ToClient::decode_length_delimited(&framed(&wire)[..]).unwrap();
        let Some(to_client::Kind::Entry(Entry { change: Some(entry::Change::Pane(pc)), .. })) = back.kind else {
            panic!("{back:?}")
        };
        let Some(pane_change::Kind::Image(note)) = pc.kind else { panic!("{pc:?}") };
        assert_eq!((pc.pane, note.id, note.image()), (4, 9, Some(image.clone())));
        // Not placed: no cells; a kind not known: none.
        let unplaced = crate::server::kitty::Image { cells: None, ..image };
        assert_eq!(ImageNote::from((1, &unplaced)).image(), Some(unplaced));
        assert_eq!(ImageNote { format: "tiff".into(), ..Default::default() }.image(), None);
    }

    #[test]
    fn a_change_goes_and_comes_back_the_same() {
        let e = journal::Entry {
            seq: 7,
            at: 1_700_000_000_000,
            change: journal::Change::Pane {
                pane: 3,
                change: journal::PaneChange::CommandEnd { command: "make".into(), exit: Some(-2), secs: 4, at: 99 },
            },
        };
        let wire = ToClient { kind: Some(to_client::Kind::Entry((&e).into())) };
        let bytes = framed(&wire);
        let back = ToClient::decode_length_delimited(&bytes[..]).unwrap();
        assert_eq!(back, wire);
        // A field this side does not know (a newer keepane's) is skipped.
        let mut newer = Hello { since: Some(5), version: "9.9.9".into(), time: 0, epoch: None }.encode_to_vec();
        newer.extend_from_slice(&[0x9a, 0x06, 0x02, b'h', b'i']); // field 99, a string
        assert_eq!(Hello::decode(&newer[..]).unwrap().since, Some(5));
    }

    #[test]
    fn a_screen_goes_deflated_and_comes_back_whole() {
        let mut p = vt100::Parser::new(50, 200, 1000);
        for i in 0..300 {
            p.process(format!("\x1b[3{}mline {i} of a long listing\x1b[0m\r\n", i % 8).as_bytes());
        }
        let snap = p.screen().snapshot();
        let small = deflate(&snap);
        assert!(small.len() * 4 < snap.len(), "{} -> {}", snap.len(), small.len());
        assert_eq!(inflate(&small, snap.len()).unwrap(), snap);
        assert!(inflate(&small, snap.len() - 1).is_none(), "bigger than asked: refused");
        assert!(inflate(b"not deflate", 100).is_none() || inflate(b"not deflate", 100).is_some_and(|v| v.len() <= 100));
    }
}
