//! The Microsoft Visual C++ runtime on Windows: finding out that it is missing, and saying which
//! download has it.
//!
//! `kimochi.exe` itself needs none (the runtime is linked into it), so Kimochi starts on a PC
//! without it. What it runs and loads does need it:
//!
//! - `kimochi-hookd-<arch>.exe`, `kimochi-voicehook-<arch>.dll`, `kimochi-cursorhook-<arch>.dll` and
//!   `kimochi-oneocr-<arch>.exe`: `vcruntime140.dll`. A 32-bit game needs the 32-bit helper, and with
//!   it the x86 runtime, which 64-bit Windows can lack while it has the x64 one.
//! - ONNX Runtime (MeikiOCR, PaddleOCR, VOCR6, speech detection): [`ONNX_RUNTIME`].
//!
//! LunaHook's host and TextractorCLI need it too, but are downloaded with their own copies; Frida
//! and the hookers' injected DLLs need none.
//!
//! A program that cannot find a DLL never runs: Windows ends it with `STATUS_DLL_NOT_FOUND`, after
//! showing its own error box, which [`quiet_loader_errors`] turns off for everything Kimochi starts.
#![cfg_attr(not(windows), allow(dead_code))]
use serde_json::{json, Value};
use std::path::Path;

/// How a program that could not find one of its DLLs exits (`STATUS_DLL_NOT_FOUND`).
const DLL_NOT_FOUND: u32 = 0xC000_0135;
/// The same as `kimochi-hookd` words it, of the 32-bit helper it runs (`inject_with_bits`).
const DLL_NOT_FOUND_TEXT: &str = "0xC0000135";
/// What Kimochi's own helpers import.
const HELPERS: &[&str] = &["vcruntime140.dll"];
/// What `onnxruntime.dll` imports.
pub const ONNX_RUNTIME: &[&str] = if cfg!(target_arch = "x86_64") {
    &["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll"]
} else {
    &["vcruntime140.dll", "msvcp140.dll", "msvcp140_1.dll"]
};

/// Which of Microsoft's Visual C++ Redistributables: one per architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redist {
    X86,
    X64,
    Arm64,
}

impl Redist {
    const ALL: [Self; 3] = [Self::X86, Self::X64, Self::Arm64];
    /// The one this build of Kimochi loads DLLs from.
    pub const OWN: Self = if cfg!(target_arch = "aarch64") { Self::Arm64 } else { Self::X64 };

    /// The one Kimochi's helpers for a game of this bitness need.
    pub fn for_bits(bits: u32) -> Self {
        if bits == 32 {
            Self::X86
        } else {
            Self::X64
        }
    }
    /// Its architecture, as Microsoft's download page and installer name it.
    pub fn arch(self) -> &'static str {
        match self {
            Self::X86 => "x86",
            Self::X64 => "x64",
            Self::Arm64 => "ARM64",
        }
    }
    /// Microsoft's permanent link to the current installer.
    pub fn url(self) -> &'static str {
        match self {
            Self::X86 => "https://aka.ms/vs/17/release/vc_redist.x86.exe",
            Self::X64 => "https://aka.ms/vs/17/release/vc_redist.x64.exe",
            Self::Arm64 => "https://aka.ms/vs/17/release/vc_redist.arm64.exe",
        }
    }
    fn name(self) -> String {
        format!("Microsoft Visual C++ Redistributable ({})", self.arch())
    }
    /// Why something cannot run without it: `effect` is what does not work ("OneOCR can't start").
    pub fn reason(self, effect: &str) -> String {
        format!("{effect} because the {} isn't installed on this PC.", self.name())
    }
    /// The one a reason made by [`Self::reason`] names, for the download offered beside it.
    pub fn named_in(reason: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|redist| reason.contains(&redist.name()))
    }
    /// As the UI takes it: `{arch, url}`.
    pub fn describe(self) -> Value {
        json!({ "arch": self.arch(), "url": self.url() })
    }
}

/// Whether what a helper said it failed with is a program that could not find a DLL.
pub fn says_missing(error: &str) -> bool {
    error.contains(DLL_NOT_FOUND_TEXT)
}

/// Whether a program ended because Windows could not find one of its DLLs.
pub fn ended_without_dll(status: std::process::ExitStatus) -> bool {
    // The exit code is the NTSTATUS, which std hands over as a signed number.
    status.code().is_some_and(|code| code as u32 == DLL_NOT_FOUND)
}

/// [`ended_without_dll`] for a program whose output has just ended: it exits within moments.
pub fn exited_without_dll(child: &mut std::process::Child) -> bool {
    for _ in 0..20 {
        match child.try_wait() {
            Ok(Some(status)) => return ended_without_dll(status),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
            Err(_) => return false,
        }
    }
    false
}

/// The redistributable `helper` (one of Kimochi's own programs) cannot start without, if that is so.
///
/// The files in the system folder settle it when they are there. When they are not, the helper may
/// still find them (a program that puts its own copy on `PATH`, as Python does), so it is run, with
/// no arguments, which only has it say how it is used.
pub fn missing_for(helper: &Path, redist: Redist) -> Option<Redist> {
    if pretended(redist) {
        return Some(redist);
    }
    (!in_system_folder(redist, HELPERS) && cannot_start(helper)).then_some(redist)
}

#[cfg(windows)]
fn cannot_start(helper: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    std::process::Command::new(helper)
        .creation_flags(0x0800_0000)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(ended_without_dll)
}
#[cfg(not(windows))]
fn cannot_start(_helper: &Path) -> bool {
    false
}

/// Whether Windows has the runtime for `redist`: 32-bit programs read `System32` as `SysWOW64`.
fn in_system_folder(redist: Redist, names: &[&str]) -> bool {
    let Some(windows) = std::env::var_os("SystemRoot") else { return true };
    let folder = if redist == Redist::X86 { "SysWOW64" } else { "System32" };
    has_all(&Path::new(&windows).join(folder), names)
}

fn has_all(folder: &Path, names: &[&str]) -> bool {
    names.iter().all(|name| folder.join(name).is_file())
}

/// Debug builds only: `KIMOCHI_MISSING_VC_RUNTIME=x86,x64` has Kimochi's helpers find those
/// runtimes missing, to see what the reader is told without uninstalling anything.
fn pretended(redist: Redist) -> bool {
    cfg!(debug_assertions)
        && std::env::var("KIMOCHI_MISSING_VC_RUNTIME")
            .is_ok_and(|list| list.split(',').any(|arch| arch.trim().eq_ignore_ascii_case(redist.arch())))
}

/// Has Windows return an error to whoever starts a program with a DLL missing, rather than stop on
/// its own "System Error" box. The programs Kimochi starts inherit this, and so do theirs.
#[cfg(windows)]
pub fn quiet_loader_errors() {
    use windows::Win32::System::Diagnostics::Debug::{
        GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
    };
    unsafe { SetErrorMode(THREAD_ERROR_MODE(GetErrorMode() | SEM_FAILCRITICALERRORS.0)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_names_the_redistributable_it_offers() {
        for redist in Redist::ALL {
            let reason = redist.reason("OneOCR can't start");
            assert_eq!(Redist::named_in(&reason), Some(redist), "{reason}");
        }
        assert_eq!(Redist::named_in("the hook helper did not start"), None);
        // A 32-bit game's helper is 32-bit whatever Windows is.
        assert_eq!(Redist::for_bits(32), Redist::X86);
        assert_eq!(Redist::for_bits(64), Redist::X64);
        assert!(Redist::X86.url().ends_with("vc_redist.x86.exe"));
    }

    #[test]
    fn the_runtime_is_there_only_with_every_file() {
        let folder = std::env::temp_dir().join(format!("kimochi-vc-runtime-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert!(!has_all(&folder, ONNX_RUNTIME));
        for name in ONNX_RUNTIME {
            assert!(!has_all(&folder, ONNX_RUNTIME), "without {name}");
            std::fs::write(folder.join(name), b"").unwrap();
        }
        assert!(has_all(&folder, ONNX_RUNTIME) && has_all(&folder, HELPERS));
        for name in ONNX_RUNTIME {
            std::fs::remove_file(folder.join(name)).unwrap();
        }
        std::fs::remove_dir(&folder).unwrap();
    }

    /// A real program whose DLL is missing: this test's own, with an import renamed to a DLL that
    /// does not exist. Windows must end it at once, without its error box (which would leave it
    /// running until someone clicked OK).
    #[cfg(windows)]
    #[test]
    fn a_program_without_its_dll_ends_at_once_and_is_recognised() {
        quiet_loader_errors();
        let mut bytes = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let import = b"kernel32.dll\0";
        let mut renamed = 0;
        for at in 0..bytes.len() - import.len() {
            if bytes[at..at + import.len()].eq_ignore_ascii_case(import) {
                bytes[at..at + 8].copy_from_slice(b"kimochi0");
                renamed += 1;
            }
        }
        assert!(renamed > 0);
        let exe = std::env::temp_dir().join(format!("kimochi-no-dll-{}.exe", std::process::id()));
        std::fs::write(&exe, bytes).unwrap();
        let mut child = std::process::Command::new(&exe).arg("--list").spawn().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break Some(status);
            }
            if std::time::Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let recognised = cannot_start(&exe);
        std::fs::remove_file(&exe).unwrap();
        assert!(ended_without_dll(status.expect("Windows stopped on its error box")));
        assert!(recognised);
        // `kimochi-hookd` passes the 32-bit helper's on as it words an exit code (`inject_with_bits`).
        let code = status.and_then(|s| s.code()).unwrap();
        assert!(says_missing(&format!("32-bit: the 32-bit injector failed (0x{code:08X}); 64-bit: no")));
        assert!(!says_missing("the 32-bit injector failed (0x00000001)"));
        // One that starts and then fails is something else.
        let ran = std::process::Command::new("cmd").args(["/c", "exit 1"]).status().unwrap();
        assert!(!ended_without_dll(ran));
    }
}
