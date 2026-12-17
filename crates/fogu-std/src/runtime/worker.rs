//! `sync.Worker`: a thread with a core of its own. Its main task takes the calls from a channel, whose
//! buffer is the queue, and runs each one in a task, so one at a time and in order; the other tasks that they
//! started go on between the calls. What ends a program, as an overflow, ends here only the call.

use super::channel::{self, fogu_chan_close, fogu_chan_drain, fogu_chan_free, fogu_chan_len, fogu_chan_new, fogu_chan_release, fogu_chan_retain, Sent};
use super::memory::{fogu_struct_drop, fogu_struct_new, raw_free, raw_zeroed};
use super::system;
use super::task::{self, abandon, core, give_up, interrupt, locked, make_ready, new_task, several, wait, Core, Op, Start, Task};
use super::text::{bytes, fogu_str_drop, string, Str};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering::*};
use std::sync::{Arc, Mutex};

/// Runs a function of the worker with the arguments of a pack, where it leaves the result; gives the error.
type Run = extern "C" fn(i64) -> Str;

/// Who called and the worker both look at it: the last one frees it.
struct Call {
    run: Run,
    pack: i64,
    /// What to write before an error.
    name: Vec<u8>,
    error: Str,
    /// A channel: a value says that it is done.
    reply: i64,
    task: *mut Task,
    references: AtomicI64,
}

impl Call {
    unsafe fn new(run: Run, pack: i64, name: Vec<u8>) -> *mut Call {
        let reply = fogu_chan_new(1);
        Box::into_raw(Box::new(Call { run, pack, name, error: null(), reply, task: null_mut(), references: AtomicI64::new(2) }))
    }

    unsafe fn release(call: *mut Call) {
        if (*call).references.fetch_sub(1, AcqRel) == 1 {
            let call = Box::from_raw(call);
            fogu_chan_free(call.reply);
            fogu_str_drop(call.error);
            fogu_struct_drop(call.pack);
        }
    }

    /// The worker does nothing more with it.
    unsafe fn answer(call: *mut Call, error: Str) {
        if !error.is_null() {
            (*call).error = string([&(&(*call).name)[..], b": ", bytes(error)]);
            fogu_str_drop(error);
        }
        channel::send((*call).reply, 1);
        Call::release(call);
    }

    unsafe fn wait(call: *mut Call) {
        let t = (*core()).current;
        (*t).calling = true;
        let answered = channel::receive((*call).reply);
        (*t).calling = false;
        if answered.is_none() {
            Call::release(call);
            give_up();
        }
    }
}

/// What the program has of a worker.
struct Handle {
    calls: i64,
    closed: AtomicBool,
    /// Why it runs no more calls; empty if it was closed.
    stopped: Mutex<String>,
}

impl Handle {
    unsafe fn close(&self) {
        self.closed.store(true, SeqCst);
        fogu_chan_close(self.calls);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { fogu_chan_free(self.calls) };
    }
}

struct End {
    reason: &'static str,
    message: Vec<u8>,
    code: i64,
}

/// What only its thread uses.
pub struct Worker {
    handle: Arc<Handle>,
    /// `chan<End>`.
    done: i64,
    /// The variables of its file: 0 gives them a value, 1 frees them.
    program: Option<Run>,
    variables: *mut u8,
    call: *mut Call,
    /// The last call gave an error.
    failed: bool,
    end: Option<End>,
}

extern "C" fn nothing(_: i64) -> Str {
    null()
}

extern "C" fn body(call: i64) {
    unsafe {
        let call = call as *mut Call;
        let error = ((*call).run)((*call).pack);
        finish((*core()).worker, error);
    }
}

/// The call that runs is done.
unsafe fn finish(w: *mut Worker, error: Str) {
    (*w).failed = !error.is_null();
    Call::answer(std::mem::replace(&mut (*w).call, null_mut()), error);
    interrupt(&raw mut (*core()).main);
}

unsafe fn execute(c: *mut Core, w: *mut Worker, call: *mut Call) {
    let t = new_task(c, Start { entry: body, argument: call as i64 });
    (*call).task = t;
    (*w).call = call;
    make_ready(c, t);
    while !(*w).call.is_null() && (*w).end.is_none() {
        let mut op = Op::new();
        wait(&raw mut op); // until `interrupt`
    }
}

unsafe fn run(c: *mut Core, w: *mut Worker, start: *mut Call, processor: i64) {
    if processor >= 0 && !system::pin(processor as usize) {
        (*w).failed = true;
        Call::answer(start, string([b"choosing a core is not supported on this system"]));
    } else if !start.is_null() {
        execute(c, w, start);
    }
    let started = start.is_null() || !(*w).failed;
    while started && (*w).end.is_none() {
        match channel::receive((&(*w).handle).calls) {
            Some(call) if call != 0 => execute(c, w, call as *mut Call),
            _ => break,
        }
    }
    let how = match &(*w).end {
        None => String::new(),
        Some(end) if end.reason == "exited" => format!("exited with code {}", end.code),
        Some(end) => format!("failed: {}", String::from_utf8_lossy(&end.message)),
    };
    let stopped = || string([format!("the worker stopped ({how})").as_bytes()]);
    *locked(&(&(*w).handle).stopped) = how.clone();
    (*w).handle.close();
    if !(*w).call.is_null() {
        Call::answer(std::mem::replace(&mut (*w).call, null_mut()), stopped());
    }
    while fogu_chan_len((&(*w).handle).calls) > 0 {
        Call::answer(fogu_chan_drain((&(*w).handle).calls) as *mut Call, stopped());
    }
}

/// None of its tasks is left.
pub unsafe fn ended(w: *mut Worker) {
    let mut w = Box::from_raw(w);
    if let Some(program) = w.program {
        program(1);
    }
    raw_free(w.variables);
    let end = w.end.take().unwrap_or(End { reason: "closed", message: Vec::new(), code: 0 });
    let value = fogu_struct_new(3) as *mut i64;
    *value = string([end.reason.as_bytes()]) as i64;
    *value.add(1) = string([&end.message]) as i64;
    *value.add(2) = end.code;
    channel::send(w.done, value as i64);
    fogu_chan_close(w.done);
    if fogu_chan_release(w.done) != 0 {
        let value = fogu_chan_drain(w.done) as *mut i64;
        fogu_str_drop(*value as Str);
        fogu_str_drop(*value.add(1) as Str);
        fogu_struct_drop(value as i64);
        fogu_chan_free(w.done);
    }
}

/// The current task cannot go on: if it is a call, only that ends, with the error. Another task ends the
/// worker. Nothing happens outside workers.
unsafe fn end_task(error: &[u8], end: End) {
    let (c, w) = (core(), (*core()).worker);
    if !several() || w.is_null() || (*c).current == &raw mut (*c).main {
        return;
    }
    let call = !(*w).call.is_null() && (*(*w).call).task == (*c).current;
    if !(*c).ending {
        if !call || end.reason == "exited" {
            (*w).end.get_or_insert(end);
        }
        if call {
            finish(w, string([error]));
        }
        interrupt(&raw mut (*c).main);
    }
    abandon()
}

pub unsafe fn failed(message: &[u8]) {
    end_task(message, End { reason: "failed", message: message.to_vec(), code: 0 });
}

/// `process.exit` in a worker ends the worker.
pub unsafe fn exit(code: i64) {
    let message = format!("the worker exited with code {code}");
    end_task(message.as_bytes(), End { reason: "exited", message: message.clone().into(), code });
}

/// It runs the calls that it has and ends: not even the end of the program stops it before.
pub unsafe fn closing(w: *mut Worker) -> bool {
    !w.is_null() && (&(*w).handle).closed.load(SeqCst)
}

/// Is it running a call, and does the call wait for another worker?
pub unsafe fn calling(w: *mut Worker) -> Option<bool> {
    (!(*w).call.is_null()).then(|| (*(*(*w).call).task).calling)
}

/// The call that it runs waits for what will never happen.
pub unsafe fn stuck(w: *mut Worker) {
    if !(*w).call.is_null() {
        interrupt((*(*w).call).task);
    }
}

unsafe fn handle<'a>(h: i64) -> &'a Handle {
    &*(h as *const Handle)
}

/// Starts a worker: its number, or 0 and the error in `fogu_err_take`. It waits until the variables of
/// its file have their values.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_worker(program: i64, processor: i64, queue: i64, done: i64, name: Str) -> i64 {
    let program: Option<Run> = std::mem::transmute(program as usize);
    let shared = Arc::new(Handle { calls: fogu_chan_new(queue), closed: AtomicBool::new(false), stopped: Mutex::default() });
    let start = if program.is_some() || processor >= 0 { Call::new(program.unwrap_or(nothing), 0, bytes(name).to_vec()) } else { null_mut() };
    let w = Box::new(Worker { handle: shared.clone(), done: fogu_chan_retain(done), program, variables: null_mut(), call: null_mut(), failed: false, end: None });
    let addresses = (Box::into_raw(w) as usize, start as usize);
    let error = if task::start_worker(addresses.0 as *mut Worker, move |c| run(c, addresses.0 as *mut Worker, addresses.1 as *mut Call, processor)) {
        if start.is_null() {
            return Arc::into_raw(shared) as i64;
        }
        Call::wait(start);
        std::mem::replace(&mut (*start).error, null())
    } else {
        drop(Box::from_raw(addresses.0 as *mut Worker));
        fogu_chan_release(done);
        if !start.is_null() {
            Call::release(start); // that of the thread
        }
        string([bytes(name), b": the system cannot start another thread"])
    };
    if !start.is_null() {
        Call::release(start);
    }
    if error.is_null() {
        return Arc::into_raw(shared) as i64;
    }
    super::text::fogu_err_set(error);
    0
}

/// The program has no more use for it.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_worker_drop(h: i64) {
    if h != 0 {
        handle(h).close();
        drop(Arc::from_raw(h as *const Handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_sync_close(h: i64) {
    handle(h).close();
}
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_closed(h: i64) -> i64 {
    handle(h).closed.load(SeqCst).into()
}
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_queued(h: i64) -> i64 {
    fogu_chan_len(handle(h).calls)
}

/// Runs a function in the worker and waits for it. `fogu_sync_call_end` frees what this gives.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_call(h: i64, run: i64, pack: i64, name: Str) -> i64 {
    let run: Run = std::mem::transmute(run as usize);
    let call = Call::new(run, pack, [b"Worker.call ", bytes(name)].concat());
    match channel::send(handle(h).calls, call as i64) {
        Sent::Yes => Call::wait(call),
        Sent::Closed => {
            let how = locked(&handle(h).stopped);
            (*call).error = if how.is_empty() {
                string([b"Worker.call: the worker is closed"])
            } else {
                string([&(&(*call).name)[..], b": the worker stopped (", how.as_bytes(), b")"])
            };
            Call::release(call);
        }
        Sent::Stuck => {
            Call::release(call);
            Call::release(call);
            give_up();
        }
    }
    call as i64
}
/// The error of the call, with a new owner.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_call_error(call: i64) -> Str {
    std::mem::replace(&mut (*(call as *mut Call)).error, null())
}
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_call_end(call: i64) {
    Call::release(call as *mut Call);
}

/// The variables of the file of this worker, which has `count`.
#[no_mangle]
pub unsafe extern "C" fn fogu_sync_variables(count: i64) -> i64 {
    let w = (*core()).worker;
    if (*w).variables.is_null() {
        (*w).variables = raw_zeroed(count as usize * 8);
    }
    (*w).variables as i64
}
