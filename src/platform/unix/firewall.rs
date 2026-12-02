//! Whether a firewall keeps other machines from reaching keepane: Windows
//! Firewall's rules by a program's path (`platform::windows::firewall`).
//! Here no firewall knows keepane by its path in a way read without
//! asking: nothing is said.

use std::path::Path;

/// This program blocked from other machines (never, here).
#[derive(Clone, Debug, PartialEq)]
pub struct Blocked {
    pub profiles: u32,
    pub networks: Vec<String>,
    pub programs: Vec<String>,
}

pub fn check(_exe: &Path) -> Result<Option<Blocked>, String> {
    Ok(None)
}

pub fn said(_b: &Blocked) -> (String, String) {
    (String::new(), String::new())
}
