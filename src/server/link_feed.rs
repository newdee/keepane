//! The machine copied: a link stream's other end (docs/design/link.md,
//! decision 17; `crate::link_stream`). `keepane web` takes the connection
//! and hands the first handshake message here (`Event::LinkStream`): the
//! server holds the key, so it reads the message, checks the machine that
//! sent it (paired, and it has all of this machine as the request comes:
//! `--full`, over Tailscale or with `--lan`), answers, and gives the web
//! task the connection's keys and a feed of the journal's changes. The
//! feed starts after the number the other machine has, or, when those are
//! no longer kept (or it has none), with a snapshot.
//!
//! The server sends each batch of changes to every feed (`stream_push`).
//! A feed whose web task has more than `FEED_LIMIT` waiting (the network is
//! slower than the panes) is ended, as is one for a machine that no longer
//! has all of this one: the other machine connects again and goes on from
//! where it is.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::sync::{mpsc, oneshot};

use super::link_state::js;
use super::{Server, journal};
use crate::link;
use crate::link_proto::Answer;

/// What may wait for a feed's web task before it is ended.
pub const FEED_LIMIT: usize = 16 << 20;
/// The largest picture sent to a machine that asks for one: half a feed's
/// room, so a picture never ends the feed it goes on (a bigger one shows as
/// a label there).
pub const PICTURE_MOST: usize = FEED_LIMIT / 2;

/// Where this machine's terminals look: each of its own sessions' window
/// and the one before it, each window's pane and the one before it. Taken
/// before another machine's command runs and put back after
/// (`stream_command`), so that command moves nobody's eye here.
struct View {
    sessions: Vec<(super::SessionId, super::WindowId, Option<super::WindowId>)>,
    windows: Vec<(super::WindowId, super::PaneId, Option<super::PaneId>)>,
}

impl View {
    fn of(server: &Server) -> View {
        let own = || server.sessions.iter().filter(|s| s.remote.is_none());
        View {
            sessions: own().filter_map(|s| s.window().map(|w| (s.id, w.id, s.last))).collect(),
            windows: own().flat_map(|s| s.windows.iter()).map(|w| (w.id, w.active, w.last_pane)).collect(),
        }
    }

    /// The pane a command put the eye on in session `sid`: the window it
    /// went to, else a window whose pane it changed (a split in a window
    /// not shown), else the window shown.
    fn moved(&self, server: &Server, sid: super::SessionId) -> Option<super::PaneId> {
        let s = server.session(sid)?;
        let shown = s.window()?;
        if self.sessions.iter().any(|&(id, cur, _)| id == sid && cur != shown.id) {
            return Some(shown.active);
        }
        let changed = s.windows.iter().find(|w| self.windows.iter().any(|&(id, a, _)| id == w.id && a != w.active));
        Some(changed.unwrap_or(shown).active)
    }

    /// What is still there as it was. A zoomed window keeps the pane the
    /// command left: the zoomed one is the one it draws, there and on every
    /// machine copying it.
    fn put_back(self, server: &mut Server) {
        for (sid, cur, last) in self.sessions {
            let Some(s) = server.session_mut(sid) else { continue };
            if let Some(i) = s.windows.iter().position(|w| w.id == cur) {
                s.cur = i;
                if last.is_none_or(|l| s.windows.iter().any(|w| w.id == l)) {
                    s.last = last;
                }
            }
        }
        for (wid, active, last) in self.windows {
            let Some(w) = server.sessions.iter_mut().flat_map(|s| s.windows.iter_mut()).find(|w| w.id == wid) else {
                continue;
            };
            if w.zoomed || w.pane(active).is_none() {
                continue;
            }
            w.active = active;
            w.last_pane = last.filter(|l| w.pane(*l).is_some());
        }
    }
}

/// A connection's first handshake message, from `keepane web`.
pub struct StreamAsk {
    pub peer: IpAddr,
    pub msg1: Vec<u8>,
    pub reply: oneshot::Sender<StreamReply>,
}

/// What to answer, and, for a welcome, the keys and the feed.
pub struct StreamReply {
    pub msg2: Vec<u8>,
    pub open: Option<(snow::TransportState, Feed)>,
}

pub struct Feed {
    pub rx: mpsc::UnboundedReceiver<FeedItem>,
    /// What waits in `rx`, as `FeedItem::cost` counts it.
    pub queued: Arc<AtomicUsize>,
    /// Bytes the machine put into its copy of a pane (`link_proto::Input`):
    /// to the server, which puts it into the pane.
    pub input: Box<dyn Fn(u32, Vec<u8>) + Send + Sync>,
    /// Keys it typed into its copy of a pane, as typed (`link_proto::Keys`):
    /// to the server, which makes them into bytes for the pane here.
    pub keys: Box<dyn Fn(u32, Vec<crate::keys::Key>) + Send + Sync>,
    /// The size of its terminal looking at one of this machine's sessions
    /// (`link_proto::View`): session, columns, rows (0: no longer).
    pub view: Box<dyn Fn(u32, u32, u32) + Send + Sync>,
    /// A command it sends about one of this machine's sessions
    /// (`link_proto::Command`): to the server, which runs it if it is one
    /// that changes a session's shape, and replies on this feed.
    pub command: Box<dyn Fn(u64, String) + Send + Sync>,
    /// A picture it shows and has not (`link_proto::ImageWanted`), by its
    /// hash: to the server, which sends its bytes on this feed.
    pub image: Box<dyn Fn(String) + Send + Sync>,
}

pub enum FeedItem {
    Entry(journal::Entry),
    Snapshot(journal::Snapshot),
    /// What became of one of its commands, after the changes it made.
    Reply(crate::link_proto::Reply),
    /// A picture's bytes it asked for.
    Image(crate::link_proto::ImageData),
    /// The feed ends, and why.
    End(String),
}

impl FeedItem {
    pub fn cost(&self) -> usize {
        match self {
            FeedItem::Entry(e) => e.cost(),
            FeedItem::Snapshot(s) => s.panes.iter().map(|p| p.screen.len() + 64).sum::<usize>() + 256,
            FeedItem::Reply(r) => r.text.len() + 32,
            FeedItem::Image(d) => d.data.len() + 128,
            FeedItem::End(_) => 0,
        }
    }
}

/// A machine fed.
pub(super) struct Subscriber {
    key: String,
    ip: IpAddr,
    addr: String,
    tx: mpsc::UnboundedSender<FeedItem>,
    queued: Arc<AtomicUsize>,
    /// The number of the next change it gets.
    next: u64,
}

impl Subscriber {
    fn send(&self, item: FeedItem) -> bool {
        self.queued.fetch_add(item.cost(), Ordering::Relaxed);
        self.tx.send(item).is_ok()
    }
}

impl Server {
    /// A connection's first handshake message: answer it, and feed the
    /// machine when it may be.
    pub(super) fn link_stream_ask(&mut self, ask: StreamAsk) {
        let refused_here = match &self.web {
            None => Some("keepane web is off on this machine".to_string()),
            Some(w) if w.read_only() => Some("read-only: this machine takes nothing from other machines".into()),
            Some(_) => None,
        };
        let l = match self.link() {
            Ok(l) => l,
            Err(e) => {
                log::warn!("link stream: {e}");
                return;
            }
        };
        // A first message that does not check out gets no answer at all:
        // it may not be from a keepane, and nothing is learnt from it.
        let opening = match crate::link_stream::open(&l.id.x25519_secret(), &ask.msg1) {
            Ok(o) => o,
            Err(e) => {
                log::info!("link stream from {}: {e:#}", ask.peer);
                return;
            }
        };
        let peer = l.peers.iter().find(|p| crate::link_stream::x25519_public(&p.key) == Some(opening.remote)).cloned();
        // A first message recorded and sent again: too old, or its ephemeral
        // key (its first 32 bytes, new for every connection) seen before.
        let now = link::now();
        let replayed = link::check_time(opening.hello.time, now).or_else(|| {
            (!l.nonces.fresh(&format!("stream:{}", link::b64(&ask.msg1[..32.min(ask.msg1.len())])), now))
                .then(|| "this handshake was seen before".to_string())
        });
        let port_hint = peer.as_ref().and_then(|p| p.addr.rsplit_once(':').map(|(_, port)| port.to_string()));
        let addr = match &port_hint {
            Some(port) => format!("{}:{port}", ask.peer),
            None => ask.peer.to_string(),
        };
        // A paired machine that may not copy this one asks now and then by
        // itself (`mirror_peers` there): nothing to tell anyone about.
        let quiet = peer.is_some() && replayed.is_none();
        let refused = refused_here.or(replayed).or_else(|| may_stream(peer.as_ref(), ask.peer, &addr).err());
        let (since, epoch) = (opening.hello.since, opening.hello.epoch);
        let answer = Answer {
            version: env!("CARGO_PKG_VERSION").into(),
            refused: refused.clone(),
            epoch: self.journal.epoch,
            commands: true,
            keys: false,
            views: true,
            keepane_keys: true,
        };
        let (msg2, keys) = match opening.answer(&answer) {
            Ok(a) => a,
            Err(e) => {
                log::warn!("link stream: {e:#}");
                return;
            }
        };
        let (Some(keys), Some(peer)) = (keys, peer) else {
            match refused {
                Some(why) if quiet => log::info!("link stream from {addr} refused: {why}"),
                Some(why) => self.link_refused(&addr, &why),
                None => {}
            }
            let _ = ask.reply.send(StreamReply { msg2, open: None });
            return;
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let mut sub =
            Subscriber { key: peer.key.clone(), ip: ask.peer, addr: addr.clone(), tx, queued: queued.clone(), next: 0 };
        // Where it starts: after what it has, or a snapshot.
        self.journal_look();
        let (ours, last) = (self.journal.epoch, self.journal.last());
        let from = resume_from(since, epoch, ours, last, |n| self.journal.since(n, None).gap);
        match from {
            Some(n) => {
                for e in self.journal.since(n, None).entries {
                    sub.send(FeedItem::Entry(e.clone()));
                }
                sub.next = self.journal.last() + 1;
            }
            None => {
                let snap = self.journal_snapshot();
                sub.next = snap.seq + 1;
                sub.send(FeedItem::Snapshot(snap));
            }
        }
        let how = match from {
            Some(n) => format!("from #{}", n + 1),
            None => "from a snapshot".into(),
        };
        self.link_note(
            &format!("link: {addr} copies this machine's sessions ({how})"),
            "stream",
            &format!(",\"addr\":{},\"key\":{}", js(&addr), js(&peer.key)),
        );
        self.feeds.push(sub);
        let (events, key) = (self.events.clone(), peer.key.clone());
        let input = Box::new(move |pane, bytes| {
            let _ = events.send(super::Event::StreamInput(key.clone(), pane, bytes));
        });
        let (events, key) = (self.events.clone(), peer.key.clone());
        let typed = Box::new(move |pane, recs| {
            let _ = events.send(super::Event::StreamKeys(key.clone(), pane, recs));
        });
        let (events, key) = (self.events.clone(), peer.key.clone());
        let view = Box::new(move |session, cols, rows| {
            let _ = events.send(super::Event::StreamView(key.clone(), session, cols, rows));
        });
        let (events, key) = (self.events.clone(), peer.key.clone());
        let command = Box::new(move |id, line| {
            let _ = events.send(super::Event::StreamCommand(key.clone(), id, line));
        });
        let (events, key) = (self.events.clone(), peer.key.clone());
        let image = Box::new(move |hash| {
            let _ = events.send(super::Event::StreamImage(key.clone(), hash));
        });
        let _ = ask.reply.send(StreamReply {
            msg2,
            open: Some((keys, Feed { rx, queued, input, keys: typed, view, command, image })),
        });
    }

    /// Send every feed what changed since it was last sent to; end those
    /// that fell behind or whose machine no longer has all of this one.
    pub(super) fn stream_push(&mut self) {
        self.views_of_ended_feeds();
        if self.feeds.is_empty() {
            return;
        }
        let last = self.journal.last();
        let mut feeds = std::mem::take(&mut self.feeds);
        feeds.retain_mut(|sub| {
            if sub.tx.is_closed() {
                return false;
            }
            let peer = self.link.as_ref().and_then(|l| l.peer_by_key(&sub.key));
            let behind = sub.next <= last && self.journal.since(sub.next.saturating_sub(1), None).gap;
            let why = may_stream(peer, sub.ip, &sub.addr)
                .err()
                .or_else(|| fed_too_much(sub.queued.load(Ordering::Relaxed), behind));
            if let Some(why) = why {
                log::info!("link stream to {}: {why}", sub.addr);
                let _ = sub.tx.send(FeedItem::End(why));
                return false;
            }
            if sub.next <= last {
                for e in self.journal.since(sub.next - 1, None).entries {
                    if !sub.send(FeedItem::Entry(e.clone())) {
                        return false;
                    }
                }
                sub.next = last + 1;
            }
            true
        });
        self.feeds = feeds;
    }

    /// A machine's terminal looking at session `session` here at `cols` x
    /// `rows` (`link_proto::View`), while the window shown is one pane: the
    /// session takes that size, as `window-size latest` takes the client
    /// used last; a client here used next takes it back (`fit_session`).
    /// Only with `window-size latest`, and not while a phone holds the size
    /// (`web-fit`). No size: no longer looked at so, back to the client here
    /// used last.
    pub(super) fn stream_view(&mut self, key: &str, session: u32, cols: u32, rows: u32) {
        if self.fed_addr(key).is_none() {
            return;
        }
        let Some(sid) = self.sessions.iter().find(|s| s.id == session && s.remote.is_none()).map(|s| s.id) else {
            return;
        };
        if cols == 0 || rows == 0 {
            if self.viewed.get(key) == Some(&sid) {
                self.viewed.remove(key);
                self.refit_here(sid);
            }
            return;
        }
        let latest = !matches!(self.opts.window_size.as_str(), "smallest" | "largest" | "manual");
        if !latest || self.web_fit_size(sid).is_some() {
            return;
        }
        let size = |v: u32| u16::try_from(v).unwrap_or(u16::MAX).clamp(1, 1000);
        if let Some(before) = self.viewed.insert(key.to_string(), sid).filter(|b| *b != sid) {
            self.refit_here(before);
        }
        self.resize_session(sid, size(cols), size(rows));
    }

    /// A session no longer sized to another machine's terminal: the size of
    /// the client here that used it last, if one is attached (else it keeps
    /// the size until one is).
    fn refit_here(&mut self, sid: super::SessionId) {
        let last = self.clients.iter().filter(|(_, c)| c.session == Some(sid)).max_by_key(|(_, c)| c.last_activity);
        if let Some(cid) = last.map(|(id, _)| *id) {
            self.fit_session(sid, Some(cid));
        }
    }

    /// Sessions sized to a machine no longer fed: back to their size here.
    fn views_of_ended_feeds(&mut self) {
        let gone: Vec<String> = self
            .viewed
            .keys()
            .filter(|k| !self.feeds.iter().any(|s| &s.key == *k && !s.tx.is_closed()))
            .cloned()
            .collect();
        for key in gone {
            if let Some(sid) = self.viewed.remove(&key) {
                self.refit_here(sid);
            }
        }
    }

    /// The address of the machine paired by `key` while it is fed and may
    /// still be (`may_stream`, judged now: what it has here can have been
    /// taken back since its last batch); None otherwise.
    pub(super) fn fed_addr(&self, key: &str) -> Option<String> {
        let sub = self.feeds.iter().find(|s| s.key == key && !s.tx.is_closed())?;
        let peer = self.link.as_ref().and_then(|l| l.peer_by_key(key));
        may_stream(peer, sub.ip, &sub.addr).ok()?;
        Some(sub.addr.clone())
    }

    /// Bytes put into a machine's copy of pane `pane` (`link_proto::Input`):
    /// into the pane, as if typed here, while that machine is fed (it has
    /// all of this one: `stream_push` ends the feed of one that no longer
    /// has). A pane of a third machine copied here is not this one's to
    /// give: no further.
    pub(super) fn stream_input(&mut self, key: &str, pane: u32, bytes: &[u8]) {
        if self.fed_addr(key).is_none() {
            return;
        }
        let Some(p) = self.find_pane_mut(pane).filter(|p| p.remote.is_none()) else { return };
        if p.exit_code.is_none() {
            p.type_input(bytes);
        }
    }

    /// Keys typed into a machine's copy of pane `pane`, as keepane's keys
    /// (`link_proto::Keys`): made into what its program reads here, by this
    /// system and the pane's modes, as if typed here; under the same terms
    /// as `stream_input`.
    pub(super) fn stream_keys(&mut self, key: &str, pane: u32, keys: &[crate::keys::Key]) {
        if self.fed_addr(key).is_none() {
            return;
        }
        let Some(p) = self.find_pane_mut(pane).filter(|p| p.remote.is_none()) else { return };
        for k in keys {
            p.press_key(k, true);
        }
    }

    /// A command a machine fed sends about one of this machine's sessions
    /// (`link_proto::Command`), while it is fed (it has all of this one):
    /// run when it changes a session's shape and names this machine's own
    /// places only (`mirrored::command_from_machine`); then, after the changes it
    /// made, its reply on that machine's feed. Kept in the event log.
    pub(super) fn stream_command(&mut self, key: &str, id: u64, line: &str) {
        let Some(addr) = self.fed_addr(key) else {
            return;
        };
        // Only to read (the board's looks): its answer, and nothing kept.
        if let Ok((cmd, _)) = self.command_from_machine(line)
            && super::mirrored::is_look(&cmd)
        {
            let (ok, text) = match self.exec(cmd, None) {
                super::Outcome::Error(e) => (false, e),
                super::Outcome::Text(t) => (true, t),
                _ => (true, String::new()),
            };
            let reply = crate::link_proto::Reply { id, ok, text, pane: None };
            if let Some(sub) = self.feeds.iter().find(|s| s.key == key) {
                sub.send(FeedItem::Reply(reply));
            }
            return;
        }
        let (ok, text, pane) = match self.command_from_machine(line) {
            Err(why) => (false, why, None),
            Ok((cmd, sid)) => {
                // Where this machine's terminals look is theirs: what another
                // machine does here (a split, a new window) leaves it as it
                // was. The pane the command put the eye on is the reply's,
                // for that machine's eye to go to.
                let view = View::of(self);
                self.by_machine = true;
                let out = self.exec(cmd, None);
                self.by_machine = false;
                let (ok, text) = match out {
                    super::Outcome::Error(e) => (false, e),
                    super::Outcome::Text(t) => (true, t),
                    _ => (true, String::new()),
                };
                let pane = view.moved(self, sid);
                view.put_back(self);
                (ok, text, pane)
            }
        };
        // Kept with a secret's value as `(set)`: the event log and the log
        // are files on disk, read by whoever reads them.
        let kept = crate::command::redact_secrets(line);
        self.observe.link(
            "command",
            &format!(",\"addr\":{},\"key\":{},\"line\":{},\"ok\":{ok}", js(&addr), js(key), js(&kept)),
        );
        log::info!("link: {addr} ran `{kept}`: {}", if ok { "done" } else { text.as_str() });
        // Its changes first: the machine has them when it reads the reply.
        self.journal_look();
        self.stream_push();
        let reply = crate::link_proto::Reply { id, ok, text, pane };
        if let Some(sub) = self.feeds.iter().find(|s| s.key == key) {
            sub.send(FeedItem::Reply(reply));
        }
    }
    /// A machine fed asks for a picture it shows (`link_proto::ImageWanted`):
    /// its bytes, when a pane of this machine's own has it and it is still on
    /// disk; else said missing. Only while the machine is fed (it has all of
    /// this one).
    pub(super) fn stream_image(&mut self, key: &str, hash: &str) {
        if self.fed_addr(key).is_none() {
            return;
        }
        let image = self
            .sessions
            .iter()
            .filter(|s| s.remote.is_none())
            .flat_map(|s| s.windows.iter())
            .flat_map(|w| w.panes.iter())
            .find_map(|p| p.graphics.images.values().find(|i| i.hash == hash).cloned());
        let dir = self.images_dir();
        let data = image.as_ref().and_then(|i| self.images.get(&dir, i)).filter(|d| d.len() <= PICTURE_MOST);
        let reply = match (&image, data) {
            (Some(i), Some(d)) => crate::link_proto::ImageData {
                hash: hash.into(),
                format: i.format.ext().into(),
                data: d.to_vec(),
                missing: false,
            },
            _ => crate::link_proto::ImageData { hash: hash.into(), missing: true, ..Default::default() },
        };
        if let Some(sub) = self.feeds.iter().find(|s| s.key == key) {
            sub.send(FeedItem::Image(reply));
        }
    }
    /// A machine fed, for a test: its feed's other end.
    #[cfg(test)]
    pub(super) fn feed_for_test(&mut self, key: &str) -> mpsc::UnboundedReceiver<FeedItem> {
        let (tx, rx) = mpsc::unbounded_channel();
        let ip = IpAddr::from([127, 0, 0, 1]);
        let queued = Arc::new(AtomicUsize::new(0));
        // From the next change on, as a feed that had what is there.
        let next = self.journal.last() + 1;
        self.feeds.push(Subscriber { key: key.into(), ip, addr: "127.0.0.1:1".into(), tx, queued, next });
        rx
    }

    /// The keys of the machines fed now, for `link list`.
    pub(super) fn feeds_to(&self) -> Vec<String> {
        self.feeds.iter().filter(|s| !s.tx.is_closed()).map(|s| s.key.clone()).collect()
    }
}

/// Whether `peer` (the machine, if paired, asking from `ip`, shown as
/// `addr`) may have a stream now: all of this machine, as the request
/// comes (over Tailscale or from this machine, or `--lan`). Judged when it
/// connects and again with each batch of changes (taken back: it ends).
/// Disconnected here (`off`) is not asked: that is whether this machine
/// asks it, not what it was given (decision 21).
pub(super) fn may_stream(peer: Option<&link::Peer>, ip: IpAddr, addr: &str) -> Result<(), String> {
    match peer {
        None => Err(format!(
            "{ip} is not paired with this machine: `keepane link add` its web address here, or `keepane link trust`"
        )),
        Some(p) if !p.full => Err(format!(
            "{addr} does not have all of this machine, which a copy of its sessions takes: `keepane link allow {addr} --full` here (outside keepane)"
        )),
        Some(p) if !p.lan && !link::full_network(ip) => Err(format!(
            "all of this machine is given to {addr} over Tailscale only, and this comes from another network (`--full --lan` gives it from any)"
        )),
        Some(_) => Ok(()),
    }
}

/// Where a stream starts: after `since` when that is a number of this run
/// of the server (`epoch` the one it names, `ours` this one), not past the
/// newest, and what came after it is still kept (`gap` says it is not);
/// else (None) from a snapshot.
pub(super) fn resume_from(
    since: Option<u64>,
    epoch: Option<u64>,
    ours: u64,
    last: u64,
    gap: impl Fn(u64) -> bool,
) -> Option<u64> {
    since.filter(|n| epoch == Some(ours) && *n <= last && !gap(*n))
}

/// Why a feed ends though its machine may still have it: more waits for
/// its web task than `FEED_LIMIT` (the network is slower than the panes),
/// or what it was not sent is no longer kept.
pub(super) fn fed_too_much(queued: usize, behind: bool) -> Option<String> {
    if queued > FEED_LIMIT {
        Some(format!("more than {} MiB waited for the network: it starts again", FEED_LIMIT >> 20))
    } else if behind {
        Some("what it had not been sent is no longer kept: it starts again".to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(full: bool, lan: bool) -> link::Peer {
        link::Peer { key: "k".into(), addr: "a:1".into(), full, lan, off: false, all: false }
    }

    #[test]
    fn only_a_machine_with_all_of_this_one_as_it_asks_may_have_a_stream() {
        let (ts, lan, here) =
            ("100.64.0.9".parse().unwrap(), "192.168.1.9".parse().unwrap(), "127.0.0.1".parse().unwrap());
        assert!(may_stream(None, ts, "x").unwrap_err().contains("not paired"));
        assert!(may_stream(Some(&peer(false, false)), ts, "x").unwrap_err().contains("--full"));
        assert!(may_stream(Some(&peer(true, false)), ts, "x").is_ok(), "over Tailscale");
        assert!(may_stream(Some(&peer(true, false)), here, "x").is_ok(), "from this machine");
        assert!(may_stream(Some(&peer(true, false)), lan, "x").unwrap_err().contains("--full --lan"));
        assert!(may_stream(Some(&peer(true, true)), lan, "x").is_ok(), "--lan: any network");
        // Disconnected here is this machine not asking it: it still has
        // what it was given (decision 21), and no more.
        let off = |full| link::Peer { off: true, ..peer(full, true) };
        assert!(may_stream(Some(&off(true)), here, "x").is_ok());
        assert!(may_stream(Some(&off(false)), here, "x").unwrap_err().contains("--full"));
    }

    #[test]
    fn a_stream_goes_on_only_from_a_number_of_this_run_still_kept() {
        let no_gap = |_| false;
        assert_eq!(resume_from(Some(5), Some(7), 7, 9, no_gap), Some(5));
        assert_eq!(resume_from(Some(9), Some(7), 7, 9, no_gap), Some(9), "has everything");
        assert_eq!(resume_from(Some(5), Some(8), 7, 9, no_gap), None, "another run of the server");
        assert_eq!(resume_from(Some(5), None, 7, 9, no_gap), None, "no run named");
        assert_eq!(resume_from(Some(10), Some(7), 7, 9, no_gap), None, "past the newest");
        assert_eq!(resume_from(Some(5), Some(7), 7, 9, |_| true), None, "no longer kept");
        assert_eq!(resume_from(None, Some(7), 7, 9, no_gap), None, "nothing: a snapshot");
    }

    #[test]
    fn a_feed_too_far_behind_ends() {
        assert_eq!(fed_too_much(FEED_LIMIT, false), None, "up to the limit");
        assert!(fed_too_much(FEED_LIMIT + 1, false).unwrap().contains("MiB"));
        assert!(fed_too_much(0, true).unwrap().contains("no longer kept"));
        assert_eq!(fed_too_much(0, false), None);
    }
}
