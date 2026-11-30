//! `keepane link`: panes on different machines passing messages
//! (docs/design/link.md). What is here holds no server state: remote
//! addresses, a server's key pair, what is signed and how it is checked,
//! the table of machines allowed in, and the plain HTTP call one server
//! makes to another. The server keeps the state (`server/link_host.rs`);
//! the other end's answers come in through `keepane web`'s listener.
//!
//! Like SSH: each server has an Ed25519 key pair that never leaves it, and
//! a table of the machines it lets send messages in (their public keys, the
//! address they were last reached at, and whether they have all of this
//! machine or only what is shared with them). Pairing puts each side's key in the other's table, once, with
//! the other side's web key as the proof; from then on every request is
//! signed by its sender and every answer by the one answering.

use anyhow::{Context, Result, bail};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// What a request says it speaks (`x-keepane-link`); an answer to another
/// number says which versions each side runs.
pub const PROTOCOL: u32 = 1;
/// How far a request's time may be from this machine's clock, in seconds.
pub const MAX_SKEW: i64 = 120;
/// How long a request's nonce is remembered: longer than the window a
/// request is taken in, so none is taken twice.
const NONCE_KEPT: i64 = 2 * MAX_SKEW;
/// Nonces remembered at most (a peer sending faster than this over the
/// window loses the oldest first, which only matters for a replay of those).
const NONCES_MAX: usize = 100_000;
/// Connecting to another machine: one that does not answer by then is off.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// The largest answer read back.
const MAX_ANSWER: usize = 4 * 1024 * 1024;

pub const H_PROTOCOL: &str = "x-keepane-link";
/// The keepane version at the other end, for the message when the
/// protocols differ.
pub const H_VERSION: &str = "x-keepane-version";
pub const H_FROM: &str = "x-keepane-from";
pub const H_PORT: &str = "x-keepane-port";
pub const H_TIME: &str = "x-keepane-time";
pub const H_NONCE: &str = "x-keepane-nonce";
pub const H_SIGN: &str = "x-keepane-sign";
/// Pairing: the HMAC made with the other side's web key.
pub const H_PROOF: &str = "x-keepane-proof";

/// Where a server's key and table live: `KEEPANE_LINK_DIR`, else beside
/// moved saved sessions or history (the tests move those, and so stay out
/// of the real directory), else `%LOCALAPPDATA%\keepane\link`; one
/// directory per socket, since each server is an end of its own on the
/// network (it has its own web port).
pub fn dir(socket: &str) -> PathBuf {
    let base = if let Some(d) = std::env::var_os("KEEPANE_LINK_DIR").filter(|d| !d.is_empty()) {
        PathBuf::from(d)
    } else if let Some(d) = std::env::var_os("KEEPANE_SESSIONS_DIR").filter(|d| !d.is_empty()) {
        PathBuf::from(d).join("link")
    } else if let Some(d) = std::env::var_os("KEEPANE_HISTORY_DIR").filter(|d| !d.is_empty()) {
        let mut d = d;
        d.push("-link");
        PathBuf::from(d)
    } else {
        crate::logger::log_dir().join("link")
    };
    base.join(crate::histlog::safe_name(socket))
}

/// A Tailscale address: 100.64.0.0/10 (CGNAT space, which Tailscale uses)
/// or fd7a:115c:a1e0::/48.
pub fn tailscale(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (64..128).contains(&o[1])
        }
        IpAddr::V6(v6) => v6.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0],
    }
}

/// The addresses `keepane web` listens on: those given (`-b`), else the
/// one this machine reaches the network through and its Tailscale addresses.
pub fn listen_addrs(bind: &[IpAddr]) -> Vec<IpAddr> {
    if !bind.is_empty() {
        return bind.to_vec();
    }
    let mut out = vec![crate::web::lan_ip()];
    for ip in crate::platform::netif::addresses() {
        if tailscale(ip) && !out.contains(&ip) {
            out.push(ip);
        }
    }
    out
}

/// `keepane link <what> ...`: each is the server command `link-<what>`
/// with the same words (`id`, `add`, `trust`, `list`, `panes`, `allow`,
/// `share`, `unshare`, `connect`, `disconnect`, `remove`, `rekey`, and the
/// rest of `WORDS`).
pub async fn run(socket: &str, args: &[String]) -> Result<i32> {
    const WORDS: &[&str] = &[
        "id",
        "add",
        "trust",
        "list",
        "panes",
        "info",
        "capture",
        "start",
        "kill",
        "allow",
        "share",
        "unshare",
        "remove",
        "connect",
        "disconnect",
        "rekey",
        "clone",
        "push",
        "send-agents",
        "watch",
        "attach",
        "mirror",
    ];
    const USAGE: &str = "usage: keepane link id | add <the other machine's web address> | \
                         trust <host:port> <key> [--full [--lan]] | list | panes <host:port> | \
                         info <host:port> | capture [-S lines] <host:port/pane> | \
                         start <host:port> [-s session] [-n name] [-m mode] [-c dir] [-- program args] | \
                         kill <host:port/pane> | watch <host:port/pane> | attach <host:port> [session] | \
                         mirror <host:port> [--stop] | \
                         allow <host:port> --full [--lan] | allow <host:port> --none | \
                         share <host:port> <session|session:window|pane>... | \
                         unshare <host:port> <session|session:window|pane>... | unshare <host:port> --all | \
                         clone <host:port> [path] [--tell pane] | push [<host:port> [path]] [--tell pane] | push -l | \
                         send-agents [<host:port>] [dir] [-s chat-id]... [-n] | send-agents -l | \
                         disconnect <host:port> | connect <host:port> | remove <host:port> | rekey";
    let Some(what) = args.first().map(String::as_str).filter(|w| WORDS.contains(w)) else {
        bail!("{USAGE}");
    };
    if !crate::client::server_running(&crate::ipc::pipe_name(socket)) {
        bail!("no keepane server is running (socket '{socket}'): start a session first, then `keepane web`");
    }
    // A program of its own: it draws the pane, it does not print an answer.
    if what == "watch" {
        let [_, target] = args else { bail!("usage: keepane link watch <host:port/pane>") };
        return crate::link_watch::run(socket, target).await;
    }
    if what == "attach" {
        let (addr, session) = match args {
            [_, addr] => (addr, None),
            [_, addr, session] => (addr, Some(session.as_str())),
            _ => bail!("usage: keepane link attach <host:port> [session]"),
        };
        return crate::link_watch::attach(socket, addr, session).await;
    }
    let argv: Vec<String> = std::iter::once(format!("link-{what}")).chain(args[1..].iter().cloned()).collect();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    // As the pane it runs in, if it runs in one: what only a person outside
    // every pane may do (`link allow`, `link trust --shell`) is refused to a
    // program in a pane, and the event log says who paired.
    let (code, out, mut err) = crate::client::query_as(socket, &argv, crate::client::own_pane(socket)).await?;
    // A server from before this (still running after an upgrade) does not
    // know these commands: say why, and what to do.
    if code != 0
        && err.contains("unknown command: link-")
        && let Some(v) = crate::client::server_version(socket).await
        && v != env!("CARGO_PKG_VERSION")
    {
        err.push_str(&format!("note: {}\n", crate::client::mismatch_note(&v)));
    }
    print!("{out}");
    eprint!("{err}");
    Ok(code)
}

/// `host:port/rest` split into the machine and what names the pane there.
/// None for a target of this machine: those never hold a `/` after a
/// `host:port` whose port is a number.
pub fn split_remote(s: &str) -> Option<(&str, &str)> {
    let (machine, rest) = s.split_once('/')?;
    valid_hostport(machine).then_some((machine, rest))
}

/// The `host:port` of a URL (`http://100.64.0.2:7681/#k=…`), as the paired
/// machines know this one; None for one without a port.
pub fn hostport_of_url(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"))?;
    let end = rest.find(['/', '#', '?']).unwrap_or(rest.len());
    let hp = &rest[..end];
    valid_hostport(hp).then_some(hp)
}

/// `host:port`, `[v6]:port`: a name or address, and a port from 1 up.
pub fn valid_hostport(s: &str) -> bool {
    let (host, port) = if let Some(r) = s.strip_prefix('[') {
        let Some((inner, port)) = r.split_once("]:") else { return false };
        if inner.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        (inner, port)
    } else {
        let Some((host, port)) = s.rsplit_once(':') else { return false };
        if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') {
            return false;
        }
        (host, port)
    };
    !host.is_empty() && port.parse::<u16>().is_ok_and(|p| p > 0) && port.bytes().all(|b| b.is_ascii_digit())
}

/// How an address and a port are written together (`[v6]:port`).
pub fn hostport(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V6(v6) => format!("[{v6}]:{port}"),
        IpAddr::V4(v4) => format!("{v4}:{port}"),
    }
}

/// What `link add` is given: the address the phone scans,
/// `http://host:port/#k=KEY`, read as the machine and its web key.
pub fn parse_invite(url: &str) -> Result<(String, String), String> {
    let bad = || format!("link add: '{url}' is not a `keepane web` address (http://host:port/#k=...)");
    let rest = url.trim().strip_prefix("http://").ok_or_else(bad)?;
    let (machine, after) = rest.split_once('/').ok_or_else(bad)?;
    let key = after.strip_prefix("#k=").ok_or_else(bad)?;
    if !valid_hostport(machine) || key.len() != 22 || !key.bytes().all(is_b64url) {
        return Err(bad());
    }
    Ok((machine.to_string(), key.to_string()))
}

fn is_b64url(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

const ALPHABET_STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn encode(bytes: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(alphabet[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
        if pad {
            out.extend(std::iter::repeat_n('=', 3 - chunk.len()));
        }
    }
    out
}

/// Base64, URL-safe alphabet, no padding.
pub fn b64(bytes: &[u8]) -> String {
    encode(bytes, ALPHABET, false)
}

/// Base64 as RFC 4648 writes it: `+` and `/`, padded with `=` (what a
/// chat's signature check takes).
pub fn b64_std(bytes: &[u8]) -> String {
    encode(bytes, ALPHABET_STD, true)
}

/// `b64` back; None for anything it would not have written.
pub fn unb64(s: &str) -> Option<Vec<u8>> {
    if s.len() % 4 == 1 {
        return None;
    }
    let val = |c: u8| ALPHABET.iter().position(|a| *a == c).map(|v| v as u32);
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.as_bytes().chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        for i in 0..chunk.len() - 1 {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    // Bits past the last byte are zero in what `b64` writes: what does
    // not come back the same was not written by it.
    (b64(&out) == s).then_some(out)
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// HMAC-SHA256 (RFC 2104), for the pairing's proof of the web key.
pub fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |x: u8| k.map(|b| b ^ x);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(msg).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

/// Compare without stopping at the first difference.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A server's key pair.
#[derive(Clone)]
pub struct Identity {
    key: SigningKey,
}

impl Identity {
    /// The key kept in `dir`, or a new one kept there from now, readable by
    /// this user alone.
    pub fn load_or_make(dir: &Path) -> Result<Identity> {
        let path = dir.join("key");
        // Only a key that is not there is made: one that cannot be read or
        // is damaged is an error, never replaced (that would void every
        // pairing made with it without a word).
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Self::make(dir),
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        };
        let seed =
            std::str::from_utf8(&bytes).ok().and_then(|t| unb64(t.trim())).filter(|s| s.len() == 32).with_context(
                || format!("{} is not a keepane link key (move it away to make a new one)", path.display()),
            )?;
        Ok(Identity { key: SigningKey::from_bytes(&seed.try_into().expect("32 bytes")) })
    }

    /// A new key pair in `dir`, in place of any before it.
    pub fn make(dir: &Path) -> Result<Identity> {
        let mut seed = [0u8; 32];
        crate::platform::random::fill(&mut seed)?;
        std::fs::create_dir_all(dir).with_context(|| format!("make {}", dir.display()))?;
        let path = dir.join("key");
        write_private(&path, &format!("{}\n", b64(&seed)))?;
        Ok(Identity { key: SigningKey::from_bytes(&seed) })
    }

    /// The public key, as the other side's table holds it.
    pub fn public(&self) -> String {
        b64(self.key.verifying_key().as_bytes())
    }

    /// This key as an X25519 secret (what the link stream's Noise handshake
    /// takes; `crate::link_stream`): the Ed25519 key's own scalar, as
    /// libsodium turns one into the other.
    pub fn x25519_secret(&self) -> [u8; 32] {
        self.key.to_scalar_bytes()
    }

    #[cfg(test)]
    pub(crate) fn from_seed(seed: [u8; 32]) -> Identity {
        Identity { key: SigningKey::from_bytes(&seed) }
    }

    pub fn sign(&self, text: &str) -> String {
        b64(&self.key.sign(text.as_bytes()).to_bytes())
    }
}

/// Whether `sig` is `public`'s signature of `text`.
pub fn verify(public: &str, text: &str, sig: &str) -> bool {
    let Some(pk) = unb64(public).and_then(|b| <[u8; 32]>::try_from(b).ok()) else { return false };
    let Some(sig) = unb64(sig).and_then(|b| <[u8; 64]>::try_from(b).ok()) else { return false };
    let Ok(pk) = VerifyingKey::from_bytes(&pk) else { return false };
    pk.verify_strict(text.as_bytes(), &Signature::from_bytes(&sig)).is_ok()
}

/// A public key well formed: 32 bytes that make a point.
pub fn valid_public(s: &str) -> bool {
    unb64(s).and_then(|b| <[u8; 32]>::try_from(b).ok()).is_some_and(|b| VerifyingKey::from_bytes(&b).is_ok())
}

/// A short form of a public key to show, `SHA256:` and the first bytes of
/// its digest (as `ssh-keygen -l` does, shorter).
pub fn fingerprint(public: &str) -> String {
    format!("SHA256:{}", &b64(&Sha256::digest(public.as_bytes()))[..16])
}

/// A file only this user may read and write.
pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))?;
    crate::platform::private::restrict(path).with_context(|| format!("keep {} to this user", path.display()))
}

/// What a request signs: its protocol, method and path, who sends it (key
/// and the port its answers come back to), whom it is for (their key: a
/// request taken off the wire is no good at another machine), when, its
/// nonce, and a digest of its body.
#[allow(clippy::too_many_arguments)]
pub fn request_text(
    method: &str,
    path: &str,
    from: &str,
    port: u16,
    to: &str,
    time: i64,
    nonce: &str,
    body: &[u8],
) -> String {
    format!("keepane-link/{PROTOCOL}\n{method}\n{path}\n{from}\n{port}\n{to}\n{time}\n{nonce}\n{}", sha256_hex(body))
}

/// What an answer signs: the request's nonce (so it answers that request
/// and no other), its status, a digest of its body.
pub fn answer_text(nonce: &str, status: u16, body: &[u8]) -> String {
    format!("keepane-link-answer/{PROTOCOL}\n{nonce}\n{status}\n{}", sha256_hex(body))
}

/// What pairing proves with the web key: the key asking in, its port, the
/// time and nonce; the answer proves the same with the key it gives back.
pub fn pair_text(from: &str, port: u16, time: i64, nonce: &str) -> String {
    format!("keepane-link-pair/{PROTOCOL}\n{from}\n{port}\n{time}\n{nonce}")
}

pub fn pair_answer_text(nonce: &str, key: &str) -> String {
    format!("keepane-link-paired/{PROTOCOL}\n{nonce}\n{key}")
}

/// Now, in Unix seconds.
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// A new nonce: 128 random bits.
pub fn nonce() -> Result<String> {
    let mut b = [0u8; 16];
    crate::platform::random::fill(&mut b)?;
    Ok(b64(&b))
}

/// None when `time` is close enough to `now`; the refusal otherwise.
pub fn check_time(time: i64, now: i64) -> Option<String> {
    let off = time - now;
    (off.abs() > MAX_SKEW).then(|| {
        format!(
            "the clocks of the two machines are {}s apart (more than {MAX_SKEW}s): set both to the network's time",
            off.abs()
        )
    })
}

/// Nonces seen lately, so a request is taken once.
#[derive(Default)]
pub struct Nonces {
    seen: HashMap<String, i64>,
}

impl Nonces {
    /// True the first time `nonce` comes (and it is remembered); false again.
    pub fn fresh(&mut self, nonce: &str, now: i64) -> bool {
        if self.seen.len() >= NONCES_MAX || self.seen.len().is_multiple_of(1024) {
            self.seen.retain(|_, at| now - *at <= NONCE_KEPT);
        }
        if self.seen.len() >= NONCES_MAX
            && let Some(oldest) = self.seen.iter().min_by_key(|(_, at)| **at).map(|(n, _)| n.clone())
        {
            self.seen.remove(&oldest);
        }
        if nonce.is_empty() || self.seen.contains_key(nonce) {
            return false;
        }
        self.seen.insert(nonce.to_string(), now);
        true
    }
}

/// A machine paired with this one, and where it was last reached. What it
/// is given here is one of two levels: all of this machine (`full`), or
/// the sessions, windows and panes shared with it (`link share`, kept on
/// them, not here); nothing until one is chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    pub key: String,
    /// `host:port`: where its answers and replies go. Updated whenever a
    /// request of its comes from somewhere else (its key says who it is).
    pub addr: String,
    /// All of this machine, as if it sat here: every pane seen and typed
    /// into, every session attached to, any message taken (one to a `shell`
    /// pane runs, which takes this), panes started here, commits and
    /// projects sent here.
    pub full: bool,
    /// `full` taken from any network: without it, only from a Tailscale
    /// address (or this machine itself), since plain HTTP on a LAN can be
    /// read by anyone on it (`full_network`).
    pub lan: bool,
    /// Disconnected here (`link disconnect`): this machine asks it nothing
    /// (no copy of its sessions, no list, no message) until `link connect`.
    /// One way: it is still answered by what it was given, the pairing and
    /// that kept (decision 21; `link allow --none` keeps it out).
    pub off: bool,
    /// Everything of this machine shared with it, to see only (`link share`
    /// `ADDR --all`; keepane 1.1.0 on): a share like those of single panes,
    /// kept beside `full` as they are (what a machine has where `full` is
    /// held: from a LAN address without `lan`; docs/design/permissions.md).
    pub all: bool,
}

const TABLE_HEAD: &str = "# keepane link: the machines paired with this server (docs/design/link.md).\n\
                          # One a line: public key, address, then `full` when it has all of this\n\
                          # machine, and `lan` when it has that from any network, not only Tailscale.\n\
                          # Without `full` it only sees, what is shared with it (`keepane link share`),\n\
                          # `all`: everything of it (`keepane link share ADDR --all`).\n\
                          # `off`: this machine does not ask it (`keepane link disconnect`); it is\n\
                          # still paired and answered by what it is given.\n";

/// The table's lines back; comments, blank and malformed lines skipped,
/// and words it does not know (keepane 0.55's five permissions were read
/// until 0.76) left out.
pub fn parse_table(text: &str) -> Vec<Peer> {
    let mut out: Vec<Peer> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut f = line.split_whitespace();
        let (Some(key), Some(addr)) = (f.next(), f.next()) else { continue };
        if !valid_public(key) || !valid_hostport(addr) || out.iter().any(|p| p.key == key) {
            continue;
        }
        let rest: Vec<&str> = f.collect();
        let has = |w: &str| rest.contains(&w);
        let full = has("full");
        out.push(Peer {
            key: key.to_string(),
            addr: addr.to_string(),
            full,
            lan: full && has("lan"),
            off: has("off"),
            all: has("all"),
        });
    }
    out
}

pub fn format_table(peers: &[Peer]) -> String {
    let mut s = TABLE_HEAD.to_string();
    for p in peers {
        let full = if p.full { " full" } else { "" };
        let lan = if p.full && p.lan { " lan" } else { "" };
        let off = if p.off { " off" } else { "" };
        let all = if p.all { " all" } else { "" };
        s.push_str(&format!("{} {}{full}{lan}{all}{off}\n", p.key, p.addr));
    }
    s
}

/// Where `full` is taken from without `lan`: a Tailscale address (its
/// traffic is WireGuard, so nobody on the way reads it) or this machine
/// itself. An IPv4 address written as IPv6 is the IPv4 one.
pub fn full_network(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    ip.is_loopback() || tailscale(ip)
}

pub fn load_table(dir: &Path) -> Vec<Peer> {
    std::fs::read_to_string(dir.join("authorized")).map(|t| parse_table(&t)).unwrap_or_default()
}

pub fn save_table(dir: &Path, peers: &[Peer]) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("make {}", dir.display()))?;
    write_private(&dir.join("authorized"), &format_table(peers))
}

/// Where a repository here goes on another machine (`clone`, `push`;
/// docs/design/link-push.md): the repository (its real path, `Repo::key`),
/// that machine's key (so a new address of it changes nothing), the path
/// there as that machine wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    pub repo: String,
    pub key: String,
    pub path: String,
}

const PUSHES_HEAD: &str = "# keepane: where this machine's repositories were cloned or pushed to\n\
                           # (docs/design/link-push.md). One a line, tab between: the repository here,\n\
                           # the other machine's public key, the path there.\n";

/// The records back; comments, blank and malformed lines skipped; one per
/// repository and machine (the last line wins).
pub fn parse_pushes(text: &str) -> Vec<Pushed> {
    let mut out: Vec<Pushed> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut f = line.split('\t');
        let (Some(repo), Some(key), Some(path), None) = (f.next(), f.next(), f.next(), f.next()) else { continue };
        if repo.is_empty() || path.is_empty() || !valid_public(key) {
            continue;
        }
        out.retain(|p| !(p.repo == repo && p.key == key));
        out.push(Pushed { repo: repo.into(), key: key.into(), path: path.into() });
    }
    out
}

pub fn format_pushes(pushes: &[Pushed]) -> String {
    let mut s = PUSHES_HEAD.to_string();
    for p in pushes {
        s.push_str(&format!("{}\t{}\t{}\n", p.repo, p.key, p.path));
    }
    s
}

pub fn load_pushes(dir: &Path) -> Vec<Pushed> {
    std::fs::read_to_string(dir.join("pushes")).map(|t| parse_pushes(&t)).unwrap_or_default()
}

/// Kept: `p` in place of what was there for its repository and machine.
pub fn save_push(dir: &Path, p: Pushed) -> Result<()> {
    let mut all = load_pushes(dir);
    all.retain(|q| !(q.repo == p.repo && q.key == p.key));
    all.push(p);
    std::fs::create_dir_all(dir).with_context(|| format!("make {}", dir.display()))?;
    write_private(&dir.join("pushes"), &format_pushes(&all))
}

/// An answer from the other machine.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> String {
        shown(&self.body).trim().to_string()
    }
}

/// What another machine answered, as text to show here: line breaks and
/// tabs kept, every other control character left out (an escape sequence
/// in it would reach the terminal it is printed in).
pub fn shown(body: &[u8]) -> String {
    String::from_utf8_lossy(body).chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect()
}

/// One HTTP request to `addr` (`host:port`), the answer read to its end.
/// `longest`: how long the whole may take (a `-w` wait on the other side).
pub async fn call(
    addr: &str,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: &[u8],
    longest: Duration,
) -> Result<Answer> {
    let mut stream = match tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::TcpStream::connect(addr)).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => bail!("{addr} is not reachable: {e}"),
        Err(_) => bail!("{addr} did not answer within {}s", CONNECT_TIMEOUT.as_secs()),
    };
    let mut head =
        format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let exchange = async {
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body).await?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.len() > MAX_ANSWER {
                bail!("the answer from {addr} is too large");
            }
        }
        anyhow::Ok(buf)
    };
    let buf = match tokio::time::timeout(longest, exchange).await {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => bail!("{addr} dropped the connection: {e}"),
        Err(_) => bail!("{addr} did not answer within {}s", longest.as_secs()),
    };
    parse_answer(&buf).with_context(|| format!("{addr} answered with something that is not HTTP"))
}

fn parse_answer(buf: &[u8]) -> Result<Answer> {
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n").context("no end of headers")?;
    let head = std::str::from_utf8(&buf[..end])?;
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split(' ').nth(1)).and_then(|s| s.parse().ok()).context("status")?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let mut body = buf[end + 4..].to_vec();
    if let Some(n) = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()) {
        if body.len() < n {
            bail!("the answer was cut short");
        }
        body.truncate(n);
    }
    Ok(Answer { status, headers, body })
}

/// A message's body on its way to another machine.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SendBody {
    /// The pane there, as its machine reads a target (`$1:@3.%7`, `%name`).
    pub to: String,
    pub text: String,
    /// Who sends it: the sender's full address on its own machine, or `user`.
    pub from: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub hop: u32,
    /// Its number and task on the sender's machine, for the answers.
    pub id: u64,
    pub task: u64,
    /// The message it answers, numbered as the receiver numbers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub re: Option<u64>,
    /// The receiver's task it carries on, numbered as the receiver does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub into: Option<u64>,
    /// `-w`: wait there until it is delivered, this many seconds at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<u64>,
    /// A group chat message of this channel (its id at the sender's
    /// machine) for a pane that joined it: taken for that pane without more
    /// (docs/design/chat.md §10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<String>,
}

/// What the receiver says of it.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct SendAnswer {
    /// Its number there.
    pub id: u64,
    /// The pane's full address there.
    pub to: String,
    /// The pane's work mode there when it came.
    pub via: String,
    /// Where it stands there, as `send-message` says it.
    pub stand: String,
    /// Its stage there (`queued`, `delivered`, ...): a `-w` that ran out
    /// with it still queued is a time-out here, as it is for a local one.
    #[serde(default)]
    pub stage: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_targets_are_told_from_local_ones() {
        assert_eq!(split_remote("100.64.0.3:7681/$1:@3.%7"), Some(("100.64.0.3:7681", "$1:@3.%7")));
        assert_eq!(split_remote("mac.tail1234.ts.net:7681/%builder"), Some(("mac.tail1234.ts.net:7681", "%builder")));
        assert_eq!(split_remote("[fd7a:115c::3]:7681/%7"), Some(("[fd7a:115c::3]:7681", "%7")));
        for local in ["$1:@3.%7", "work:2.1", "%builder", "work:src/lib", "a:0/x", "host:/x", "[zz]:1/x", "h:70000/x"] {
            assert_eq!(split_remote(local), None, "{local}");
        }
        assert!(valid_hostport("localhost:1") && !valid_hostport("localhost") && !valid_hostport(":80"));
    }

    #[test]
    fn what_another_machine_answers_is_shown_without_its_escapes() {
        let body = "host\tmac\x1b]52;c;aGk=\x07\r\nline two \u{9b}2J\n";
        assert_eq!(shown(body.as_bytes()), "host\tmac]52;c;aGk=\nline two 2J\n");
        let a = Answer { status: 200, headers: Vec::new(), body: b"  ok\x1b[31m  \n".to_vec() };
        assert_eq!(a.text(), "ok[31m");
        assert_eq!(shown(b"\xff\xfe"), "\u{fffd}\u{fffd}", "not UTF-8: as lossy text");
    }

    #[test]
    fn a_urls_host_and_port_are_read() {
        assert_eq!(hostport_of_url("http://100.64.0.2:7681/#k=abc"), Some("100.64.0.2:7681"));
        assert_eq!(hostport_of_url("https://[fd7a::1]:7681/x"), Some("[fd7a::1]:7681"));
        assert_eq!(hostport_of_url("http://box:7681"), Some("box:7681"));
        assert_eq!(hostport_of_url("http://box:7681#k"), Some("box:7681"));
        assert_eq!(hostport_of_url("http://box/"), None, "no port");
        assert_eq!(hostport_of_url("ftp://box:21/"), None);
        assert_eq!(hostport_of_url(""), None);
    }

    #[test]
    fn tailscale_addresses_are_listened_on_beside_the_lan_one() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        for yes in ["100.64.0.3", "100.127.255.255", "fd7a:115c:a1e0::1"] {
            assert!(tailscale(ip(yes)), "{yes}");
        }
        for no in ["100.63.255.255", "100.128.0.0", "10.0.0.1", "fd7b:115c:a1e0::1", "fd7a:115c:a1e1::1"] {
            assert!(!tailscale(ip(no)), "{no}");
        }
        assert_eq!(listen_addrs(&[ip("192.168.1.5")]), vec![ip("192.168.1.5")], "--bind: that one alone");
        let two = [ip("192.168.1.5"), ip("10.0.0.7")];
        assert_eq!(listen_addrs(&two), two.to_vec(), "--bind twice: both, in order");
        let all = listen_addrs(&[]);
        assert_eq!(all[0], crate::web::lan_ip());
        assert!(all[1..].iter().all(|a| tailscale(*a)), "{all:?}");
        assert_eq!(hostport(ip("fd7a:115c:a1e0::1"), 7681), "[fd7a:115c:a1e0::1]:7681");
    }

    #[test]
    fn an_invite_is_the_address_the_phone_scans() {
        assert_eq!(
            parse_invite("http://100.64.0.3:7681/#k=AAAAAAAAAAAAAAAAAAAAAA"),
            Ok(("100.64.0.3:7681".into(), "AAAAAAAAAAAAAAAAAAAAAA".into()))
        );
        assert!(parse_invite("http://100.64.0.3:7681/").is_err());
        assert!(parse_invite("https://100.64.0.3:7681/#k=AAAAAAAAAAAAAAAAAAAAAA").is_err());
        assert!(parse_invite("http://100.64.0.3:7681/#k=short").is_err());
    }

    #[test]
    fn base64_goes_there_and_back() {
        for n in 0..70 {
            let bytes: Vec<u8> = (0..n).map(|i| (i * 37 + n) as u8).collect();
            assert_eq!(unb64(&b64(&bytes)), Some(bytes), "{n} bytes");
        }
        assert_eq!(b64(b"\xfb\xff"), "-_8");
        assert_eq!(unb64("A"), None);
        assert_eq!(unb64("A*=="), None);
        // Stray bits past the last byte: not what b64 writes.
        assert_eq!(unb64("-_9"), None);
    }

    /// RFC 4648 §10's vectors, and the two alphabets' last letters.
    #[test]
    fn standard_base64_is_rfc_4648() {
        let want = ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "Zm9vYmE=", "Zm9vYmFy"];
        for (n, w) in want.iter().enumerate() {
            assert_eq!(b64_std(&b"foobar"[..n]), *w);
        }
        assert_eq!(b64_std(b"\xfb\xff"), "+/8=");
    }

    /// RFC 4231 test cases 1 and 6 (a key longer than a block).
    #[test]
    fn hmac_is_rfc_4231() {
        let hex = |b: [u8; 32]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(
            hex(hmac(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(hmac(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First")),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn a_signature_holds_for_its_text_and_key_only() {
        let dir = std::env::temp_dir().join(format!("keepane-link-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = Identity::load_or_make(&dir).unwrap();
        let again = Identity::load_or_make(&dir).unwrap();
        assert_eq!(a.public(), again.public(), "kept");
        assert!(valid_public(&a.public()) && !valid_public("abc"));
        let text = request_text("POST", "/link/send", &a.public(), 7681, "them", 1000, "n1", b"body");
        let sig = a.sign(&text);
        assert!(verify(&a.public(), &text, &sig));
        assert!(!verify(&a.public(), &text.replace("/link/send", "/link/sent"), &sig), "the text changed");
        let other = Identity::make(&dir.join("b")).unwrap();
        assert!(!verify(&other.public(), &text, &sig), "another key");
        assert!(!verify(&a.public(), &text, "junk"));
        assert!(fingerprint(&a.public()).starts_with("SHA256:"));
        let made = Identity::make(&dir).unwrap();
        assert_ne!(made.public(), a.public(), "rekey makes a new one");
        // A damaged key, text or not, is an error and stays as it was.
        for junk in [&b"not a key"[..], &[0xff, 0xfe, 0x00, 0x80][..]] {
            std::fs::write(dir.join("key"), junk).unwrap();
            let e = Identity::load_or_make(&dir).err().expect("an error").to_string();
            assert!(e.contains("is not a keepane link key"), "{e}");
            assert_eq!(std::fs::read(dir.join("key")).unwrap(), junk, "not replaced");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_time_and_the_nonce_let_a_request_in_once() {
        assert_eq!(check_time(1000, 1000 + MAX_SKEW), None);
        assert!(check_time(1000, 1001 + MAX_SKEW).unwrap().contains("clocks"));
        let mut n = Nonces::default();
        assert!(n.fresh("a", 0) && !n.fresh("a", 1) && n.fresh("b", 1) && !n.fresh("", 1));
        // Long after, the old ones are forgotten (by then their time is refused anyway).
        for i in 0..2048 {
            n.fresh(&format!("x{i}"), 10_000);
        }
        assert!(!n.seen.contains_key("a"));
    }

    /// A key is base64url, so one in 64 starts with `-`: it is still a key,
    /// not a flag, to `link-trust` (only `--shell` is one).
    #[test]
    fn a_key_that_starts_with_a_dash_is_a_key() {
        let key = (0u8..=255)
            .map(|n| Identity { key: SigningKey::from_bytes(&[n; 32]) }.public())
            .chain((0u16..10_000).map(|n| {
                let mut seed = [0u8; 32];
                seed[..2].copy_from_slice(&n.to_le_bytes());
                seed[2] = 7;
                Identity { key: SigningKey::from_bytes(&seed) }.public()
            }))
            .find(|k| k.starts_with('-'))
            .expect("one in 64 keys starts with -");
        let parse = |w: &[&str]| crate::command::parse(&w.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let want =
            |full, lan| crate::command::Cmd::LinkTrust { addr: "10.0.0.1:7681".into(), key: key.clone(), full, lan };
        assert_eq!(parse(&["link-trust", "10.0.0.1:7681", &key]), Ok(want(false, false)));
        assert_eq!(parse(&["link-trust", "10.0.0.1:7681", &key, "--full"]), Ok(want(true, false)));
        assert_eq!(parse(&["link-trust", "--full", "10.0.0.1:7681", &key]), Ok(want(true, false)));
        assert_eq!(parse(&["link-trust", "10.0.0.1:7681", &key, "--full", "--lan"]), Ok(want(true, true)));
        // Written back, it reads the same.
        for w in [want(true, false), want(true, true), want(false, false)] {
            let line = w.to_string();
            let words = crate::command::tokenize(&line).unwrap();
            assert_eq!(crate::command::parse(&words), Ok(w), "{line}");
        }
        // Anything else is a word, checked as one: a flag mistyped is not a key.
        let e = parse(&["link-trust", "10.0.0.1:7681", &key, "--ful"]).unwrap_err();
        assert!(e.contains("host:port and the machine's public key"), "{e}");
        // `--lan` is a network for `--full`, nothing alone; the permissions of
        // 0.55 say what took their place.
        let e = parse(&["link-trust", "10.0.0.1:7681", &key, "--lan"]).unwrap_err();
        assert!(e.contains("--lan goes with --full"), "{e}");
        for old in ["--shell", "--screen", "--panes", "--push", "--agents", "--all"] {
            let e = parse(&["link-trust", "10.0.0.1:7681", &key, old]).unwrap_err();
            assert!(e.contains("--full") && e.contains("link share"), "{old}: {e}");
        }
    }

    #[test]
    fn the_table_reads_back_and_skips_what_is_not_a_line_of_it() {
        let dir = std::env::temp_dir().join(format!("keepane-link-table-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let k1 = Identity::make(&dir.join("1")).unwrap().public();
        let k2 = Identity::make(&dir.join("2")).unwrap().public();
        let k3 = Identity::make(&dir.join("3")).unwrap().public();
        let k4 = Identity::make(&dir.join("4")).unwrap().public();
        let peers = vec![
            // Everything shared before it was given `full`: kept beside it.
            Peer { key: k1.clone(), addr: "100.64.0.3:7681".into(), full: true, lan: false, off: false, all: true },
            // Disconnected here (`link disconnect`): kept in the table, with
            // what it has, with `full` or without.
            Peer { key: k2.clone(), addr: "[fd7a::1]:7681".into(), full: false, lan: false, off: true, all: false },
            Peer { key: k3.clone(), addr: "10.0.0.3:7681".into(), full: true, lan: true, off: true, all: false },
            // Everything shared with it, to see only (`link share ADDR --all`).
            Peer { key: k4.clone(), addr: "10.0.0.4:7681".into(), full: false, lan: false, off: false, all: true },
        ];
        save_table(&dir, &peers).unwrap();
        assert_eq!(load_table(&dir), peers);
        let text = format_table(&peers);
        assert!(text.contains(&format!("{k2} [fd7a::1]:7681 off\n")), "{text}");
        assert!(text.contains(&format!("{k3} 10.0.0.3:7681 full lan off\n")), "{text}");
        assert!(text.contains(&format!("{k4} 10.0.0.4:7681 all\n")), "{text}");
        assert!(text.contains(&format!("{k1} 100.64.0.3:7681 full all\n")), "{text}");
        // `all` is kept beside `full` (what it sees where `full` is held).
        assert!(parse_table(&format!("{k1} 1.2.3.4:5 full all\n"))[0].all);
        let hand =
            format!("# mine\n\n{k1} 1.2.3.4:5 full\nnot a line\n{k2} nothost\n{k1} 9.9.9.9:9\n{k2} 5.6.7.8:9 lan\n");
        assert_eq!(
            parse_table(&hand),
            vec![
                Peer { key: k1.clone(), addr: "1.2.3.4:5".into(), full: true, lan: false, off: false, all: false },
                Peer { key: k2.clone(), addr: "5.6.7.8:9".into(), full: false, lan: false, off: false, all: false },
            ],
            "lan is nothing without full"
        );
        // keepane 0.55's five words are not read any more (since 0.77): a
        // machine with them only has nothing, as one with no word.
        let old = format!("{k1} 1.1.1.1:1 shell screen panes push agents\n{k3} 3.3.3.3:3\n");
        assert_eq!(parse_table(&old).iter().map(|p| p.full).collect::<Vec<_>>(), [false, false]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `full` without `lan` is taken over Tailscale and from this machine:
    /// not from a LAN address, nor a LAN address written as IPv6.
    #[test]
    fn full_control_comes_over_tailscale_or_from_here() {
        for (ip, yes) in [
            ("100.64.0.1", true),
            ("100.127.255.254", true),
            ("100.128.0.1", false),
            ("127.0.0.1", true),
            ("::1", true),
            ("fd7a:115c:a1e0::3", true),
            ("::ffff:100.89.165.28", true),
            ("::ffff:192.168.1.2", false),
            ("192.168.1.2", false),
            ("10.0.0.5", false),
            ("fe80::1", false),
        ] {
            assert_eq!(full_network(ip.parse().unwrap()), yes, "{ip}");
        }
    }

    /// Where repositories went: read back as written, one per repository
    /// and machine (the last kept), what is not a line of it skipped.
    #[test]
    fn where_repositories_went_reads_back() {
        let dir = std::env::temp_dir().join(format!("keepane-pushes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let k1 = Identity::make(&dir.join("1")).unwrap().public();
        let k2 = Identity::make(&dir.join("2")).unwrap().public();
        let p = |repo: &str, key: &str, path: &str| Pushed { repo: repo.into(), key: key.into(), path: path.into() };
        save_push(&dir, p(r"C:\a b\proj", &k1, "/home/u/keepane/proj")).unwrap();
        save_push(&dir, p(r"C:\a b\proj", &k2, r"D:\x")).unwrap();
        save_push(&dir, p(r"C:\a b\proj", &k1, "/home/u/src/proj")).unwrap();
        assert_eq!(
            load_pushes(&dir),
            vec![p(r"C:\a b\proj", &k2, r"D:\x"), p(r"C:\a b\proj", &k1, "/home/u/src/proj")],
            "one per repository and machine, the last kept"
        );
        let hand = format!("# mine\n\nr\tnot-a-key\t/p\nr\t{k1}\t\nr\t{k1}\t/p\textra\nr\t{k1}\t/q\n");
        assert_eq!(parse_pushes(&hand), vec![p("r", &k1, "/q")]);
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn an_answer_is_read_to_its_length() {
        let a =
            parse_answer(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 3\r\nX-Keepane-Sign: s\r\n\r\nno!extra").unwrap();
        assert_eq!((a.status, a.text().as_str(), a.header("x-keepane-sign")), (403, "no!", Some("s")));
        assert!(parse_answer(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nshort").is_err());
    }
}
