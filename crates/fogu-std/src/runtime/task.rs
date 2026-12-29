//! Tasks. They are cooperative: one runs until it waits, for a channel, the time or the system.
//!
//! Each core has a thread with its own tasks, timers and turns, and a task stays where it started: what
//! a core has needs no locks. With one core, which is the default, everything runs on the thread of the
//! program, like the `fg` of Fogu 0.8. With `FOGU_CORES`, the tasks that the compiler knows to be independent
//! (`fogu_spawn_free`) go to a queue, and whichever core has nothing to do starts them.

use super::memory::{raw, raw_free};
use super::small;
use super::output::{fogu_flush, die, Stream};
use super::system::{self, Bell, Stack};
use super::text::Str;
use std::cell::Cell;
use std::collections::VecDeque;
use std::ptr::{null_mut, NonNull};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicPtr, AtomicUsize, Ordering::*};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

pub struct Task {
    pub stack: Stack,
    core: *mut Core,
    entry: Option<extern "C" fn(i64)>,
    argument: i64,
    next: *mut Task,
    /// All the live tasks of the core.
    prior: *mut Task,
    pub later: *mut Task,
    /// Methods that read a struct of an `any` which another task, now waiting, is changing: until they end,
    /// this task may not wait, or that one would go on and change what they read.
    pub reading: u32,
    /// For `fogu test`: the test that started it, or -1.
    pub(crate) owner: i64,
    launch: Launch,
}

impl Task {
    const fn new(stack: Stack, core: *mut Core) -> Task {
        Task { stack, core, entry: None, argument: 0, next: null_mut(), prior: null_mut(), later: null_mut(), reading: 0, owner: -1, launch: Launch::NONE }
    }
}

/// Where a task was launched, and the channels that came as its arguments: it has a reference to each until it ends.
/// Those that do not fit are left out, and then less is found (`channel::stuck`), but nothing false.
#[derive(Clone, Copy)]
struct Launch {
    place: Str,
    channels: [i64; 3],
}
// Safety: the place is a constant of the program, and the channels are only compared.
unsafe impl Send for Launch {}

impl Launch {
    const NONE: Launch = Launch { place: std::ptr::null(), channels: [0; 3] };
}

thread_local! { static LAUNCH: Cell<Launch> = const { Cell::new(Launch::NONE) }; }

/// Comes before the launch of a task that has channels as arguments: the bits of `which` say where they are.
#[no_mangle]
pub unsafe extern "C" fn fogu_task_place(place: Str, arguments: i64, which: i64) {
    let mut launch = Launch { place, ..Launch::NONE };
    let places = (0..63).filter(|k| which >> k & 1 == 1);
    for (to, k) in launch.channels.iter_mut().zip(places) {
        *to = *(arguments as *const i64).add(k);
    }
    LAUNCH.set(launch);
}

/// A variable of this task that has a channel gets another one: it may be one of those of the launch, and from now
/// on nothing is said about them.
#[no_mangle]
pub unsafe extern "C" fn fogu_task_forget() {
    (*(*core()).current).launch.channels = [0; 3];
}

/// A task that has not started.
struct Start {
    entry: extern "C" fn(i64),
    argument: i64,
    owner: i64,
    launch: Launch,
}

impl Start {
    unsafe fn new(entry: extern "C" fn(i64), argument: i64) -> Start {
        Start { entry, argument, owner: owner(), launch: LAUNCH.replace(Launch::NONE) }
    }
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
    /// It sleeps in `poll`, and not in the condition.
    polling: bool,
    /// It sleeps without a time and without waiting for the system or for a worker: only another core can wake it.
    forever: bool,
}

pub struct Core {
    main: Task,
    current: *mut Task,
    first: *mut Task,
    last: *mut Task,
    finished: *mut Task,
    timers: Timers,
    all: *mut Task,
    waits: *mut Wait,
    /// How many tasks wait for another thread (`runtime::worker`).
    outside: usize,
    turns: u32,
    /// How many times a task went on without giving its turn, see `overdue`.
    steps: u32,
    polled: Vec<Poll>,
    /// Stacks of tasks that ended, for the next ones.
    spare: Vec<Stack>,
    /// Values made here minus those freed here.
    pub live: i64,
    /// Bytes of values made here since the collector of cycles last ran.
    pub made: usize,
    /// Bytes that malloc gave here minus those freed here (another core may free them, so one core's count
    /// may even be below 0: only the sum of all means something). Only this core writes it, other cores read
    /// it (`held`), so it is atomic, but needs no read-modify-write.
    pub held: AtomicIsize,
    /// The small blocks that this core made.
    pub heap: small::Heap,
    /// Do small blocks come from `heap`, and not from `malloc`?
    pub small: bool,
    /// What was printed since the last line, while several cores run.
    pub line: Vec<u8>,
    /// Where the text begins that is being made in `line`.
    pub text: usize,
    /// What to do when the core stops.
    pub end: Option<unsafe extern "C" fn()>,
    number: usize,
    inbox: Mutex<Inbox>,
    /// There is something in `inbox`.
    mail: AtomicBool,
    asleep: AtomicBool,
    /// It has nothing to do: it sleeps, or it was woken and is on its way to take something.
    idle: AtomicBool,
    condition: Condvar,
    bell: Option<Bell>,
}

const SPARE: usize = 64;
const MOST: usize = 256;

static CORES: [AtomicPtr<Core>; MOST] = [const { AtomicPtr::new(null_mut()) }; MOST];
static COUNT: AtomicUsize = AtomicUsize::new(1);
static SEVERAL: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// How many cores sleep `forever`.
static FOREVER: AtomicUsize = AtomicUsize::new(0);
static QUEUE: Mutex<VecDeque<Start>> = Mutex::new(VecDeque::new());
static QUEUED: AtomicUsize = AtomicUsize::new(0);
/// The calls of `sync.Worker`, and the tasks that they start: every core takes them, except the first one, so
/// that the program goes on.
static WORK: Mutex<VecDeque<Start>> = Mutex::new(VecDeque::new());
static WORKING: AtomicUsize = AtomicUsize::new(0);
/// The program has ended: the cores stop at the next turn.
static STOPPING: AtomicBool = AtomicBool::new(false);
static STOPPED: AtomicUsize = AtomicUsize::new(0);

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

/// A function of the program goes to C: from here on, this thread is known as one that may call it.
#[no_mangle]
pub extern "C" fn fogu_callback_ready() {
    core();
}

/// C calls a function of the program. In a thread that C made there is no task, and the memory of the program is not
/// for two threads at once: it ends here, and touches nothing that another thread may be using.
#[no_mangle]
pub extern "C" fn fogu_callback_enter() {
    if CORE.get().is_null() {
        super::output::Stream::Error.write(b"error: C called a function of Fogu from a thread that is not of Fogu\n");
        unsafe { libc::_exit(1) }
    }
    // such as with `atexit`: what the program had is already freed
    if super::channel::leaving() {
        super::output::Stream::Error.write(b"error: C called a function of Fogu after the end of 'main'\n");
        unsafe { libc::_exit(1) }
    }
}

fn new_core(number: usize) -> *mut Core {
    let c = Box::into_raw(Box::new(Core {
        main: Task::new(Stack::NONE, null_mut()),
        current: null_mut(),
        first: null_mut(),
        last: null_mut(),
        finished: null_mut(),
        timers: Timers::EMPTY,
        all: null_mut(),
        waits: null_mut(),
        outside: 0,
        turns: 0,
        steps: 0,
        polled: Vec::new(),
        spare: Vec::new(),
        live: 0,
        made: 0,
        held: AtomicIsize::new(0),
        heap: small::Heap::new(),
        small: small::wanted(),
        line: Vec::new(),
        text: 0,
        end: None,
        number,
        inbox: Mutex::default(),
        mail: AtomicBool::new(false),
        asleep: AtomicBool::new(false),
        // its thread begins by looking for something to do
        idle: AtomicBool::new(number != 0),
        condition: Condvar::new(),
        bell: None,
    }));
    unsafe {
        (*c).main.core = c;
        (*c).current = &raw mut (*c).main;
    }
    c
}

/// The task that runs on this core, as a number that no other task has while it lives.
pub unsafe fn current() -> usize {
    (*core()).current as usize
}

/// Do several cores run? Once they do, it does not go back.
#[inline]
pub fn several() -> bool {
    SEVERAL.load(Relaxed)
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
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
        Op { task: (*core()).current, fired: AtomicBool::new(false), chosen: 0, closed: false, received: 0 }
    }

    /// The place of the launch of the task that waits, and how many references to this channel it got there.
    pub unsafe fn launched_with(op: *mut Op, channel: i64) -> (Str, i64) {
        let launch = &(*(*op).task).launch;
        (launch.place, launch.channels.iter().filter(|c| **c == channel).count() as i64)
    }
}

/// It is in the stack of its task, or in its `select`, and does not move while it is in `Timers`.
pub struct Timer {
    op: *mut Op,
    index: i64,
    /// Where it is in `Timers`.
    place: usize,
}

impl Timer {
    const OUT: usize = usize::MAX;
    pub const NONE: Timer = Timer { op: null_mut(), index: 0, place: Timer::OUT };
}

#[derive(Clone, Copy)]
struct Entry {
    deadline: i64,
    /// Those with the same deadline go on in the order in which they were added.
    order: u64,
    timer: *mut Timer,
}

impl Entry {
    fn before(&self, other: &Entry) -> bool {
        (self.deadline, self.order) < (other.deadline, other.order)
    }
}

/// The timers of a core, in a binary heap: the first one is the next to end. Each timer knows its place, so
/// one that is cancelled leaves without a search.
struct Timers {
    heap: Vec<Entry>,
    added: u64,
}

impl Timers {
    const EMPTY: Timers = Timers { heap: Vec::new(), added: 0 };

    unsafe fn put(&mut self, at: usize, e: Entry) {
        self.heap[at] = e;
        (*e.timer).place = at;
    }

    unsafe fn up(&mut self, mut at: usize) {
        let e = self.heap[at];
        while at > 0 {
            let parent = self.heap[(at - 1) / 2];
            if !e.before(&parent) {
                break;
            }
            self.put(at, parent);
            at = (at - 1) / 2;
        }
        self.put(at, e);
    }

    unsafe fn down(&mut self, mut at: usize) {
        let e = self.heap[at];
        loop {
            let mut child = 2 * at + 1;
            if child + 1 < self.heap.len() && self.heap[child + 1].before(&self.heap[child]) {
                child += 1;
            }
            if child >= self.heap.len() || !self.heap[child].before(&e) {
                break;
            }
            self.put(at, self.heap[child]);
            at = child;
        }
        self.put(at, e);
    }

    unsafe fn add(&mut self, deadline: i64, timer: *mut Timer) {
        self.added += 1;
        self.heap.push(Entry { deadline, order: self.added, timer });
        self.up(self.heap.len() - 1);
    }

    /// It may have left already.
    unsafe fn remove(&mut self, timer: *mut Timer) {
        let at = std::mem::replace(&mut (*timer).place, Timer::OUT);
        if at == Timer::OUT {
            return;
        }
        let last = self.heap.pop().expect("a timer with a place");
        if at < self.heap.len() {
            // the last one takes its place, and may belong above or below
            self.heap[at] = last;
            self.up(at);
            self.down((*last.timer).place);
        }
    }
}

/// For `fogu test`, the test that a new task belongs to: that of the task that starts it, or the one that
/// runs now (`fogu_test_owner`).
fn owner() -> i64 {
    match spawned_owner() {
        Some(owner) => owner,
        None => crate::base::test::OWNER.load(Relaxed),
    }
}

/// The test that started the task that runs now, if it is not the main one.
pub fn spawned_owner() -> Option<i64> {
    let c = CORE.get();
    if c.is_null() {
        return None;
    }
    unsafe { ((*c).current != &raw mut (*c).main && !(*c).current.is_null()).then(|| (*(*c).current).owner) }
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

unsafe fn make_ready(c: *mut Core, t: *mut Task) {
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

/// Tasks whose time ended together, because another one took long, go on in the order that they should have.
pub unsafe fn add_timer(t: *mut Timer, after: i64, op: *mut Op, index: i64) {
    t.write(Timer { op, index, ..Timer::NONE });
    (*core()).timers.add(now().saturating_add(after), t);
}

pub unsafe fn remove_timer(t: *mut Timer) {
    (*core()).timers.remove(t);
}

unsafe fn expire_timers() {
    let c = core();
    let now = now();
    while let Some(&Entry { deadline, timer, .. }) = (*c).timers.heap.first() {
        if deadline > now {
            break;
        }
        // before `wake`: after it the timer may not exist
        (*c).timers.remove(timer);
        if Op::claim((*timer).op) {
            wake((*timer).op, (*timer).index);
        }
    }
}

/// The timers of operations that already happened, which their tasks have not removed yet, do not count.
unsafe fn next_deadline() -> Option<i64> {
    let c = core();
    while let Some(&Entry { deadline, timer, .. }) = (*c).timers.heap.first() {
        if !(*(*timer).op).fired.load(Relaxed) {
            return Some(deadline);
        }
        (*c).timers.remove(timer);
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
            // a bell that the system could not give (Windows without sockets for it): only short waits
            // let another core in, and on Windows each one may last a timer tick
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
    schedule();
    let mut place = &raw mut (*core()).waits;
    while !(*place).is_null() {
        if *place == wait {
            *place = (*wait).next;
            break;
        }
        place = &raw mut (**place).next;
    }
    remove_timer(timer);
    (*op).chosen
}

/// Malloc gave (or, below 0, took back) `bytes` on this core.
#[inline]
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub unsafe fn count_held(bytes: isize) {
    let held = &(*core()).held;
    held.store(held.load(Relaxed) + bytes, Relaxed);
}

/// The bytes that the program holds, on all cores, as `memory` counts them: what one core made may be freed
/// by another, so only the sum tells what stays.
#[cfg_attr(target_vendor = "apple", allow(dead_code))]
pub unsafe fn held() -> isize {
    let mut all: isize = 0;
    for core in CORES.iter().take(COUNT.load(Acquire).max(1)) {
        let core = core.load(Acquire);
        if !core.is_null() {
            all += (*core).held.load(Relaxed);
        }
    }
    all
}

/// The bytes of the small blocks, which `malloc` does not know.
#[cfg_attr(not(target_vendor = "apple"), allow(dead_code))]
pub unsafe fn held_small() -> isize {
    CORES.iter().take(COUNT.load(Acquire).max(1)).map(|c| c.load(Acquire)).filter(|c| !c.is_null()).map(|c| (*c).heap.used()).sum()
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

/// What wakes a task from a thread that is not of a core. It does not touch the task, which may not exist if the
/// program has ended.
pub struct Waker {
    core: *const Core,
    task: *mut Task,
}
// Safety: only `ring` uses the core, which never ends, and it has locks.
unsafe impl Send for Waker {}

impl Waker {
    pub fn wake(self) {
        ring(unsafe { &*self.core }, |inbox| inbox.woken.push(self.task as usize));
    }
}

/// Is there anything else to run while the current task waits?
pub unsafe fn has_others() -> bool {
    several() || !(*core()).all.is_null()
}

/// For the current task to wait for another thread. `None` if nothing else can run while it waits.
pub unsafe fn outside() -> Option<Waker> {
    if !has_others() {
        return None;
    }
    let c = core();
    if (*c).bell.is_none() {
        (*c).bell = Bell::new();
    }
    (*c).bell.as_ref()?;
    Some(Waker { core: c, task: (*c).current })
}

/// Until its `Waker` is used, which may have happened already.
pub unsafe fn wait_outside() {
    let c = core();
    (*c).outside += 1;
    schedule();
    (*c).outside -= 1;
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

/// A task may go on without ever waiting: it starts others and always finds a value in its channel, or it asks with
/// `select` and `default`. From time to time the others have a turn anyway.
unsafe fn overdue(c: *mut Core) -> bool {
    (*c).steps = (*c).steps.wrapping_add(1);
    (*c).steps % 64 == 0
}

pub unsafe fn nothing_ready() {
    if overdue(core()) {
        give_turn();
    }
}

/// The other tasks have a turn.
pub unsafe fn give_turn() {
    make_ready(core(), (*core()).current);
    schedule();
}

pub unsafe fn sleep(ms: i64) {
    let mut op = Op::new();
    let mut timer = Timer::NONE;
    let timer = &raw mut timer;
    add_timer(timer, ms.saturating_mul(1_000_000), &raw mut op, 0);
    schedule();
    remove_timer(timer);
}

// ---- the turns ----

/// A task of this core, which is not in any queue yet.
unsafe fn new_task(c: *mut Core, start: Start) -> *mut Task {
    let Some(stack) = (*c).spare.pop().or_else(|| Stack::new()) else { die("out of memory: too many tasks") };
    let t: *mut Task = raw(size_of::<Task>()).cast();
    t.write(Task { entry: Some(start.entry), argument: start.argument, owner: start.owner, launch: start.launch, later: (*c).all, ..Task::new(stack, c) });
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
/// to count what they have; false if some did not stop.
pub unsafe fn stop(wait: bool) -> bool {
    let others = COUNT.load(Acquire) - 1;
    if !STOPPING.swap(true, SeqCst) {
        for i in 1..=others {
            ring(&*CORES[i].load(Acquire), |_| {});
        }
        let limit = Instant::now() + Duration::from_millis(if wait { 5000 } else { 20 });
        while STOPPED.load(Acquire) < others && Instant::now() < limit {
            std::thread::sleep(Duration::from_micros(50));
        }
    }
    STOPPED.load(Acquire) == others
}

/// The main program has ended: no task runs again.
pub unsafe fn discard(wait: bool) -> End {
    let c = core();
    let others = COUNT.load(Acquire) - 1;
    let mut end = End { tasks: 0, live: 0, running: false };
    if others > 0 {
        end.running = !stop(wait);
        end.tasks += (locked(&QUEUE).len() + locked(&WORK).len()) as i64;
    }
    reap(c);
    for core in CORES.iter().take(others + 1) {
        let c = core.load(Acquire);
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
    (*c).timers.heap = Vec::new();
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
    if several() && (*c).turns % 64 == 0 {
        start_queued(c);
    }
    loop {
        if several() || (*c).outside > 0 {
            read_mail(c);
        }
        if !(*c).timers.heap.is_empty() {
            expire_timers();
        }
        if !(*c).first.is_null() || (several() && start_queued(c)) {
            break;
        }
        (*c).idle.store(true, SeqCst);
        let time = next_deadline().map(|d| Duration::from_nanos((d - now()).max(0) as u64));
        if several() || (*c).outside > 0 {
            sleep_until(c, time);
        } else if (*c).waits.is_null() {
            let Some(time) = time else { deadlock() };
            fogu_flush();
            std::thread::sleep(time);
        } else {
            fogu_flush();
            poll_system(c, time, None);
        }
    }
    if (*c).idle.load(Relaxed) {
        (*c).idle.store(false, SeqCst);
    }
    let (to, from) = ((*c).first, (*c).current);
    (*c).first = (*to).next;
    if (*c).first.is_null() {
        (*c).last = null_mut();
    }
    if to != from {
        switch(c, from, to);
        reap(c);
    }
}

/// The only way from one task to another (`schedule`, `fogu_spawn`). A task in a method that reads a struct
/// which another task is changing (`reading`, see `any::lend`) cannot leave: the one that changes it could
/// run and free what the method reads. Leaving is waiting (a channel, `select`, `sleep`, I/O, a turn) or
/// starting a task, which runs at once; a task that ended has given back what it read.
unsafe fn switch(c: *mut Core, from: *mut Task, to: *mut Task) {
    if (*from).reading > 0 && (*c).finished != from {
        crate::runtime::output::die("a method that reads a struct which another task is changing cannot wait, nor start a task: that task would go on and change what it reads");
    }
    (*c).current = to;
    system::switch(&raw mut (*from).stack, &raw const (*to).stack);
}

fn deadlock() -> ! {
    die("deadlock: all tasks are blocked waiting on channels or tasks")
}

/// Where each task starts, in its own stack.
pub unsafe extern "C" fn body() -> ! {
    let c = core();
    reap(c);
    let t = (*c).current;
    if let Some(entry) = (*t).entry {
        entry((*t).argument);
    }
    (*c).finished = t;
    schedule();
    unreachable!("a task that ended does not run again")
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
    let start = Start::new(entry, argument);
    if (*c).number != 0 {
        // what the whole program shares is only for the first core
        return ring(&*CORES[0].load(Acquire), |inbox| inbox.starts.push(start));
    }
    prepare(c);
    let t = new_task(c, start);
    // as in Fogu 0.8, the new task runs right away, until it waits; the one that started it comes next
    let from = (*c).current;
    if overdue(c) {
        make_ready(c, from);
    } else {
        (*from).next = (*c).first;
        (*c).first = from;
        if (*c).last.is_null() {
            (*c).last = from;
        }
    }
    switch(c, from, t);
    reap(c);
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

/// How many cores there are for `sync.Worker`: those of `FOGU_CORES`, or all.
fn for_workers() -> usize {
    static ALL: OnceLock<usize> = OnceLock::new();
    *ALL.get_or_init(|| match std::env::var_os("FOGU_CORES") {
        Some(_) => wanted(),
        None => std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, MOST),
    })
}

/// A call of a `sync.Worker`, which is free as those of `fogu_spawn_free`. It runs beside the first core, unless
/// the machine or `FOGU_CORES` has only that one.
#[no_mangle]
pub unsafe extern "C" fn fogu_spawn_worker(entry: extern "C" fn(i64), argument: i64) {
    if !several() {
        if for_workers() == 1 {
            return fogu_spawn(entry, argument);
        }
        start_cores(for_workers());
    }
    let mut work = locked(&WORK);
    work.push_back(Start::new(entry, argument));
    WORKING.store(work.len(), SeqCst);
    drop(work);
    ring_one(1);
}

/// Wakes a core that sleeps, from this number on.
unsafe fn ring_one(from: usize) {
    for core in CORES.iter().take(COUNT.load(Acquire)).skip(from) {
        let core = &*core.load(Acquire);
        if core.asleep.load(SeqCst) {
            return ring(core, |_| {});
        }
    }
}

/// Is another core free for what is in the queue? One that sleeps is woken.
unsafe fn left_to_another() -> bool {
    for core in CORES.iter().take(COUNT.load(Acquire)).skip(1) {
        let core = &*core.load(Acquire);
        if core.idle.load(SeqCst) {
            if core.asleep.load(SeqCst) {
                ring(core, |_| {});
            }
            return true;
        }
    }
    false
}

/// Is there a task that has not started, which this core may take?
fn unstarted(number: usize) -> bool {
    QUEUED.load(SeqCst) > 0 || (number != 0 && WORKING.load(SeqCst) > 0)
}

/// A task that uses nothing that the program shares, besides channels: any core may run it.
#[no_mangle]
pub unsafe extern "C" fn fogu_spawn_free(entry: extern "C" fn(i64), argument: i64) {
    if wanted() == 1 {
        // what a worker starts stays out of the first core
        return if (*core()).number != 0 { fogu_spawn_worker(entry, argument) } else { fogu_spawn(entry, argument) };
    }
    if !several() {
        start_cores(wanted());
    }
    let mut queue = locked(&QUEUE);
    queue.push_back(Start::new(entry, argument));
    QUEUED.store(queue.len(), SeqCst);
    drop(queue);
    ring_one(0);
}

unsafe fn start_cores(count: usize) {
    struct Pointer(NonNull<Core>);
    unsafe impl Send for Pointer {}

    let c = core();
    prepare(c);
    for (i, place) in CORES.iter().enumerate().take(count) {
        let core = if i == 0 { c } else { new_core(i) };
        // the first one may have it, and another thread may be using it
        if (*core).bell.is_none() {
            (*core).bell = Bell::new();
        }
        if (*core).bell.is_none() {
            die("could not start the cores");
        }
        place.store(core, Release);
    }
    COUNT.store(count, Release);
    SEVERAL.store(true, SeqCst);
    for i in 1..count {
        let c = Pointer(NonNull::new_unchecked(CORES[i].load(Acquire)));
        let started = std::thread::Builder::new().name(format!("fogu core {i}")).spawn(move || {
            let c = c;
            let c = c.0.as_ptr();
            CORE.set(c);
            unsafe {
                system::watch_stacks(&raw mut (*c).main);
                // the thread itself is not a task: it never has another turn
                schedule();
            }
            unreachable!("no one wakes the thread of a core")
        });
        if started.is_err() {
            die("could not start the cores");
        }
    }
}

/// Starts one of the tasks that wait for a core.
unsafe fn start_queued(c: *mut Core) -> bool {
    if !unstarted((*c).number) {
        return false;
    }
    // a task does not change cores, and `main`, the timers, the signals and the connections wait in the first one:
    // it only takes a task, which may compute for long, when the others have what to do
    if (*c).number == 0 && !STOPPING.load(Relaxed) && left_to_another() {
        std::thread::yield_now();
        return false;
    }
    let mut start = None;
    if (*c).number != 0 && WORKING.load(SeqCst) > 0 {
        let mut work = locked(&WORK);
        start = work.pop_front();
        WORKING.store(work.len(), SeqCst);
    }
    if start.is_none() {
        let mut queue = locked(&QUEUE);
        start = queue.pop_front();
        QUEUED.store(queue.len(), SeqCst);
    }
    let Some(start) = start else { return false };
    let t = new_task(c, start);
    make_ready(c, t);
    true
}

unsafe fn read_mail(c: *mut Core) {
    if STOPPING.load(Relaxed) && (*c).number != 0 {
        if let Some(end) = (*c).end.take() {
            end();
        }
        STOPPED.fetch_add(1, AcqRel);
        loop {
            std::thread::park();
        }
    }
    if !(*c).mail.load(Acquire) {
        return;
    }
    let (woken, starts, closed) = {
        let mut inbox = locked(&(*c).inbox);
        (*c).mail.store(false, Relaxed);
        (std::mem::take(&mut inbox.woken), std::mem::take(&mut inbox.starts), std::mem::take(&mut inbox.closed))
    };
    for t in woken {
        make_ready(c, t as *mut Task);
    }
    closed.into_iter().for_each(|key| wake_here(key));
    for start in starts {
        let t = new_task(c, start);
        make_ready(c, t);
    }
}

/// There is nothing to run here: until another core rings, the system has something, or the time ends.
unsafe fn sleep_until(c: *mut Core, time: Option<Duration>) {
    // an answer from another core often comes right away
    for _ in 0..500 {
        if (*c).mail.load(Acquire) || unstarted((*c).number) {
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
    if time.is_none() && !polls && here.outside == 0 {
        inbox.forever = true;
        FOREVER.fetch_add(1, SeqCst);
    }
    // whoever adds to the queue looks for a core that sleeps after adding
    if !unstarted(here.number) && !STOPPING.load(SeqCst) {
        // a call of a worker that nobody took yet has a core that was woken for it
        if inbox.forever && FOREVER.load(SeqCst) == COUNT.load(Acquire) && WORKING.load(SeqCst) == 0 {
            deadlock();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Each timer is where it says, and none is before the one above it.
    unsafe fn check(t: &Timers) {
        for (i, e) in t.heap.iter().enumerate() {
            assert_eq!((*e.timer).place, i);
            assert!(i == 0 || !e.before(&t.heap[(i - 1) / 2]));
        }
    }

    /// Against a list in order, with many repeated deadlines and timers that leave from any place.
    #[test]
    fn timers() {
        unsafe {
            let mut timers = Timers::EMPTY;
            let mut all: Vec<Timer> = (0..300).map(|_| Timer::NONE).collect();
            let all = all.as_mut_ptr();
            let mut model: Vec<(i64, u64, usize)> = Vec::new();
            let mut seed = 1u64;
            for step in 0..60_000u64 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let i = (seed >> 33) as usize % 300;
                let t = all.add(i);
                if (*t).place == Timer::OUT && (seed >> 20) % 3 > 0 {
                    let deadline = (seed >> 45) as i64 % 40;
                    timers.add(deadline, t);
                    model.push((deadline, step, i));
                } else if (seed >> 25) % 4 == 0 && !model.is_empty() {
                    let first = *model.iter().min().unwrap();
                    assert_eq!(timers.heap[0].timer, all.add(first.2));
                    timers.remove(all.add(first.2));
                    model.retain(|m| *m != first);
                } else {
                    timers.remove(t); // also when it is not there
                    model.retain(|m| m.2 != i);
                }
                assert_eq!(timers.heap.len(), model.len());
                check(&timers);
            }
            model.sort();
            for (_, _, i) in model {
                assert_eq!(timers.heap[0].timer, all.add(i));
                timers.remove(all.add(i));
            }
            assert!(timers.heap.is_empty());
        }
    }
}
