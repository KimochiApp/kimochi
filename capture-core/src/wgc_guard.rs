//! Keeps a lost graphics device from ending the process through Windows' own capture thread (#548).
//!
//! Every WGC frame pool runs a thread inside `GraphicsCapture.dll`
//! (`Direct3D11CaptureFramePool::PresentThread`) that takes the next buffer whenever a frame
//! arrives. When the device is gone (a virtual machine resumed, a driver restarted), that call
//! returns `DXGI_ERROR_DEVICE_REMOVED` and the thread throws a C++ exception nothing catches, so
//! Windows terminates the app. The thread isn't ours, so there is no call to wrap and no moment to
//! close the pool safely before it.
//!
//! What is ours is the process's unhandled exception filter, which runs only once an exception is
//! about to end the process. For a C++ exception on a thread that `GraphicsCapture.dll` started,
//! [`filter`] unwinds the thread to where Windows started it and lets it exit. Unwinding runs the
//! library's own cleanup, which matters: it throws holding the pool's lock and the device's, and
//! ending the thread without it would hang the next call on either. Every other exception goes to
//! the filter that was there before, so real crashes are reported as they always were.
//!
//! The pool is dead afterwards. [`ended_threads`] tells the backend to replace its sessions.
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use ::windows::core::w;
use ::windows::Win32::Foundation::HMODULE;
use ::windows::Win32::System::Diagnostics::Debug::{
    RtlLookupFunctionEntry, RtlVirtualUnwind, CONTEXT, EXCEPTION_POINTERS, EXCEPTION_RECORD, UNW_FLAG_NHANDLER,
};
use ::windows::Win32::System::LibraryLoader::{
    GetModuleHandleExW, GetModuleHandleW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
    GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
};

/// The code of every exception thrown by Microsoft's C++ runtime.
const CPP_EXCEPTION: i32 = 0xE06D_7363_u32 as i32;
const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
/// More frames than a thread that has just thrown can have; a walk this long has gone wrong.
const MAX_FRAMES: usize = 256;

// "system-unwind": the unwind passes through `filter`'s own frame, which Rust otherwise forbids.
type Filter = unsafe extern "system-unwind" fn(*const EXCEPTION_POINTERS) -> i32;

#[link(name = "kernel32")]
unsafe extern "system-unwind" {
    fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
    fn RtlUnwindEx(
        target_frame: *const c_void,
        target_ip: *const c_void,
        record: *const EXCEPTION_RECORD,
        return_value: *const c_void,
        context: *mut CONTEXT,
        history: *mut c_void,
    );
}

static PREVIOUS: OnceLock<Option<Filter>> = OnceLock::new();
static ENDED: AtomicUsize = AtomicUsize::new(0);

/// Installs the filter, once.
pub(crate) fn install() {
    PREVIOUS.get_or_init(|| unsafe { SetUnhandledExceptionFilter(Some(filter)) });
}

/// How many capture threads have been ended instead of the process.
pub(crate) fn ended_threads() -> usize {
    ENDED.load(Ordering::SeqCst)
}

unsafe extern "system-unwind" fn filter(info: *const EXCEPTION_POINTERS) -> i32 {
    unsafe {
        let (record, context) = ((*info).ExceptionRecord, (*info).ContextRecord);
        if (*record).ExceptionCode.0 == CPP_EXCEPTION {
            if let Some(base) = thread_base(&*context, capture_library()) {
                ENDED.fetch_add(1, Ordering::SeqCst);
                let mut scratch = Aligned(CONTEXT::default());
                // Does not return: the thread carries on in `BaseThreadInitThunk`, as if its
                // function had returned 0, and exits.
                RtlUnwindEx(base.frame, base.ip, record, std::ptr::null(), &mut scratch.0, std::ptr::null_mut());
            }
        }
        match PREVIOUS.get().copied().flatten() {
            Some(previous) => previous(info),
            None => EXCEPTION_CONTINUE_SEARCH,
        }
    }
}

fn capture_library() -> Option<HMODULE> {
    // The tests stand in for the library with a thread of their own.
    #[cfg(test)]
    return unsafe { GetModuleHandleW(None) }.ok();
    #[cfg(not(test))]
    unsafe { GetModuleHandleW(w!("GraphicsCapture.dll")) }.ok()
}

/// Windows reads and writes a `CONTEXT` as 16-byte aligned, which the binding's type is not.
#[repr(C, align(16))]
struct Aligned(CONTEXT);

/// The frame of `BaseThreadInitThunk`, which called the thread's own function.
struct ThreadBase {
    frame: *const c_void,
    ip: *const c_void,
}

/// Where `context`'s thread was started, if the function it was started with is in `library`.
unsafe fn thread_base(context: &CONTEXT, library: Option<HMODULE>) -> Option<ThreadBase> {
    let library = library?;
    let kernel32 = unsafe { GetModuleHandleW(w!("kernel32.dll")) }.ok()?;
    let ntdll = unsafe { GetModuleHandleW(w!("ntdll.dll")) }.ok()?;
    let mut context = Aligned(*context);
    // The original may say it also holds extended registers, which are stored after it and so are
    // not in this copy.
    context.0.ContextFlags = CONTEXT_REGISTERS;
    // The outermost frames of a thread are always its own function, `kernel32!BaseThreadInitThunk`
    // and `ntdll!RtlUserThreadStart`. They are told by their place, not by address: to an x64 app on
    // Arm, an export's address is a thunk for the real function. There, calls between x64 and Arm
    // code also add a kernel32 frame of their own, so neighbouring ones count as one.
    let mut inner: [Option<HMODULE>; 2] = [None; 2];
    let mut from_library = false;
    let mut base = None;
    for _ in 0..MAX_FRAMES {
        let ip = instruction(&context.0);
        if ip == 0 {
            return base.filter(|_| inner == [Some(kernel32), Some(ntdll)]);
        }
        let module = module_of(ip)?;
        let mut image = 0;
        let mut frame = 0;
        let mut handler_data = std::ptr::null_mut();
        unsafe {
            let entry = RtlLookupFunctionEntry(ip, &mut image, None);
            if entry.is_null() {
                return None;
            }
            let _ = RtlVirtualUnwind(
                UNW_FLAG_NHANDLER,
                image,
                ip,
                entry,
                &mut context.0,
                &mut handler_data,
                &mut frame,
                None,
            );
        }
        if module == kernel32 {
            if inner[1] != Some(kernel32) {
                from_library = inner[1] == Some(library);
            }
            base = from_library.then_some(ThreadBase { frame: frame as *const c_void, ip: ip as *const c_void });
        }
        inner = [inner[1], Some(module)];
    }
    None
}

fn module_of(ip: Address) -> Option<HMODULE> {
    let mut module = HMODULE::default();
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
    unsafe { GetModuleHandleExW(flags, ::windows::core::PCWSTR(ip as *const u16), &mut module) }.ok()?;
    Some(module)
}

#[cfg(target_arch = "x86_64")]
type Address = u64;
#[cfg(target_arch = "aarch64")]
type Address = usize;

#[cfg(target_arch = "x86_64")]
use ::windows::Win32::System::Diagnostics::Debug::CONTEXT_FULL_AMD64 as CONTEXT_REGISTERS;
#[cfg(target_arch = "aarch64")]
use ::windows::Win32::System::Diagnostics::Debug::CONTEXT_FULL_ARM64 as CONTEXT_REGISTERS;

#[cfg(target_arch = "x86_64")]
fn instruction(context: &CONTEXT) -> Address {
    context.Rip
}
#[cfg(target_arch = "aarch64")]
fn instruction(context: &CONTEXT) -> Address {
    context.Pc as Address
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    use ::windows::Win32::Foundation::CloseHandle;
    use ::windows::Win32::System::Threading::{GetExitCodeThread, WaitForSingleObject};

    #[link(name = "kernel32")]
    unsafe extern "system-unwind" {
        fn RaiseException(code: u32, flags: u32, count: u32, arguments: *const usize);
        fn CreateThread(
            attributes: *const c_void,
            stack: usize,
            start: unsafe extern "system-unwind" fn(*mut c_void) -> u32,
            parameter: *mut c_void,
            flags: u32,
            id: *mut u32,
        ) -> *mut c_void;
    }

    static LOCK: Mutex<()> = Mutex::new(());
    static CLEANED_UP: AtomicBool = AtomicBool::new(false);

    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            CLEANED_UP.store(true, Ordering::SeqCst);
        }
    }

    #[inline(never)]
    fn throw(code: u32) {
        let _held = LOCK.lock().unwrap();
        let _cleanup = Cleanup;
        unsafe { RaiseException(code, 0, 0, std::ptr::null()) };
    }

    unsafe extern "system-unwind" fn throwing_thread(code: *mut c_void) -> u32 {
        throw(code as usize as u32);
        7
    }

    /// Runs one test again in a process of its own, as `role`, and returns how that ended.
    fn child(test: &str, role: &str) -> std::process::ExitStatus {
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env("KIMOCHI_GUARD_TEST", role)
            .status()
            .unwrap()
    }

    fn throw_on_a_thread(code: u32) -> u32 {
        install();
        unsafe {
            let thread = ::windows::Win32::Foundation::HANDLE(CreateThread(
                std::ptr::null(),
                0,
                throwing_thread,
                code as usize as *mut c_void,
                0,
                std::ptr::null_mut(),
            ));
            WaitForSingleObject(thread, 10_000);
            let mut exit = u32::MAX;
            GetExitCodeThread(thread, &mut exit).unwrap();
            let _ = CloseHandle(thread);
            exit
        }
    }

    #[test]
    fn a_capture_threads_exception_ends_the_thread_and_releases_its_locks() {
        if std::env::var_os("KIMOCHI_GUARD_TEST").is_some() {
            assert_eq!(throw_on_a_thread(CPP_EXCEPTION as u32), 0);
            assert_eq!(ended_threads(), 1);
            assert!(CLEANED_UP.load(Ordering::SeqCst));
            assert!(LOCK.try_lock().is_ok() || LOCK.is_poisoned());
            return;
        }
        assert!(child("wgc_guard::tests::a_capture_threads_exception_ends_the_thread_and_releases_its_locks", "1")
            .success());
    }

    #[test]
    fn any_other_exception_still_ends_the_process() {
        const OTHER: u32 = 0xE000_0548;
        if std::env::var_os("KIMOCHI_GUARD_TEST").is_some() {
            throw_on_a_thread(OTHER);
            return;
        }
        assert!(!child("wgc_guard::tests::any_other_exception_still_ends_the_process", "1").success());
    }
}
