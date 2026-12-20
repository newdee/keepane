//! The server's own copy of keepane, for a Scoop install.
//!
//! Windows Firewall knows a program by the path of its file, the junction
//! followed (Scoop's `current` is no help), and asks again for every new
//! one that listens. Scoop keeps each version in a folder of its own, so
//! after each update the server was a new program and the firewall asked
//! again (a rule for `current` did not stop it, 1.10.0 to 1.19.0). So the
//! server of a Scoop install runs from a copy in a folder that never
//! changes (`dir`): the firewall asks once for it, never again.
//!
//! The copy is made when the server starts and the copy is not of the
//! program starting it (`stamp`); the server then starts again from it
//! (`relaunched`).

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// The files the server needs beside it: the console host the panes run
/// in (build.rs) comes with the program.
const FILES: [&str; 3] = ["conpty.dll", "OpenConsole.exe", "keepane.exe"];

/// What the copy was made from, kept beside it.
const STAMP: &str = "from.txt";

/// How long the copy is tried again while in use, well within the 5 s a
/// client waits for the server it started.
const IN_USE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Where the server's copy is: `%LOCALAPPDATA%\keepane\server`, only when
/// keepane uses its real folders; else, for tests (whose own folders keep
/// the real one out of reach, `logger::uses_real_dirs`),
/// `KEEPANE_TEST_SERVER_COPY_DIR`'s when set.
pub fn dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("KEEPANE_TEST_SERVER_COPY_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(d));
    }
    if !crate::logger::uses_real_dirs() {
        return None;
    }
    let local = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty())?;
    Some(PathBuf::from(local).join("keepane").join("server"))
}

/// Which program `exe` is, for telling whether the copy is of it: its path
/// with the junction followed (a Scoop update moves `current`), its size
/// and when it was written.
fn stamp(exe: &Path) -> Result<String> {
    let real = exe.canonicalize().with_context(|| format!("reading {}", exe.display()))?;
    let meta = std::fs::metadata(&real)?;
    let written = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    Ok(format!("{}\n{}\n{}\n", real.display(), meta.len(), written.as_millis()))
}

/// The copy of `exe` (and the files beside it, `FILES`) in `dir`, made
/// when it is not of `exe` already. Each file is written beside its place
/// and then put there, so a copy cut short is never taken for whole; one
/// in use (a server of another socket running from it) fails it.
pub fn copy_of(exe: &Path, dir: &Path) -> Result<PathBuf> {
    let target = dir.join("keepane.exe");
    let stamp_now = stamp(exe)?;
    let kept = dir.join(STAMP);
    if target.is_file() && std::fs::read_to_string(&kept).is_ok_and(|s| s == stamp_now) {
        return Ok(target);
    }
    let from = exe.parent().context("the program has no folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let _ = std::fs::remove_file(&kept);
    for name in FILES {
        let source = from.join(name);
        if !source.is_file() {
            if name == "keepane.exe" {
                bail!("{} is missing", source.display());
            }
            continue;
        }
        let new = dir.join(format!("{name}.new"));
        std::fs::copy(&source, &new).with_context(|| format!("copying {}", source.display()))?;
        if let Err(e) = std::fs::rename(&new, dir.join(name)) {
            let _ = std::fs::remove_file(&new);
            return Err(e).with_context(|| format!("{} is in use", dir.join(name).display()));
        }
    }
    std::fs::write(&kept, stamp_now)?;
    Ok(target)
}

/// At the server's start (`__server`): when this is a Scoop install's
/// keepane, the server starts again from its copy (`copy_of`), with the
/// same arguments and `takeover::INSTALLED_ARG` naming this program, and
/// true is returned (this process has nothing more to do). False: the
/// server runs here, as before (not Scoop's, under a test's directories,
/// or the copy could not be made, which is logged).
pub fn relaunched() -> bool {
    use super::process::{leave_job_denied, spawn_detached};
    let Ok(me) = std::env::current_exe() else { return false };
    if super::update::kind_of(&me) != super::update::Kind::Scoop {
        return false;
    }
    let Some(dir) = dir() else { return false };
    // A server just told to go (`restart-server`, `update`) may still hold
    // the copy for a moment: tried again a little.
    let until = std::time::Instant::now() + IN_USE_WAIT;
    let made = loop {
        match copy_of(&me, &dir) {
            Err(_) if std::time::Instant::now() < until => std::thread::sleep(std::time::Duration::from_millis(100)),
            r => break r,
        }
    };
    let copy = match made {
        Ok(copy) => copy,
        Err(e) => {
            log::warn!("the server runs from {} (Windows Firewall may ask about it): {e:#}", me.display());
            return false;
        }
    };
    let installed = me.to_string_lossy().into_owned();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> =
        args.iter().map(String::as_str).chain([crate::takeover::INSTALLED_ARG, installed.as_str()]).collect();
    let started = match spawn_detached(&copy, &args, true) {
        Err(e) if leave_job_denied(&e) => spawn_detached(&copy, &args, false),
        r => r,
    };
    match started {
        Ok(()) => {
            log::info!("the server starts from {} (a copy of {})", copy.display(), me.display());
            true
        }
        Err(e) => {
            log::warn!("could not start the server from {}: {e:#}; it runs from {}", copy.display(), me.display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keepane-serverexe-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The copy is made with the files beside the program, not again for
    /// the same program, again for another (a new version), and not over
    /// a copy in use, which is left as it was.
    #[test]
    fn the_servers_copy_is_made_once_per_program() {
        let root = scratch("copy");
        let (v1, v2, server) = (root.join("1.0.0"), root.join("1.1.0"), root.join("server"));
        for (v, text) in [(&v1, "one"), (&v2, "two!")] {
            std::fs::create_dir_all(v).unwrap();
            std::fs::write(v.join("keepane.exe"), text).unwrap();
            std::fs::write(v.join("conpty.dll"), format!("dll {text}")).unwrap();
        }
        let copy = copy_of(&v1.join("keepane.exe"), &server).unwrap();
        assert_eq!(copy, server.join("keepane.exe"));
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(server.join("conpty.dll")).unwrap(), "dll one");
        assert!(!server.join("OpenConsole.exe").exists(), "what is not there is not made up");
        // The same program: not copied again (a change by hand stays).
        std::fs::write(&copy, "kept").unwrap();
        copy_of(&v1.join("keepane.exe"), &server).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "kept");
        // Another version: copied.
        copy_of(&v2.join("keepane.exe"), &server).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "two!");
        assert_eq!(std::fs::read_to_string(server.join("conpty.dll")).unwrap(), "dll two!");
        // In use (open without sharing, as a running program's file is
        // held): not copied, said, and the next start tries again.
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new().read(true).share_mode(0).open(server.join("conpty.dll")).unwrap()
        };
        let err = copy_of(&v1.join("keepane.exe"), &server).unwrap_err();
        assert!(format!("{err:#}").contains("in use"), "{err:#}");
        drop(held);
        assert!(!server.join(STAMP).exists(), "not taken for whole");
        assert!(!server.join("conpty.dll.new").exists(), "nothing left half made");
        copy_of(&v1.join("keepane.exe"), &server).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "one");
        // What it was made from spoilt, or the copy gone: made again.
        std::fs::write(server.join(STAMP), "junk\0").unwrap();
        std::fs::write(&copy, "spoilt").unwrap();
        copy_of(&v1.join("keepane.exe"), &server).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "one");
        std::fs::remove_file(&copy).unwrap();
        copy_of(&v1.join("keepane.exe"), &server).unwrap();
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "one");
        // No program: an error, not a copy.
        assert!(copy_of(&root.join("none").join("keepane.exe"), &server).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
