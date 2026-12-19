//! Native Linux emulators use Agent; Windows games keep their own Wine prefix.
use super::{
    agent::index,
    process::{program_name, Running, Target},
    wine,
};
use std::io::Read;

fn x64_elf(bytes: &[u8]) -> bool {
    bytes.get(..6) == Some(b"\x7fELF\x02\x01") && bytes.get(18..20) == Some(&62u16.to_le_bytes())
}

pub fn target(pid: u32) -> Result<Target, String> {
    if pid == 0 || pid == std::process::id() || pid == crate::flatpak::own_pid() {
        return Err("Kimochi and the system cannot be hooked".into());
    }
    // From Kimochi's Flatpak the game is a host process, read through the host relay.
    let exe = crate::flatpak::procfs::read_link(pid, "exe")
        .map_err(|_| "this process is not running or cannot be inspected".to_string())?;
    if wine::is_wine_loader(&exe) || wine::is_x86_emulator(&exe) {
        return wine::target(pid);
    }
    if !cfg!(target_arch = "x86_64") || index::emulator_platform(&exe).is_none() {
        return Err("Text hooking works with Windows games in Wine or Proton; this is a Linux app.".into());
    }
    let mut header = [0; 64];
    std::fs::File::open(&exe)
        .and_then(|mut f| f.read_exact(&mut header))
        .map_err(|_| "this emulator's executable cannot be inspected")?;
    if !x64_elf(&header) {
        return Err("Native Linux Agent scripts require an x64 ELF emulator.".into());
    }
    Ok(Target { pid, exe, bits: 64, arm64: false, wine: None })
}

/// The parent's id in a `/proc/<pid>/stat`: the field after the state, after the name in
/// parentheses (which may hold spaces and parentheses of its own).
fn parent_in_stat(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

/// The path of the program process `pid` runs (the host's, under Flatpak), hookable or not.
pub fn exe_path(pid: u32) -> Option<std::path::PathBuf> {
    crate::flatpak::procfs::read_link(pid, "exe").ok()
}

/// The program process `pid` runs: a Windows program under Wine (or an x86 emulator) by the name
/// on its command line (`Game.exe`), anything else by its executable's file name.
pub fn program(pid: u32) -> Option<String> {
    let exe = crate::flatpak::procfs::read_link(pid, "exe").ok()?;
    if wine::is_wine_loader(&exe) || wine::is_x86_emulator(&exe) {
        let cmdline = crate::flatpak::procfs::read(pid, "cmdline").unwrap_or_default();
        let first = String::from_utf8_lossy(cmdline.split(|b| *b == 0).next().unwrap_or_default()).trim().to_string();
        if program_name(&first).ends_with(".exe") {
            return first.rsplit(['\\', '/']).next().map(str::to_string);
        }
    }
    Some(exe.file_name()?.to_string_lossy().into_owned())
}

/// Every process Kimochi may look into (the reader's own), as the host sees them.
pub fn running() -> Vec<Running> {
    let proc = crate::flatpak::procfs::dir();
    let Ok(entries) = std::fs::read_dir(&proc) else { return Vec::new() };
    let mut out: Vec<Running> = entries
        .flatten()
        .filter_map(|entry| {
            let pid = entry.file_name().to_str()?.parse::<u32>().ok()?;
            let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
            Some(Running { pid, ppid: parent_in_stat(&stat)?, name: program(pid)? })
        })
        .collect();
    out.sort_by_key(|r| r.pid);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parent_is_read_past_a_name_with_spaces_and_parentheses() {
        assert_eq!(parent_in_stat("4242 (Game (1).exe) S 4100 4242 4100 0 -1"), Some(4100));
        assert_eq!(parent_in_stat("1 (systemd) S 0 1 1 0 -1"), Some(0));
        assert_eq!(parent_in_stat("garbage"), None);
    }

    #[test]
    fn native_injector_requires_a_little_endian_x64_elf() {
        let mut header = [0; 64];
        header[..6].copy_from_slice(b"\x7fELF\x02\x01");
        header[18..20].copy_from_slice(&62u16.to_le_bytes());
        assert!(x64_elf(&header));
        header[18..20].copy_from_slice(&183u16.to_le_bytes());
        assert!(!x64_elf(&header));
        header[18..20].copy_from_slice(&62u16.to_le_bytes());
        header[4] = 1;
        assert!(!x64_elf(&header));
        assert!(!x64_elf(b"MZ"));
    }
}
