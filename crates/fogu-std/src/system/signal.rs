//! `fogu:signal`: what the system tells the program, such as Ctrl+C. The handler only notes the signal and
//! writes a byte, which wakes the task that waits in `fogu_signal_next`.

use crate::runtime::task;
use crate::runtime::text::{bytes, Str};
use std::ffi::CStr;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering::SeqCst};

/// `fogu_signal_next` gives the position here.
const NAMES: [&CStr; 7] = [c"SIGINT", c"SIGTERM", c"SIGHUP", c"SIGQUIT", c"SIGUSR1", c"SIGUSR2", c"SIGBREAK"];

/// A bit for each one that arrived and that the program has not seen.
static PENDING: AtomicU32 = AtomicU32::new(0);
/// Where to write to wake the program; 0 is nothing yet.
static WAKE: AtomicI64 = AtomicI64::new(0);

fn arrived(which: usize) -> bool {
    let before = PENDING.fetch_or(1 << which, SeqCst);
    system::wake(WAKE.load(SeqCst));
    before & (1 << which) != 0
}

#[cfg(unix)]
mod system {
    use libc::c_int;

    const SIGNALS: [c_int; 6] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT, libc::SIGUSR1, libc::SIGUSR2];

    /// Only what can be called inside a signal.
    extern "C" fn handler(signal: c_int) {
        unsafe {
            #[cfg(target_os = "macos")]
            let errno = libc::__error();
            #[cfg(not(target_os = "macos"))]
            let errno = libc::__errno_location();
            let saved = *errno;
            if let Some(which) = SIGNALS.iter().position(|s| *s == signal) {
                // the program computes and does not see the first one: the second ends it
                if super::arrived(which) && which < 2 {
                    libc::_exit(128 + signal);
                }
            }
            *errno = saved;
        }
    }

    pub fn wake(handle: i64) {
        unsafe { libc::write(handle as c_int, [1u8].as_ptr().cast(), 1) };
    }

    /// Where to read and where to write.
    pub fn pipe() -> Option<(i64, i64)> {
        let mut ends = [0; 2];
        unsafe {
            if libc::pipe(ends.as_mut_ptr()) != 0 {
                return None;
            }
            for end in ends {
                libc::fcntl(end, libc::F_SETFL, libc::O_NONBLOCK);
                libc::fcntl(end, libc::F_SETFD, libc::FD_CLOEXEC);
            }
        }
        Some((ends[0].into(), ends[1].into()))
    }

    pub fn empty(handle: i64) {
        let mut part = [0u8; 64];
        while unsafe { libc::read(handle as c_int, part.as_mut_ptr().cast(), part.len()) } > 0 {}
    }

    pub fn watch(which: usize) {
        let Some(signal) = SIGNALS.get(which) else { return };
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler as extern "C" fn(c_int) as usize;
            // the stack of a task is small
            action.sa_flags = libc::SA_RESTART | libc::SA_ONSTACK;
            libc::sigaction(*signal, &action, std::ptr::null_mut());
        }
    }
}

#[cfg(windows)]
mod system {
    use std::net::UdpSocket;
    use std::os::windows::io::{AsRawSocket, FromRawSocket, IntoRawSocket};
    use std::sync::Once;

    extern "system" {
        fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, add: i32) -> i32;
        fn Sleep(ms: u32);
    }

    /// It runs in a thread of the system.
    extern "system" fn handler(event: u32) -> i32 {
        let which = match event {
            0 => 0,         // Ctrl+C
            1 => 6,         // Ctrl+Break
            2 | 5 | 6 => 1, // the window closes, the session ends
            _ => return 0,
        };
        if super::watched(which) == 0 || (super::arrived(which) && which == 0) {
            return 0; // the system ends the program
        }
        if which == 1 {
            // the system ends the program when this returns: it has that time to finish
            unsafe { Sleep(10_000) };
        }
        1
    }

    fn with<R>(handle: i64, f: impl FnOnce(&UdpSocket) -> R) -> R {
        let s = std::mem::ManuallyDrop::new(unsafe { UdpSocket::from_raw_socket(handle as _) });
        f(&s)
    }

    pub fn wake(handle: i64) {
        if handle != 0 {
            let _ = with(handle, |s| s.send(&[1]));
        }
    }

    /// Here only sockets can be waited for: one that talks to itself.
    pub fn pipe() -> Option<(i64, i64)> {
        let s = UdpSocket::bind("127.0.0.1:0").ok()?;
        s.connect(s.local_addr().ok()?).ok()?;
        s.set_nonblocking(true).ok()?;
        let handle = s.as_raw_socket() as i64;
        let _ = s.into_raw_socket();
        Some((handle, handle))
    }

    pub fn empty(handle: i64) {
        with(handle, |s| while s.recv(&mut [0; 8]).is_ok() {});
    }

    pub fn watch(_: usize) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            SetConsoleCtrlHandler(handler, 1);
        });
    }
}

static WATCHED: AtomicU32 = AtomicU32::new(0);
#[cfg(windows)]
fn watched(which: usize) -> u32 {
    WATCHED.load(SeqCst) & (1 << which)
}
static READ: AtomicI64 = AtomicI64::new(0);

/// From now on the signal comes to the program: 1. 0 if it is not a signal.
#[no_mangle]
pub unsafe extern "C" fn fogu_signal_watch(name: Str) -> i64 {
    let Some(which) = NAMES.iter().position(|n| n.to_bytes() == bytes(name)) else { return 0 };
    if WAKE.load(SeqCst) == 0 {
        let Some((read, write)) = system::pipe() else {
            crate::runtime::output::die("the system cannot give its signals to the program")
        };
        READ.store(read, SeqCst);
        WAKE.store(write, SeqCst);
        crate::network::net::use_poller();
    }
    WATCHED.fetch_or(1 << which, SeqCst);
    system::watch(which);
    1
}

#[no_mangle]
pub unsafe extern "C" fn fogu_signal_name(which: i64) -> Str {
    NAMES[which as usize].as_ptr()
}

/// Waits for a signal, while the other tasks go on; its position in `NAMES`.
#[no_mangle]
pub unsafe extern "C" fn fogu_signal_next() -> i64 {
    let read = READ.load(SeqCst);
    loop {
        // first the bytes: a signal that comes now leaves another one
        system::empty(read);
        let pending = PENDING.load(SeqCst);
        if pending != 0 {
            let which = pending.trailing_zeros();
            PENDING.fetch_and(!(1 << which), SeqCst);
            if pending & !(1 << which) != 0 {
                system::wake(WAKE.load(SeqCst));
            }
            return which.into();
        }
        task::wait_system(read, 0, false, -1);
    }
}
