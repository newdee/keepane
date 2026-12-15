//! Sessions of another machine, kept here as sessions of this server
//! (docs/design/link.md, decision 17). A copy (`link_mirror`) hands every
//! shape and every pane change here: the machine's sessions become sessions
//! here, named `name@host:port`, their windows and panes placed as they are
//! there and each pane's model fed the bytes the pane there printed. They
//! are attached to, looked at, switched between and typed into like any
//! other. What changes their shape (a split, a kill, a resize) is that
//! machine's to do: asked for here, it is sent there and done by it
//! (`mirror_route`, `link_feed::stream_command`). Looking at one from here
//! never resizes it there: a client smaller than the session sees part of
//! it.
//!
//! None of them is this machine's own: they are not saved, not told to the
//! machines that copy this one, and a bare name never names them (`name`
//! is this machine's session `name`; `host:port/name` the other's).

use std::collections::{HashMap, HashSet};
use std::io::{self, Write};
use std::time::Instant;

use tokio::sync::mpsc::UnboundedSender;

use super::layout::{self, Node, Rect};
use super::pane::{Callbacks, Pane, RemotePane, There};
use super::{Chrome, PaneId, Server, Session, SessionId, Window, WindowId};
use crate::command::{Cmd, Target};
use crate::link_proto::{self as proto, ToServer, to_server};

/// Which machine's session a session is (`Session::remote`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RemoteSession {
    /// The machine's public key, as paired.
    pub key: String,
    /// `host:port`, as the session's name shows it.
    pub addr: String,
    /// Its id there.
    pub id: u32,
}

/// A session as a person last went to it (`Server::last_place`), known
/// across its copy going and coming back: this machine's by its id, another
/// machine's by that machine's key and its id there; with its name, to say
/// it, and why its copy went when it did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Place {
    sid: SessionId,
    remote: Option<(String, u32)>,
    name: String,
    gone: Option<String>,
}
/// A window of another machine (`Window::remote`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RemoteWindow {
    /// Its id there.
    pub id: u32,
    /// Zoomed there: one pane drawn, the whole window's size. Which one is
    /// chosen here, as any pane is.
    pub zoomed: bool,
    /// The pane zoomed there (its id here): where the one chosen here is
    /// drawn.
    pub zoomed_pane: Option<PaneId>,
    /// Where its panes are there, as told: placed here again whenever the
    /// window area or what the panes give up around them changes here
    /// (`Window::relayout`).
    pub placed: Vec<Placed>,
    /// Its `#{window_index}` there (its own base-index).
    pub index: u64,
}

/// A pane of another machine's window where it is there (its id here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Placed {
    pub id: PaneId,
    pub x: u32,
    pub y: u32,
    pub cols: u16,
    pub rows: u16,
}

/// Where bytes put into a pane of another machine go (a paste, the mouse,
/// `send-keys`; keys typed go as `RemoteKeys`): that machine's copy's
/// connection (`link_mirror`), which sends them on while it is up and lets
/// them go while it is down (input into a dead link is never typed minutes
/// later).
pub(super) struct RemoteInput {
    pub pane: u32,
    pub tx: UnboundedSender<ToServer>,
}

impl Write for RemoteInput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let input = proto::Input { pane: self.pane, bytes: buf.to_vec() };
        let _ = self.tx.send(ToServer { kind: Some(to_server::Kind::Input(input)) });
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Where the keys typed into a pane of another machine go, as keepane's keys
/// (`link_proto::Keys`): that machine makes them into what its program
/// reads, by its system and the pane's modes there. Sent and let go as
/// `RemoteInput` is.
pub(super) struct RemoteKeys {
    pub pane: u32,
    pub tx: UnboundedSender<ToServer>,
}

impl RemoteKeys {
    pub fn send(&self, key: &crate::keys::Key) {
        let keys = proto::Keys { pane: self.pane, keys: vec![key.into()] };
        let _ = self.tx.send(ToServer { kind: Some(to_server::Kind::Keys(keys)) });
    }
}

/// A new model for a pane of another machine: a snapshot's or a screen's
/// (`set_remote_model`), and the bytes of output it has been fed.
pub(super) type Model = (vt100::Parser<Callbacks>, u64);

/// A size from the wire: 1 to 1000.
pub(super) fn dim(v: u32) -> Result<u16, String> {
    u16::try_from(v).ok().filter(|v| (1..=1000).contains(v)).ok_or_else(|| format!("a size of {v}"))
}

/// A pane's model as a snapshot or a screen change sends it, read back.
pub(super) fn model_of(snapshot: &[u8]) -> Option<vt100::Parser<Callbacks>> {
    let mut parser = vt100::Parser::new_with_callbacks(1, 1, 0, Callbacks::default());
    parser.screen_mut().restore(snapshot).then_some(parser)
}

/// Where a window of another machine's panes are drawn here: where they
/// are there, from the top left of this session's window area. Their
/// rectangles there include what the panes give up around them
/// (`pane-border-status`, `pane-frames`); taken as given up as they are
/// here, so the same options on both machines draw the same picture.
/// `zoomed`: the pane zoomed there, the only one drawn.
pub(super) fn place(placed: &[Placed], zoomed: Option<PaneId>, area: Rect, chrome: Chrome) -> Vec<(PaneId, Rect)> {
    let panes: Vec<&Placed> = placed.iter().filter(|p| zoomed.is_none_or(|z| z == p.id)).collect();
    let (pad_x, pad_y) = match chrome {
        Chrome::Frames => (1, 1),
        Chrome::Status(true) => (0, 1),
        Chrome::Status(false) | Chrome::Lines => (0, 0),
    };
    let ox = panes.iter().map(|p| p.x).min().unwrap_or(0).saturating_sub(pad_x);
    let oy = panes.iter().map(|p| p.y).min().unwrap_or(0).saturating_sub(pad_y);
    let at = |v: u32, o: u32, base: u16| base.saturating_add(u16::try_from(v - o).unwrap_or(u16::MAX));
    panes
        .into_iter()
        .map(|p| (p.id, Rect { x: at(p.x, ox, area.x), y: at(p.y, oy, area.y), w: p.cols, h: p.rows }))
        .collect()
}

impl Server {
    /// A pane of machine `key`'s copy, by its id there.
    pub(super) fn mirror_pane_mut(&mut self, key: &str, id: u32) -> Option<&mut Pane> {
        self.sessions
            .iter_mut()
            .filter(|s| s.remote.as_ref().is_some_and(|r| r.key == key))
            .flat_map(|s| s.windows.iter_mut())
            .flat_map(|w| w.panes.iter_mut())
            .find(|p| p.remote.is_some_and(|r| r.id == id))
    }

    /// The panes of machine `key`'s copy, by their ids there.
    pub(super) fn mirror_panes(&self, key: &str) -> Vec<&Pane> {
        let mut panes: Vec<&Pane> = self
            .sessions
            .iter()
            .filter(|s| s.remote.as_ref().is_some_and(|r| r.key == key))
            .flat_map(|s| s.windows.iter())
            .flat_map(|w| w.panes.iter())
            .collect();
        panes.sort_by_key(|p| p.remote.map(|r| r.id));
        panes
    }

    /// Machine `key`'s sessions here made what `shape` says they are there:
    /// new ones made, gone ones dropped, the rest changed in place, each
    /// window and pane kept (with what it shows) when it is still there,
    /// wherever it moved. What a client chose to look at (a window, a pane)
    /// stays chosen while it is there. `models`: new models of panes (a
    /// snapshot's), by their ids there.
    pub(super) fn mirror_shape(
        &mut self,
        key: &str,
        addr: &str,
        input: &UnboundedSender<ToServer>,
        shape: &proto::Shape,
        mut models: HashMap<u32, Model>,
    ) {
        let mine = |s: &Session| s.remote.as_ref().is_some_and(|r| r.key == key);
        // What is there now, taken out, to go back where the shape has it.
        let mut panes: HashMap<u32, Pane> = HashMap::new();
        let mut windows: HashMap<u32, Window> = HashMap::new();
        let mut chosen: HashMap<SessionId, (Option<WindowId>, Option<WindowId>)> = HashMap::new();
        for s in self.sessions.iter_mut().filter(|s| mine(s)) {
            chosen.insert(s.id, (s.window().map(|w| w.id), s.last));
            for mut w in s.windows.drain(..) {
                for p in w.panes.drain(..) {
                    if let Some(r) = p.remote {
                        panes.insert(r.id, p);
                    }
                }
                if let Some(r) = &w.remote {
                    windows.insert(r.id, w);
                }
            }
        }
        let history = self.opts.history_limit;
        let chrome = self.chrome();
        let mut kept: HashSet<SessionId> = HashSet::new();
        for rs in &shape.sessions {
            let (cols, rows) = (dim(rs.cols).unwrap_or(80), dim(rs.rows).unwrap_or(24));
            let area = self.window_area(cols, rows);
            let mut built: Vec<Window> = Vec::new();
            let mut current = None;
            for rw in rs.windows.iter().filter(|w| !w.panes.is_empty()) {
                let mut w = match windows.remove(&rw.id) {
                    Some(w) => w,
                    None => {
                        let id = self.alloc_id();
                        new_window(id, rw.id)
                    }
                };
                let mut ids = Vec::new();
                for rp in &rw.panes {
                    let mut p = match panes.remove(&rp.id) {
                        Some(p) => p,
                        None => {
                            let (c, r) = (dim(rp.cols).unwrap_or(80), dim(rp.rows).unwrap_or(24));
                            let parser = vt100::Parser::new_with_callbacks(r, c, history, Callbacks::default());
                            let writer = Box::new(RemoteInput { pane: rp.id, tx: input.clone() });
                            let keys = RemoteKeys { pane: rp.id, tx: input.clone() };
                            let id = self.alloc_id();
                            Pane::remote(
                                id,
                                RemotePane { id: rp.id, at: 0 },
                                parser,
                                writer,
                                keys,
                                self.pane_tx.clone(),
                            )
                        }
                    };
                    if let Some((parser, at)) = models.remove(&rp.id) {
                        p.set_remote_model(parser, at);
                    }
                    // What that machine says is shown here (the status line,
                    // `list-panes`, the dashboard): no control characters.
                    p.title = super::link_tree::printable(&rp.title, 1024);
                    p.command = super::link_tree::printable(&rp.command, 1024);
                    p.cwd = rp.cwd.as_deref().map(|c| super::link_tree::printable(c, 4096));
                    p.exit_code = rp.exited;
                    // Its name there, to be read here (`#{pane_name}`, `C-b v`);
                    // `%name` never finds it (`pane_by_name`), and a rename
                    // is done there. A name no keepane gives (control
                    // characters, say) is none. Its work mode stays that
                    // machine's: one here would have messages delivered into
                    // it from here.
                    p.actor.name = rp.name.clone().filter(|n| super::actor::check_name(n).is_ok());
                    p.there = There {
                        mode: super::link_tree::printable(&rp.mode, 32),
                        index: rp.index,
                        inbox: rp.inbox,
                        idle: rp.idle,
                        state: rp.state.as_deref().map(|s| super::link_tree::printable(s, 32)),
                        message: rp.message,
                        status: rp.status.as_deref().map(|s| super::link_tree::printable(s, 256)),
                        unheard: rp.unheard,
                        // Text from the wire: printable, short, as shown.
                        agent: rp.agent.as_ref().map(|a| {
                            let short = |s: &str| super::link_tree::printable(s, 64);
                            crate::link_proto::AgentShape {
                                kind: short(&a.kind),
                                model: short(&a.model),
                                cost: short(&a.cost),
                                tokens: short(&a.tokens),
                                context: short(&a.context),
                                limit: short(&a.limit),
                            }
                        }),
                    };
                    ids.push(p.id);
                    w.panes.push(p);
                }
                let theirs = rw.panes.iter().position(|p| p.id == rw.active).map_or(ids[0], |i| ids[i]);
                // The pane looked at here is chosen here: what that machine
                // looks at (a zoom there included) moves it only when it is
                // gone. Zoomed there, the pane chosen here is drawn where
                // the zoomed one is (`zoom_on_active`).
                let zoomed_pane = rw.zoomed.then_some(theirs);
                if !ids.contains(&w.active) {
                    w.active = theirs;
                }
                w.last_pane = w.last_pane.filter(|id| ids.contains(id));
                w.name = super::link_tree::printable(&rw.name, 256);
                let placed = rw
                    .panes
                    .iter()
                    .zip(&ids)
                    .map(|(p, &id)| Placed {
                        id,
                        x: p.x,
                        y: p.y,
                        cols: dim(p.cols).unwrap_or(1),
                        rows: dim(p.rows).unwrap_or(1),
                    })
                    .collect();
                w.remote =
                    Some(Box::new(RemoteWindow { id: rw.id, zoomed: rw.zoomed, zoomed_pane, placed, index: rw.index }));
                let mut node = layout::parse_layout(&rw.layout)
                    .ok()
                    .filter(|n| n.panes().len() == ids.len())
                    .or_else(|| layout::Preset::EvenHorizontal.build(&ids))
                    .unwrap_or(Node::Leaf(ids[0]));
                node.set_panes(&ids);
                w.layout = node;
                w.relayout(area, chrome);
                if rw.index == rs.current {
                    current = Some(built.len());
                }
                built.push(w);
            }
            if built.is_empty() {
                continue;
            }
            let at = self.sessions.iter().position(|s| mine(s) && s.remote.as_ref().is_some_and(|r| r.id == rs.id));
            let sid = match at {
                Some(i) => self.sessions[i].id,
                None => {
                    let sid = self.alloc_id();
                    self.sessions.push(Session {
                        id: sid,
                        name: String::new(),
                        windows: Vec::new(),
                        cur: 0,
                        last: None,
                        cols,
                        rows,
                        created: Instant::now(),
                        created_at: chrono::Local::now().timestamp(),
                        last_used: Instant::now(),
                        remote: Some(RemoteSession { key: key.to_string(), addr: addr.to_string(), id: rs.id }),
                    });
                    sid
                }
            };
            kept.insert(sid);
            let (was, last) = chosen.get(&sid).copied().unwrap_or((None, None));
            let s = self.session_mut(sid).expect("just found or made");
            s.name = format!("{}@{addr}", super::link_tree::printable(&rs.name, 256));
            if let Some(r) = s.remote.as_mut() {
                r.addr = addr.to_string();
            }
            (s.cols, s.rows) = (cols, rows);
            s.cur = was.and_then(|id| built.iter().position(|w| w.id == id)).or(current).unwrap_or(0);
            s.last = last.filter(|id| built.iter().any(|w| w.id == *id));
            s.windows = built;
        }
        let gone: Vec<SessionId> =
            self.sessions.iter().filter(|s| mine(s) && !kept.contains(&s.id)).map(|s| s.id).collect();
        for sid in gone {
            self.drop_mirror_session(sid, &format!("the session is gone from {addr}"));
        }
        // A window split, zoomed or closed there: whether it is one pane now.
        self.remote_fit_all(key);
    }

    /// A session that is this machine's own; another machine's copied here
    /// is that machine's to change (`what`: what was to be done).
    pub(super) fn own_session(&self, sid: SessionId, what: &str) -> Result<(), String> {
        match self.session(sid).map(|s| (&s.name, &s.remote)) {
            Some((name, Some(r))) => Err(format!("{name} is a session of {}: only that machine can {what}", r.addr)),
            _ => Ok(()),
        }
    }

    /// Every session of machine `key` dropped: its copy stopped.
    pub(super) fn mirror_forget(&mut self, key: &str, why: &str) {
        let ids: Vec<SessionId> =
            self.sessions.iter().filter(|s| s.remote.as_ref().is_some_and(|r| r.key == key)).map(|s| s.id).collect();
        for sid in ids {
            self.drop_mirror_session(sid, why);
        }
    }

    /// A session of another machine taken away (nothing ran here to end).
    /// A client in it goes to this machine's session used last and reads
    /// why, a key putting that away; with none here, it is detached. Where
    /// a person last was keeps why it went, for the next attach.
    fn drop_mirror_session(&mut self, sid: SessionId, why: &str) {
        let Some(pos) = self.sessions.iter().position(|s| s.id == sid) else { return };
        let s = self.sessions.remove(pos);
        let mine = s.remote.as_ref().map(|r| (r.key.clone(), r.id));
        if let Some(p) = self.last_place.as_mut().filter(|p| p.remote.is_some() && p.remote == mine) {
            p.gone = Some(why.to_string());
        }
        let clients: Vec<_> = self.clients.values().filter(|c| c.session == Some(sid)).map(|c| c.id).collect();
        let here = self.resolve_session(None, None).ok();
        for cid in clients {
            match here {
                Some(to) => self.move_client(cid, to, &format!("{} is gone: {why}", s.name)),
                None => self.detach(cid, why),
            }
        }
        log::info!("session {}: {why}", s.name);
    }

    /// Client `cid` put in session `to`, `said` shown over it until a key.
    pub(super) fn move_client(&mut self, cid: super::ClientId, to: SessionId, said: &str) {
        let name = self.session(to).map(|s| s.name.clone()).unwrap_or_default();
        let Some(c) = self.clients.get_mut(&cid) else { return };
        c.session = Some(to);
        c.last_session = None;
        c.last_grid = None;
        c.prompt = None;
        c.chooser = None;
        c.popup = None;
        c.overlay = Some(super::Overlay::new(vec![said.to_string(), format!("This is {name}; any key closes this.")]));
        self.note_place(to);
        self.fit_session(to, Some(cid));
    }

    /// Session `sid` is where a person went last.
    pub(super) fn note_place(&mut self, sid: SessionId) {
        if let Some(s) = self.session(sid) {
            let remote = s.remote.as_ref().map(|r| (r.key.clone(), r.id));
            self.last_place = Some(Place { sid, remote, name: s.name.clone(), gone: None });
        }
    }

    /// The session an attach naming none goes to: where a person last was
    /// (another machine's too, decision 24); when that was another
    /// machine's and it is not here now, this machine's used last, with
    /// why for the client to read (`attach_note`); else this machine's used
    /// last, else any.
    pub(super) fn attach_back(&mut self, cid: super::ClientId) -> Result<SessionId, String> {
        let here = |s: &Self| s.resolve_session(None, None);
        let Some(p) = self.last_place.clone() else {
            return here(self).or_else(|e| self.sessions.first().map(|s| s.id).ok_or(e));
        };
        let now = match &p.remote {
            Some(r) => {
                self.sessions.iter().find(|s| s.remote.as_ref().map(|x| (x.key.clone(), x.id)).as_ref() == Some(r))
            }
            None => self.sessions.iter().find(|s| s.id == p.sid && s.remote.is_none()),
        };
        // There, unless its machine's connection is lost: a copy as last seen
        // is not where to go back to (said, as for one gone).
        let lost = p.remote.as_ref().and_then(|(key, _)| self.mirror_lost(key));
        if let Some(s) = now
            && lost.is_none()
        {
            return Ok(s.id);
        }
        let sid = here(self).or_else(|e| self.sessions.first().map(|s| s.id).ok_or(e))?;
        if p.remote.is_some() {
            let why = lost.or(p.gone).unwrap_or_else(|| "its machine is not connected".to_string());
            let name = self.session(sid).map(|s| s.name.clone()).unwrap_or_default();
            self.attach_note =
                Some((cid, format!("{} is not here now: {why}\nThis is {name}; any key closes this.", p.name)));
        }
        Ok(sid)
    }

    /// The session named `host:port/name` (or `host:port/$id`, its id
    /// there) among the sessions of other machines kept here.
    pub(super) fn mirror_session(&self, machine: &str, name: &str) -> Option<SessionId> {
        let id = name.strip_prefix('$').and_then(|n| n.parse::<u32>().ok());
        self.sessions
            .iter()
            .filter(|s| s.remote.as_ref().is_some_and(|r| r.addr == machine))
            .find(|s| {
                let r = s.remote.as_ref().expect("filtered");
                id == Some(r.id) || s.name.strip_suffix(&format!("@{machine}")) == Some(name)
            })
            .map(|s| s.id)
    }

    /// A command line another machine sent about one of this machine's
    /// sessions (`link_feed::stream_command`), read: one that changes a
    /// session's shape (`there_targets`), every place named and this
    /// machine's own (never a third machine's copied here, nor one on
    /// another machine). With the session it is about first.
    pub(super) fn command_from_machine(&self, line: &str) -> Result<(Cmd, SessionId), String> {
        let mut cmd = match crate::command::parse_line(line) {
            Ok(Some(c)) => c,
            Ok(None) => return Err("an empty command".into()),
            Err(e) => return Err(e),
        };
        let first = first_target(&cmd);
        let Some(targets) = there_targets(&mut cmd) else {
            return Err(format!("not a command another machine runs here: {line}"));
        };
        for (t, level) in targets {
            let Some(t) = t.as_ref() else {
                if matches!(level, Level::Optional) {
                    continue;
                }
                return Err(format!("{line}: every place is named"));
            };
            if t.remote.is_some() {
                return Err(format!("{line}: names a place on another machine"));
            }
            let sid = self.resolve_session(Some(t), None)?;
            if self.session(sid).is_some_and(|s| s.remote.is_some()) {
                return Err(format!("{line}: names a session copied here from another machine"));
            }
        }
        let sid = self.resolve_session(first.as_ref(), None)?;
        Ok((cmd, sid))
    }
    /// Where `cmd` runs when it is about a session of another machine copied
    /// here: one that changes that session's shape (a split, a kill, a
    /// resize, a rename) is sent to that machine and runs there
    /// (`mirror_send`); one that would do something of this machine's to it
    /// (pipe its output to a program here, save it here) is refused; one
    /// that moves a pane between machines is refused. None: it is not about
    /// such a session, or it only looks, chooses what to look at, copies
    /// out or types in, and runs here as it is.
    pub(super) fn mirror_route(&mut self, cmd: &Cmd, cid: Option<super::ClientId>) -> Option<super::Outcome> {
        use super::Outcome;
        if let Some((targets, what)) = refused_on_copy(cmd) {
            for t in targets {
                let Ok(sid) = self.resolve_session(t, cid) else { continue };
                if let Some(s) = self.session(sid)
                    && let Some(r) = &s.remote
                {
                    return Some(Outcome::Error(format!(
                        "{} is a session of {}: only that machine can {what}",
                        s.name, r.addr
                    )));
                }
            }
            return None;
        }
        // (Most commands are none of these: none to route.)
        if targets_of(cmd).is_empty() {
            return None;
        }
        let mut there = cmd.clone();
        let follow = matches!(
            cmd,
            Cmd::SplitWindow { detached: false, .. } | Cmd::NewWindow { detached: false, .. } | Cmd::BreakPane { .. }
        );
        let marked = self.marked;
        let targets = there_targets(&mut there)?;
        // Where each target is here; a pane marked here stands for a missing
        // join-pane source, as it does here.
        let mut places = Vec::new();
        for (t, level) in &targets {
            let found = match (t.as_ref(), level) {
                (None, Level::Source) => match marked.and_then(|p| self.window_of_pane(p).map(|(s, w)| (s, w, p))) {
                    Some(place) => Some(place),
                    None => continue,
                },
                (None, Level::Optional) => continue,
                _ => self.resolve(t.as_ref(), cid).ok(),
            };
            places.push(found);
        }
        let machines: Vec<Option<String>> = places
            .iter()
            .map(|p| p.and_then(|(sid, _, _)| self.session(sid)).and_then(|s| s.remote.as_ref().map(|r| r.key.clone())))
            .collect();
        if machines.iter().all(Option::is_none) {
            return None;
        }
        let key = machines.iter().flatten().next().cloned().expect("one is");
        if machines.iter().any(|m| m.as_deref() != Some(key.as_str())) {
            return Some(Outcome::Error(
                "a pane cannot move between machines: its program runs on the machine it was started on".into(),
            ));
        }
        // Each target by that machine's ids for it.
        let mut places = places.into_iter();
        for (t, level) in targets {
            if t.is_none() && matches!(level, Level::Optional) {
                continue;
            }
            let Some((sid, widx, pid)) = places.next().flatten() else {
                // `move-window -t :5` names an index free there: the session's
                // id, the index as written.
                let sid = self.resolve_session(t.as_ref(), cid).ok()?;
                let rsid = self.session(sid)?.remote.as_ref()?.id;
                *t = Some(Target {
                    session: Some(format!("${rsid}")),
                    window: t.as_ref().and_then(|t| t.window.clone()),
                    ..Default::default()
                });
                continue;
            };
            let s = self.session(sid)?;
            let w = s.windows.get(widx)?;
            let rsid = s.remote.as_ref()?.id;
            let rwid = w.remote.as_ref()?.id;
            let rpid = w.pane(pid)?.remote?.id;
            *t = Some(match level {
                Level::Session => Target { session: Some(format!("${rsid}")), ..Default::default() },
                Level::Window => {
                    Target { session: Some(format!("${rsid}")), window: Some(format!("@{rwid}")), ..Default::default() }
                }
                Level::Pane | Level::Source | Level::Optional => Target {
                    session: Some(format!("${rsid}")),
                    window: Some(format!("@{rwid}")),
                    pane_id: Some(rpid),
                    ..Default::default()
                },
            });
        }
        let sid = self.resolve_session(first_target(cmd).as_ref(), cid).ok();
        Some(self.mirror_send(&key, there.to_string(), cid, sid.filter(|_| follow)))
    }
}

/// How much of a place a command's target names, as the machine it is sent
/// to is told it: its session, its window, its pane; a source pane that may
/// be missing (join-pane: then the pane marked), or a pane that may be left
/// out (swap-pane -U/-D: then none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Level {
    Session,
    Window,
    Pane,
    Source,
    Optional,
}

/// The commands run on the machine whose session it is (`mirror_route`
/// here, `stream_command` there), with their targets: what changes a
/// session's shape, and what a machine with all of that one does to its
/// panes there as it would here (a work mode, a directory, a pipe, a
/// recording, a save: run there, its files there; docs/design/permissions.md).
fn there_targets(cmd: &mut Cmd) -> Option<Vec<(&mut Option<Target>, Level)>> {
    use Level::*;
    Some(match cmd {
        Cmd::KillSession { target, all_but: false }
        | Cmd::RenameSession { target, .. }
        | Cmd::NewWindow { target, .. }
        | Cmd::ResizeWindow { target, .. } => vec![(target, Session)],
        Cmd::KillWindow { target, .. }
        | Cmd::RenameWindow { target, .. }
        | Cmd::SelectLayout { target, .. }
        | Cmd::RotateWindow { target, .. } => vec![(target, Window)],
        Cmd::SwapWindow { src, dst, .. } => vec![(src, Window), (dst, Window)],
        Cmd::SplitWindow { target, .. }
        | Cmd::KillPane { target, .. }
        | Cmd::PaneTitle { target, title: Some(_), .. }
        | Cmd::ResizePane { target, .. }
        | Cmd::BreakPane { target }
        | Cmd::RespawnPane { target, .. }
        | Cmd::RenamePane { target, .. } => vec![(target, Pane)],
        Cmd::SwapPane { target, source, .. } => vec![(target, Pane), (source, Optional)],
        // The pane's new place first: the session the command is about.
        Cmd::JoinPane { src, dst, .. } => vec![(dst, Pane), (src, Source)],
        Cmd::SetWorkMode { target, .. }
        | Cmd::SetCwd { target, .. }
        | Cmd::PipePane { target, .. }
        | Cmd::Record { target, .. } => vec![(target, Pane)],
        // A pane's own environment is kept where the pane runs (a keepane
        // before 1.15 there says it runs no such command). Without -t it is
        // this machine's table: nothing to route.
        Cmd::SetEnvironment { target: target @ Some(_), .. }
        | Cmd::ShowEnvironment { target: target @ Some(_), .. } => {
            vec![(target, Pane)]
        }
        Cmd::SaveSession { target, all: false } => vec![(target, Session)],
        // What the board reads of a pane (its events, its agent's trace, its
        // directories, a file, its repository): asked of the machine it runs
        // on when `-t` names it, as is (no -t: this machine's, as ever).
        Cmd::ListEvents { target, .. }
        | Cmd::TracePane { target, .. }
        | Cmd::ListDir { target, .. }
        | Cmd::PreviewFile { target, .. }
        | Cmd::GitView { target, .. } => vec![(target, Optional)],
        // Its inbox and what is in it (a message's record, its place in the
        // queue, deleted or brought back), its agent's being ready, a task,
        // its session's tasks: by that machine's numbers, so asked there.
        Cmd::ListMessages { target, all: false, .. }
        | Cmd::TraceMessage { target, wait: None, .. }
        | Cmd::DropMessage { target, .. }
        | Cmd::MoveMessage { target, .. }
        | Cmd::ShowTask { target, .. }
        | Cmd::PaneReady { target, .. } => vec![(target, Optional)],
        Cmd::ListTasks { target } => vec![(target, Session)],
        _ => return None,
    })
}

/// A command another machine sends only to read (`there_targets`'s looks):
/// answered, not kept in the event log nor followed by a push of what
/// changed (nothing did), as the board asks every second.
pub(super) fn is_look(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::ListEvents { .. }
            | Cmd::TracePane { .. }
            | Cmd::ListDir { .. }
            | Cmd::PreviewFile { .. }
            | Cmd::GitView { .. }
            | Cmd::ListMessages { all: false, .. }
            | Cmd::TraceMessage { wait: None, .. }
            | Cmd::ShowTask { .. }
            | Cmd::ListTasks { .. }
            | Cmd::ShowEnvironment { .. }
    )
}

/// The most columns of a machine's name in a line of text (a question, a
/// heading): the name is the machine's own to say and can be any length
/// (a macOS runner's is over 60 columns), and what follows it in the line
/// (its address, the keys, `(y/n)`) is to stay in sight. A longer name
/// ends in `…`.
pub(super) const NAME_MOST: usize = 24;

/// A machine's name as a line of text says it: at most `NAME_MOST` columns.
pub(super) fn name_said(name: &str) -> String {
    super::truncate(name, NAME_MOST)
}

/// A question about something of another machine, the machine said after
/// it: a long name cut at the screen's edge never hides what is asked.
pub(super) fn asked_on(question: &str, machine: Option<&str>) -> String {
    match machine {
        Some(m) => format!("{question}  on {m}"),
        None => question.to_string(),
    }
}

/// The question before a machine's pairing is forgotten (`D` on its block
/// in the chart): what is asked first, then the machine (`said`).
pub(super) fn forget_asked(said: &str) -> String {
    format!("forget this machine? pairing again takes `link add` (y/n)  {said} ")
}

/// The question before what a machine has here is taken back (`R` on its
/// block in the chart): `link allow --none`, still paired.
pub(super) fn revoke_asked(said: &str) -> String {
    format!("take back all it has here? still paired (y/n)  {said} ")
}

impl Server {
    /// The machine a session is of, as a person reads it: `DFINE
    /// (100.64.0.3:7681)`, its address alone until it said its name; none
    /// for a session of this machine.
    pub(super) fn machine_said(&self, sid: super::SessionId) -> Option<String> {
        let addr = &self.session(sid)?.remote.as_ref()?.addr;
        Some(self.machine_at(addr))
    }

    /// The machine paired at `addr`, as a person reads it in a line: its
    /// name (at most `NAME_MOST` columns) and its address, the address
    /// alone until it said its name.
    pub(super) fn machine_at(&self, addr: &str) -> String {
        match self.machine_name(addr) {
            Some(name) => format!("{} ({addr})", name_said(name)),
            None => addr.to_string(),
        }
    }

    /// The other machine a kill is done on (`kill-pane`, `kill-window`,
    /// `kill-session` of a session of it): said in the question before
    /// it, since what it closes is not on this machine (decision 20).
    pub(super) fn kill_is_on(&self, cmd: &Cmd, cid: Option<super::ClientId>) -> Option<String> {
        let target = match cmd {
            Cmd::KillPane { target, .. } | Cmd::KillWindow { target, .. } | Cmd::KillSession { target, .. } => target,
            _ => return None,
        };
        self.machine_said(self.resolve_session(target.as_ref(), cid).ok()?)
    }
}

/// The target a command is about first: its session is the one a split or
/// a new window puts the eye in.
fn first_target(cmd: &Cmd) -> Option<Target> {
    targets_of(cmd).into_iter().next().flatten()
}

/// The targets of a command, as `there_targets` lists them: one table, so a
/// command it routes is never one this does not see (a work mode set on a
/// pane there went unrouted while the two were kept apart, 2026-11-30).
fn targets_of(cmd: &Cmd) -> Vec<Option<Target>> {
    let mut copy = cmd.clone();
    there_targets(&mut copy).map(|ts| ts.into_iter().map(|(t, _)| t.clone()).collect()).unwrap_or_default()
}
/// The commands whose meaning mixes two machines, refused for a session of
/// another with what they would have done: killing every other session (of
/// which machine?), fitting it to a phone of this one's page.
fn refused_on_copy(cmd: &Cmd) -> Option<(Vec<Option<&Target>>, &'static str)> {
    Some(match cmd {
        Cmd::KillSession { target, all_but: true } => (vec![target.as_ref()], "be the one session kept"),
        Cmd::WebFit { target, .. } => (vec![target.as_ref()], "size it to a phone"),
        _ => return None,
    })
}

/// A window of another machine, empty: its panes go in next.
fn new_window(id: WindowId, remote: u32) -> Window {
    Window {
        id,
        name: String::new(),
        layout: Node::Leaf(0),
        panes: Vec::new(),
        active: 0,
        last_pane: None,
        zoomed: false,
        layout_preset: None,
        synchronized: false,
        rects: Vec::new(),
        layout_rects: Vec::new(),
        alert_activity: false,
        alert_bell: false,
        alert_silence: false,
        alert_mail: false,
        last_output: Instant::now(),
        anim: None,
        remote: Some(Box::new(RemoteWindow {
            id: remote,
            zoomed: false,
            zoomed_pane: None,
            placed: Vec::new(),
            index: 0,
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Panes 10 and 11 (10x4) at those places there.
    fn window(panes: &[(u32, u32)]) -> Vec<Placed> {
        panes.iter().zip([10, 11]).map(|(&(x, y), id)| Placed { id, x, y, cols: 10, rows: 4 }).collect()
    }

    /// Where the panes go: from the top left of the window area here, the
    /// row or column a border or frame takes there taken as taken here.
    #[test]
    fn panes_go_where_they_are_there_from_the_window_area_here() {
        let area = Rect { x: 0, y: 1, w: 80, h: 23 };
        let rects = |w: &[Placed], chrome| place(w, None, area, chrome);
        let side = window(&[(0, 0), (11, 0)]);
        assert_eq!(
            rects(&side, Chrome::Lines),
            [(10, Rect { x: 0, y: 1, w: 10, h: 4 }), (11, Rect { x: 11, y: 1, w: 10, h: 4 })]
        );
        // A status line at the top there: its area starts a row down.
        let down = window(&[(0, 1), (11, 1)]);
        assert_eq!(rects(&down, Chrome::Lines)[0].1.y, 1);
        // Border rows above the panes, here as there: the row stays.
        let bordered = window(&[(0, 2), (11, 2)]);
        assert_eq!(rects(&bordered, Chrome::Status(true))[0].1.y, 2);
        // Frames: a column and a row each side.
        let framed = window(&[(1, 1), (12, 1)]);
        assert_eq!(rects(&framed, Chrome::Frames)[0].1, Rect { x: 1, y: 2, w: 10, h: 4 });
        // Zoomed there: only the zoomed pane, the others' places ignored.
        let zoomed = window(&[(0, 0), (0, 0)]);
        assert_eq!(place(&zoomed, Some(11), area, Chrome::Lines), [(11, Rect { x: 0, y: 1, w: 10, h: 4 })]);
    }
}
