//! HTTPS on the phone page's own port (docs/design/voice-https.md §3–5).
//!
//! A connection whose first byte is a TLS handshake's (0x16) is TLS; any
//! other is HTTP as before, so the old addresses, codes and links still
//! work. The certificate: by this machine's Tailscale name (`tailscale
//! cert`, `web-tls-tailscale`) when the phone asks by that name; else one
//! keepane's own local CA signs for the address the phone reached. The CA's
//! key stays in keepane's data folder; its Name Constraints (critical) let
//! it sign private addresses and `.local` names only, so where they are
//! obeyed it cannot stand in for any public site.

use anyhow::{Context, Result, bail};
use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa, Issuer,
    KeyPair, KeyUsagePurpose, NameConstraints, SerialNumber,
};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// Where the CA (and Tailscale's certificate) are kept.
pub fn dir() -> PathBuf {
    crate::logger::log_dir().join("web-tls")
}
const CA_CERT: &str = "ca.crt";
const CA_KEY: &str = "ca.key";
const DAY: Duration = Duration::from_secs(86_400);
/// The CA's life: ten years.
const CA_DAYS: u64 = 3650;
/// A served certificate's life: 397 days, the most Apple takes.
const LEAF_DAYS: u64 = 397;
/// Signed again when less than this is left.
const RENEW_LEFT: Duration = Duration::from_secs(30 * 86_400);
/// How long another server's first CA may take to appear beside its key.
const MAKING_TAKES: Duration = Duration::from_secs(10);

/// The addresses and names the CA may sign for: private IPv4 (and
/// Tailscale's 100.64/10), loopback, link-local, IPv6 ULA (Tailscale's
/// fd7a:… among them), `localhost` and `.local`.
fn permitted() -> Vec<GeneralSubtree> {
    let v4 = |a: [u8; 4], p: u8| GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix(a, p));
    let v6 = |first: u16, p: u8| {
        let mut a = [0u8; 16];
        a[..2].copy_from_slice(&first.to_be_bytes());
        GeneralSubtree::IpAddress(CidrSubnet::from_v6_prefix(a, p))
    };
    let mut loopback6 = [0u8; 16];
    loopback6[15] = 1;
    vec![
        v4([10, 0, 0, 0], 8),
        v4([172, 16, 0, 0], 12),
        v4([192, 168, 0, 0], 16),
        v4([100, 64, 0, 0], 10),
        v4([127, 0, 0, 0], 8),
        v4([169, 254, 0, 0], 16),
        v6(0xfc00, 7),
        v6(0xfe80, 10),
        GeneralSubtree::IpAddress(CidrSubnet::from_v6_prefix(loopback6, 128)),
        GeneralSubtree::DnsName("localhost".into()),
        GeneralSubtree::DnsName("local".into()),
    ]
}

/// Whether the CA may sign for `ip` (the same ranges as `permitted`).
pub fn signable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private() || v4.is_loopback() || v4.is_link_local() || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments()[0];
            v6.is_loopback() || (s & 0xfe00) == 0xfc00 || (s & 0xffc0) == 0xfe80
        }
    }
}

fn random_serial() -> Result<SerialNumber> {
    let mut b = [0u8; 16];
    crate::platform::random::fill(&mut b)?;
    // Positive, as DER integers go.
    b[0] &= 0x7f;
    Ok(SerialNumber::from_slice(&b))
}

fn since_now(back: Duration, ahead: Duration) -> (time::OffsetDateTime, time::OffsetDateTime) {
    let now = SystemTime::now();
    (time::OffsetDateTime::from(now - back), time::OffsetDateTime::from(now + ahead))
}

/// This machine's name as a `.local` name may carry it: lowercase letters,
/// digits and hyphens; none when it has nothing else.
fn local_name() -> Option<String> {
    let h: String =
        crate::sysinfo::hostname().to_ascii_lowercase().chars().map(|c| if c == '_' { '-' } else { c }).collect();
    let ok = !h.is_empty() && h.len() <= 63 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    ok.then(|| format!("{}.local", h.trim_matches('-')))
}

/// The CA, as kept on disk.
pub struct Ca {
    pub pem: String,
    pub der: Vec<u8>,
    key: KeyPair,
}

impl Ca {
    /// The CA kept here, if there is one (both its files, and they read).
    pub fn load() -> Result<Option<Ca>> {
        Ca::load_from(&dir())
    }

    fn load_from(d: &std::path::Path) -> Result<Option<Ca>> {
        let (Ok(pem), Ok(key)) = (std::fs::read_to_string(d.join(CA_CERT)), std::fs::read_to_string(d.join(CA_KEY)))
        else {
            return Ok(None);
        };
        // Damaged: an error, never replaced unasked (a phone trusts this one).
        let damaged =
            |f: &str| format!("{} is damaged (`keepane web ca --forget` makes a new CA)", d.join(f).display());
        let der = pem::parse(&pem).with_context(|| damaged(CA_CERT))?.into_contents();
        let key = KeyPair::from_pem(&key).with_context(|| damaged(CA_KEY))?;
        Ok(Some(Ca { pem, der, key }))
    }

    /// The CA kept here, made now if there is none.
    pub fn load_or_make() -> Result<Ca> {
        Ca::load_or_make_in(&dir(), MAKING_TAKES)
    }

    /// The same in `d`. Every server of this user shares one CA, so two
    /// making their first at once must keep one pair: the key file is made
    /// by one of them alone (`create_new`), its certificate written after it;
    /// another waits for that certificate. A key with no certificate for
    /// `wait` was left by one that stopped half way: removed, made again.
    fn load_or_make_in(d: &std::path::Path, wait: Duration) -> Result<Ca> {
        for _ in 0..2 {
            if let Some(ca) = Ca::load_from(d)? {
                return Ok(ca);
            }
            std::fs::create_dir_all(d)?;
            let ca = Ca::make()?;
            match create_private(&d.join(CA_KEY), ca.key.serialize_pem().as_bytes()) {
                Ok(()) => {
                    let tmp = d.join(format!("ca.crt.{}.part", std::process::id()));
                    std::fs::write(&tmp, &ca.pem)?;
                    std::fs::rename(&tmp, d.join(CA_CERT))?;
                    log::info!("web: made keepane's local CA in {}", d.display());
                    return Ok(ca);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let until = std::time::Instant::now() + wait;
                    while std::time::Instant::now() < until {
                        if let Some(ca) = Ca::load_from(d)? {
                            return Ok(ca);
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    log::info!("web: {} had no certificate beside it: made again", d.join(CA_KEY).display());
                    let _ = std::fs::remove_file(d.join(CA_KEY));
                }
                Err(e) => return Err(e).with_context(|| d.join(CA_KEY).display().to_string()),
            }
        }
        bail!("{}: could not make keepane's local CA there", d.display())
    }

    /// A new CA, kept nowhere yet.
    fn make() -> Result<Ca> {
        let mut p = CertificateParams::default();
        p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        p.distinguished_name.push(DnType::OrganizationName, "keepane");
        p.distinguished_name.push(DnType::CommonName, format!("keepane local CA ({})", crate::sysinfo::hostname()));
        p.name_constraints = Some(NameConstraints { permitted_subtrees: permitted(), excluded_subtrees: vec![] });
        (p.not_before, p.not_after) = since_now(DAY, DAY * CA_DAYS as u32);
        p.serial_number = Some(random_serial()?);
        let key = KeyPair::generate()?;
        let cert = p.self_signed(&key)?;
        Ok(Ca { pem: cert.pem(), der: cert.der().to_vec(), key })
    }

    /// `keepane web ca --forget`: the CA's files removed; whether there were any.
    pub fn forget() -> Result<bool> {
        let d = dir();
        let mut had = false;
        for f in [CA_CERT, CA_KEY] {
            match std::fs::remove_file(d.join(f)) {
                Ok(()) => had = true,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e).with_context(|| d.join(f).display().to_string()),
            }
        }
        Ok(had)
    }

    /// The SHA-256 of the certificate, as a phone's settings show it.
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(&self.der).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
    }

    /// Its subject's common name.
    fn name(&self) -> String {
        format!("keepane local CA ({})", crate::sysinfo::hostname())
    }

    /// A certificate for `ip` (and this machine's `.local` name, and
    /// `localhost` on loopback), signed now; with its key.
    fn sign(&self, ip: IpAddr) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
        if !signable(ip) {
            bail!("{ip}: not an address the local CA signs for");
        }
        self.sign_any(ip)
    }

    /// The same, for any address (the tests: one the constraints refuse).
    fn sign_any(&self, ip: IpAddr) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
        let mut names = vec![ip.to_string()];
        names.extend(local_name());
        if ip.is_loopback() {
            names.push("localhost".into());
        }
        let mut p = CertificateParams::new(names)?;
        // Not a host name: name constraints are not read into it.
        p.distinguished_name.push(DnType::CommonName, format!("keepane on {}", crate::sysinfo::hostname()));
        p.is_ca = IsCa::ExplicitNoCa;
        p.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        p.use_authority_key_identifier_extension = true;
        // 397 days and an hour: within the 398 Apple takes.
        (p.not_before, p.not_after) = since_now(Duration::from_secs(3600), DAY * LEAF_DAYS as u32);
        p.serial_number = Some(random_serial()?);
        let key = KeyPair::generate()?;
        let issuer = Issuer::from_ca_cert_der(&CertificateDer::from(self.der.clone()), &self.key)?;
        let cert = p.signed_by(&key, &issuer)?;
        Ok((cert.der().clone(), PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()))))
    }

    /// The CA as an iPhone installs it: a configuration profile.
    pub fn mobileconfig(&self) -> String {
        let fp: String = self.fingerprint().replace(':', "");
        // UUIDs from the fingerprint: the same profile each time.
        let uuid = |salt: &str| {
            use sha2::{Digest, Sha256};
            let h: String = Sha256::digest(format!("{salt}{fp}")).iter().take(16).map(|b| format!("{b:02X}")).collect();
            format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
        };
        let host = xml_escape(&crate::sysinfo::hostname());
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>PayloadContent</key>
  <array>
    <dict>
      <key>PayloadCertificateFileName</key><string>keepane-ca.crt</string>
      <key>PayloadContent</key><data>{data}</data>
      <key>PayloadDescription</key><string>Lets this phone open keepane's page on {host} over HTTPS.</string>
      <key>PayloadDisplayName</key><string>{name}</string>
      <key>PayloadIdentifier</key><string>tech.dfine.keepane.ca.{short}</string>
      <key>PayloadType</key><string>com.apple.security.root</string>
      <key>PayloadUUID</key><string>{u1}</string>
      <key>PayloadVersion</key><integer>1</integer>
    </dict>
  </array>
  <key>PayloadDescription</key><string>keepane's local CA for {host}: it signs private addresses and .local names only.</string>
  <key>PayloadDisplayName</key><string>keepane on {host}</string>
  <key>PayloadIdentifier</key><string>tech.dfine.keepane.{short}</string>
  <key>PayloadRemovalDisallowed</key><false/>
  <key>PayloadType</key><string>Configuration</string>
  <key>PayloadUUID</key><string>{u2}</string>
  <key>PayloadVersion</key><integer>1</integer>
</dict>
</plist>
"#,
            data = crate::server::kitty::base64_encode(&self.der),
            name = xml_escape(&self.name()),
            short = &fp[..16],
            u1 = uuid("cert"),
            u2 = uuid("profile"),
        )
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A private key's file, made here and not there before (AlreadyExists
/// otherwise): readable by this user only (on Windows the data folder
/// already is).
fn create_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(bytes)
}

fn server_config(chain: Vec<CertificateDer<'static>>, key: PrivateKeyDer<'static>) -> Result<Arc<ServerConfig>> {
    let mut c = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(chain, key)?;
    c.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(c))
}

/// A certificate served, and when to sign it again.
struct Served {
    config: Arc<ServerConfig>,
    renew: SystemTime,
}

/// Tailscale's certificate for this machine's name (asked for again daily
/// by `keep_tailnet`, which renews it).
struct Tailnet {
    name: String,
    config: Arc<ServerConfig>,
}

/// The Tailscale CLI: on PATH, else where its installers put it.
fn tailscale_program() -> Option<PathBuf> {
    if let Some(p) = crate::config::which(if cfg!(windows) { "tailscale.exe" } else { "tailscale" }) {
        return Some(p);
    }
    let known: &[&str] = if cfg!(windows) {
        &[r"C:\Program Files\Tailscale\tailscale.exe"]
    } else if cfg!(target_os = "macos") {
        &[
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
        ]
    } else {
        &["/usr/bin/tailscale", "/usr/sbin/tailscale", "/usr/local/bin/tailscale"]
    };
    known.iter().map(PathBuf::from).find(|p| p.is_file())
}

/// This machine's name in its tailnet, from `tailscale status --json`,
/// when the tailnet gives HTTPS certificates for it; else why not.
pub fn tailnet_name(status: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(status).map_err(|e| format!("tailscale status: {e}"))?;
    let name = v["Self"]["DNSName"].as_str().unwrap_or("").trim_end_matches('.').to_ascii_lowercase();
    if name.is_empty() {
        return Err("tailscale is not logged in (no name for this machine)".into());
    }
    let certs = v["CertDomains"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if !certs.iter().any(|d| d.as_str().is_some_and(|d| d.eq_ignore_ascii_case(&name))) {
        return Err(format!(
            "this tailnet gives no HTTPS certificates for {name}: turn them on in Tailscale's admin console (DNS › HTTPS Certificates)"
        ));
    }
    Ok(name)
}

/// After asking Tailscale for the certificate failed `failed_in_a_row`
/// times (0: it came), how long until it is asked again. At logon keepane
/// may start before Tailscale is logged in, so a failure is asked again
/// soon (1 min, 5 min, then every 10 min, as the firewall is read again);
/// a certificate that came is renewed daily.
fn tailnet_wait(failed_in_a_row: u32) -> Duration {
    const SOON: [Duration; 2] = [Duration::from_secs(60), Duration::from_secs(300)];
    const EVERY: Duration = Duration::from_secs(600);
    match failed_in_a_row {
        0 => DAY,
        n => SOON.get(n as usize - 1).copied().unwrap_or(EVERY),
    }
}

/// `tailscale cert` for this machine's name (Let's Encrypt, through
/// Tailscale; the name goes into public Certificate Transparency logs):
/// the name, the certificate and the key, as PEM text.
pub fn fetch_tailnet() -> Result<(String, String, String), String> {
    let program = tailscale_program().ok_or("no tailscale here")?;
    let run = |args: &[&str]| {
        let mut c = crate::platform::process::quiet_command(&program.to_string_lossy());
        c.args(args).stdin(std::process::Stdio::null());
        let out = c.output().map_err(|e| format!("{}: {e}", program.display()))?;
        if !out.status.success() {
            return Err(format!("tailscale {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let name = tailnet_name(&run(&["status", "--json"])?)?;
    let d = dir();
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let (cert, key) = (d.join("ts.crt"), d.join("ts.key"));
    let (cert_s, key_s) = (cert.to_string_lossy().into_owned(), key.to_string_lossy().into_owned());
    run(&["cert", "--cert-file", &cert_s, "--key-file", &key_s, &name])?;
    let read = |p: &PathBuf| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    Ok((name, read(&cert)?, read(&key)?))
}

/// What the page's HTTPS serves with.
pub struct Tls {
    /// The CA as last read; the certificates it signed, by address.
    ca: Mutex<Option<Arc<Ca>>>,
    signed: Mutex<HashMap<IpAddr, Served>>,
    tailnet: Mutex<Option<Tailnet>>,
    /// How the Tailscale certificate went, for `web status`.
    tailnet_note: Mutex<Option<TailnetState>>,
}

/// How asking Tailscale for this machine's certificate went. The address
/// it serves at is said by `web status`, which knows the port and the key.
#[derive(Clone, Debug, PartialEq)]
pub enum TailnetState {
    Asking,
    /// Served by this name; why the last daily ask failed (None: it worked;
    /// the one it had still serves, 90 days).
    Serving {
        name: String,
        failed: Option<String>,
    },
    Failed(String),
}

impl Tls {
    pub fn new(ca: Ca) -> Tls {
        Tls {
            ca: Mutex::new(Some(Arc::new(ca))),
            signed: Mutex::new(HashMap::new()),
            tailnet: Mutex::new(None),
            tailnet_note: Mutex::new(None),
        }
    }

    /// Asks Tailscale for this machine's certificate now, then again as
    /// `tailnet_wait` says, on a thread of its own, for as long as this
    /// serves (`web-tls-tailscale`).
    pub fn keep_tailnet(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.note(TailnetState::Asking);
        std::thread::spawn(move || {
            let mut failed_in_a_row = 0;
            let mut said: Option<String> = None;
            loop {
                let got = fetch_tailnet();
                let Some(tls) = weak.upgrade() else { return };
                let state = match got.and_then(|g| {
                    let name = g.0.clone();
                    tls.set_tailnet(Some(g)).map_err(|e| format!("{e:#}"))?;
                    Ok(name)
                }) {
                    Ok(name) => {
                        if said.take().is_some() {
                            log::info!("web: Tailscale certificate for {name}");
                        }
                        failed_in_a_row = 0;
                        TailnetState::Serving { name, failed: None }
                    }
                    Err(e) => {
                        // Said once, not each time it is asked again.
                        if said.as_deref() != Some(e.as_str()) {
                            log::info!("web: no Tailscale certificate: {e}; asked again soon");
                            said = Some(e.clone());
                        }
                        failed_in_a_row += 1;
                        match tls.tailnet_name() {
                            Some(name) => TailnetState::Serving { name, failed: Some(e) },
                            None => TailnetState::Failed(e),
                        }
                    }
                };
                tls.note(state);
                drop(tls);
                // Looking each minute whether the page still serves.
                let mut left = tailnet_wait(failed_in_a_row);
                while !left.is_zero() {
                    let step = left.min(Duration::from_secs(60));
                    std::thread::sleep(step);
                    left -= step;
                    if weak.strong_count() == 0 {
                        return;
                    }
                }
            }
        });
    }

    pub(crate) fn note(&self, state: TailnetState) {
        if let Ok(mut n) = self.tailnet_note.lock() {
            *n = Some(state);
        }
    }

    /// `web status`'s lines about HTTPS; `address` is the page's whole
    /// address at a host name (its port and key), as the phone opens it.
    pub fn status(&self, address: impl Fn(&str) -> String) -> Vec<String> {
        let mut out = Vec::new();
        if self.ca().is_some() {
            out.push(
                "https: on the same port, by keepane's local CA (`keepane web ca` to install it on a phone)".into(),
            );
        }
        let state = self.tailnet_note.lock().ok().and_then(|n| n.clone());
        out.extend(state.map(|s| match s {
            TailnetState::Asking => "https: asking tailscale for a certificate…".to_string(),
            TailnetState::Serving { name, failed: None } => {
                format!("https: {} by Tailscale's certificate, asked again daily", address(&name))
            }
            TailnetState::Serving { name, failed: Some(e) } => {
                format!("https: {} by Tailscale's certificate; asking again failed: {e}", address(&name))
            }
            TailnetState::Failed(e) => format!("https: no Tailscale certificate: {e} (asked again within 10 min)"),
        }));
        out
    }

    /// The CA as it is on disk now: forgotten (`web ca --forget`), the
    /// certificates it signed go with it; made again, they are signed again.
    pub fn ca(&self) -> Option<Arc<Ca>> {
        let on_disk = std::fs::read_to_string(dir().join(CA_CERT)).ok();
        let mut ca = self.ca.lock().ok()?;
        let same = matches!((&*ca, &on_disk), (Some(c), Some(p)) if c.pem == *p);
        if !same {
            if let Ok(mut s) = self.signed.lock() {
                s.clear();
            }
            *ca = match on_disk {
                Some(_) => Ca::load().ok().flatten().map(Arc::new),
                None => None,
            };
        }
        ca.clone()
    }

    /// The configuration to answer a phone with: Tailscale's certificate
    /// when it asked for that name, else the local CA's for the address it
    /// reached (`local`). None: no certificate for it (the handshake ends).
    pub fn config(&self, local: IpAddr, sni: Option<&str>) -> Option<Arc<ServerConfig>> {
        if let (Some(sni), Ok(t)) = (sni, self.tailnet.lock())
            && let Some(t) = &*t
            && t.name.eq_ignore_ascii_case(sni)
        {
            return Some(t.config.clone());
        }
        let ca = self.ca()?;
        self.config_for(&ca, local)
    }

    /// The local CA's certificate for `local`, as signed before while it
    /// lasts, else signed now.
    fn config_for(&self, ca: &Ca, local: IpAddr) -> Option<Arc<ServerConfig>> {
        // An IPv4 phone on a dual-stack socket: its IPv4 address, as signed.
        let local = local.to_canonical();
        let mut signed = self.signed.lock().ok()?;
        if let Some(s) = signed.get(&local).filter(|s| SystemTime::now() < s.renew) {
            return Some(s.config.clone());
        }
        match ca.sign(local).and_then(|(cert, key)| server_config(vec![cert], key)) {
            Ok(config) => {
                let renew = SystemTime::now() + DAY * LEAF_DAYS as u32 - RENEW_LEFT;
                signed.insert(local, Served { config: config.clone(), renew });
                Some(config)
            }
            Err(e) => {
                log::info!("web: no certificate for {local}: {e:#}");
                None
            }
        }
    }

    /// Tailscale's certificate for `name` from now (PEM files' text), or none.
    pub fn set_tailnet(&self, got: Option<(String, String, String)>) -> Result<()> {
        let t = match got {
            None => None,
            Some((name, cert_pem, key_pem)) => {
                let chain: Vec<CertificateDer<'static>> =
                    pem::parse_many(&cert_pem)?.into_iter().map(|p| CertificateDer::from(p.into_contents())).collect();
                if chain.is_empty() {
                    bail!("no certificate in tailscale's file");
                }
                let key = pem::parse(&key_pem)?;
                let key = match key.tag() {
                    "EC PRIVATE KEY" => PrivateKeyDer::Sec1(key.into_contents().into()),
                    "RSA PRIVATE KEY" => PrivateKeyDer::Pkcs1(key.into_contents().into()),
                    _ => PrivateKeyDer::Pkcs8(key.into_contents().into()),
                };
                let config = server_config(chain, key)?;
                Some(Tailnet { name, config })
            }
        };
        if let Ok(mut now) = self.tailnet.lock() {
            *now = t;
        }
        Ok(())
    }

    /// The Tailscale name served, if any.
    pub fn tailnet_name(&self) -> Option<String> {
        self.tailnet.lock().ok()?.as_ref().map(|t| t.name.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::client::danger::ServerCertVerifier;
    use rustls::pki_types::{ServerName, UnixTime};

    /// What a phone that installed the CA does with a certificate it is
    /// shown (webpki, which keeps to Name Constraints).
    fn phone_takes(ca: &Ca, cert: &CertificateDer<'static>, ip: &str) -> Result<(), String> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(ca.der.clone())).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier =
            rustls::client::WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider).build().unwrap();
        let name = ServerName::try_from(ip.to_string()).unwrap();
        verifier.verify_server_cert(cert, &[], &name, &[], UnixTime::now()).map(|_| ()).map_err(|e| e.to_string())
    }

    /// A certificate the CA signs for a private address is taken by a
    /// phone that trusts the CA, for that address and not another; one it
    /// signed for a public address (as it never does) is refused all the
    /// same, by the CA's own constraints.
    #[test]
    fn the_ca_signs_private_addresses_and_its_constraints_hold() {
        let ca = Ca::make().unwrap();
        let (leaf, _) = ca.sign("192.168.1.5".parse().unwrap()).unwrap();
        assert_eq!(phone_takes(&ca, &leaf, "192.168.1.5"), Ok(()));
        assert!(phone_takes(&ca, &leaf, "192.168.1.6").is_err(), "another address");
        let (tail, _) = ca.sign("100.101.102.103".parse().unwrap()).unwrap();
        assert_eq!(phone_takes(&ca, &tail, "100.101.102.103"), Ok(()), "a Tailscale address");
        let (local, _) = ca.sign("127.0.0.1".parse().unwrap()).unwrap();
        assert_eq!(phone_takes(&ca, &local, "localhost"), Ok(()));
        // An IPv4 phone on a dual-stack socket is served as its IPv4 address.
        let tls = Tls::new(Ca::make().unwrap());
        assert!(tls.config_for(&ca, "::ffff:192.168.1.5".parse().unwrap()).is_some());
        let signed: Vec<IpAddr> = tls.signed.lock().unwrap().keys().copied().collect();
        assert_eq!(signed, ["192.168.1.5".parse::<IpAddr>().unwrap()]);
        assert!(ca.sign("8.8.8.8".parse().unwrap()).is_err(), "not signed for");
        let (public, _) = ca.sign_any("8.8.8.8".parse().unwrap()).unwrap();
        let refused = phone_takes(&ca, &public, "8.8.8.8").unwrap_err();
        assert!(refused.to_lowercase().contains("name"), "refused by the constraints: {refused}");
        // Another CA's certificate: not taken.
        let other = Ca::make().unwrap();
        assert!(phone_takes(&other, &leaf, "192.168.1.5").is_err());
    }

    /// Servers making their first CA at once keep one pair: each comes away
    /// with the same CA, and the files on disk are it. A key left with no
    /// certificate (one stopped half way) is made again.
    #[test]
    fn servers_making_the_ca_at_once_keep_one() {
        let d = std::env::temp_dir().join(format!("keepane-ca-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&d);
        let made: Vec<String> = std::thread::scope(|s| {
            let all: Vec<_> = (0..8).map(|_| s.spawn(|| Ca::load_or_make_in(&d, MAKING_TAKES).unwrap().pem)).collect();
            all.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let kept = Ca::load_from(&d).unwrap().unwrap();
        assert!(made.iter().all(|p| *p == kept.pem), "one CA for all");
        // The key on disk is the certificate's: what it signs, the CA verifies.
        let (leaf, _) = kept.sign("10.0.0.2".parse().unwrap()).unwrap();
        assert_eq!(phone_takes(&kept, &leaf, "10.0.0.2"), Ok(()));
        // Half made: a key alone.
        std::fs::remove_file(d.join(CA_CERT)).unwrap();
        let again = Ca::load_or_make_in(&d, Duration::from_millis(200)).unwrap();
        assert_ne!(again.pem, kept.pem);
        assert_eq!(Ca::load_from(&d).unwrap().unwrap().pem, again.pem);
        let leftovers: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(leftovers.len(), 2, "{leftovers:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A damaged CA is an error that says how to make a new one; it is not
    /// replaced unasked (a phone trusts the one there).
    #[test]
    fn a_damaged_ca_is_said_not_replaced() {
        let d = std::env::temp_dir().join(format!("keepane-ca-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&d);
        let ca = Ca::load_or_make_in(&d, MAKING_TAKES).unwrap();
        std::fs::write(d.join(CA_CERT), "not a certificate").unwrap();
        for e in [Ca::load_from(&d).err(), Ca::load_or_make_in(&d, MAKING_TAKES).err()] {
            let e = format!("{:#}", e.expect("an error"));
            assert!(e.contains("ca.crt is damaged") && e.contains("--forget"), "{e}");
        }
        assert_eq!(std::fs::read_to_string(d.join(CA_CERT)).unwrap(), "not a certificate", "left as it was");
        std::fs::write(d.join(CA_CERT), &ca.pem).unwrap();
        std::fs::write(d.join(CA_KEY), "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n").unwrap();
        let e = format!("{:#}", Ca::load_from(&d).err().expect("an error"));
        assert!(e.contains("ca.key is damaged"), "{e}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The profile an iPhone installs holds the CA itself, the same each time.
    #[test]
    fn the_iphone_profile_holds_the_ca() {
        let ca = Ca::make().unwrap();
        let m = ca.mobileconfig();
        assert!(m.contains(&crate::server::kitty::base64_encode(&ca.der)));
        assert!(m.contains("<string>com.apple.security.root</string>"));
        assert_eq!(m, ca.mobileconfig());
        assert_eq!(ca.fingerprint().len(), 32 * 3 - 1);
    }

    /// The name comes from `tailscale status --json` only when the tailnet
    /// gives certificates for it.
    #[test]
    fn the_tailnet_name_is_taken_when_it_has_certificates() {
        let ok = r#"{"Self":{"DNSName":"Desk.tail12ab.ts.net."},"CertDomains":["desk.tail12ab.ts.net"]}"#;
        assert_eq!(tailnet_name(ok), Ok("desk.tail12ab.ts.net".into()));
        let off = r#"{"Self":{"DNSName":"desk.tail12ab.ts.net."},"CertDomains":null}"#;
        assert!(tailnet_name(off).unwrap_err().contains("HTTPS Certificates"));
        let out = r#"{"Self":{"DNSName":""}}"#;
        assert!(tailnet_name(out).unwrap_err().contains("not logged in"));
        assert!(tailnet_name("not json").is_err());
    }

    /// Not logged in yet at logon: asked again within minutes, not a day
    /// later; once it came, renewed daily.
    #[test]
    fn a_failed_ask_for_the_tailscale_certificate_is_tried_again_soon() {
        let mins = |n| tailnet_wait(n).as_secs() / 60;
        assert_eq!([1, 2, 3, 4, 50].map(mins), [1, 5, 10, 10, 10]);
        assert_eq!(tailnet_wait(0), DAY);
    }
    #[test]
    fn only_private_addresses_are_signed_for() {
        for ok in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.1",
            "192.168.1.5",
            "100.64.0.1",
            "100.127.1.1",
            "127.0.0.1",
            "::1",
            "fd7a:115c:a1e0::1",
            "fe80::1",
        ] {
            assert!(signable(ok.parse().unwrap()), "{ok}");
        }
        for no in ["8.8.8.8", "172.32.0.1", "100.128.0.1", "100.63.255.255", "2001:db8::1", "1.1.1.1"] {
            assert!(!signable(no.parse().unwrap()), "{no}");
        }
    }
}
