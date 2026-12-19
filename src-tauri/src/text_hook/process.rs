//! From a window to the process(es) to hook, and whether they can be hooked at all.
//!
//! - The window's owning process comes from its source id (`windows:window:<hwnd>:<pid>`).
//! - A thin launcher's real engine runs as a child with another image extension
//!   (`game.exe` starting `game.bin` or `game.log`); those children are hooked too, and so are
//!   children running the same program (an Electron or NW.js game's renderers).
//! - Bitness comes from the image's PE header, corrected by what the process actually runs
//!   as: a .NET "Any CPU" image says i386 in its header but runs 64-bit (or ARM64).
//! - On Linux the window's process is a Wine loader running a Windows game (`wine.rs`); its
//!   target carries how to run programs in the game's prefix, and its Wine process ids are
//!   found when hooking starts.
//! - Not hookable: Kimochi itself, Windows' own processes and Store apps, native ARM64
//!   processes (the hook DLLs are x86/x64), and any process we may not open for injection
//!   (protected, anti-cheat, or elevated while Kimochi is not).
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
use std::path::Path;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    /// The process id the hooker addresses it by: Windows', or under Wine the prefix's own.
    pub pid: u32,
    /// The game's image (a Linux path under Wine), which keys what is remembered for the game.
    pub exe: PathBuf,
    pub bits: u32,
    /// Native ARM64 Windows process: x86/x64 hook DLLs (LunaHook/Textractor) cannot enter it,
    /// only an Agent script through `agent-arm64` can.
    pub arm64: bool,
    /// Under Wine: how to run the hook helper alongside the game. `None` on Windows.
    pub wine: Option<super::wine::Wine>,
}

/// A running process, for choosing one to hook in place of a window's own (`through.rs`): its id,
/// its parent's, and the name of the program it runs. A Windows program under Wine is named as
/// Windows names it (`Game.exe`), not by the Wine loader that runs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Running {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
}

/// A program's file name, lowercased: what a game is matched by across launches, whatever folder
/// or drive it is seen through (a Wine drive letter, a Flatpak's view of the home folder).
pub fn program_name(path: &str) -> String {
    path.trim().rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase()
}

/// The PE image's bitness from its header: 32 for i386, 64 for x64, `None` for anything else
/// (ARM64 native images cannot take x86/x64 hook DLLs). `bytes` is the start of the file.
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
pub fn pe_bits(bytes: &[u8]) -> Option<u32> {
    if bytes.get(..2)? != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(bytes.get(0x3c..0x40)?.try_into().ok()?) as usize;
    if bytes.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    match u16::from_le_bytes(bytes.get(pe + 4..pe + 6)?.try_into().ok()?) {
        0x014c => Some(32),
        0x8664 => Some(64),
        _ => None,
    }
}

/// Windows' own programs, which are never games: anything under the Windows directory, and
/// packaged Store apps (their processes refuse injection).
#[cfg(any(windows, test))]
pub fn is_system_image(exe: &Path) -> bool {
    let lower = exe.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_ascii_lowercase();
    lower.starts_with(&(windows + "\\")) || lower.contains("\\windowsapps\\") || lower.contains("\\systemapps\\")
}

/// A launcher's child that is the real game: same family of image, another extension.
#[cfg(any(windows, target_os = "linux", target_os = "macos", test))]
pub fn is_engine_child(exe: &Path) -> bool {
    exe.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .is_some_and(|e| matches!(e.as_str(), "bin" | "log" | "dat"))
}

/// A child running the same program as its parent: a Chromium-based game's renderer (Electron,
/// NW.js), where TyranoScript's and RPG Maker MV/MZ's script, and so their text, run.
#[cfg(any(windows, test))]
pub fn is_same_program(parent: Option<&str>, child: &str) -> bool {
    parent.is_some_and(|parent| parent.eq_ignore_ascii_case(child))
}

/// Whether the program in `dir` is Chromium-based (Electron, NW.js, CEF): Chromium's resource
/// packs are next to it.
pub fn is_chromium_dir(dir: &std::path::Path) -> bool {
    ["resources.pak", "nw.pak", "chrome_100_percent.pak", "nw_100_percent.pak", "cef.pak"]
        .iter()
        .any(|p| dir.join(p).is_file())
}

/// The processes the voice hook goes into. A Chromium-based game's sounds are all read from disk
/// by its browser process (the window's, `targets[0]`), which the hook's file adapter watches;
/// its children of the same program (renderers, GPU, utilities) are sandboxed, so the DLL cannot
/// load there, or play only the mix: they are left out. Any other game: every target.
pub fn voice_targets(targets: &[Target], chromium: impl Fn(&std::path::Path) -> bool) -> Vec<Target> {
    let Some(root) = targets.first() else { return Vec::new() };
    if !root.exe.parent().is_some_and(chromium) {
        return targets.to_vec();
    }
    targets.iter().filter(|t| t.pid == root.pid || t.exe != root.exe).cloned().collect()
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::SystemInformation::{
        IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_MACHINE_ARM64, IMAGE_FILE_MACHINE_I386,
        IMAGE_FILE_MACHINE_UNKNOWN,
    };
    use windows::Win32::System::Threading::{
        GetProcessInformation, IsWow64Process2, OpenProcess, ProcessMachineTypeInfo, QueryFullProcessImageNameW,
        PROCESS_CREATE_THREAD, PROCESS_MACHINE_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ, PROCESS_VM_WRITE,
    };

    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn image(handle: HANDLE) -> Option<PathBuf> {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        unsafe { QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }

    /// What the process runs as: `(bits, arm64)` or `None` for an unsupported machine.
    fn running_bits(handle: HANDLE) -> Option<Option<(u32, bool)>> {
        let mut info = PROCESS_MACHINE_INFORMATION::default();
        let machine = unsafe {
            GetProcessInformation(
                handle,
                ProcessMachineTypeInfo,
                (&mut info as *mut PROCESS_MACHINE_INFORMATION).cast(),
                std::mem::size_of::<PROCESS_MACHINE_INFORMATION>() as u32,
            )
        }
        .ok()
        .map(|()| info.ProcessMachine)
        .or_else(|| {
            // Before Windows 11: only WoW64 is visible, which is enough off ARM64.
            let (mut process, mut native) = (IMAGE_FILE_MACHINE::default(), IMAGE_FILE_MACHINE::default());
            unsafe { IsWow64Process2(handle, &mut process, Some(&mut native)) }.ok()?;
            Some(if process == IMAGE_FILE_MACHINE_UNKNOWN { native } else { process })
        })?;
        Some(match machine {
            IMAGE_FILE_MACHINE_I386 => Some((32, false)),
            IMAGE_FILE_MACHINE_AMD64 => Some((64, false)),
            IMAGE_FILE_MACHINE_ARM64 if cfg!(target_arch = "aarch64") => Some((64, true)),
            _ => None,
        })
    }

    /// The process as a hook target, or why it cannot be one.
    pub fn target(pid: u32) -> Result<Target, String> {
        if pid == std::process::id() || pid == 0 || pid == 4 {
            return Err("Kimochi and the system cannot be hooked".into());
        }
        let query = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .map_err(|_| "this process is not running or cannot be inspected".to_string())?;
        let query = Owned(query);
        let exe = image(query.0).ok_or("this process cannot be inspected")?;
        if is_system_image(&exe) {
            return Err("this is part of Windows".into());
        }
        // The rights injection needs; refused for protected, anti-cheat and elevated processes.
        let inject = unsafe {
            OpenProcess(
                PROCESS_CREATE_THREAD
                    | PROCESS_QUERY_INFORMATION
                    | PROCESS_VM_OPERATION
                    | PROCESS_VM_WRITE
                    | PROCESS_VM_READ,
                false,
                pid,
            )
        }
        .map_err(|_| {
            "Windows does not let Kimochi into this app (it may be protected, or running as administrator)".to_string()
        })?;
        drop(Owned(inject));
        let header = std::fs::File::open(&exe).ok().and_then(|f| {
            use std::io::Read;
            let mut bytes = vec![0u8; 4096];
            let n = f.take(4096).read(&mut bytes).ok()?;
            bytes.truncate(n);
            Some(bytes)
        });
        let from_header = header.as_deref().and_then(pe_bits);
        let (bits, arm64) = match running_bits(query.0) {
            Some(Some(pair)) => pair,
            Some(None) => return Err("this app runs as native ARM64, which text hooks cannot enter".into()),
            None => (from_header.ok_or("this app is not an x86 or x64 program")?, false),
        };
        Ok(Target { pid, exe, bits, arm64, wine: None })
    }

    /// How long the process has been running.
    pub fn age(pid: u32) -> Option<std::time::Duration> {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
        use windows::Win32::System::Threading::GetProcessTimes;
        let process = Owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
        let (mut created, mut exited, mut kernel, mut user) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
        let now = unsafe { GetSystemTimeAsFileTime() };
        let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        Some(std::time::Duration::from_nanos(ticks(now).saturating_sub(ticks(created)) * 100))
    }

    /// Every process with its parent and image name, from one snapshot.
    fn processes() -> Vec<(u32, u32, String)> {
        let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return Vec::new();
        };
        let snapshot = Owned(snapshot);
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut out = Vec::new();
        let mut ok = unsafe { Process32FirstW(snapshot.0, &mut entry) }.is_ok();
        while ok {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            out.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                String::from_utf16_lossy(&entry.szExeFile[..len]),
            ));
            ok = unsafe { Process32NextW(snapshot.0, &mut entry) }.is_ok();
        }
        out
    }

    /// The window's process and its engine children (a launcher's `.bin`/`.log` process, and the
    /// renderer processes an Electron or NW.js game runs its script in), each that can be hooked.
    pub fn game_processes(pid: u32) -> Vec<Target> {
        let all = processes();
        let name_of = |pid: u32| all.iter().find(|(p, _, _)| *p == pid).map(|(_, _, name)| name.as_str());
        let mut pids = vec![pid];
        let mut i = 0;
        while i < pids.len() {
            let parent = pids[i];
            let parent_name = name_of(parent);
            for (child, ppid, name) in &all {
                if *ppid == parent
                    && !pids.contains(child)
                    && (is_engine_child(Path::new(name)) || is_same_program(parent_name, name))
                {
                    pids.push(*child);
                }
            }
            i += 1;
        }
        pids.into_iter().filter_map(|p| target(p).ok()).collect()
    }

    /// Every running process.
    pub fn running() -> Vec<Running> {
        processes().into_iter().map(|(pid, ppid, name)| Running { pid, ppid, name }).collect()
    }

    /// The path of the program process `pid` runs, hookable or not.
    pub fn exe_path(pid: u32) -> Option<PathBuf> {
        let query = Owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
        image(query.0)
    }

    /// The name of the program process `pid` runs.
    pub fn program(pid: u32) -> Option<String> {
        processes().into_iter().find(|(p, _, _)| *p == pid).map(|(_, _, name)| name)
    }
}

#[cfg(windows)]
pub use imp::{age, exe_path, game_processes, program, running, target};

/// Not known off Windows.
#[cfg(not(windows))]
pub fn age(_pid: u32) -> Option<std::time::Duration> {
    None
}

#[cfg(target_os = "linux")]
pub use super::linux::{exe_path, program, running, target};
#[cfg(target_os = "macos")]
pub use super::macos::{executable as exe_path, program, running, target};
/// Under Wine, the window's process alone; its engine children are found inside the prefix
/// (`wine::windows_targets`), where the parent links are.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn game_processes(pid: u32) -> Vec<Target> {
    target(pid).into_iter().collect()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn target(_pid: u32) -> Result<Target, String> {
    Err("text hooking runs on Windows and Linux".into())
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn game_processes(_pid: u32) -> Vec<Target> {
    Vec::new()
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn running() -> Vec<Running> {
    Vec::new()
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn program(_pid: u32) -> Option<String> {
    None
}
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn exe_path(_pid: u32) -> Option<std::path::PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pe(machine: u16) -> Vec<u8> {
        let mut bytes = vec![0u8; 0x100];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
        bytes[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        bytes
    }

    #[test]
    fn bitness_comes_from_the_pe_machine() {
        assert_eq!(pe_bits(&pe(0x014c)), Some(32));
        assert_eq!(pe_bits(&pe(0x8664)), Some(64));
        assert_eq!(pe_bits(&pe(0xaa64)), None);
        assert_eq!(pe_bits(b"not a program"), None);
    }

    #[test]
    fn launchers_hand_off_to_bin_and_log_children() {
        assert!(is_engine_child(Path::new("C:\\Games\\VN\\game.bin")));
        assert!(is_engine_child(Path::new("Game.LOG")));
        assert!(!is_engine_child(Path::new("C:\\Games\\VN\\updater.exe")));
    }

    #[test]
    fn a_chromium_games_renderers_are_hooked_with_it() {
        // An Electron game's window belongs to its browser process; the script, and its text,
        // run in its children of the same name.
        assert!(is_same_program(Some("Game.exe"), "game.exe"));
        assert!(!is_same_program(Some("Game.exe"), "crashpad_handler.exe"));
        assert!(!is_same_program(None, "game.exe"));
    }

    #[test]
    fn a_chromium_games_voice_hook_goes_into_its_browser_process_alone() {
        let t = |pid, exe: &str| Target { pid, exe: PathBuf::from(exe), bits: 64, arm64: false, wine: None };
        let game =
            [t(10, "C:\\G\\game.exe"), t(11, "C:\\G\\game.exe"), t(12, "C:\\G\\game.exe"), t(13, "C:\\G\\game.bin")];
        let pids = |v: Vec<Target>| v.iter().map(|t| t.pid).collect::<Vec<_>>();
        assert_eq!(pids(voice_targets(&game, |_| true)), vec![10, 13]);
        // Not Chromium: every process, as before.
        assert_eq!(pids(voice_targets(&game, |_| false)), vec![10, 11, 12, 13]);
        assert!(voice_targets(&[], |_| true).is_empty());
    }

    #[test]
    fn chromium_programs_are_told_by_their_resource_packs() {
        let dir = std::env::temp_dir().join(format!("kimochi-chromium-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!is_chromium_dir(&dir));
        std::fs::write(dir.join("resources.pak"), b"").unwrap();
        assert!(is_chromium_dir(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn programs_are_named_by_their_file_whatever_the_path() {
        assert_eq!(program_name("C:\\Games\\VN\\Game.exe"), "game.exe");
        assert_eq!(program_name("Z:\\home\\me\\Games/VN/Game.EXE"), "game.exe");
        assert_eq!(program_name("/usr/bin/gamescope"), "gamescope");
        assert_eq!(program_name("ShaderGlass.exe"), "shaderglass.exe");
    }

    #[test]
    fn windows_own_programs_are_not_games() {
        assert!(is_system_image(Path::new("C:\\Windows\\explorer.exe")));
        assert!(is_system_image(Path::new("C:\\Program Files\\WindowsApps\\Microsoft.Photos\\Photos.exe")));
        assert!(!is_system_image(Path::new("D:\\Games\\VN\\game.exe")));
    }
}
