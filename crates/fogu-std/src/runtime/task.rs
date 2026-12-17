//! Tasks. They are cooperative: one runs until it waits, for a channel, the time or the system.
//!
//! Each core has a thread with its own tasks, timers and turns, and a task stays where it started: what
//! a core has needs no locks. With one core, which is the default, everything runs on the thread of the
//! program, like the `fg` of Fogu 0.8. With `FOGU_CORES`, the tasks that the compiler knows to be independent
//! (`fogu_spawn_free`) go to a queue, and whichever core has nothing to do starts them. A `sync.Worker`
//! (`worker.rs`) has a core of its own, which starts only its tasks.

use super::memory::{raw, raw_free};
use super::output::{die, end_program, fogu_flush, Stream};
use super::system::{self, Bell, Stack};
use super::worker::{self, Worker};
use std::cell::Cell;
use std::collections::VecDeque;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicPtr, AtomicU8, AtomicUsize, Ordering::*};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub struct Task {
    pub stack: Stack,
    core: *mut Core,
    entry: Option<extern "C" fn(i64)>,
    argument: i64,
    /// What it waits for (`wait`).
    op: *mut Op,
    /// It waits for the answer of a worker.
    pub calling: bool,
    next: *mut Task,
    /// All the live tasks of the core.
    prior: *mut Task,
    pub later: *mut Task,
}

impl Task {
    const fn new(stack: Stack, core: *mut Core) -> Task {
        Task { stack, core, entry: None, argument: 0, op: null_mut(), calling: false, next: null_mut(), prior: null_mut(), later: null_mut() }
    }
}

/// A task that has not started.
pub struct Start {
    pub entry: extern "C" fn(i64),
    pub argument: i64,
}
// Safety: its argument has only copies and what it owns.
unsafe impl Send for Start {}

/// What the other cores leave for this one.
#[derive(Default)]
struct Inbox {
    /// Tasks of this core that another one woke.
    woken: Vec<usize>,
    starts: Vec<Start>,
    /// What was closed while a task of this core waited for it.
    closed: Vec<i64>,
    /// All the cores wait for nothing: the call that this worker runs ends with an error.
    stuck: bool,
    /// It sleeps in `poll`, and not in the condition.
    polling: bool,
    /// It sleeps without a time and without waiting for the system: only another core can wake it.
    forever: bool,
}

pub struct Core {
    pub main: Task,
    pub current: *mut Task,
    first: *mut Task,
    last: *mut Task,
    finished: *mut Task,
    timers: *mut Timer,
    pub all: *mut Task,
    waits: *mut Wait,
    turns: u32,
    polled: Vec<Poll>,
    /// Stacks of tasks that ended, for the next ones.
    spare: Vec<Stack>,
    /// Values made here minus those freed here.
    pub live: i64,
    /// What was printed since the last line, while several cores run.
    pub line: Vec<u8>,
    number: usize,
    /// This core is of a worker.
    pub worker: *mut Worker,
    /// The worker ended: none of its tasks goes on.
    pub ending: bool,
    inbox: Mutex<Inbox>,
    /// There is something in `inbox`.
    mail: AtomicBool,
    asleep: AtomicBool,
    state: AtomicU8,
    condition: Condvar,
    bell: Option<Bell>,
}

const SPARE: usize = 64;
/// The most that `FOGU_CORES` can ask for, and those with the workers.
const MOST: usize = 256;
const MOST_WORKERS: usize = 4096;

/// `Core::state`. A core is never freed, because the others may be looking at it: when its worker ends it
/// waits for another one.
const RUNS: u8 = 0;
const STOPPED: u8 = 1;
const IDLE: u8 = 2;

static CORES: [AtomicPtr<Core>; MOST + MOST_WORKERS] = [const { AtomicPtr::new(null_mut()) }; MOST + MOST_WORKERS];
/// How many places of `CORES` have one, and how many run.
static COUNT: AtomicUsize = AtomicUsize::new(1);
static RUNNING: AtomicUsize = AtomicUsize::new(1);
/// Who adds a core, or takes an idle one, has this.
static ADDING: Mutex<()> = Mutex::new(());
/// The cores of `FOGU_CORES` run.
static POOL: AtomicBool = AtomicBool::new(false);
static SEVERAL: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// How many cores sleep `forever`.
static FOREVER: AtomicUsize = AtomicUsize::new(0);
static QUEUE: Mutex<VecDeque<Start>> = Mutex::new(VecDeque::new());
static QUEUED: AtomicUsize = AtomicUsize::new(0);
/// The program has ended: the cores stop at the next turn.
static STOPPING: AtomicBool = AtomicBool::new(false);
/// The values that the cores of ended workers left.
static LEFT: AtomicI64 = AtomicI64::new(0);

thread_local! {
    static CORE: Cell<*mut Core> = const { Cell::new(null_mut()) };
}

/// The core of this thread.
#[inline]
pub fn core() -> *mut Core {
    let c = CORE.get();
    if c.is_null() { first_core() } else { c }
}

#[cold]
fn first_core() -> *mut Core {
    let c = new_core(0);
    CORE.set(c);
    CORES[0].store(c, Release);
    c
}

fn new_core(number: usize) -> *mut Core {
    let c = Box::into_raw(Box::new(Core {
        main: Task::new(Stack::NONE, null_mut()),
        current: null_mut(),
        first: null_mut(),
        last: null_mut(),
        finished: null_mut(),
        timers: null_mut(),
        all: null_mut(),
        waits: null_mut(),
        turns: 0,
        polled: Vec::new(),
        spare: Vec::new(),
        live: 0,
        line: Vec::new(),
        number,
        worker: null_mut(),
        ending: false,
        inbox: Mutex::default(),
        mail: AtomicBool::new(false),
        asleep: AtomicBool::new(false),
        state: AtomicU8::new(RUNS),
        condition: Condvar::new(),
        bell: None,
    }));
    unsafe {
        (*c).main.core = c;
        (*c).current = &raw mut (*c).main;
    }
    c
}

/// Do several cores run? Once they do, it does not go back.
#[inline]
pub fn several() -> bool {
    SEVERAL.load(Relaxed)
}

pub fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// An operation that waits: a simple one or a `select`. It is in the stack of its task.
pub struct Op {
    task: *mut Task,
    fired: AtomicBool,
    /// Which of the things that it waits for happened.
    pub chosen: i64,
    /// The channel where it was sending was closed.
    pub closed: bool,
    pub received: i64,
    /// It will never happen.
    stuck: bool,
}

impl Op {
    /// Only one of the things that it waits for happens: `true` for the one that arrives first, which
    /// then says what happened and calls `wake`.
    pub unsafe fn claim(op: *mut Op) -> bool {
        if several() {
            return !(*op).fired.swap(true, AcqRel);
        }
        let before = (*op).fired.load(Relaxed);
        (*op).fired.store(true, Relaxed);
        !before
    }

    pub unsafe fn new() -> Op {
        Op { task: (*core()).current, fired: AtomicBool::new(false), chosen: 0, closed: false, received: 0, stuck: false }
    }
}

pub struct Timer {
    deadline: i64,
    op: *mut Op,
    index: i64,
    next: *mut Timer,
}

impl Timer {
    pub const NONE: Timer = Timer { deadline: 0, op: null_mut(), index: 0, next: null_mut() };
}

/// Has any task existed?
pub fn started() -> bool {
    STARTED.load(Relaxed)
}

/// The tasks of this core besides the main one, for the handler of stack overflows.
#[cfg(unix)]
pub unsafe fn all() -> *mut Task {
    (*core()).all
}

#[cfg(windows)]
pub unsafe fn in_main() -> bool {
    let c = core();
    (*c).current == &raw mut (*c).main
}

fn now() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

pub unsafe fn make_ready(c: *mut Core, t: *mut Task) {
    (*t).next = null_mut();
    if (*c).last.is_null() {
        (*c).first = t;
    } else {
        (*(*c).last).next = t;
    }
    (*c).last = t;
}

/// The task of an operation that was claimed goes on. After this, the operation may not exist.
pub unsafe fn wake(op: *mut Op, index: i64) {
    (*op).chosen = index;
    let t = (*op).task;
    let there = (*t).core;
    if !several() || there == core() {
        make_ready(there, t);
    } else {
        ring(&*there, |inbox| inbox.woken.push(t as usize));
    }
}

/// The current task waits for `op`, which is already registered somewhere. `false` if it will never happen:
/// who called takes `op` out of where it is, and then does `give_up`.
pub unsafe fn wait(op: *mut Op) -> bool {
    let t = (*op).task;
    (*t).op = op;
    schedule();
    (*t).op = null_mut();
    !(*op).stuck
}

/// The current task waited for what will never happen.
pub unsafe fn give_up() -> ! {
    if (*core()).ending {
        abandon()
    }
    die(DEADLOCK)
}

/// The current task does not go on. What it had stays until the program ends.
pub unsafe fn abandon() -> ! {
    (*core()).finished = (*core()).current;
    schedule();
    unreachable!("a task that ended does not run again")
}

/// A task of this core that waits has nothing more to wait for; nothing if it was already woken.
pub unsafe fn interrupt(t: *mut Task) {
    let op = (*t).op;
    if !op.is_null() && Op::claim(op) {
        (*op).stuck = true;
        wake(op, 0);
    }
}

/// Leaves something for another core, and wakes it.
fn ring(c: &Core, leave: impl FnOnce(&mut Inbox)) {
    let mut inbox = locked(&c.inbox);
    leave(&mut inbox);
    c.mail.store(true, SeqCst);
    if std::mem::take(&mut inbox.forever) {
        FOREVER.fetch_sub(1, SeqCst);
    }
    if c.asleep.swap(false, SeqCst) {
        match (&c.bell, inbox.polling) {
            (Some(bell), true) => bell.ring(),
            _ => c.condition.notify_one(),
        }
    }
}

/// The list is in the order of the deadlines: tasks whose time ended together, because another one took
/// long, go on in the order that they should have.
pub unsafe fn add_timer(t: *mut Timer, after: i64, op: *mut Op, index: i64) {
    let deadline = now().saturating_add(after);
    let mut place = &raw mut (*core()).timers;
    while !(*place).is_null() && (**place).deadline <= deadline {
        place = &raw mut (**place).next;
    }
    t.write(Timer { deadline, op, index, next: *place });
    *place = t;
}

pub unsafe fn remove_timer(t: *mut Timer) {
    let mut place = &raw mut (*core()).timers;
    while !(*place).is_null() {
        if *place == t {
            *place = (*t).next;
            return;
        }
        place = &raw mut (**place).next;
    }
}

unsafe fn expire_timers() {
    let now = now();
    let mut t = (*core()).timers;
    while !t.is_null() && (*t).deadline <= now {
        if Op::claim((*t).op) {
            wake((*t).op, (*t).index);
        }
        t = (*t).next;
    }
}

unsafe fn next_deadline() -> Option<i64> {
    let mut t = (*core()).timers;
    while !t.is_null() {
        if !(*(*t).op).fired.load(Relaxed) {
            return Some((*t).deadline);
        }
        t = (*t).next;
    }
    None
}

// ---- waiting for the system ----
// fogu:net says how to ask it (`set_poller`): the programs without network have nothing of it.

pub struct Poll {
    pub handle: i64,
    pub writing: bool,
    pub ready: bool,
}
/// Without a time, it waits for one to be ready.
pub type Poller = fn(&mut [Poll], Option<Duration>);

struct Wait {
    handle: i64,
    key: i64,
    writing: bool,
    op: *mut Op,
    next: *mut Wait,
}
static POLLER: OnceLock<Poller> = OnceLock::new();

pub fn set_poller(p: Poller) {
    let _ = POLLER.set(p);
}

/// Wakes the tasks whose handle is ready. With a bell, the other cores can end the wait.
unsafe fn poll_system(c: *mut Core, time: Option<Duration>, bell: Option<&Bell>) {
    let items = &mut *(&raw mut (*c).polled);
    items.clear();
    let mut w = (*c).waits;
    while !w.is_null() {
        items.push(Poll { handle: (*w).handle, writing: (*w).writing, ready: false });
        w = (*w).next;
    }
    let mut time = time;
    if let Some(bell) = bell {
        match bell.handle() {
            Some(handle) => items.push(Poll { handle, writing: false, ready: false }),
            None => time = Some(time.map_or(Duration::from_millis(1), |t| t.min(Duration::from_millis(1)))),
        }
    }
    if let Some(poller) = POLLER.get() {
        poller(items, time);
    }
    let mut w = (*c).waits;
    for item in items {
        if w.is_null() {
            break; // the bell
        }
        if item.ready && Op::claim((*w).op) {
            wake((*w).op, 1);
        }
        w = (*w).next;
    }
    if let Some(bell) = bell {
        bell.quiet();
    }
}

/// The current task waits until the handle is ready: 1; 0 after `ms` (< 0: no limit); -1 if `key`, which is
/// never used again, was closed.
pub unsafe fn wait_system(handle: i64, key: i64, writing: bool, ms: i64) -> i64 {
    let mut op = Op::new();
    let op = &raw mut op;
    let mut wait = Wait { handle, key, writing, op, next: null_mut() };
    let wait = &raw mut wait;
    let mut end = &raw mut (*core()).waits;
    while !(*end).is_null() {
        end = &raw mut (**end).next;
    }
    *end = wait;
    let mut timer = Timer::NONE;
    let timer = &raw mut timer;
    if ms >= 0 {
        add_timer(timer, ms.saturating_mul(1_000_000), op, 0);
    }
    let ready = self::wait(op);
    let mut place = &raw mut (*core()).waits;
    while !(*place).is_null() {
        if *place == wait {
            *place = (*wait).next;
            break;
        }
        place = &raw mut (**place).next;
    }
    remove_timer(timer);
    if !ready {
        give_up();
    }
    (*op).chosen
}

/// Those who wait with this key, on any core: it was closed.
pub unsafe fn wake_system(key: i64) {
    wake_here(key);
    if several() {
        let own = (*core()).number;
        for core in CORES.iter().take(COUNT.load(Acquire)) {
            let core = &*core.load(Acquire);
            if core.number != own {
                ring(core, |inbox| inbox.closed.push(key));
            }
        }
    }
}

unsafe fn wake_here(key: i64) {
    let mut w = (*core()).waits;
    while !w.is_null() {
        if (*w).key == key && Op::claim((*w).op) {
            wake((*w).op, -1);
        }
        w = (*w).next;
    }
}

/// The other tasks have a turn.
pub unsafe fn give_turn() {
    make_ready(core(), (*core()).current);
    schedule();
    if (*core()).ending {
        abandon();
    }
}

pub unsafe fn sleep(ms: i64) {
    let mut op = Op::new();
    let mut timer = Timer::NONE;
    let timer = &raw mut timer;
    add_timer(timer, ms.saturating_mul(1_000_000), &raw mut op, 0);
    let ready = wait(&raw mut op);
    remove_timer(timer);
    if !ready {
        give_up();
    }
}

// ---- the turns ----

/// A task of this core, which is not in any queue yet.
pub unsafe fn new_task(c: *mut Core, start: Start) -> *mut Task {
    let Some(stack) = (*c).spare.pop().or_else(|| Stack::new()) else { die("out of memory: too many tasks") };
    let t: *mut Task = raw(size_of::<Task>()).cast();
    t.write(Task { entry: Some(start.entry), argument: start.argument, later: (*c).all, ..Task::new(stack, c) });
    if !(*c).all.is_null() {
        (*(*c).all).prior = t;
    }
    (*c).all = t;
    t
}

unsafe fn destroy(c: *mut Core, t: *mut Task) {
    if (*t).prior.is_null() {
        (*c).all = (*t).later;
    } else {
        (*(*t).prior).later = (*t).later;
    }
    if !(*t).later.is_null() {
        (*(*t).later).prior = (*t).prior;
    }
    let mut stack = std::mem::replace(&mut (*t).stack, Stack::NONE);
    if (*c).spare.len() < SPARE && stack.reuse() {
        (*c).spare.push(stack);
    } else {
        stack.free();
    }
    raw_free(t);
}

unsafe fn reap(c: *mut Core) {
    if !(*c).finished.is_null() && (*c).finished != (*c).current {
        destroy(c, (*c).finished);
        (*c).finished = null_mut();
    }
}

pub struct End {
    /// How many tasks did not end.
    pub tasks: i64,
    pub live: i64,
    /// Some core did not stop.
    pub running: bool,
}

/// The tasks of the other cores do not run again. With `wait`, it gives time to those that are computing,
/// to count what they have; false if some did not stop. A worker that was closed goes on until it ends.
pub unsafe fn stop(wait: bool) -> bool {
    let first = !STOPPING.swap(true, SeqCst);
    let others = || CORES.iter().take(COUNT.load(Acquire)).skip(1).map(|core| unsafe { &*core.load(Acquire) });
    let stopped = || others().all(|core| core.state.load(Acquire) != RUNS);
    if first {
        others().for_each(|core| ring(core, |_| {}));
        let limit = Instant::now() + Duration::from_millis(if wait { 5000 } else { 20 });
        while !stopped() && Instant::now() < limit {
            std::thread::sleep(Duration::from_micros(50));
        }
    }
    stopped()
}

/// The main program has ended: no task runs again.
pub unsafe fn discard(wait: bool) -> End {
    let c = core();
    let mut end = End { tasks: 0, live: 0, running: false };
    if several() {
        end.running = !stop(wait);
        end.tasks += locked(&QUEUE).len() as i64;
    }
    end.live = LEFT.load(Acquire);
    reap(c);
    for core in CORES.iter().take(COUNT.load(Acquire)) {
        let c = core.load(Acquire);
        // a worker that was not closed still has its variables
        end.tasks += i64::from((*c).number != 0 && !(*c).worker.is_null() && (*c).state.load(Acquire) != IDLE);
        let mut t = (*c).all;
        while !t.is_null() {
            end.tasks += i64::from(t != (*c).finished);
            t = (*t).later;
        }
        end.live += (*c).live;
    }
    while !(*c).all.is_null() {
        destroy(c, (*c).all);
    }
    for mut stack in (*c).spare.drain(..) {
        stack.free();
    }
    (*c).first = null_mut();
    (*c).last = null_mut();
    (*c).timers = null_mut();
    (*c).waits = null_mut();
    (*c).live = 0;
    end
}

/// Goes to another task; the current one is already registered somewhere, or has ended.
pub unsafe fn schedule() {
    let c = core();
    (*c).turns = (*c).turns.wrapping_add(1);
    // tasks that are always ready do not stop the others from seeing the system
    if !(*c).waits.is_null() && !(*c).first.is_null() && (*c).turns % 16 == 0 {
        poll_system(c, Some(Duration::ZERO), None);
    }
    // nor those that have not started
    if several() && (*c).turns % 64 == 0 && (*c).worker.is_null() {
        start_queued(c);
    }
    loop {
        if several() {
            read_mail(c);
        }
        if !(*c).timers.is_null() {
            expire_timers();
        }
        if !(*c).first.is_null() || (several() && (*c).worker.is_null() && start_queued(c)) {
            break;
        }
        let time = next_deadline().map(|d| Duration::from_nanos((d - now()).max(0) as u64));
        if several() {
            sleep_until(c, time);
        } else if (*c).waits.is_null() {
            let Some(time) = time else { end_program(DEADLOCK) };
            fogu_flush();
            std::thread::sleep(time);
        } else {
            fogu_flush();
            poll_system(c, time, None);
        }
    }
    let (to, from) = ((*c).first, (*c).current);
    (*c).first = (*to).next;
    if (*c).first.is_null() {
        (*c).last = null_mut();
    }
    if to != from {
        (*c).current = to;
        system::switch(&raw mut (*from).stack, &raw const (*to).stack);
        reap(c);
    }
}

pub const DEADLOCK: &str = "deadlock: all tasks are blocked waiting on channels";

/// All the cores wait for nothing. If some worker runs a call, the call ends with the error, and who called
/// goes on: first the one that does not wait for another worker. If not, the program ends.
unsafe fn deadlock() {
    let mut found: *mut Core = null_mut();
    for core in CORES.iter().take(COUNT.load(Acquire)) {
        let c = core.load(Acquire);
        // what it wrote before it went to sleep
        let _inbox = locked(&(*c).inbox);
        let running = (*c).state.load(Acquire) == RUNS && !(*c).worker.is_null();
        if let Some(calling) = running.then(|| worker::calling((*c).worker)).flatten() {
            if !calling || found.is_null() {
                found = c;
            }
            if !calling {
                break;
            }
        }
    }
    if found.is_null() {
        end_program(DEADLOCK);
    }
    ring(&*found, |inbox| inbox.stuck = true);
}

/// Where each task starts, in its own stack.
pub unsafe extern "C" fn body() -> ! {
    let c = core();
    reap(c);
    let t = (*c).current;
    if let Some(entry) = (*t).entry.take().filter(|_| !(*c).ending) {
        entry((*t).argument);
    }
    abandon()
}

unsafe fn prepare(c: *mut Core) {
    if !STARTED.load(Relaxed) {
        fogu_flush(); // what was printed before the first task
        STARTED.store(true, Relaxed);
        system::watch_stacks(&raw mut (*c).main);
    }
}

#[no_mangle]
pub unsafe extern "C" fn fogu_spawn(entry: extern "C" fn(i64), argument: i64) {
    let c = core();
    let start = Start { entry, argument };
    if (*c).number != 0 && (*c).worker.is_null() {
        // what the whole program shares is only for the first core
        return ring(&*CORES[0].load(Acquire), |inbox| inbox.starts.push(start));
    }
    prepare(c);
    let t = new_task(c, start);
    // as in Fogu 0.8, the new task runs right away, until it waits; the one that started it comes next
    let from = (*c).current;
    (*from).next = (*c).first;
    (*c).first = from;
    if (*c).last.is_null() {
        (*c).last = from;
    }
    (*c).current = t;
    system::switch(&raw mut (*from).stack, &raw const (*t).stack);
    reap(c);
    if (*c).ending {
        abandon();
    }
}

// ---- several cores ----

/// `FOGU_CORES`: a number, or `all`.
fn wanted() -> usize {
    static WANTED: OnceLock<usize> = OnceLock::new();
    *WANTED.get_or_init(|| {
        let all = || std::thread::available_parallelism().map_or(1, |n| n.get());
        match std::env::var("FOGU_CORES") {
            Ok(n) if n == "all" => all(),
            Ok(n) => n.parse().unwrap_or_else(|_| die(format!("FOGU_CORES is a number or 'all', not '{n}'"))),
            Err(_) => 1,
        }
        .clamp(1, MOST)
    })
}

/// A task that uses nothing that the program shares, besides channels: any core may run it.
#[no_mangle]
pub unsafe extern "C" fn fogu_spawn_free(entry: extern "C" fn(i64), argument: i64) {
    if wanted() == 1 || !(*core()).worker.is_null() {
        return fogu_spawn(entry, argument);
    }
    if !POOL.load(Acquire) {
        start_cores();
    }
    let mut queue = locked(&QUEUE);
    queue.push_back(Start { entry, argument });
    QUEUED.store(queue.len(), SeqCst);
    drop(queue);
    for core in CORES.iter().take(COUNT.load(Acquire)) {
        let core = &*core.load(Acquire);
        if core.asleep.load(SeqCst) && core.worker.is_null() {
            return ring(core, |_| {});
        }
    }
}

/// A core that waits for its thread, with a place in `CORES`; `None` if the system gives no more.
unsafe fn add_core(worker: *mut Worker) -> Option<*mut Core> {
    let _adding = locked(&ADDING);
    if !several() {
        let c = core();
        (*c).bell = Some(Bell::new()?);
        prepare(c);
        SEVERAL.store(true, SeqCst);
    }
    let count = COUNT.load(Acquire);
    let idle = CORES.iter().take(count).map(|core| core.load(Acquire)).find(|c| unsafe { (**c).state.load(Acquire) == IDLE });
    let c = match idle.filter(|_| !worker.is_null()) {
        Some(c) => {
            (*c).ending = false;
            (*c).worker = worker;
            *locked(&(*c).inbox) = Inbox::default();
            (*c).mail.store(false, SeqCst);
            (*c).state.store(RUNS, SeqCst);
            c
        }
        None => {
            if count == CORES.len() {
                return None;
            }
            let bell = Some(Bell::new()?);
            let c = new_core(count);
            (*c).bell = bell;
            (*c).worker = worker;
            CORES[count].store(c, Release);
            COUNT.store(count + 1, Release);
            c
        }
    };
    RUNNING.fetch_add(1, SeqCst);
    Some(c)
}

/// The thread of a core, where `f` runs.
unsafe fn start_core(name: String, worker: *mut Worker, f: impl FnOnce(*mut Core) + Send + 'static) -> bool {
    struct Pointer(*mut Core);
    unsafe impl Send for Pointer {}

    let Some(c) = add_core(worker) else { return false };
    let pointer = Pointer(c);
    let started = std::thread::Builder::new().name(name).spawn(move || {
        let pointer = pointer;
        let c = pointer.0;
        CORE.set(c);
        unsafe { system::watch_stacks(&raw mut (*c).main) };
        f(c);
    });
    if started.is_err() {
        leave(c);
    }
    started.is_ok()
}

/// The core has no thread any more.
unsafe fn leave(c: *mut Core) {
    LEFT.fetch_add(std::mem::take(&mut (*c).live), AcqRel);
    (*c).state.store(IDLE, SeqCst);
    RUNNING.fetch_sub(1, SeqCst);
    // the others may now be all waiting for nothing: one of them looks
    ring(&*CORES[0].load(Acquire), |_| {});
}

/// The core of a worker, where `f` runs until the worker ends.
pub unsafe fn start_worker(worker: *mut Worker, f: impl FnOnce(*mut Core) + Send + 'static) -> bool {
    start_core("fogu worker".into(), worker, |c| unsafe {
        f(c);
        // each task that waits leaves where it was waiting; nothing else of it runs
        (*c).ending = true;
        while !(*c).all.is_null() {
            let mut t = (*c).all;
            while !t.is_null() {
                interrupt(t);
                t = (*t).later;
            }
            make_ready(c, (*c).current);
            schedule();
        }
        worker::ended((*c).worker);
        Stream::end_line();
        for mut stack in (*c).spare.drain(..) {
            stack.free();
        }
        system::unwatch_stacks();
        leave(c);
    })
}

unsafe fn start_cores() {
    POOL.store(true, Release);
    for i in 1..wanted() {
        let started = start_core(format!("fogu core {i}"), null_mut(), |_| {
            // the thread itself is not a task: it never has another turn
            unsafe { schedule() };
            unreachable!("no one wakes the thread of a core")
        });
        if !started {
            die("could not start the cores");
        }
    }
}

/// Starts one of the tasks that wait for a core.
unsafe fn start_queued(c: *mut Core) -> bool {
    if QUEUED.load(SeqCst) == 0 {
        return false;
    }
    let mut queue = locked(&QUEUE);
    let start = queue.pop_front();
    QUEUED.store(queue.len(), SeqCst);
    drop(queue);
    let Some(start) = start else { return false };
    let t = new_task(c, start);
    make_ready(c, t);
    true
}

unsafe fn read_mail(c: *mut Core) {
    if STOPPING.load(Relaxed) && (*c).number != 0 && !worker::closing((*c).worker) {
        (*c).state.store(STOPPED, Release);
        loop {
            std::thread::park();
        }
    }
    if !(*c).mail.load(Acquire) {
        return;
    }
    let (woken, starts, closed, stuck) = {
        let mut inbox = locked(&(*c).inbox);
        (*c).mail.store(false, Relaxed);
        (std::mem::take(&mut inbox.woken), std::mem::take(&mut inbox.starts), std::mem::take(&mut inbox.closed), std::mem::take(&mut inbox.stuck))
    };
    for t in woken {
        make_ready(c, t as *mut Task);
    }
    closed.into_iter().for_each(|key| wake_here(key));
    if stuck {
        worker::stuck((*c).worker);
    }
    for start in starts {
        let t = new_task(c, start);
        make_ready(c, t);
    }
}

/// There is nothing to run here: until another core rings, the system has something, or the time ends.
unsafe fn sleep_until(c: *mut Core, time: Option<Duration>) {
    let takes = (*c).worker.is_null();
    // an answer from another core often comes right away
    for _ in 0..500 {
        if (*c).mail.load(Acquire) || (takes && QUEUED.load(Relaxed) > 0) {
            return;
        }
        std::hint::spin_loop();
    }
    Stream::Out.flush();
    let here = &*c;
    let mut inbox = locked(&here.inbox);
    if here.mail.load(SeqCst) {
        return;
    }
    here.asleep.store(true, SeqCst);
    let polls = !here.waits.is_null();
    inbox.polling = polls;
    if time.is_none() && !polls {
        inbox.forever = true;
        FOREVER.fetch_add(1, SeqCst);
    }
    // whoever adds to the queue looks for a core that sleeps after adding
    if (!takes || QUEUED.load(SeqCst) == 0) && (!STOPPING.load(SeqCst) || worker::closing((*c).worker)) {
        if inbox.forever && FOREVER.load(SeqCst) == RUNNING.load(SeqCst) && !STOPPING.load(SeqCst) {
            inbox.forever = false;
            FOREVER.fetch_sub(1, SeqCst);
            here.asleep.store(false, SeqCst);
            drop(inbox);
            return deadlock();
        }
        if polls {
            drop(inbox);
            poll_system(c, time, here.bell.as_ref());
            inbox = locked(&here.inbox);
        } else {
            let limit = time.map(|t| Instant::now() + t);
            while here.asleep.load(SeqCst) {
                inbox = match limit {
                    None => here.condition.wait(inbox).unwrap_or_else(|e| e.into_inner()),
                    Some(limit) => {
                        let left = limit.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        here.condition.wait_timeout(inbox, left).unwrap_or_else(|e| e.into_inner()).0
                    }
                };
            }
        }
    }
    here.asleep.store(false, SeqCst);
    inbox.polling = false;
    if std::mem::take(&mut inbox.forever) {
        FOREVER.fetch_sub(1, SeqCst);
    }
}
