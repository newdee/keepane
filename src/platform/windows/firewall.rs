//! Whether Windows Firewall keeps other machines from reaching keepane.
//!
//! The firewall knows a program by its path, and asks the first time a new
//! one listens; what is ticked then (the network the machine is on, often
//! Public) is allowed and the rest blocked. A Scoop install that keeps each
//! version in a folder of its own is a new program after every update, and
//! Tailscale is a Private network: the phones' page and the link go on
//! serving, and nothing reaches them (2026-12-02). So, while the page
//! serves, the rules are read (no administrator needed) and a block of this
//! program on a network the machine is connected to is said, with how to
//! lift it.

use std::path::Path;

/// The firewall's profiles, as its rules give them (`NET_FW_PROFILE2_*`).
pub const DOMAIN: u32 = 1;
pub const PRIVATE: u32 = 2;
pub const PUBLIC: u32 = 4;

/// What a rule says, as far as this needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    /// The program it is about, as written in it (may hold `%VAR%`).
    pub program: String,
    pub inbound: bool,
    pub enabled: bool,
    pub block: bool,
    /// Which profiles it applies in.
    pub profiles: u32,
}

/// A network the machine is connected to now, and its profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: String,
    pub profile: u32,
}

/// This program blocked from other machines: in which profiles, and the
/// networks connected now in them.
#[derive(Clone, Debug, PartialEq)]
pub struct Blocked {
    pub profiles: u32,
    pub networks: Vec<String>,
    /// The programs as the blocking rules write them: what lifting it goes by.
    pub programs: Vec<String>,
}

/// This program, known by any of `exes` (the path it runs by, and the one
/// that is once a junction such as Scoop's `current` is followed: which
/// one the firewall goes by is its own), blocked by `rules` on any of
/// `networks`: a block wins over any allow (as the firewall has it), so one
/// enabled inbound block of it in a profile a connected network is in is
/// enough. None: nothing connected now is blocked for it.
pub fn judge(
    exes: &[String],
    rules: &[Rule],
    networks: &[Network],
    expand: impl Fn(&str) -> String,
) -> Option<Blocked> {
    let norm = |p: &str| expand(p).replace('/', "\\").to_lowercase();
    let me: Vec<String> = exes.iter().map(|e| norm(e)).collect();
    let blocking: Vec<&Rule> =
        rules.iter().filter(|r| r.enabled && r.inbound && r.block && me.contains(&norm(&r.program))).collect();
    let blocked = blocking.iter().fold(0, |bits, r| bits | r.profiles);
    let hit: Vec<&Network> = networks.iter().filter(|n| n.profile & blocked != 0).collect();
    if hit.is_empty() {
        return None;
    }
    let profiles = hit.iter().fold(0, |bits, n| bits | n.profile);
    let mut programs: Vec<String> = Vec::new();
    for r in blocking.iter().filter(|r| r.profiles & profiles != 0) {
        if !programs.contains(&r.program) {
            programs.push(r.program.clone());
        }
    }
    // Each name once; one Windows gives none is not named.
    let mut names: Vec<String> = Vec::new();
    for n in hit.iter().filter(|n| !n.name.is_empty()) {
        if !names.contains(&n.name) {
            names.push(n.name.clone());
        }
    }
    Some(Blocked { profiles, networks: names, programs })
}

/// A profile's name, as Windows shows it in its settings.
fn profile_names(bits: u32) -> Vec<&'static str> {
    [(DOMAIN, "Domain"), (PRIVATE, "Private"), (PUBLIC, "Public")]
        .into_iter()
        .filter(|(b, _)| bits & b != 0)
        .map(|(_, name)| name)
        .collect()
}

/// What to say of `b`: the short line (the status line), and the command
/// that lifts it, run as administrator in PowerShell (`web-status`): this
/// program's inbound blocks, by the programs the rules name, made allows.
pub fn said(b: &Blocked) -> (String, String) {
    let here = if b.networks.is_empty() { String::new() } else { format!(" (here: {})", b.networks.join(", ")) };
    let line = format!(
        "Windows Firewall blocks keepane on {} networks{here}: other machines cannot reach this one",
        profile_names(b.profiles).join(" and "),
    );
    // A single quote in a path is doubled, as PowerShell reads '…'.
    let paths: Vec<String> = b.programs.iter().map(|p| format!("'{}'", p.replace('\'', "''"))).collect();
    let fix = format!(
        "Get-NetFirewallRule -Direction Inbound -Action Block | Where-Object {{ ($_ | Get-NetFirewallApplicationFilter).Program -in @({}) }} | Set-NetFirewallRule -Action Allow",
        paths.join(", ")
    );
    (line, fix)
}

/// The rules and the networks connected now, read through COM (no
/// administrator needed), on this thread; then `judge`.
pub fn check(exe: &Path) -> Result<Option<Blocked>, String> {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let read = rules().and_then(|r| networks().map(|n| (r, n)));
    if com {
        unsafe { CoUninitialize() };
    }
    let (rules, networks) = read.map_err(|e| format!("reading the firewall's rules: {e}"))?;
    Ok(judge(&known_as(exe), &rules, &networks, expand_env))
}

/// The paths `exe` may be known by: as given, and with links followed
/// (without the `\\?\` that `canonicalize` puts before it).
fn known_as(exe: &Path) -> Vec<String> {
    let mut out = vec![exe.to_string_lossy().into_owned()];
    if let Ok(real) = exe.canonicalize() {
        let real = real.to_string_lossy();
        out.push(real.strip_prefix(r"\\?\").unwrap_or(&real).to_string());
    }
    out
}

/// `%VAR%` in a rule's program, as Windows expands it.
fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    use windows_sys::Win32::System::Environment::ExpandEnvironmentStringsW;
    let wide: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
    let mut out = vec![0u16; 1024];
    let n = unsafe { ExpandEnvironmentStringsW(wide.as_ptr(), out.as_mut_ptr(), out.len() as u32) } as usize;
    if n == 0 || n > out.len() {
        return s.to_string();
    }
    String::from_utf16_lossy(&out[..n - 1])
}

fn rules() -> windows::core::Result<Vec<Rule>> {
    use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwPolicy2, NetFwPolicy2};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    use windows::Win32::System::Ole::IEnumVARIANT;
    use windows::Win32::System::Variant::{VARIANT, VariantClear};
    use windows::core::Interface;
    let mut out = Vec::new();
    unsafe {
        let policy: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
        let all: IEnumVARIANT = policy.Rules()?._NewEnum()?.cast()?;
        loop {
            let mut item = [VARIANT::default()];
            let mut got = 0u32;
            if all.Next(&mut item, &mut got).is_err() || got == 0 {
                break;
            }
            let rule = rule_of(&item[0]);
            // The rule the enumerator handed over is released with it: a
            // read every ten minutes, of hundreds of rules, for as long as
            // the server runs.
            let _ = VariantClear(&mut item[0]);
            out.extend(rule);
        }
    }
    Ok(out)
}

/// The rule in an enumerator's `item`, if it holds one.
unsafe fn rule_of(item: &windows::Win32::System::Variant::VARIANT) -> Option<Rule> {
    use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwRule, NET_FW_ACTION_BLOCK, NET_FW_RULE_DIR_IN};
    use windows::Win32::System::Variant::VT_DISPATCH;
    use windows::core::Interface;
    unsafe {
        let v = &item.Anonymous.Anonymous;
        if v.vt != VT_DISPATCH {
            return None;
        }
        let rule = v.Anonymous.pdispVal.as_ref()?.cast::<INetFwRule>().ok()?;
        Some(Rule {
            program: rule.ApplicationName().map(|s| s.to_string()).unwrap_or_default(),
            inbound: rule.Direction().is_ok_and(|d| d == NET_FW_RULE_DIR_IN),
            enabled: rule.Enabled().is_ok_and(|e| e.as_bool()),
            block: rule.Action().is_ok_and(|a| a == NET_FW_ACTION_BLOCK),
            profiles: rule.Profiles().map(|p| p as u32).unwrap_or(0),
        })
    }
}

fn networks() -> windows::core::Result<Vec<Network>> {
    use windows::Win32::Networking::NetworkListManager::{
        INetwork, INetworkListManager, NLM_ENUM_NETWORK_CONNECTED, NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED,
        NLM_NETWORK_CATEGORY_PRIVATE, NetworkListManager,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    let mut out = Vec::new();
    unsafe {
        let nlm: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let all = nlm.GetNetworks(NLM_ENUM_NETWORK_CONNECTED)?;
        loop {
            let mut item: [Option<INetwork>; 1] = [None];
            let mut got = 0u32;
            if all.Next(&mut item, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(net) = item[0].take() else { break };
            let profile = match net.GetCategory()? {
                NLM_NETWORK_CATEGORY_PRIVATE => PRIVATE,
                NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => DOMAIN,
                _ => PUBLIC,
            };
            out.push(Network { name: net.GetName().map(|s| s.to_string()).unwrap_or_default(), profile });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Users\me\scoop\apps\keepane\current\keepane.exe";

    fn rule(program: &str, block: bool, profiles: u32) -> Rule {
        Rule { program: program.into(), inbound: true, enabled: true, block, profiles }
    }

    fn nets() -> Vec<Network> {
        vec![
            Network { name: "Ethernet".into(), profile: PUBLIC },
            Network { name: "Tailscale".into(), profile: PRIVATE },
        ]
    }

    /// What the firewall's question left (Public ticked): this program
    /// blocked on Private, where Tailscale is; a block wins over an allow;
    /// the path's case, `/` and `%VAR%` do not matter.
    #[test]
    fn a_block_of_this_program_on_a_connected_network_is_found() {
        let rules = [rule(&EXE.to_lowercase(), false, PUBLIC), rule(&EXE.replace('\\', "/"), true, PRIVATE)];
        let none = |s: &str| s.to_string();
        let me = [EXE.to_string()];
        assert_eq!(
            judge(&me, &rules, &nets(), none),
            Some(Blocked {
                profiles: PRIVATE,
                networks: vec!["Tailscale".into()],
                programs: vec![EXE.replace('\\', "/")],
            }),
            "the program as the rule writes it, for the command that lifts it"
        );
        let var = r"%HOME%\scoop\apps\keepane\current\keepane.exe";
        let with_var = [rule(var, true, PRIVATE | PUBLIC)];
        let home = |s: &str| s.replace("%HOME%", r"C:\Users\me");
        assert_eq!(
            judge(&me, &with_var, &nets(), home),
            Some(Blocked {
                profiles: PRIVATE | PUBLIC,
                networks: vec!["Ethernet".into(), "Tailscale".into()],
                programs: vec![var.into()],
            })
        );
    }

    /// Not this program, not inbound, not enabled, an allow, or a block on
    /// a profile no connected network is in: nothing to say.
    #[test]
    fn what_does_not_keep_others_out_is_not_said() {
        let none = |s: &str| s.to_string();
        let other = rule(r"C:\Users\me\scoop\apps\keepane\1.6.0\keepane.exe", true, PRIVATE);
        let outbound = Rule { inbound: false, ..rule(EXE, true, PRIVATE) };
        let off = Rule { enabled: false, ..rule(EXE, true, PRIVATE) };
        let domain_only = rule(EXE, true, DOMAIN);
        let allowed = rule(EXE, false, PRIVATE | PUBLIC);
        for r in [other, outbound, off, domain_only, allowed] {
            assert_eq!(judge(&[EXE.to_string()], std::slice::from_ref(&r), &nets(), none), None, "{r:?}");
        }
        assert_eq!(judge(&[EXE.to_string()], &[rule(EXE, true, PRIVATE)], &[], none), None, "no network connected");
    }

    /// Networks with no name, or the same name twice: each name said once,
    /// none said when there is none.
    #[test]
    fn each_network_is_named_once_and_a_nameless_one_not_at_all() {
        let none = |s: &str| s.to_string();
        let me = [EXE.to_string()];
        let nets = [
            Network { name: String::new(), profile: PRIVATE },
            Network { name: "Tailscale".into(), profile: PRIVATE },
            Network { name: "Tailscale".into(), profile: PRIVATE },
        ];
        let b = judge(&me, &[rule(EXE, true, PRIVATE)], &nets, none).unwrap();
        assert_eq!(b.networks, ["Tailscale"]);
        assert!(said(&b).0.contains("on Private networks (here: Tailscale):"), "{}", said(&b).0);
        let nameless = judge(&me, &[rule(EXE, true, PRIVATE)], &nets[..1], none).unwrap();
        assert!(nameless.networks.is_empty());
        assert!(said(&nameless).0.contains("on Private networks: other machines"), "{}", said(&nameless).0);
    }

    /// The line names the profiles and the networks; the command flips the
    /// inbound blocks of the programs the rules name to allows, each path
    /// quoted for PowerShell.
    #[test]
    fn it_says_where_and_how_to_lift_it() {
        let b = Blocked {
            profiles: PRIVATE,
            networks: vec!["Tailscale".into()],
            programs: vec![r"C:\Users\o'neil\keepane.exe".into(), EXE.into()],
        };
        let (line, fix) = said(&b);
        assert!(line.contains("on Private networks (here: Tailscale)"), "{line}");
        assert!(fix.contains(&format!(r"-in @('C:\Users\o''neil\keepane.exe', '{EXE}')")), "{fix}");
        assert!(fix.ends_with("Set-NetFirewallRule -Action Allow"), "{fix}");
        let both = Blocked { profiles: PRIVATE | PUBLIC, networks: vec!["Tailscale".into(), "Ethernet".into()], ..b };
        assert!(said(&both).0.contains("on Private and Public networks"));
    }

    /// Known by its path and by the one behind a junction (Scoop's
    /// `current`): a block of either is found.
    #[test]
    fn a_block_of_the_path_behind_a_junction_is_found_too() {
        let none = |s: &str| s.to_string();
        let versioned = r"C:\Users\me\scoop\apps\keepane\1.7.0\keepane.exe";
        let both = [EXE.to_string(), versioned.to_string()];
        let found = judge(&both, &[rule(versioned, true, PRIVATE)], &nets(), none);
        assert_eq!(found.map(|b| b.networks), Some(vec!["Tailscale".to_string()]));
        // A real junction: the path behind it is one of those looked at.
        let dir = std::env::temp_dir().join(format!("keepane-fw-{}", std::process::id()));
        let (real, link) = (dir.join("1.0.0"), dir.join("current"));
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("keepane.exe"), b"").unwrap();
        let made =
            std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&real).output().unwrap();
        assert!(made.status.success(), "{made:?}");
        let names = known_as(&link.join("keepane.exe"));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].ends_with(r"current\keepane.exe") && names[1].ends_with(r"1.0.0\keepane.exe"), "{names:?}");
        assert!(!names[1].starts_with(r"\\?\"), "{names:?}");
    }

    /// The real rules and networks can be read without an administrator.
    #[test]
    fn the_rules_are_read() {
        assert!(check(&std::env::current_exe().unwrap()).is_ok());
        // Every Windows comes with rules, programs' among them (svchost's):
        // what is read is the rules themselves, not an empty list.
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let read = rules().unwrap();
        assert!(read.len() > 10, "{} rules", read.len());
        assert!(read.iter().any(|r| r.inbound && r.enabled && !r.program.is_empty()), "{:?}", &read[..3]);
        assert!(read.iter().any(|r| r.profiles != 0));
        let connected = networks().unwrap();
        assert!(connected.iter().all(|n| [DOMAIN, PRIVATE, PUBLIC].contains(&n.profile)), "{connected:?}");
    }
}
