//! Windows: each task is a fiber, and the system puts the guard at the end of its stack.

use super::{MAIN_OVERFLOW, OVERFLOW, STACK_BYTES};
use crate::runtime::output::die;
use crate::runtime::task::{self, Task};
use std::ffi::{c_int, c_void};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

type Fiber = *mut c_void;

#[repr(C)]
struct ExceptionRecord {
    code: u32, // and more, which is not used
}
#[repr(C)]
struct ExceptionPointers {
    record: *const ExceptionRecord,
    context: *const c_void,
}

extern "system" {
    fn CreateFiberEx(commit: usize, reserve: usize, flags: u32, start: unsafe extern "system" fn(*mut c_void), parameter: *const c_void) -> Fiber;
    fn ConvertThreadToFiberEx(parameter: *const c_void, flags: u32) -> Fiber;
    fn DeleteFiber(fiber: Fiber);
    fn SwitchToFiber(fiber: Fiber);
    fn SetThreadStackGuarantee(bytes: *mut u32) -> i32;
    fn AddVectoredExceptionHandler(first: u32, handler: unsafe extern "system" fn(*const ExceptionPointers) -> i32) -> *mut c_void;
    fn GetStdHandle(which: u32) -> *mut c_void;
    fn WriteFile(file: *mut c_void, data: *const u8, size: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn GetCurrentProcess() -> *mut c_void;
    fn TerminateProcess(process: *mut c_void, code: u32) -> i32;
    fn CreateThread(attributes: *const c_void, stack: usize, start: unsafe extern "system" fn(*mut c_void) -> u32, parameter: *const c_void, flags: u32, id: *mut u32) -> *mut c_void;
    fn Sleep(ms: u32);
    fn GetConsoleOutputCP() -> u32;
    fn SetConsoleOutputCP(page: u32) -> i32;
}
extern "C" {
    fn _setmode(file: c_int, mode: c_int) -> c_int;
}

const FLOAT_SWITCH: u32 = 1;

pub struct Stack {
    fiber: Fiber,
}

impl Stack {
    pub const NONE: Stack = Stack { fiber: null_mut() };

    pub unsafe fn new() -> Option<Stack> {
        let fiber = CreateFiberEx(16 * 1024, STACK_BYTES + 64 * 1024, FLOAT_SWITCH, start, null());
        (!fiber.is_null()).then_some(Stack { fiber })
    }

    /// A fiber starts only once.
    pub unsafe fn reuse(&mut self) -> bool {
        false
    }

    pub unsafe fn free(&mut self) {
        DeleteFiber(self.fiber);
    }
}

unsafe extern "system" fn start(_: *mut c_void) {
    let mut reserve = 16 * 1024; // so that the handler can run after an overflow
    SetThreadStackGuarantee(&mut reserve);
    task::body()
}

pub unsafe fn switch(_from: *mut Stack, to: *const Stack) {
    SwitchToFiber((*to).fiber);
}

unsafe extern "system" fn fault(info: *const ExceptionPointers) -> i32 {
    const STACK_OVERFLOW: u32 = 0xC000_00FD;
    let main = task::in_main();
    if (*(*info).record).code == STACK_OVERFLOW && (!main || WATCH_MAIN.load(Relaxed)) {
        let text = if main { MAIN_OVERFLOW } else { OVERFLOW };
        write_error(text);
        if main {
            // what was printed before. Another thread may be in the middle of a write: this does not wait for ever
            CreateThread(null(), 0, end_soon, null(), 0, null_mut());
            libc::fflush(null_mut());
        }
        TerminateProcess(GetCurrentProcess(), 1);
    }
    0 // the next handler
}

unsafe fn write_error(text: &[u8]) {
    const STDERR: u32 = -12i32 as u32;
    let mut written = 0;
    WriteFile(GetStdHandle(STDERR), text.as_ptr(), text.len() as u32, &mut written, null_mut());
}

/// Ends the program with this error. The C library may have ended before: a DLL runs what it gave to `atexit` when it
/// leaves the process, and then `stderr` is closed and `_exit` would wait for that DLL.
pub fn last_words(text: &[u8]) -> ! {
    unsafe {
        write_error(text);
        TerminateProcess(GetCurrentProcess(), 1);
    }
    std::process::abort()
}

unsafe extern "system" fn end_soon(_: *mut c_void) -> u32 {
    Sleep(2000);
    TerminateProcess(GetCurrentProcess(), 1);
    0
}

static WATCH_MAIN: AtomicBool = AtomicBool::new(false);

unsafe fn handle_faults() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        AddVectoredExceptionHandler(1, fault);
    });
}

/// For a program that may overflow its main stack: it says so, and the code is that of the other errors.
#[no_mangle]
pub unsafe extern "C" fn fogu_stack_watch() {
    let mut reserve = 64 * 1024; // so that the handler can run, and write what was printed
    SetThreadStackGuarantee(&mut reserve);
    WATCH_MAIN.store(true, Relaxed);
    handle_faults();
}

pub unsafe fn watch_stacks(main: *mut Task) {
    (*main).stack.fiber = ConvertThreadToFiberEx(null(), FLOAT_SWITCH);
    if (*main).stack.fiber.is_null() {
        die("could not start the tasks");
    }
    handle_faults();
}

// ---- the output is the same on every system: "\n" alone, and UTF-8 also in the console ----

const UTF8: u32 = 65001;
static mut CONSOLE_BEFORE: u32 = 0;

extern "C" fn restore_console() {
    unsafe { SetConsoleOutputCP(CONSOLE_BEFORE) };
}

extern "C" fn prepare_output() {
    const BINARY: c_int = 0x8000;
    unsafe {
        _setmode(1, BINARY);
        _setmode(2, BINARY);
        CONSOLE_BEFORE = GetConsoleOutputCP();
        if CONSOLE_BEFORE != 0 && CONSOLE_BEFORE != UTF8 && SetConsoleOutputCP(UTF8) != 0 {
            libc::atexit(restore_console);
        }
    }
}

/// The C library calls what is in this section before `main`.
#[used]
#[link_section = ".CRT$XCU"]
static PREPARE: extern "C" fn() = prepare_output;

/// Wakes a thread that is waiting for the system in `WSAPoll`, which only waits for sockets: two connected
/// sockets of this machine, which `poll` waits for together with those of the program.
pub struct Bell {
    ends: Option<(TcpStream, TcpStream)>,
}

impl Bell {
    /// If the system gives no sockets, there is still a bell, without a handle: then the wait for the system is
    /// cut into short ones (`task::poll_system`), and a core may wake up to a timer tick late, as before.
    pub fn new() -> Option<Bell> {
        Some(Bell { ends: pair().ok() })
    }

    /// What `poll` can wait for.
    pub fn handle(&self) -> Option<i64> {
        self.ends.as_ref().map(|(read, _)| read.as_raw_socket() as i64)
    }

    /// The byte stays in the socket until `quiet`: a ring before the wait ends it at once.
    pub fn ring(&self) {
        if let Some((_, write)) = &self.ends {
            let _ = (&*write).write(&[1]); // when the system has no room, there are bytes already
        }
    }

    /// Reads every byte, without waiting: one wake is enough for several rings.
    pub fn quiet(&self) {
        if let Some((read, _)) = &self.ends {
            let mut bytes = [0u8; 64];
            while matches!((&*read).read(&mut bytes), Ok(n) if n > 0) {}
        }
    }
}

/// The read end and the write end, connected through 127.0.0.1, which only this machine reaches; the end that
/// is accepted is ours, and not of another program that connected first.
fn pair() -> io::Result<(TcpStream, TcpStream)> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let write = TcpStream::connect(listener.local_addr()?)?;
    let ours = write.local_addr()?;
    for _ in 0..16 {
        let (read, from) = listener.accept()?;
        if from == ours {
            for end in [&read, &write] {
                end.set_nonblocking(true)?;
                end.set_nodelay(true)?; // each ring goes at once, and not after the last is acknowledged
            }
            return Ok((read, write));
        }
    }
    Err(io::ErrorKind::ConnectionRefused.into())
}
