//! Running inside a Flatpak sandbox (packaging/flatpak/): what Kimochi does differently there.

use std::path::PathBuf;

/// Whether Kimochi runs in a Flatpak sandbox, which always has `/.flatpak-info`.
pub fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && std::path::Path::new("/.flatpak-info").exists()
}

/// Kimochi's process id as the rest of the computer sees it, which is what the X server, KWin,
/// Hyprland and Gamescope report for Kimochi's windows. In a Flatpak, the sandbox has process ids
/// of its own (Kimochi is 2 there). The X server knows Kimochi's connection by its id outside;
/// without one, the host's `/proc/self` (through the relay) names it. `std::process::id()`
/// outside a Flatpak.
pub fn own_pid() -> u32 {
    #[cfg(target_os = "linux")]
    if in_flatpak() {
        static HOST: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        if let Some(pid) = HOST.get() {
            return *pid;
        }
        let from_host = || std::fs::read_link(procfs::dir().join("self")).ok().and_then(|p| p.to_str()?.parse().ok());
        if let Some(pid) = crate::platform::x11_own_host_pid().or_else(from_host) {
            return *HOST.get_or_init(|| pid);
        }
    }
    std::process::id()
}

/// A directory the host sees at the same path, for files a host process reads by path (the
/// KWin bridge script, the tray icon's image): `$XDG_RUNTIME_DIR/app/<app id>`. Elsewhere in the
/// sandbox's runtime directory, and in its `/tmp`, files are the sandbox's alone. `None` outside
/// a Flatpak.
pub fn shared_runtime_dir() -> Option<PathBuf> {
    if !in_flatpak() {
        return None;
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let id = std::env::var_os("FLATPAK_ID")?;
    Some(PathBuf::from(runtime).join("app").join(id))
}

/// The X display as the rest of the computer names it (`:0` in Gaming Mode). Flatpak gives the
/// sandbox the same display under a number of its own, so Kimochi's Gaming Mode launcher passes
/// the real one in `KIMOCHI_HOST_DISPLAY`; outside a Flatpak it is `DISPLAY`.
#[cfg(target_os = "linux")]
pub fn host_display() -> Option<String> {
    let set = |key: &str| std::env::var(key).ok().filter(|v| !v.is_empty());
    if in_flatpak() {
        if let Some(display) = set("KIMOCHI_HOST_DISPLAY") {
            return Some(display);
        }
    }
    set("DISPLAY")
}

/// Connect to the compositor the way an unsandboxed app does. Flatpak hands the sandbox its
/// Wayland socket through a security context (`wp_security_context_v1`), and compositors keep
/// their privileged protocols from such clients: Hyprland, Sway and other wlroots-likes hide
/// layer-shell and screen capture (no overlay, no pop-ups over the game, the system picker for
/// every source), KWin its window list and screencast. The context keeps nothing from this
/// Flatpak that it can't already reach: it runs programs on the host (`org.freedesktop.Flatpak`).
///
/// So the host links its compositor socket into the folder it shares with the sandbox
/// ([`shared_runtime_dir`]; a Unix socket can be hard-linked like a file), and Kimochi connects
/// there. Must run before anything connects to Wayland (GTK, capture). Not on GNOME, where Mutter
/// offers none of these protocols to anyone (Kimochi's Shell extension does that work), nor on
/// KDE ([`host_wayland_wanted`]), nor in Gaming Mode. `KIMOCHI_FLATPAK_SANDBOXED_WAYLAND=1` keeps the sandbox's socket.
#[cfg(target_os = "linux")]
pub fn use_host_wayland() {
    if !in_flatpak() || std::env::var_os("KIMOCHI_FLATPAK_SANDBOXED_WAYLAND").is_some() {
        return;
    }
    let Some(name) = std::env::var("WAYLAND_DISPLAY").ok().filter(|v| !v.is_empty() && !v.contains('/')) else {
        return;
    };
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !host_wayland_wanted(&desktop) {
        return;
    }
    let (Some(runtime), Some(dir)) = (std::env::var_os("XDG_RUNTIME_DIR"), shared_runtime_dir()) else {
        return;
    };
    // The host's runtime folder is at the same path; there, `name` is the compositor's own socket.
    let socket = PathBuf::from(runtime).join(&name);
    // Niri names its socket after the display and compositor PID, so a static
    // xdg-run permission cannot name it. Share just this session's socket using
    // the same host permission as Wayland, before native capture probes Niri.
    if let Some(path) = std::env::var_os("NIRI_SOCKET").map(PathBuf::from) {
        if niri_socket_for(&path, &socket) && !path.exists() {
            let link = dir.join("niri-host");
            if share_socket(&path, &link) {
                std::env::set_var("NIRI_SOCKET", link);
            } else {
                eprintln!("Niri: IPC unavailable in Flatpak, keeping the system picker");
            }
        }
    }
    let link = dir.join("wayland-host");
    if share_socket(&socket, &link) {
        eprintln!("Wayland: connecting to the compositor's own socket ({})", link.display());
        std::env::set_var("WAYLAND_DISPLAY", &link);
    } else {
        eprintln!("Wayland: the compositor's own socket is unavailable; staying in the sandbox's");
    }
}

#[cfg(target_os = "linux")]
fn niri_socket_for(path: &std::path::Path, display: &std::path::Path) -> bool {
    let Some(name) = display.file_name().and_then(|s| s.to_str()) else { return false };
    path.parent() == display.parent()
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix(&format!("niri.{name}.")))
            .and_then(|s| s.strip_suffix(".sock"))
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(target_os = "linux")]
fn share_socket(socket: &std::path::Path, link: &std::path::Path) -> bool {
    let Some(dir) = link.parent() else { return false };
    let _ = std::fs::create_dir_all(dir);
    let mut ln = std::process::Command::new("ln");
    ln.arg("-f").arg("--").arg(socket).arg(link);
    let linked = host::command(&ln)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    use std::os::unix::fs::FileTypeExt;
    linked && std::fs::metadata(link).is_ok_and(|m| m.file_type().is_socket())
}

/// Whether [`use_host_wayland`] has anything to gain on this desktop (`XDG_CURRENT_DESKTOP`).
#[cfg(target_os = "linux")]
fn host_wayland_wanted(desktop: &str) -> bool {
    // KDE: KWin judges the process, not its socket (6.8 refuses its window list and screencast to
    // a Flatpak either way: `platform::native::authorize_kwin` connects from the host for those),
    // and would only lose the app's identity (its icon in the share dialog). It gives the sandbox
    // layer-shell already.
    !desktop.split(':').any(|d| {
        d.eq_ignore_ascii_case("GNOME") || d.eq_ignore_ascii_case("KDE") || d.eq_ignore_ascii_case("gamescope")
    })
}

/// The host side of the sandbox, for what Kimochi does to other programs: Text hooking reads a
/// Wine game's process and prefix and starts Windows programs beside it; adding Kimochi to Steam
/// runs Steam's own tools.
///
/// The sandbox has a process namespace of its own, so the host's processes are not in its
/// `/proc`, and it runs in a user namespace of its own, so even through the host's `/proc` the
/// kernel keeps it out of their environments, executables and root folders (they are ptrace
/// checks, which a different user namespace fails). Programs on the host are started through
/// `flatpak-spawn --host` (the `org.freedesktop.Flatpak` permission). What must be read *as* the
/// host is opened by Kimochi's own binary run there the same way (the relay), which passes
/// the open file back over a socket: once open, a file is Kimochi's to read like any other, and
/// a folder opened there (a process's root, the host's `/`) is a path Kimochi can open files
/// under (`/proc/self/fd/<n>/…`).
#[cfg(target_os = "linux")]
pub mod host {
    use std::collections::HashMap;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::{Mutex, OnceLock};

    /// The argument that runs Kimochi's binary as the relay (`main` checks it first).
    const RELAY_FLAG: &str = "--flatpak-host-relay";

    /// The relay: Kimochi's own binary, run on the host (see `start`). It answers one JSON request
    /// per packet on the socket it is given (`open`, `readlink`, `list`, `kill`), attaching what it
    /// opened, and exits when the socket closes: when Kimochi's process ends, however it ends. A
    /// process it stopped (`SIGSTOP`) and was not asked to continue is continued then, if it is
    /// still the same process (its start time), so a Kimochi that crashed never leaves Steam or a
    /// game stopped. `SIGTERM`, `SIGHUP` and `SIGINT` end it the same way.
    ///
    /// Returns whether the binary was started as the relay, in which case the process should exit.
    pub fn run_if_invoked() -> bool {
        let mut args = std::env::args().skip(1);
        if args.next().as_deref() != Some(RELAY_FLAG) {
            return false;
        }
        let Some(fd) = args.next().and_then(|fd| fd.parse::<RawFd>().ok()) else { return true };
        unsafe {
            libc::signal(libc::SIGPIPE, libc::SIG_IGN);
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for number in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
                libc::sigaddset(&mut set, number);
            }
            libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
            let signals = libc::signalfd(-1, &set, libc::SFD_CLOEXEC);
            serve(fd, (signals >= 0).then_some(signals));
        }
        true
    }

    /// The start time of `pid` (`/proc/<pid>/stat`'s 22nd field), which tells it apart from a
    /// later process given the same number.
    fn started(pid: i32) -> Option<String> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat.rsplit_once(')')?.1.split_whitespace().nth(19).map(str::to_string)
    }

    /// The relay's loop, until its socket closes or a signal arrives on `signals`.
    pub(super) fn serve(socket: RawFd, signals: Option<RawFd>) {
        let mut held: HashMap<i32, Option<String>> = HashMap::new();
        let mut buf = vec![0u8; 65536];
        loop {
            let mut fds = vec![libc::pollfd { fd: socket, events: libc::POLLIN, revents: 0 }];
            if let Some(signals) = signals {
                fds.push(libc::pollfd { fd: signals, events: libc::POLLIN, revents: 0 });
            }
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) };
            if ready < 0 {
                if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if fds.get(1).is_some_and(|f| f.revents != 0) {
                break;
            }
            let n = unsafe { libc::recv(socket, buf.as_mut_ptr().cast(), buf.len(), 0) };
            if n <= 0 {
                break;
            }
            let (answer, opened) = match answer(&buf[..n as usize], &mut held) {
                Ok((answer, opened)) => (answer, opened),
                Err(e) => (
                    serde_json::json!({ "ok": false, "errno": e.raw_os_error().unwrap_or(libc::EIO), "error": e.to_string() }),
                    None,
                ),
            };
            if send(socket, &answer.to_string(), opened.as_ref().map(AsRawFd::as_raw_fd)).is_err() {
                break;
            }
        }
        for (pid, start) in held {
            if start.is_some() && started(pid) == start {
                unsafe { libc::kill(pid, libc::SIGCONT) };
            }
        }
    }

    /// One request's answer, and the file it opened.
    fn answer(
        packet: &[u8],
        held: &mut HashMap<i32, Option<String>>,
    ) -> io::Result<(serde_json::Value, Option<OwnedFd>)> {
        use base64::Engine as _;
        use std::os::unix::ffi::OsStrExt;
        let encode = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
        let request: serde_json::Value =
            serde_json::from_slice(packet).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let path = PathBuf::from(request["path"].as_str().unwrap_or_default());
        match request["op"].as_str().unwrap_or_default() {
            "open" => {
                let flags = match request["mode"].as_str() {
                    Some("read") => libc::O_RDONLY,
                    Some("path") => libc::O_PATH,
                    Some("dir") => libc::O_PATH | libc::O_DIRECTORY,
                    _ => return Err(io::Error::from_raw_os_error(libc::EINVAL)),
                };
                let name = std::ffi::CString::new(path.as_os_str().as_bytes())
                    .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
                let fd = unsafe { libc::open(name.as_ptr(), flags | libc::O_CLOEXEC) };
                if fd < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok((serde_json::json!({ "ok": true }), Some(unsafe { OwnedFd::from_raw_fd(fd) })))
            }
            "readlink" => {
                let target = std::fs::read_link(&path)?;
                Ok((serde_json::json!({ "ok": true, "target": encode(target.as_os_str().as_bytes()) }), None))
            }
            "list" => {
                let names: Vec<String> = std::fs::read_dir(&path)?
                    .filter_map(Result::ok)
                    .map(|entry| encode(entry.file_name().as_bytes()))
                    .collect();
                Ok((serde_json::json!({ "ok": true, "names": names }), None))
            }
            "connect" => {
                // A Unix socket connected here, so its server judges the host's process, not
                // Kimochi's (KWin keeps its window list and screencast from Flatpak apps).
                use std::os::unix::fs::FileTypeExt;
                if !std::fs::metadata(&path)?.file_type().is_socket() {
                    return Err(io::Error::from_raw_os_error(libc::ENOTSOCK));
                }
                let stream = std::os::unix::net::UnixStream::connect(&path)?;
                Ok((serde_json::json!({ "ok": true }), Some(OwnedFd::from(stream))))
            }
            "kill" => {
                let pid = request["pid"].as_i64().unwrap_or(0) as i32;
                let number = request["signal"].as_i64().unwrap_or(0) as i32;
                if pid <= 0 {
                    return Err(io::Error::from_raw_os_error(libc::EINVAL));
                }
                let start = started(pid);
                if unsafe { libc::kill(pid, number) } != 0 {
                    return Err(io::Error::last_os_error());
                }
                if number == libc::SIGSTOP {
                    held.insert(pid, start);
                } else if number == libc::SIGCONT || number == libc::SIGKILL {
                    held.remove(&pid);
                }
                Ok((serde_json::json!({ "ok": true }), None))
            }
            _ => Err(io::Error::from_raw_os_error(libc::EINVAL)),
        }
    }

    /// Sends one answer, with `fd` attached when given.
    fn send(socket: RawFd, answer: &str, fd: Option<RawFd>) -> io::Result<()> {
        let mut iov = libc::iovec { iov_base: answer.as_ptr() as *mut _, iov_len: answer.len() };
        let mut control = [0u64; 4];
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        if let Some(fd) = fd {
            unsafe {
                msg.msg_control = control.as_mut_ptr().cast();
                msg.msg_controllen = libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as _;
                let cmsg = libc::CMSG_FIRSTHDR(&msg);
                (*cmsg).cmsg_level = libc::SOL_SOCKET;
                (*cmsg).cmsg_type = libc::SCM_RIGHTS;
                (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as _;
                std::ptr::write_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>(), fd);
            }
        }
        if unsafe { libc::sendmsg(socket, &msg, libc::MSG_NOSIGNAL) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// How the host runs Kimochi's binary: the Flatpak's own files as the host sees them
    /// (`/.flatpak-info`'s `app-path` and `runtime-path`), started with the runtime's dynamic
    /// loader and libraries, so the host needs nothing of its own (no matching libraries, no
    /// Python). The arguments before the binary's own.
    fn host_binary() -> io::Result<Vec<String>> {
        let info = std::fs::read_to_string("/.flatpak-info")?;
        let key = |name: &str| {
            info.lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
                .map(str::to_string)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("/.flatpak-info has no {name}")))
        };
        let (app, runtime) = (key("app-path")?, key("runtime-path")?);
        let exe = std::env::current_exe()?;
        let inside = exe.strip_prefix("/app").map_err(|_| io::Error::other("Kimochi's binary is not in /app"))?;
        #[cfg(target_arch = "x86_64")]
        let (triplet, loader) = ("x86_64-linux-gnu", "ld-linux-x86-64.so.2");
        #[cfg(target_arch = "aarch64")]
        let (triplet, loader) = ("aarch64-linux-gnu", "ld-linux-aarch64.so.1");
        let binary = Path::new(&app).join(inside);
        Ok(vec![
            format!("{runtime}/lib/{triplet}/{loader}"),
            "--library-path".into(),
            format!("{app}/lib:{runtime}/lib/{triplet}:{runtime}/lib"),
            path_str(&binary)?.to_string(),
        ])
    }

    struct Relay {
        socket: OwnedFd,
        child: Child,
    }

    impl Drop for Relay {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn relay() -> &'static Mutex<Option<Relay>> {
        static RELAY_SLOT: OnceLock<Mutex<Option<Relay>>> = OnceLock::new();
        RELAY_SLOT.get_or_init(|| Mutex::new(None))
    }

    fn start() -> io::Result<Relay> {
        let mut pair = [0 as RawFd; 2];
        if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, pair.as_mut_ptr()) }
            != 0
        {
            return Err(io::Error::last_os_error());
        }
        let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1])) };
        let fd = theirs.as_raw_fd();
        let mut command = Command::new("flatpak-spawn");
        command
            // No --watch-bus: the relay ends when its socket closes, and continues what it stopped
            // on the way out, which a kill from outside would skip.
            .args(["--host".to_string(), format!("--forward-fd={fd}")])
            .args(host_binary()?)
            .args([RELAY_FLAG.to_string(), fd.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            // Kimochi's own stderr: a pipe read here would only end once the relay on the host
            // does, which waits for its socket to close.
            .stderr(Stdio::inherit());
        // Only flatpak-spawn inherits the relay's end (and passes it on as the same number).
        unsafe {
            use std::os::unix::process::CommandExt;
            command.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn()?;
        drop(theirs);
        Ok(Relay { socket: ours, child })
    }

    /// One request to the relay: its answer and the file it opened, if any. Starts the relay
    /// the first time, and again if it stopped.
    fn ask(request: serde_json::Value) -> io::Result<(serde_json::Value, Option<OwnedFd>)> {
        let mut slot = relay().lock().unwrap_or_else(|e| e.into_inner());
        for attempt in 0..2 {
            if slot.as_mut().is_none_or(|r| r.child.try_wait().ok().flatten().is_some()) {
                *slot = Some(start()?);
            }
            let relay = slot.as_mut().expect("started above");
            match exchange(relay.socket.as_raw_fd(), &request) {
                // The relay's own answer, a refusal (a file that is not there) included: only a
                // relay that stopped answering is started again, since that continues what it
                // stopped.
                Ok(answer) => return answer,
                Err(e) if attempt == 0 => {
                    log::warn!("host relay: {e}; starting it again");
                    *slot = None;
                }
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::other("unreachable"))
    }

    /// One request and its answer. The outer error is the relay's socket failing; the inner one
    /// is the relay's answer that the request failed there (with its errno).
    #[allow(clippy::type_complexity)]
    pub(super) fn exchange(
        socket: RawFd,
        request: &serde_json::Value,
    ) -> io::Result<io::Result<(serde_json::Value, Option<OwnedFd>)>> {
        let packet = request.to_string();
        // A signal arriving while the relay starts must not count as a failed request.
        let retry = |result: isize| result < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted;
        let sent = loop {
            let sent = unsafe { libc::send(socket, packet.as_ptr().cast(), packet.len(), libc::MSG_NOSIGNAL) };
            if !retry(sent) {
                break sent;
            }
        };
        if sent < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u8; 65536];
        let mut control = [0u64; 8];
        let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = std::mem::size_of_val(&control) as _;
        let n = loop {
            let n = unsafe { libc::recvmsg(socket, &mut msg, libc::MSG_CMSG_CLOEXEC) };
            if !retry(n) {
                break n;
            }
        };
        if n < 0 {
            return Err(io::Error::last_os_error());
        }
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the host relay stopped"));
        }
        let mut fd = None;
        unsafe {
            let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
            while !cmsg.is_null() {
                if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                    let raw = std::ptr::read_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>());
                    fd = Some(OwnedFd::from_raw_fd(raw));
                }
                cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
            }
        }
        let answer: serde_json::Value = serde_json::from_slice(&buf[..n as usize]).map_err(io::Error::other)?;
        if answer["ok"] != true {
            // The errno itself (`procfs::kill` passes it on: ESRCH is a process gone, not a failure).
            let errno = answer["errno"].as_i64().unwrap_or(libc::EIO as i64) as i32;
            return Ok(Err(io::Error::from_raw_os_error(errno)));
        }
        Ok(Ok((answer, fd)))
    }

    fn relay_error(e: io::Error) -> io::Error {
        if matches!(e.kind(), io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe) {
            io::Error::new(e.kind(), format!("Kimochi's Flatpak could not reach the rest of the computer: {e}"))
        } else {
            e
        }
    }

    fn path_str(path: &Path) -> io::Result<&str> {
        path.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a UTF-8 path"))
    }

    /// `path` on the host, opened there: `mode` is `read` (a file to read), `path` or `dir`.
    pub fn open(path: &Path, mode: &str) -> io::Result<OwnedFd> {
        let (_, fd) =
            ask(serde_json::json!({ "op": "open", "path": path_str(path)?, "mode": mode })).map_err(relay_error)?;
        fd.ok_or_else(|| io::Error::other("the host relay sent no file"))
    }

    /// The Unix socket at `path` on the host, connected by the relay: the server sees a host
    /// process as its client.
    pub fn connect(path: &Path) -> io::Result<std::os::unix::net::UnixStream> {
        let (_, fd) = ask(serde_json::json!({ "op": "connect", "path": path_str(path)? })).map_err(relay_error)?;
        Ok(fd.ok_or_else(|| io::Error::other("the host relay sent no socket"))?.into())
    }

    /// Whether `path` is a file on the host, its links followed there. A path under [`root`]
    /// cannot answer that for a link with an absolute target (`/usr/bin/steam` →
    /// `/usr/bin/steam-jupiter` on SteamOS): the sandbox resolves the target against its own `/`.
    pub fn is_file(path: &Path) -> bool {
        if !super::in_flatpak() {
            return path.is_file();
        }
        open(path, "path")
            .and_then(|fd| std::fs::metadata(format!("/proc/self/fd/{}", fd.as_raw_fd())))
            .is_ok_and(|m| m.is_file())
    }

    /// The whole of a file on the host (a process's `environ`).
    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        let mut file = std::fs::File::from(open(path, "read")?);
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut bytes)?;
        Ok(bytes)
    }

    /// A symbolic link on the host, as the host reads it (`/proc/<pid>/exe`, `/proc/self/ns/mnt`).
    pub fn read_link(path: &Path) -> io::Result<PathBuf> {
        use base64::Engine as _;
        use std::os::unix::ffi::OsStringExt;
        let (answer, _) = ask(serde_json::json!({ "op": "readlink", "path": path_str(path)? })).map_err(relay_error)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(answer["target"].as_str().unwrap_or_default())
            .map_err(io::Error::other)?;
        Ok(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }

    /// The names in a folder on the host that only the host may list (`/proc/<pid>/fd`).
    pub fn list(path: &Path) -> io::Result<Vec<std::ffi::OsString>> {
        use base64::Engine as _;
        use std::os::unix::ffi::OsStringExt;
        let (answer, _) = ask(serde_json::json!({ "op": "list", "path": path_str(path)? })).map_err(relay_error)?;
        Ok(answer["names"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|name| base64::engine::general_purpose::STANDARD.decode(name.as_str()?).ok())
            .map(std::ffi::OsString::from_vec)
            .collect())
    }

    /// Sends `signal` to a host process (the sandbox cannot signal outside its own namespace).
    /// A process stopped this way is continued if this Kimochi process ends before it does so.
    pub fn kill(pid: u32, signal: i32) -> io::Result<()> {
        ask(serde_json::json!({ "op": "kill", "pid": pid, "signal": signal })).map_err(relay_error).map(|_| ())
    }

    /// Folders opened on the host, kept open for the paths under them (`/proc/self/fd/<n>`).
    fn folders() -> &'static Mutex<HashMap<String, OwnedFd>> {
        static FOLDERS: OnceLock<Mutex<HashMap<String, OwnedFd>>> = OnceLock::new();
        FOLDERS.get_or_init(Default::default)
    }

    fn folder(key: String, path: &Path, fresh: bool) -> io::Result<PathBuf> {
        let mut folders = folders().lock().unwrap_or_else(|e| e.into_inner());
        if fresh || !folders.contains_key(&key) {
            let fd = open(path, "dir")?;
            folders.insert(key.clone(), fd);
        }
        Ok(PathBuf::from(format!("/proc/self/fd/{}", folders[&key].as_raw_fd())))
    }

    /// The host's `/`, as a folder Kimochi can open files under: `path` on the host is this joined
    /// with `path` (without its leading `/`).
    pub fn root() -> io::Result<PathBuf> {
        folder("/".into(), Path::new("/"), false)
    }

    /// Process `pid`'s root folder (`/proc/<pid>/root` on the host), opened again each time so a
    /// reused id never shows another process's files.
    pub fn process_root(pid: u32) -> io::Result<PathBuf> {
        folder(format!("pid:{pid}"), Path::new(&format!("/proc/{pid}/root")), true)
    }

    /// Process `pid`'s root folder as last opened by [`process_root`].
    pub fn last_process_root(pid: u32) -> io::Result<PathBuf> {
        folder(format!("pid:{pid}"), Path::new(&format!("/proc/{pid}/root")), false)
    }

    /// `path` on the host, as Kimochi opens it.
    pub fn path(path: &Path) -> io::Result<PathBuf> {
        Ok(under(&root()?, path))
    }

    /// `path` (absolute) under the opened folder `root`.
    pub fn under(root: &Path, path: &Path) -> PathBuf {
        root.join(path.strip_prefix("/").unwrap_or(path))
    }

    /// `command` run on the host (`flatpak-spawn --host`), with the environment it sets and
    /// without the variables it removes; its standard streams are whatever the caller gives the
    /// command returned. It stops when Kimochi does.
    pub fn command(command: &Command) -> Command {
        let mut host = Command::new("flatpak-spawn");
        host.args(["--host", "--watch-bus"]);
        if let Some(dir) = command.get_current_dir() {
            host.arg(format!("--directory={}", dir.display()));
        }
        let mut removed = Vec::new();
        for (key, value) in command.get_envs() {
            match value {
                Some(value) => {
                    let mut arg = std::ffi::OsString::from("--env=");
                    arg.push(key);
                    arg.push("=");
                    arg.push(value);
                    host.arg(arg);
                }
                None => removed.push(key.to_os_string()),
            }
        }
        if !removed.is_empty() {
            host.arg("env");
            for key in removed {
                host.arg("-u").arg(key);
            }
        }
        host.arg(command.get_program()).args(command.get_args());
        host
    }
}

/// Other programs' processes, as the host sees them: `/proc` and signals directly, or from
/// Kimochi's Flatpak through [`host`] (the host's `/proc` for what anyone may read, the relay for
/// what only the host may: environments, executables, open files, signals).
#[cfg(target_os = "linux")]
pub mod procfs {
    use std::io;
    use std::path::{Path, PathBuf};

    /// The host's `/proc`, to list processes and read what any process may (`stat`, `comm`).
    pub fn dir() -> PathBuf {
        if super::in_flatpak() {
            if let Ok(path) = super::host::path(Path::new("/proc")) {
                return path;
            }
        }
        PathBuf::from("/proc")
    }

    /// `/proc/<pid>/<name>` read as the host (`environ`).
    pub fn read(pid: u32, name: &str) -> io::Result<Vec<u8>> {
        let path = PathBuf::from(format!("/proc/{pid}/{name}"));
        if super::in_flatpak() {
            super::host::read(&path)
        } else {
            std::fs::read(path)
        }
    }

    /// The link `/proc/<pid>/<name>` read as the host (`exe`, `fd/3`, `ns/mnt`).
    pub fn read_link(pid: u32, name: &str) -> io::Result<PathBuf> {
        let path = PathBuf::from(format!("/proc/{pid}/{name}"));
        if super::in_flatpak() {
            super::host::read_link(&path)
        } else {
            std::fs::read_link(path)
        }
    }

    /// What process `pid` has open (`/proc/<pid>/fd/*`), as paths.
    pub fn open_files(pid: u32) -> Vec<PathBuf> {
        let fd = PathBuf::from(format!("/proc/{pid}/fd"));
        if super::in_flatpak() {
            let names = super::host::list(&fd).unwrap_or_default();
            return names.iter().filter_map(|name| super::host::read_link(&fd.join(name)).ok()).collect();
        }
        std::fs::read_dir(fd)
            .map(|fds| fds.flatten().filter_map(|fd| std::fs::read_link(fd.path()).ok()).collect())
            .unwrap_or_default()
    }

    /// Whether signals go through the host relay (Kimochi's Flatpak), where a pidfd cannot reach.
    pub fn relayed() -> bool {
        super::in_flatpak()
    }

    /// Sends `signal` to process `pid` (from the Flatpak through the host; a process stopped
    /// that way is continued if this Kimochi process ends first). 0, or -1 with errno set.
    pub fn kill(pid: u32, signal: i32) -> i32 {
        if super::in_flatpak() {
            return match super::host::kill(pid, signal) {
                Ok(()) => 0,
                Err(e) => {
                    unsafe { *libc::__errno_location() = e.raw_os_error().unwrap_or(libc::EIO) };
                    -1
                }
            };
        }
        unsafe { libc::kill(pid as libc::pid_t, signal) }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {

    #[cfg(target_os = "linux")]
    #[test]
    fn host_wayland_everywhere_but_gnome_kde_and_gaming_mode() {
        use super::host_wayland_wanted;
        assert!(host_wayland_wanted("Hyprland"));
        assert!(!host_wayland_wanted("KDE"));
        assert!(host_wayland_wanted("niri"));
        assert!(host_wayland_wanted(""));
        assert!(!host_wayland_wanted("ubuntu:GNOME"));
        assert!(!host_wayland_wanted("gamescope"));
    }
    use std::process::Command;

    #[test]
    fn outside_a_flatpak_kimochi_is_its_own_process_id() {
        if !super::in_flatpak() {
            assert_eq!(super::own_pid(), std::process::id());
        }
    }

    #[test]
    fn a_host_command_carries_its_environment_and_removals_through_flatpak_spawn() {
        let mut command = Command::new("/usr/bin/wine");
        command.env_remove("LD_PRELOAD").env("WINEPREFIX", "/home/u/.wine").arg("C:\\k\\hookd.exe").current_dir("/tmp");
        let host = super::host::command(&command);
        assert_eq!(host.get_program(), "flatpak-spawn");
        let args: Vec<_> = host.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(
            args,
            [
                "--host",
                "--watch-bus",
                "--directory=/tmp",
                "--env=WINEPREFIX=/home/u/.wine",
                "env",
                "-u",
                "LD_PRELOAD",
                "/usr/bin/wine",
                "C:\\k\\hookd.exe",
            ]
        );
    }

    #[test]
    fn host_paths_go_under_the_opened_root() {
        let root = std::path::Path::new("/proc/self/fd/9");
        assert_eq!(super::host::under(root, "/tmp/x".as_ref()), std::path::Path::new("/proc/self/fd/9/tmp/x"));
        assert_eq!(super::host::under(root, "/".as_ref()), root);
    }
    /// The relay's requests, and its promise: a process it stopped is continued when its socket
    /// closes.
    #[test]
    fn the_relay_opens_reads_lists_signals_and_continues_what_it_stopped_when_its_socket_closes() {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let mut pair = [0; 2];
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, pair.as_mut_ptr()) },
            0
        );
        let (ours, theirs) = unsafe { (OwnedFd::from_raw_fd(pair[0]), OwnedFd::from_raw_fd(pair[1])) };
        let relay = std::thread::spawn(move || super::host::serve(theirs.as_raw_fd(), None));
        let ask = |request: serde_json::Value| super::host::exchange(ours.as_raw_fd(), &request).unwrap();

        let (_, file) = ask(serde_json::json!({ "op": "open", "path": "/proc/self/stat", "mode": "read" })).unwrap();
        let file = file.unwrap();
        let text = std::fs::read_to_string(format!("/proc/self/fd/{}", file.as_raw_fd())).unwrap();
        assert!(text.starts_with(&format!("{} ", std::process::id())));
        let (answer, _) = ask(serde_json::json!({ "op": "readlink", "path": "/proc/self/cwd" })).unwrap();
        assert!(answer["target"].as_str().is_some_and(|t| !t.is_empty()));
        let (answer, _) = ask(serde_json::json!({ "op": "list", "path": "/proc/self/fd" })).unwrap();
        assert!(answer["names"].as_array().is_some_and(|n| !n.is_empty()));
        let missing = ask(serde_json::json!({ "op": "open", "path": "/no/such/file", "mode": "read" })).unwrap_err();
        assert_eq!(missing.raw_os_error(), Some(libc::ENOENT));
        let gone = ask(serde_json::json!({ "op": "kill", "pid": i32::MAX, "signal": 0 })).unwrap_err();
        assert_eq!(gone.raw_os_error(), Some(libc::ESRCH));
        assert!(ask(serde_json::json!({ "op": "nope" })).is_err());
        let dir = std::env::temp_dir().join(format!("kimochi-relay-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let listener = std::os::unix::net::UnixListener::bind(dir.join("s")).unwrap();
        let (_, socket) = ask(serde_json::json!({ "op": "connect", "path": dir.join("s").to_str().unwrap() })).unwrap();
        let mut socket = std::os::unix::net::UnixStream::from(socket.unwrap());
        let (mut accepted, _) = listener.accept().unwrap();
        std::io::Write::write_all(&mut socket, b"hi").unwrap();
        let mut got = [0u8; 2];
        std::io::Read::read_exact(&mut accepted, &mut got).unwrap();
        assert_eq!(&got, b"hi");
        let not_socket = ask(serde_json::json!({ "op": "connect", "path": "/proc/self/stat" })).unwrap_err();
        assert_eq!(not_socket.raw_os_error(), Some(libc::ENOTSOCK));
        let _ = std::fs::remove_dir_all(&dir);

        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let state = |pid: u32| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            stat.rsplit_once(") ").unwrap().1.chars().next().unwrap()
        };
        ask(serde_json::json!({ "op": "kill", "pid": child.id(), "signal": libc::SIGSTOP })).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_eq!(state(child.id()), 'T');
        drop(ours);
        relay.join().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert_ne!(state(child.id()), 'T');
        child.kill().unwrap();
        child.wait().unwrap();
    }
    #[test]
    fn only_share_niris_socket_for_this_session() {
        use super::niri_socket_for;
        use std::path::Path;
        let matches = |p: &str| niri_socket_for(Path::new(p), Path::new("/run/user/1000/wayland-1"));
        assert!(matches("/run/user/1000/niri.wayland-1.1019.sock"));
        assert!(!matches("/run/user/1000/niri.wayland-2.1019.sock"));
        assert!(!matches("/tmp/niri.wayland-1.1019.sock"));
        assert!(!matches("/run/user/1000/niri.wayland-1.fake.sock"));
    }
}
