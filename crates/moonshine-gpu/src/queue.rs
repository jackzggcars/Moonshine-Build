//! Command queues. Submitted lists run on the host GPU and are waited for,
//! so fence signals complete at once.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::object::{self, E_INVALIDARG, HRESULT, Iid, Object, QUEUE, S_OK, Table, This, guid};
use crate::resource::PAGEABLE_IIDS;

const QUEUE_IIDS: [Iid; 4] = [
    guid(
        0x0ec870a6,
        0x5d7e,
        0x4c22,
        [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed],
    ),
    PAGEABLE_IIDS[0],
    PAGEABLE_IIDS[1],
    PAGEABLE_IIDS[2],
];

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct QueueDesc {
    kind: u32,
    priority: i32,
    flags: u32,
    nodes: u32,
}

static NEXT_PIX_OWNER: AtomicU64 = AtomicU64::new(1);

fn next_pix_owner() -> u64 {
    NEXT_PIX_OWNER.fetch_add(1, Ordering::Relaxed)
}

/// The title reads the list type right after the header.
#[repr(C)]
struct Queue {
    object: Object,
    kind: u32,
    desc: QueueDesc,
    /// What the queue was given after a wait for a fence that had not been
    /// reached, in order; it runs when the fence gets there.
    held: std::sync::Mutex<Vec<Held>>,
    /// Unique ID of this title queue so shared host queues can unwind and
    /// re-open scopes safely across interleaved `BeginEvent` / `EndEvent`
    /// and queue drops.
    pix_owner: u64,
    /// Set once [`crate::pix::QueueEventStack`] holds tracked scope or
    /// rejected-overflow state for this queue on its host queue.
    pix_active: AtomicBool,
}
const _: () = assert!(std::mem::offset_of!(Queue, kind) == 0x10);

impl Queue {
    fn record_pix_begin(&self, begin: impl FnOnce(u64) -> crate::pix::BeginOutcome) {
        if begin(self.pix_owner).is_tracked() {
            self.pix_active.store(true, Ordering::Release);
        }
    }

    fn record_pix_end(&self, end: impl FnOnce(u64)) {
        if self.pix_active.load(Ordering::Acquire) {
            end(self.pix_owner);
        }
    }

    fn drop_pix_owner(&mut self, drop_owner: impl FnOnce(u64, u32)) {
        if std::mem::replace(self.pix_active.get_mut(), false) {
            drop_owner(self.pix_owner, self.kind);
        }
    }

    fn drop_pix_with_cell(&mut self, cell: &std::sync::OnceLock<Option<crate::host::Host>>) {
        self.drop_pix_owner(|owner, kind| {
            if let Some(host) = crate::host::initialized(cell) {
                host.queue_pix_drop_owner(kind, owner);
            }
        });
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        // Submissions it still held go unsent: no longer counted as held.
        let held = self.held.get_mut().unwrap_or_else(|e| e.into_inner());
        for _ in held.iter().filter(|h| matches!(h, Held::Run(..))) {
            crate::host::held_run_sent();
        }
        self.drop_pix_with_cell(crate::host::host_cell());
    }
}

/// One queued PIX operation on a waiting title queue.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PixOp {
    SetMarker(String),
    BeginEvent(String),
    EndEvent,
}

/// One thing a waiting queue holds back.
enum Held {
    /// The queue waits for the fence to reach the value.
    Wait(crate::fence::FenceRef, u64),
    /// A list of the next submission waits for a memory value.
    Value(crate::list::ValueWait),
    /// A submission: the lists' host sides, taken from the title's lists
    /// (which it may reset meanwhile), and the order they run in; and per
    /// host queue (`crate::queues`) the fence value from which the card has
    /// run what came before the bottom-of-pipe write that met a wait before
    /// it ([`value_met`]; 0: none).
    Run(Vec<crate::list::Detached>, Vec<usize>, [u64; 2]),
    /// A signal of the queue's, due after what it holds before it.
    Signal(crate::fence::FenceRef, u64),
    /// A PIX marker/event operation ordered behind held waits/submissions.
    Pix(PixOp),
    /// In the place of the submission at the front while a pass sends it
    /// with the queue's `held` lock let go ([`drain_held_with`]): the queue
    /// still holds something, so a signal, a wait or a submission the title
    /// gives it meanwhile goes behind the one being sent, without waiting
    /// for the pass to prepare it.
    Sending,
}

/// The queues that hold something (their addresses). A queue is taken off
/// it and freed with this lock and [`RELEASING`] held ([`release`]): who
/// reads a queue through it holds one of the two.
static WAITING: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

/// One pass of [`release_held`] at a time. It keeps a queue's own
/// submissions in order: a pass sends the one at a queue's front with the
/// queue's `held` lock let go ([`Held::Sending`] in its place), and a second
/// pass could otherwise send the one behind it first. It also orders the
/// pass's last word, [`STANDS_AT_VALUE`]: each pass says whether a queue
/// is left standing at an unmet memory value, and with two passes at once
/// an older pass's "no" could land after a newer pass's "yes", and the
/// watcher ([`watch_values`]) would sleep while a queue stands at the gate.
/// It is held for the whole pass, waits for the card included, and is not
/// narrowed: every wait for the card inside a pass is also under the host's
/// submission lock (a submission sent or waited for, a settle for a value
/// wait), which any caller that could send work needs as well, so a
/// narrower lock would free no one to send. It also keeps a queue from
/// being freed while a pass reads it from its copy of [`WAITING`]
/// ([`release`]).
static RELEASING: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Set when a speculative `release_held(false, _)` sees `RELEASING` busy and
/// returns without blocking; the current holder re-checks after its pass.
static RECHECK: AtomicBool = AtomicBool::new(false);

/// Who waits to take [`RELEASING`] ([`RELEASE_WAITED`]'s places).
#[derive(Clone, Copy)]
pub(crate) enum Releaser {
    /// The title's queue calls: a submission, a wait, the release of a
    /// queue.
    Queue = 0,
    /// The title's present.
    Present = 1,
    /// A fence set at once by a signal (`crate::fence`): the title's
    /// signal on the fence, or a queue's that nothing holds back.
    Fence = 2,
    /// The thread that looks at the queues after a landing
    /// (`crate::host`).
    Helper = 3,
    /// The thread that watches the memory value a queue stands at
    /// ([`watch_values`]).
    Watcher = 4,
}

/// Since the last frame-rate line: microseconds spent waiting to take
/// [`RELEASING`], by [`Releaser`].
static RELEASE_WAITED: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// [`RELEASING`], taken for `by`, its wait counted.
fn releasing(by: Releaser) -> std::sync::MutexGuard<'static, ()> {
    let waiting = std::time::Instant::now();
    let one = lock(&RELEASING);
    RELEASE_WAITED[by as usize].fetch_add(waiting.elapsed().as_micros() as u64, Ordering::Relaxed);
    one
}

/// For the frame-rate line: [`RELEASE_WAITED`] since the last one, and
/// zeroed.
pub(crate) fn release_waited() -> [u64; 5] {
    RELEASE_WAITED.each_ref().map(|w| w.swap(0, Ordering::Relaxed))
}

/// Whether a queue stands at a wait for a memory value that is not met
/// ([`release_held`] says so each time it has looked), and the word for the
/// thread that watches such memory ([`watch_values`]).
static STANDS_AT_VALUE: (std::sync::Mutex<bool>, std::sync::Condvar) =
    (std::sync::Mutex::new(false), std::sync::Condvar::new());

/// How often the memory of a value wait a queue stands at is read.
const VALUE_WATCH: std::time::Duration = std::time::Duration::from_micros(100);

/// The thread that reads the memory value a queue stands at, while one
/// does, and has the queues looked at once it is met.
///
/// A queue's wait for a memory value is the card's on the console: the
/// card goes on when the value is there, whoever stored it. The title
/// stores one such value with its CPU, with no call of ours behind the
/// store: its CPU gate word, by a job that nothing on its CPU waits for.
/// Everything else that
/// looks at the queues is a call of the title's or a landing of ours
/// ([`release_held`]'s callers), and the title need not make one: its
/// render thread, in a synchronous texture read-back, submits and then
/// spins on its fence's memory, the signal of which the queue holds behind
/// the gate's wait. With the store after the last look, no frame followed
/// (five runs, the first frame of the world at a cap of
/// 60).
fn watch_values() {
    crate::host::frame_thread();
    loop {
        {
            let mut stands = lock(&STANDS_AT_VALUE.0);
            while !*stands {
                let _noted = crate::stall::doing(crate::stall::Doing::Idle, 0);
                stands = STANDS_AT_VALUE.1.wait(stands).unwrap_or_else(|e| e.into_inner());
            }
        }
        std::thread::sleep(VALUE_WATCH);
        // Without a wait for a lock a looker holds: it looks itself.
        let met = WAITING.try_lock().is_ok_and(|waiting| {
            waiting.iter().any(|&q| {
                // SAFETY: a live queue: one is freed and taken off the list with the list locked ([`release`]).
                let held = unsafe { &(*(q as *const Queue)).held };
                held.try_lock().is_ok_and(|held| matches!(held.first(), Some(Held::Value(wait)) if wait.met()))
            })
        });
        if met {
            static SEEN: AtomicU64 = AtomicU64::new(0);
            let seen = SEEN.fetch_add(1, Ordering::Relaxed) + 1;
            if seen <= 4 || seen.is_power_of_two() {
                tracing::debug!(
                    times = seen,
                    "queues: a memory value a queue stood at was stored with no call behind it; the queues are looked at"
                );
            }
            release_held(false, Releaser::Watcher);
        }
    }
}

/// Says whether a queue stands at an unmet wait for a memory value
/// ([`STANDS_AT_VALUE`]), and starts the thread that watches for it.
fn stands_at_value(stands: bool) {
    let mut now = lock(&STANDS_AT_VALUE.0);
    if *now == stands {
        return;
    }
    *now = stands;
    drop(now);
    if stands {
        static WATCHER: std::sync::Once = std::sync::Once::new();
        WATCHER.call_once(|| {
            if let Err(e) = std::thread::Builder::new().name("moonshine-value-wait".into()).spawn(watch_values) {
                tracing::warn!(error = %e, "queues: no thread to watch the memory values they wait for");
            }
        });
        STANDS_AT_VALUE.1.notify_one();
    }
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

// Queues wait for fences, and a list is cut into host lists at its waits
// for memory values (`crate::list::cut`): a queue runs a submission part by
// part ([`submit_cut`]), standing at each wait until the value is in
// memory, with everything recorded before the wait run and its
// bottom-of-pipe writes done, as on the console.
//
// Holding a submission whole made the title's queues wait for each other:
// a graphics submission was held for a value a compute list writes, and
// that compute list for a value an earlier list of the same graphics
// submission writes. Nothing moved until the present forced it, and the
// title reached its present only after waiting about 2.5 s, every frame
// (four runs: 2.4-2.9 s from the last submission to the present call,
// 13-32 ms before waits were honoured; the frame's main graphics
// submissions, 88 lists, ran forced, the compute lists before them).
// Held list by list a wait still held its whole list: the title's lists
// are chains of jobs, each behind a wait for a value another queue's list
// writes in the middle of its own chain (one frame: a compute
// list of 433 commands with 13 waits; graphics lists of the form "341
// dispatches, wait, draws"), so two lists each waited for a write behind
// the other's wait and only the present moved them, in the wrong order.
//
// A present runs what queues still hold: a wait is not kept across frames.

/// A submission to a queue whose lists are cut at their waits.
/// The lists before the first one that waits run at once if the queue
/// holds nothing; the rest goes behind what the queue holds, part by part
/// (`crate::list::detach_parts`): the waits of a part, then its host
/// lists. [`release_held`] runs the queue's line as far as the values are
/// there, now and whenever a submission has run.
/// `MOONSHINE_ASYNC_SUBMIT`: `1`/`on`/`true`/`yes` always, `0`/`off`/`false`/`no`
/// never, and by default (`play`) only in play ([`play_second`]): two runs
/// with it on from the start lost the device while loading, cause not yet
/// found. Only with submissions sent ahead (`crate::host::late`). The title's
/// submissions are given to their queue as held parts ([`Held::Run`]) and
/// prepared and sent by a thread of ours ([`submit_worker`]) in the order
/// given, behind the queue's waits and ahead of its signals, as a queue
/// that waits for a fence holds them already. The title's
/// `ExecuteCommandLists` returns at once, so its thread records on while
/// the last submission is prepared (up to 13 ms of a frame in the city).
/// Its fences are reached as before: a signal after a held submission is
/// held behind it, and set when the card has run it. The console's card
/// reads memory when it runs a list, not at the submission, so what a
/// submission reads may be taken from title memory any time before its
/// fence is reached, as it is here.
pub(crate) fn async_submit() -> bool {
    match async_mode() {
        ASYNC_OFF => false,
        ASYNC_ON => crate::host::late(),
        _ => PLAYING.load(Ordering::Relaxed) && crate::host::late(),
    }
}

/// [`async_submit`]'s mode: [`ASYNC_PLAY`], [`ASYNC_ON`] or [`ASYNC_OFF`]
/// (`MOONSHINE_ASYNC_SUBMIT` at the first read, then the menu's).
fn async_mode() -> u8 {
    let mode = ASYNC.load(Ordering::Relaxed);
    if mode != ASYNC_UNREAD {
        return mode;
    }
    let asked = async_mode_of(std::env::var("MOONSHINE_ASYNC_SUBMIT").ok().as_deref());
    tracing::info!(
        mode = ["", "off", "on", "in play"][usize::from(asked)],
        late = crate::host::late(),
        "queues: the title's submissions are prepared and sent by a thread of ours, the title's call returning at once \
         (MOONSHINE_ASYNC_SUBMIT=1: always; 0: never; by default only in play, not while loading)"
    );
    let _ = ASYNC.compare_exchange(ASYNC_UNREAD, asked, Ordering::Relaxed, Ordering::Relaxed);
    ASYNC.load(Ordering::Relaxed)
}

fn async_mode_of(value: Option<&str>) -> u8 {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "on" | "true" | "yes") => ASYNC_ON,
        Some("0" | "off" | "false" | "no") => ASYNC_OFF,
        _ => ASYNC_PLAY,
    }
}

/// With [`ASYNC_PLAY`]: the title is in play now ([`play_second`]).
static PLAYING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Seconds in a row of play so far, in milliseconds ([`play_second`]).
static PLAY_MS: AtomicU64 = AtomicU64::new(0);

/// Draws a frame from which a stretch counts as play (a menu or a loading
/// screen draws tens; the city thousands).
const PLAY_DRAWS: f64 = 1000.0;
/// Under this many draws a frame: a load or a menu, never play.
const LOAD_DRAWS: f64 = 300.0;
/// Play this long in a row before submissions go to our thread.
const PLAY_AFTER_MS: u64 = 10_000;

/// Whether `secs` more of frames with `draws` a frame, after `so_far_ms` of
/// play in a row, make play (`in_world`: the title's render phases are built
/// and settled, its menu's hold over); and the play in a row after them.
fn play_step(so_far_ms: u64, draws: f64, secs: f64, in_world: bool) -> (bool, u64) {
    if !in_world || draws < LOAD_DRAWS {
        return (false, 0);
    }
    let ms = if draws >= PLAY_DRAWS { so_far_ms + (secs * 1000.0) as u64 } else { so_far_ms };
    (ms >= PLAY_AFTER_MS, ms)
}

/// The frame line's figures (`crate::host`): `secs` of frames with `draws`
/// a frame. With [`ASYNC_PLAY`], submissions go to our thread once the
/// title has drawn as in play for [`PLAY_AFTER_MS`] after its world was
/// built, and back to the title's thread at the first stretch that draws
/// as a load or a menu.
pub(crate) fn play_second(draws: f64, secs: f64) {
    if async_mode() != ASYNC_PLAY {
        return;
    }
    let in_world = crate::pipeline::in_world();
    let (playing, ms) = play_step(PLAY_MS.load(Ordering::Relaxed), draws, secs, in_world);
    PLAY_MS.store(ms, Ordering::Relaxed);
    if PLAYING.swap(playing, Ordering::Relaxed) != playing {
        tracing::info!(
            playing,
            draws = format_args!("{draws:.0}"),
            "queues: {}",
            if playing {
                "in play: the title's submissions are prepared and sent by a thread of ours"
            } else {
                "a load or a menu: the title's thread prepares its submissions again"
            }
        );
        wake_submit_worker();
    }
}

/// [`async_submit`]'s mode for the menu: 0 in play, 1 on, 2 off.
pub fn async_submit_mode() -> usize {
    match async_mode() {
        ASYNC_ON => 1,
        ASYNC_OFF => 2,
        _ => 0,
    }
}

/// [`async_submit`]'s state: not read yet, off, on.
static ASYNC: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(ASYNC_UNREAD);
const ASYNC_UNREAD: u8 = 0;
const ASYNC_OFF: u8 = 1;
const ASYNC_ON: u8 = 2;
const ASYNC_PLAY: u8 = 3;

/// [`async_submit`] switched while the title runs (the menu: 0 in play, 1
/// on, 2 off). Turned off, what the queues still hold is sent by our thread
/// as before; from then on the title's thread prepares its submissions
/// itself.
pub fn set_async_submit(mode: usize) {
    let _ = async_mode();
    let mode = [ASYNC_PLAY, ASYNC_ON, ASYNC_OFF][mode.min(2)];
    ASYNC.store(mode, Ordering::Relaxed);
    tracing::info!(mode = ["", "off", "on", "in play"][usize::from(mode)], "queues: the title's submissions prepared by a thread of ours, switched in the menu");
    wake_submit_worker();
}

/// Work for [`submit_worker`]: set when a queue was given a submission.
static SUBMIT_WORK: std::sync::Mutex<bool> = std::sync::Mutex::new(false);
static SUBMIT_WORK_CV: std::sync::Condvar = std::sync::Condvar::new();

/// Tells [`submit_worker`] that a queue holds a submission (started once).
fn wake_submit_worker() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        if let Err(e) = std::thread::Builder::new().name("moonshine-submit".into()).spawn(submit_worker) {
            tracing::warn!(error = %e, "queues: no thread to send the title's submissions; they go at its next present");
        }
    });
    *lock(&SUBMIT_WORK) = true;
    SUBMIT_WORK_CV.notify_one();
}

/// Sends what the queues hold as far as their fences allow, each time a
/// queue is given a submission ([`async_submit`]).
fn submit_worker() {
    moonshine_tracy::title_thread_name("moonshine: submits");
    loop {
        {
            let mut work = lock(&SUBMIT_WORK);
            while !*work {
                work = SUBMIT_WORK_CV.wait(work).unwrap_or_else(|e| e.into_inner());
            }
            *work = false;
        }
        release_held(false, Releaser::Helper);
    }
}

fn submit_cut(this: This, lists: &[This]) {
    let Some(host) = crate::host::host() else {
        return;
    };
    let asynchronous = async_submit();
    let first = if asynchronous {
        0
    } else if lock(&queue(this).held).is_empty() {
        lists
            .iter()
            .position(|&l| crate::list::cut_list(l))
            .unwrap_or(lists.len())
    } else {
        0
    };
    #[cfg(feature = "diagnostics")]
    crate::capture::op(this as usize, || {
        let named: Vec<String> = lists
            .iter()
            .map(|&l| match crate::list::host_list(l) {
                Some(h) => format!("{:#x}", std::ptr::from_ref(h) as usize),
                None => format!("title {l:?}"),
            })
            .collect();
        format!(
            "SUBMIT queue kind {:?} held {} lists {named:?} (the first {first} run at once, the rest part by part)",
            Some(queue(this).kind),
            first < lists.len()
        )
    });
    if first > 0 && crate::host::late() {
        // A large submission goes in up to three groups, each sent to the
        // card as soon as it is prepared, so the card starts on the first
        // while the rest are prepared (`crate::host::sendprep`).
        if !crate::host::sendprep::execute(host, &lists[..first], crate::queues::for_kind(queue(this).kind)) {
            // Sent to the card and not waited for: their host sides are taken
            // from the title's lists (which it may reset before they have run)
            // and come back, with their tables' slots, when they are settled.
            let (taken, order) = crate::list::detach(&lists[..first]);
            host.execute_late(taken, order, crate::queues::for_kind(queue(this).kind), [0; 2]);
        }
    } else if first > 0 {
        let now: Vec<_> = lists[..first]
            .iter()
            .flat_map(|&l| crate::list::host_lists_of(l))
            .collect();
        host.execute(&now);
        // They have run: their descriptor tables' slots are free again, as
        // on the path without cuts ([`execute`]). This path replaced that
        // one without the call, so the lists that run at once kept their
        // slots until the title's reset and the ring ran out as before
        // (one run: 3,143 of 15,942 tables refused in one frame).
        crate::list::tables_done(&lists[..first]);
    }
    // An upscaler dispatch among them is the one the next present's frame
    // generation goes by, whether its list runs now or is held at a wait:
    // the present runs what the queues still hold before it shows anything.
    crate::dlssfg::submitted(lists);
    if first < lists.len() {
        let parts = crate::list::detach_parts(&lists[first..]);
        static SEEN: AtomicU64 = AtomicU64::new(0);
        if SEEN.fetch_add(1, Ordering::Relaxed) < 8 {
            tracing::debug!(
                kind = queue(this).kind,
                lists = lists.len(),
                run_at_once = first,
                parts = parts.len(),
                waits = parts.iter().map(|p| p.0.len()).sum::<usize>(),
                "queues: a submission is given to its queue part by part (its lists wait for memory values)"
            );
        }
        {
            let mut held = lock(&queue(this).held);
            for (waits, taken, order) in parts {
                held.extend(waits.into_iter().map(Held::Value));
                crate::host::held_run_added();
                held.push(Held::Run(taken, order, [0; 2]));
            }
        }
        let mut waiting = lock(&WAITING);
        if !waiting.contains(&(this as usize)) {
            waiting.push(this as usize);
        }
    }
    if asynchronous {
        // Prepared and sent by our thread ([`submit_worker`]).
        wake_submit_worker();
        return;
    }
    // What ran may be what another queue waits for, and what was just
    // given to the queue may be free to run already.
    release_held(false, Releaser::Queue);
}

/// Adds `what()` to what the queue holds, if it holds anything (it waits
/// for a fence): whether it was added.
fn hold(this: This, what: impl FnOnce() -> Held) -> bool {
    if this.is_null() {
        return false;
    }
    let mut held = lock(&queue(this).held);
    if held.is_empty() {
        return false;
    }
    held.push(what());
    true
}

fn drain_held(all: bool) {
    drain_held_with(all, emit_pix_op);
}

fn drain_held_with(all: bool, mut on_pix: impl FnMut(&Queue, PixOp)) {
    // Whether a queue is left standing at a memory value: the last pass
    // over the queues says (it moves nothing).
    let mut at_value;
    loop {
        at_value = false;
        let queues = lock(&WAITING).clone();
        let mut moved = false;
        for q in queues {
            // SAFETY: a live queue: one is freed and taken off the list
            // only with `RELEASING` held, which this pass holds
            // ([`release`]).
            let held_lock = unsafe { &(*(q as *const Queue)).held };
            let mut held = lock(held_lock);
            loop {
                let met = match held.first() {
                    None => break,
                    // Being sent by another pass (not while passes take
                    // [`RELEASING`] one at a time): what is behind it waits.
                    Some(Held::Sending) => break,
                    Some(Held::Wait(fence, value))
                        if !all && crate::fence::value(fence.as_this()) < *value =>
                    {
                        break;
                    }
                    Some(Held::Value(wait)) => match value_met(wait) {
                        None if !all => {
                            at_value = true;
                            break;
                        }
                        met => met,
                    },
                    Some(_) => None,
                };
                // A submission is sent with the lock let go (`Held::Sending`
                // keeps its place): its preparing takes milliseconds, and the
                // title's queue calls (`ExecuteCommandLists`, `Signal`) take
                // the lock to add to the queue. With the submissions sent by
                // our thread ([`async_submit`]) they waited for each one to
                // be prepared (one run: 2 ms a submission, 0.5 ms a signal,
                // 13 to 22 ms a frame of the title's thread in those calls).
                let front = if matches!(held.first(), Some(Held::Run(..))) {
                    std::mem::replace(&mut held[0], Held::Sending)
                } else {
                    held.remove(0)
                };
                match front {
                    Held::Sending => unreachable!("stopped at above"),
                    Held::Wait(..) => {}
                    Held::Value(wait) => {
                        // The part behind the wait goes behind the write
                        // that meets it, on whichever host queue.
                        if let Some(after) = met
                            && let Some(Held::Run(_, _, behind)) = held.iter_mut().find(|h| matches!(h, Held::Run(..)))
                        {
                            for (b, a) in behind.iter_mut().zip(after) {
                                *b = (*b).max(a);
                            }
                        }
                        // Passed at a present without being met: what the
                        // queue stood at.
                        if all && met.is_none() {
                            static SEEN: AtomicU64 = AtomicU64::new(0);
                            if SEEN.fetch_add(1, Ordering::Relaxed) < 16 {
                                tracing::warn!(
                                    queue = format_args!("{q:#x}"),
                                    ?wait,
                                    "queues: a wait for a memory value was not met at a present; the queue runs on"
                                );
                            }
                        }
                    }
                    Held::Run(lists, order, after) => {
                        // Diagnostics: the fed heap's check names the
                        // lists a released part (`crate::heapfeed::Released`).
                        #[cfg(feature = "diagnostics")]
                        let _released = crate::heapfeed::Released::part();
                        #[cfg(feature = "diagnostics")]
                        crate::capture::op(q, || {
                            format!(
                                "RUN held submission of {} lists (forced {all})",
                                order.len()
                            )
                        });
                        // Diagnostics: the part behind this one stands at
                        // waits that are met already, so the two could have
                        // been one host submission (one wait for the card,
                        // each range shaders write compared once).
                        #[cfg(feature = "diagnostics")]
                        {
                            // Behind `Held::Sending`, this one's place.
                            let waits = held.iter().skip(1).take_while(|h| matches!(h, Held::Value(_))).count();
                            if waits > 0
                                && matches!(held.get(1 + waits), Some(Held::Run(..)))
                                && held[1..=waits].iter().all(|h| matches!(h, Held::Value(w) if w.met()))
                            {
                                crate::copystat::add(crate::copystat::C::PartsTogether, 1);
                            }
                        }
                        drop(held);
                        if crate::host::late()
                            && let Some(host) = crate::host::host()
                        {
                            // Not waited for: the host keeps the lists
                            // until they are settled.
                            // SAFETY: a live queue, as above.
                            let kind = unsafe { (*(q as *const Queue)).kind };
                            host.execute_late(lists, order, crate::queues::for_kind(kind), after);
                        } else {
                            let _ = after;
                            let ran = {
                                let runs: Vec<&crate::host::HostList> =
                                    order.iter().map(|&i| lists[i].host()).collect();
                                match crate::host::host() {
                                    Some(host) => {
                                        host.execute(&runs);
                                        true
                                    }
                                    None => false,
                                }
                            };
                            // They have run: their host lists are used again.
                            if ran {
                                crate::list::recycle(lists, &order);
                            }
                        }
                        held = lock(held_lock);
                        debug_assert!(matches!(held.first(), Some(Held::Sending)));
                        held.remove(0);
                        // Sent: what was retired meanwhile can be stamped behind it.
                        crate::host::held_run_sent();
                        if all {
                            #[cfg(feature = "diagnostics")]
                            crate::copystat::add(crate::copystat::C::Forced, 1);
                            static ONCE: AtomicBool = AtomicBool::new(false);
                            if !ONCE.swap(true, Ordering::Relaxed) {
                                tracing::warn!(
                                    "queues: a queue still held a submission at a present; its fence was not reached"
                                );
                            }
                        }
                    }
                    // Behind what was sent to the card and not waited
                    // for, if anything was.
                    Held::Signal(fence, value) => {
                        if !crate::host::late_signal(fence.as_this(), value) {
                            crate::fence::set(fence.as_this(), value);
                        }
                    }
                    Held::Pix(op) => {
                        // SAFETY: `q` is a live `Queue` kept alive while `drain_held` runs.
                        let q_ref = unsafe { &*(q as *const Queue) };
                        on_pix(q_ref, op);
                    }
                }
                moved = true;
            }
            if held.is_empty() {
                lock(&WAITING).retain(|&w| w != q);
            }
        }
        if !moved {
            break;
        }
    }
    stands_at_value(at_value);
}

/// Runs what waiting queues hold as far as their fences have been reached
/// (`all`: all of it), each queue's in the order it was given. Called
/// where a fence may have moved: after a signal and after a submission (a
/// list's bottom-of-pipe write may be into a fence), never from inside
/// one. `by` says who calls, for the count of waits to take
/// [`RELEASING`].
pub(crate) fn release_held(all: bool, by: Releaser) {
    if lock(&WAITING).is_empty() {
        return;
    }
    let opt = crate::perf_flags::opt_release_held();
    let _zones = crate::submitzones::enter(crate::submitzones::Place::Release);
    // Only speculative queue/helper/watcher passes may return on contention;
    // fence signals stay synchronous so a rapid fence rewind cannot hide an
    // intermediate signal value, and present drains synchronously.
    let mut guard = if opt && !all && !matches!(by, Releaser::Fence | Releaser::Present) {
        RECHECK.store(true, Ordering::SeqCst);
        match RELEASING.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        }
    } else {
        releasing(by)
    };
    loop {
        RECHECK.store(false, Ordering::SeqCst);
        drain_held(all);
        drop(guard);
        if !crate::perf_flags::opt_release_held() || !RECHECK.load(Ordering::SeqCst) {
            break;
        }
        guard = match RELEASING.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => break,
        };
    }
}

/// At a present: runs the normal pass (when `late`) and then the forced pass
/// under a single `RELEASING` guard so a ready producer is always submitted
/// before any consumer is forced past an unmet wait.
fn release_held_at_present(late: bool) {
    if lock(&WAITING).is_empty() {
        return;
    }
    let _zones = crate::submitzones::enter(crate::submitzones::Place::Release);
    let guard = releasing(Releaser::Present);
    RECHECK.store(false, Ordering::SeqCst);
    if late {
        drain_held(false);
    }
    drain_held(true);
    drop(guard);
    if crate::perf_flags::opt_release_held() && RECHECK.load(Ordering::SeqCst) {
        release_held(false, Releaser::Present);
    }
}

/// What each waiting queue holds, for the stall report (`crate::stall`):
/// its kind, what it stands at with the value there now, and what is
/// behind that. A title thread that waits for a fence a queue holds a
/// signal of, before the present that would run the queue on, waits for
/// good (the title's synchronous texture read-back does, in three runs).
/// Looks without waiting: a lock found held is said.
pub(crate) fn held_report() -> Vec<String> {
    let Ok(waiting) = WAITING.try_lock() else {
        return vec!["queues: the list of waiting queues is locked".into()];
    };
    let mut lines = Vec::new();
    for &q in waiting.iter() {
        // SAFETY: a live queue: one is freed and taken off the list with the list locked ([`release`]).
        let queue = unsafe { &*(q as *const Queue) };
        let Ok(held) = queue.held.try_lock() else {
            lines.push(format!("queue {q:#x} kind {}: what it holds is locked", queue.kind));
            continue;
        };
        let stands = match held.first() {
            None => "nothing".to_string(),
            Some(Held::Wait(fence, value)) => {
                format!(
                    "a wait for the fence {:#x} to reach {value} (now {})",
                    fence.addr(),
                    crate::fence::value(fence.as_this())
                )
            }
            Some(Held::Value(wait)) => format!("{wait:?} (in memory now: {:?})", wait.now()),
            Some(Held::Run(_, order, _)) => format!("a submission of {} lists", order.len()),
            Some(Held::Sending) => "a submission being sent".to_string(),
            Some(Held::Signal(fence, value)) => format!("a signal of the fence {:#x} to {value}", fence.addr()),
            Some(Held::Pix(op)) => match op {
                PixOp::SetMarker(name) => format!("a PIX marker ({name})"),
                PixOp::BeginEvent(name) => format!("a PIX event ({name})"),
                PixOp::EndEvent => "a PIX event end".to_string(),
            },
        };
        let count = |f: fn(&Held) -> bool| held.iter().filter(|h| f(h)).count();
        let signals: Vec<String> = held
            .iter()
            .filter_map(|h| match h {
                Held::Signal(fence, value) => {
                    Some(format!("{:#x} to {value} (now {})", fence.addr(), crate::fence::value(fence.as_this())))
                }
                _ => None,
            })
            .take(4)
            .collect();
        lines.push(format!(
            "queue {q:#x} kind {} stands at {stands}; behind it {} fence waits, {} value waits, {} submissions, {} signals {signals:?}",
            queue.kind,
            count(|h| matches!(h, Held::Wait(..))),
            count(|h| matches!(h, Held::Value(_))),
            count(|h| matches!(h, Held::Run(..))),
            count(|h| matches!(h, Held::Signal(..))),
        ));
    }
    lines
}

/// Whether a queue may pass `wait`: memory holds the value, or, with
/// submissions sent to the card without a wait (`crate::host::late`), it
/// will once those in the air have run. If it may, per host queue the
/// fence value from which the card has run what came before the
/// bottom-of-pipe write that meets it (0: none), which the part behind the
/// wait goes behind.
fn value_met(wait: &crate::list::ValueWait) -> Option<[u64; 2]> {
    if wait.met() {
        return Some([0; 2]);
    }
    if crate::host::late() { crate::host::late_met(wait) } else { None }
}

fn queue<'a>(this: This) -> &'a Queue {
    // SAFETY: called from queue methods only.
    unsafe { &*this.cast::<Queue>() }
}

pub(crate) extern "system" fn create(
    _: This,
    desc: *const QueueDesc,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(&desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    tracing::debug!(?desc, "queues: command queue made");
    let queue = Box::new(Queue {
        object: if crate::device::newer() {
            Object::new(&NEWER_FUNCTIONS)
        } else {
            Object::new(&FUNCTIONS)
        },
        kind: desc.kind,
        desc,
        held: Default::default(),
        pix_owner: next_pix_owner(),
        pix_active: AtomicBool::new(false),
    });
    object::hand_out(QUEUE, queue, iid, &QUEUE_IIDS, out)
}

/// The console's queue description: an engine or pipe and a queue on it
/// in place of PC's priority and node mask.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct QueueDescX {
    kind: u32,
    flags: u32,
    engine_or_pipe: u32,
    queue: u32,
}

/// Device method `CreateCommandQueueX`. The host picks engines itself, so
/// the queue is created as on PC.
pub(crate) extern "system" fn create_x(
    this: This,
    desc: *const QueueDescX,
    iid: *const Iid,
    out: *mut This,
) -> HRESULT {
    // SAFETY: the title passes a description (null is tolerated).
    let Some(&x) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    tracing::debug!(desc = ?x, "queues: console command queue made");
    let desc = QueueDesc {
        kind: x.kind,
        priority: 0,
        flags: x.flags,
        nodes: 1,
    };
    create(this, &desc, iid, out)
}

extern "system" fn query(this: This, iid: *const Iid, out: *mut This) -> HRESULT {
    object::answer(
        QUEUE,
        iid,
        object::is(iid, &QUEUE_IIDS).then_some(this),
        out,
    )
}
/// The title's release of a queue reference. The last one frees the queue,
/// which may still be in [`WAITING`]; whoever reads a queue through that
/// list holds [`RELEASING`] (a pass of [`release_held`], from its copy of
/// the list to its end) or the list's own lock (the memory value watcher,
/// the stall report). So the last release takes both, in a pass's order,
/// takes the queue off the list and frees it before either is let go: no
/// one finds it there freed. A release that leaves a reference takes
/// neither.
extern "system" fn release(this: This) -> u32 {
    let mut held_releasing = false;
    let count = object::release_boxed_held::<Queue, _>(this, || {
        let one = releasing(Releaser::Queue);
        held_releasing = true;
        let mut waiting = lock(&WAITING);
        waiting.retain(|&q| q != this as usize);
        (one, waiting)
    });
    // Hand off any speculative rescan that saw `RELEASING` busy while this
    // queue was being destroyed.
    if held_releasing && RECHECK.load(Ordering::SeqCst) {
        release_held(false, Releaser::Queue);
    }
    count
}

/// Runs the lists' host lists and waits for them (decision 0007). A queue
/// that waits for a fence keeps them until the fence is reached.
extern "system" fn execute(this: This, count: u32, lists: *const This) {
    if lists.is_null() {
        return;
    }
    let _timed = crate::framewaits::call(crate::framewaits::Call::Execute);
    if let Some(host) = crate::host::host() {
        // SAFETY: the title passes `count` lists.
        let lists = unsafe { std::slice::from_raw_parts(lists, count as usize) };
        moonshine_tracy::title_thread_name("title: submits");
        let _zones = crate::submitzones::enter(crate::submitzones::Place::Queue);
        // Lists whose calls are written down: the lists of ours made from them
        // (their translation waited for here).
        let made;
        let lists = if crate::list::thin_on() {
            made = crate::list::thin_submitted(lists);
            &made[..]
        } else {
            lists
        };
        #[cfg(feature = "diagnostics")]
        crate::passes::submitted(
            this as usize,
            if this.is_null() { u32::MAX } else { queue(this).kind },
            lists.iter().flat_map(|&l| crate::list::host_parts(l)),
        );
        if !this.is_null() {
            submit_cut(this, lists);
            return;
        }
        let kept = hold(this, || {
            let (taken, order) = crate::list::detach(lists);
            crate::host::held_run_added();
            Held::Run(taken, order, [0; 2])
        });
        // Diagnostics: the order submissions are made in, next to the
        // commands of the frame's `ops` file (which are in recording order).
        #[cfg(feature = "diagnostics")]
        crate::capture::op(this as usize, || {
            let kind = (!this.is_null()).then(|| queue(this).kind);
            // The lists as the frame's other lines name them (their host sides).
            let named: Vec<String> = lists
                .iter()
                .map(|&l| match crate::list::host_list(l) {
                    Some(h) => format!("{:#x}", std::ptr::from_ref(h) as usize),
                    None => format!("title {l:?}"),
                })
                .collect();
            format!("SUBMIT queue kind {kind:?} held {kept} lists {named:?}")
        });
        if kept {
            return;
        }
        let host_lists: Vec<_> = lists
            .iter()
            .flat_map(|&l| crate::list::host_lists_of(l))
            .collect();
        host.execute(&host_lists);
        crate::list::tables_done(lists);
        // What the lists wrote at the bottom of the pipe may be a fence
        // another queue waits for.
        release_held(false, Releaser::Queue);
        return;
    }
    let _ = this;
    static ONCE: AtomicBool = AtomicBool::new(false);
    if !ONCE.swap(true, Ordering::Relaxed) {
        tracing::warn!(count, "queues: command lists submitted with no host device to run them");
    }
}

/// A present's plane as the title fills it (`frame_submit_thread_main`,
/// 72 bytes each): frame token, the plane's resources, then the part of
/// each that is shown and where on the screen (the title gives the whole
/// of one resource over the whole screen, `crate::planes`) and its colour
/// space.
#[repr(C)]
pub(crate) struct Plane {
    token: u64,
    count: u32,
    resources: *const This,
    _source: *const u8,
    _placement: *const u8,
    colour_space: u32,
    _rest: [u32; 7],
}
const _: () = assert!(std::mem::size_of::<Plane>() == 72);
/// The colour space a plane in HDR10 has: PQ over BT.2020
/// (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`).
const HDR10_COLOUR_SPACE: u32 = 12;
/// Submission tagged with the frame it belongs to `(count, lists, frame
/// token, flags)`; frames are paced elsewhere, so it runs as a plain one.
extern "system" fn execute_x(this: This, count: u32, lists: *const This, _token: u64, _flags: u32) {
    execute(this, count, lists);
}
/// Signal with sync settings for the top and bottom of the pipe; our
/// submissions are complete when they return, so it signals at once.
extern "system" fn signal2_x(
    this: This,
    fence: This,
    value: u64,
    _bottom: *const u8,
    _top: *const u8,
) -> HRESULT {
    signal(this, fence, value)
}
fn pix_op_from(marker: crate::pix::DecodedMarker) -> PixOp {
    match marker.kind {
        crate::pix::EventKind::SetMarker => PixOp::SetMarker(marker.name),
        crate::pix::EventKind::BeginEvent => PixOp::BeginEvent(marker.name),
        crate::pix::EventKind::EndEvent => PixOp::EndEvent,
    }
}

fn emit_pix_op(q: &Queue, op: PixOp) {
    let Some(host) = crate::host::host() else {
        return;
    };
    match op {
        PixOp::SetMarker(name) => host.queue_pix_set_marker(q.kind, &name),
        PixOp::BeginEvent(name) => {
            q.record_pix_begin(|owner| host.queue_pix_begin_event(q.kind, owner, &name));
        }
        PixOp::EndEvent => {
            q.record_pix_end(|owner| host.queue_pix_end_event(q.kind, owner));
        }
    }
}

fn apply_pix_marker(this: This, marker: crate::pix::DecodedMarker) {
    apply_pix_marker_with(this, marker, crate::pix::forward_enabled(), emit_pix_op);
}

fn apply_pix_marker_with(
    this: This,
    marker: crate::pix::DecodedMarker,
    forward: bool,
    emit_now: impl FnOnce(&Queue, PixOp),
) {
    crate::pix::log_marker("queue", &marker);
    if !forward || this.is_null() {
        return;
    }
    let q = queue(this);
    let op = pix_op_from(marker);
    let mut held = lock(&q.held);
    if !held.is_empty() {
        held.push(Held::Pix(op));
        return;
    }
    drop(held);
    emit_now(q, op);
}

extern "system" fn set_marker(
    this: This,
    metadata: u32,
    data: *const std::ffi::c_void,
    size: u32,
) {
    // SAFETY: caller passes `data` readable for `size` bytes (or null/0) while queued.
    if let Some(decoded) = unsafe {
        crate::pix::decode_marker_ptr(crate::pix::EventKind::SetMarker, metadata, data, size)
    } {
        apply_pix_marker(this, decoded);
    }
}

extern "system" fn begin_event(
    this: This,
    metadata: u32,
    data: *const std::ffi::c_void,
    size: u32,
) {
    // SAFETY: caller passes `data` readable for `size` bytes (or null/0) while queued.
    if let Some(decoded) = unsafe {
        crate::pix::decode_marker_ptr(crate::pix::EventKind::BeginEvent, metadata, data, size)
    } {
        apply_pix_marker(this, decoded);
    }
}

extern "system" fn end_event(this: This) {
    if crate::pix::enabled() {
        apply_pix_marker(this, crate::pix::DecodedMarker::end_event());
    }
}

extern "system" fn insert_gpu_marker(
    this: This,
    opcode: u8,
    data: *const std::ffi::c_void,
    size: u32,
) {
    // SAFETY: caller passes `data` readable for `size` bytes (or null/0) while queued.
    if let Some(decoded) = unsafe { crate::pix::decode_gpu_marker_ptr(opcode, data, size) } {
        apply_pix_marker(this, decoded);
    }
}

extern "system" fn insert_timing_marker(_this: This, opcode: u8) {
    if crate::pix::enabled() {
        crate::pix::log_timing_marker("queue", opcode);
    }
}
extern "system" fn signal(this: This, fence: This, value: u64) -> HRESULT {
    if fence.is_null() {
        return E_INVALIDARG;
    }
    let _zones = crate::submitzones::enter(crate::submitzones::Place::Signal);
    let _timed = crate::framewaits::call(crate::framewaits::Call::Signal);
    crate::framewaits::signalled(fence as usize, value);
    // A queue that waits signals after what it holds.
    if hold(this, || Held::Signal(crate::fence::FenceRef::retain(fence), value)) {
        return S_OK;
    }
    // Behind the submissions sent to the card and not waited for: the
    // fence is set when they are settled.
    if crate::host::late_signal(fence, value) {
        return S_OK;
    }
    let _ = this;
    crate::fence::signal(fence, value)
}
/// From here on the queue runs nothing it is given until `fence` reaches
/// `value`: how the console orders work between queues (the title's
/// compute queue waits for the depth the graphics queue draws). Our
/// submissions run when they are made, so a wait for a value already
/// reached is nothing; otherwise what the queue is given next is held
/// ([`Held`]) until a signal or a list's bottom-of-pipe write gets the
/// fence there.
extern "system" fn wait(this: This, fence: This, value: u64) -> HRESULT {
    if fence.is_null() {
        return E_INVALIDARG;
    }
    let _zones = crate::submitzones::enter(crate::submitzones::Place::Wait);
    let _timed = crate::framewaits::call(crate::framewaits::Call::Wait);
    if !this.is_null() {
        let now = crate::fence::value(fence);
        // Whether the title uses this at all (the first calls).
        {
            static CALLS: AtomicU64 = AtomicU64::new(0);
            if CALLS.fetch_add(1, Ordering::Relaxed) < 8 {
                tracing::debug!(kind = queue(this).kind, now, value, "queues: a queue is told to wait for a fence");
            }
        }
        #[cfg(feature = "diagnostics")]
        crate::capture::op(this as usize, || format!("WAIT queue kind {} for fence {fence:?} value {value} (now {now})", queue(this).kind));
        let behind = {
            let mut held = lock(&queue(this).held);
            let behind = !held.is_empty() || now < value;
            if behind {
                held.push(Held::Wait(crate::fence::FenceRef::retain(fence), value));
            }
            behind
        };
        if behind {
            static SEEN: AtomicU64 = AtomicU64::new(0);
            if SEEN.fetch_add(1, Ordering::Relaxed) < 8 {
                tracing::debug!(
                    kind = queue(this).kind,
                    now,
                    value,
                    "queues: a queue waits for a fence not reached yet"
                );
            }
        }
        if behind {
            {
                let mut waiting = lock(&WAITING);
                if !waiting.contains(&(this as usize)) {
                    waiting.push(this as usize);
                }
            }
            // The fence may have got there meanwhile.
            release_held(false, Releaser::Queue);
        }
    }
    let _ = (this, value);
    S_OK
}
/// Ticks per second of GPU timestamps (see [`Written::GpuTimestamp`]).
extern "system" fn timestamp_frequency(_: This, out: *mut u64) -> HRESULT {
    if out.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: checked non-null.
    unsafe { out.write(TIMESTAMP_FREQUENCY) };
    S_OK
}
const TIMESTAMP_FREQUENCY: u64 = 100_000_000;

/// What a list's bottom-of-pipe write stores when the list has run.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Written {
    Value(u64),
    /// The GPU clock: [`TIMESTAMP_FREQUENCY`] ticks per second since the
    /// process started (our GPU work is done on the CPU's timeline).
    GpuTimestamp,
    /// The CPU's performance counter.
    SystemTimestamp,
    /// The qword at this address of a mapped host buffer the list keeps,
    /// as the list's work left it (a host structure's compacted size).
    Mapped(usize),
    /// The answer of a title query at this address (`crate::query`), as
    /// the lists that counted it left it.
    Answer(usize),
    /// Into the layer's own memory, not the title's (`crate::query`'s
    /// answers): this value.
    Own(u64),
    /// Into the layer's own memory: the qword there plus the one at this
    /// address of a mapped host buffer the list keeps (a host query's
    /// count).
    Add(usize),
}

impl Written {
    /// Stores the low `bytes` (4 or 8) of the value at `at`.
    pub(crate) fn write(self, at: *mut u8, bytes: usize) {
        // The layer's own words: an aligned qword held while the list that
        // writes it is.
        let own = || {
            // SAFETY: as above.
            unsafe { &*at.cast::<std::sync::atomic::AtomicU64>() }
        };
        match self {
            Written::Own(v) => {
                own().store(v, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            Written::Add(from) => {
                // SAFETY: a qword of a mapping the list keeps.
                let n = unsafe { std::ptr::read_volatile(from as *const u64) };
                own().fetch_add(n, std::sync::atomic::Ordering::Relaxed);
                return;
            }
            _ => {}
        }
        let value = match self {
            Written::Value(v) => v,
            Written::GpuTimestamp => {
                static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
                let elapsed = START.get_or_init(std::time::Instant::now).elapsed();
                (elapsed.as_nanos() / (1_000_000_000 / u128::from(TIMESTAMP_FREQUENCY))) as u64
            }
            Written::SystemTimestamp => system_timestamp(),
            // SAFETY: a mapped buffer the list keeps until its reset.
            Written::Mapped(from) => unsafe { std::ptr::read_volatile(from as *const u64) },
            Written::Answer(from) => crate::query::landed(from),
            Written::Own(_) | Written::Add(_) => return,
        };
        // SAFETY: the title names writable GPU memory (unified with ours).
        unsafe {
            if bytes == 4 {
                at.cast::<u32>().write_unaligned(value as u32);
            } else {
                at.cast::<u64>().write_unaligned(value);
            }
        }
        // Into a live piece's system copy: the piece does not see it
        // (counted).
        #[cfg(feature = "diagnostics")]
        crate::pieces::ours(at as usize, bytes, crate::pieces::Ours::BottomOfPipe);
        // Into the heap fed in the card's memory: likewise.
        crate::heapfeed::layer_wrote(at as usize, bytes);
    }
}

fn system_timestamp() -> u64 {
    let mut count = 0;
    // SAFETY: a valid out pointer.
    unsafe { windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut count) };
    count as u64
}

/// Frames presented so far.
static FRAMES: AtomicU64 = AtomicU64::new(0);

/// What runs after each present, on the presenting thread, once the host's
/// Present has returned (`moonshine-hle` gameinput: the time from a change of
/// pad state to the presents after it).
static ON_PRESENT: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Sets what runs after each present.
pub fn on_present(hook: fn()) {
    let _ = ON_PRESENT.set(hook);
}

/// Frames presented so far ([`FRAMES`]).
pub(crate) fn presented() -> u64 {
    FRAMES.load(Ordering::Relaxed)
}

/// The plane the others are laid over: the first in the HDR10 colour space
/// that has a resource, else the first plane.
///
/// Under its HDR output mode with an interface plane of its own (which a
/// custom output size brings, through the legacy 4K interface flag), the
/// title gives the interface first (sRGB, 8 bits) and its scene second
/// (HDR10, 10 bits), and the console's display lays the interface over the
/// scene. Taken as the base, the interface would set the swap chain's
/// format (8 bits, so HDR10 never on) and the opaque scene would cover it.
/// Otherwise (SDR, where the scene comes first, or a first plane in the
/// HDR10 colour space) the first plane stays the base.
fn base_plane(planes: &[Plane]) -> usize {
    planes
        .iter()
        .position(|plane| {
            plane.colour_space == HDR10_COLOUR_SPACE
                && plane.count > 0
                && !plane.resources.is_null()
        })
        .unwrap_or(0)
}

/// Shows the planes' first resources in our window, the others laid over
/// the base plane ([`base_plane`], `crate::planes`).
///
/// shortcut: every plane whole over the whole window, whatever part and
/// placement its parameters give; the sources expected in the common
/// state.
extern "system" fn present(
    _: This,
    planes: u32,
    plane_parameters: *const Plane,
    _parameters: *const u8,
) -> HRESULT {
    moonshine_tracy::title_thread_name("title: presents");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::Present);
    let _timed = crate::framewaits::call(crate::framewaits::Call::Present);
    #[cfg(feature = "diagnostics")]
    crate::copystat::present_begins();
    #[cfg(feature = "diagnostics")]
    crate::passrec::present_begins();
    // The present is sent ahead too: what waits for a value a flight will
    // write runs behind that flight, and nothing is settled here; what a
    // queue holds runs in its own order before anything is forced. Both the
    // normal pass and the forced pass execute under one `RELEASING` guard.
    //
    // shortcut: what a queue still holds at a present runs now, whatever
    // its fence or memory value: a wait is not kept across frames.
    //
    // On the console the queue that stands at a wait stays there, and the
    // present, posted behind it on the same queue, waits with it. The one
    // wait the title leaves to time is its CPU gate:
    // the frame's
    // graphics lists wait on the GPU for the gate word, which a write-back
    // job stores, and nothing on the title's CPU waits for that job before
    // the present of the same frame is posted. So only time orders the
    // gate's store before the present; on the console the present simply
    // runs once the queue has passed the gate. Serving that faithfully
    // means a present held in the queue behind the wait and made by another
    // thread once the queue reaches it. The layer instead runs, at the
    // present, everything a queue still holds, the wait passed unmet. A
    // run's log shows when it happens: "a wait for a memory value was not
    // met at a present" (each wait passed so, the first 16) and "a queue
    // still held a submission at a present" (once).
    release_held_at_present(crate::host::late());
    let frame = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    if cfg!(feature = "diagnostics") && frame.is_power_of_two() {
        let (draws, dispatches) = crate::list::take_counts();
        let (drawn, dispatched) = {
            static DRAWN: AtomicU64 = AtomicU64::new(0);
            static DISPATCHED: AtomicU64 = AtomicU64::new(0);
            let since = |last: &AtomicU64, now: u64| now - last.swap(now, Ordering::Relaxed);
            (
                since(&DRAWN, crate::draw::drawn()),
                since(&DISPATCHED, crate::draw::dispatched()),
            )
        };
        tracing::debug!(
            frame,
            draws,
            drawn,
            dispatches,
            dispatched,
            "present: draws and dispatches since the last line, and those run on the host"
        );
        if frame >= 256 {
            let (hits, misses) = crate::shader_cache::counts();
            tracing::debug!(hits, misses, "shaders: from the cache and translated so far");
        }
    }
    crate::capture::frame_drew(frame, crate::draw::drawn());
    #[cfg(feature = "diagnostics")]
    if crate::capture::listed(frame) {
        crate::capture::dump_targets(frame);
    }
    let all: &[Plane] = if planes > 0 && !plane_parameters.is_null() {
        // SAFETY: the title passes `planes` plane descriptions.
        unsafe { std::slice::from_raw_parts(plane_parameters, planes as usize) }
    } else {
        &[]
    };
    let base = base_plane(all);
    if base != 0 {
        static ONCE: AtomicBool = AtomicBool::new(false);
        if !ONCE.swap(true, Ordering::Relaxed) {
            tracing::info!(
                base,
                planes,
                "present: the plane in the HDR10 colour space is the base, the others are laid over it (said once)"
            );
        }
    }
    if let Some(plane) = all.get(base)
        && plane.count > 0
        && !plane.resources.is_null()
        // SAFETY: the plane lists `count` resources.
        && let resource = unsafe { *plane.resources }
        && let Some((texture, _)) = crate::resource::host_side(resource)
        && let Some(host) = crate::host::host()
    {
        #[cfg(feature = "diagnostics")]
        if crate::capture::listed(frame) {
            tracing::debug!(frame, resource = ?resource, layouts = ?texture.layouts(), "present: a captured frame's picture");
        }
        // The planes other than the base, in their order, each by its first
        // resource.
        let over: Vec<_> = all
            .iter()
            .enumerate()
            .filter(|&(i, plane)| i != base && plane.count > 0 && !plane.resources.is_null())
            // SAFETY: each plane lists `count` resources.
            .filter_map(|(_, plane)| crate::resource::host_copy(unsafe { *plane.resources }))
            .collect();
        let reflex = crate::reflex::present_begin();
        let shown = host.present(&texture, &over, frame);
        crate::reflex::present_end(reflex);
        #[cfg(feature = "diagnostics")]
        blinks(frame, resource, shown);
        #[cfg(not(feature = "diagnostics"))]
        let _ = shown;
    }
    // Diagnostics: the pass recorder's frame, triggers and saves.
    #[cfg(feature = "diagnostics")]
    crate::passrec::presented(frame);
    if let Some(hook) = ON_PRESENT.get() {
        hook();
    }
    // The profiler's frame: from present to present.
    moonshine_tracy::frame_mark();
    S_OK
}
/// Diagnostics: logs a presented frame that is black after one that was
/// not, with what was presented and how many draws ran since.
#[cfg(feature = "diagnostics")]
fn blinks(frame: u64, resource: This, shown: Option<bool>) {
    static LAST: std::sync::Mutex<(bool, u64, u64)> = std::sync::Mutex::new((false, 0, 0));
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let drawn = crate::draw::drawn();
    let black = shown.unwrap_or(false);
    let draws = crate::draw::take_frame();
    if black && !last.0 {
        last.2 += 1;
        tracing::debug!(
            frame,
            resource = ?resource,
            draws = drawn - last.1,
            copied = shown.is_some(),
            black_frames = last.2,
            levels = ?crate::capture::recent_levels(),
            "present: a black frame after a frame that was not"
        );
        for d in draws {
            tracing::trace!("present: black frame {frame}, draw: {d}");
        }
        AFTER.store(frame + 6, Ordering::Relaxed);
    }
    // Six frames on: the levels around it (a fade or a single drop).
    static AFTER: AtomicU64 = AtomicU64::new(0);
    if AFTER.load(Ordering::Relaxed) == frame {
        tracing::debug!(frame, levels = ?crate::capture::recent_levels(), "present: levels six frames after the black frame");
    }
    *last = (black, drawn, last.2);
}

/// Suspend (0xb8 in newer queues): the title calls it on its way to being
/// suspended (window closed, `moonshine_hle::modules::lifecycle`), at
/// title+0x24900a5. It got `E_NOTIMPL` from the missing slot, logged as a
/// warning on every exit. The submissions sent to the card are settled so
/// the queue is idle, as a suspended one is; arguments are not read.
extern "system" fn suspend(_: This) -> HRESULT {
    // Submissions our thread has not sent yet ([`async_submit`]) go first.
    if async_submit() {
        release_held_at_present(true);
    }
    crate::host::settle_for_suspend();
    S_OK
}

/// Resume (0xc0 in newer queues): nothing was stopped by [`suspend`], so
/// the queue takes work again at once.
extern "system" fn resume(_: This) -> HRESULT {
    S_OK
}

extern "system" fn desc(this: This, out: *mut QueueDesc) {
    if !out.is_null() {
        // SAFETY: checked non-null; the title passes room for a description.
        unsafe { out.write(queue(this).desc) };
    }
}

/// The queue methods by their slot in older titles' queues (the 2020-era
/// layout): IUnknown 3, object 4, device child 1, queue 26 (12 as on PC,
/// then console ones).
const METHODS: [(usize, *const ()); 16] = [
    (0, query as *const ()),
    (2, release as *const ()),
    (7, object::parent_device as *const ()), // 0x38
    (10, execute as *const ()),              // 0x50
    (11, set_marker as *const ()),           // 0x58 set marker
    (12, begin_event as *const ()),          // 0x60 begin event
    (13, end_event as *const ()),            // 0x68 end event
    (14, signal as *const ()),               // 0x70
    (15, wait as *const ()),                 // 0x78
    (16, timestamp_frequency as *const ()),  // 0x80
    (21, suspend as *const ()),              // 0xa8 (newer 0xb8)
    (22, resume as *const ()),               // 0xb0 (newer 0xc0)
    (26, desc as *const ()),                 // 0xd0
    // 29 (0xe8) `CopyPageMappingsBatchX`: the title's streaming pager calls
    // it, and it does not run (`crate::pager`); a call is said by the
    // slot's report.
    (30, present as *const ()),              // 0xf0
    (33, execute_x as *const ()),            // 0x108
    (32, signal2_x as *const ()),            // 0x100
];

/// Newer titles' queues (`ID3D12CommandQueue`) have two more methods after
/// `SetMarker` (11 / 0x58), `BeginEvent` (12 / 0x60), and `EndEvent`
/// (13 / 0x68) and before `Signal`: slot 14 (0x70) = `InsertGpuMarker` and
/// slot 15 (0x78) = `InsertTimingMarker`, so every slot from 0x70 (`>= 14`)
/// on is two later (the methods before it kept in place). Inferred from the
/// title's calls: `Signal` 0x80 `(fence, value)`, timestamp frequency 0x90
/// (title+0x24841a6), suspend and resume 0xb8/0xc0, `PresentX` 0x100, the
/// frame-token submission 0x118 `(count, lists, token, flags)`
/// (title+0x24821dd).
const fn newer_slot(slot: usize) -> usize {
    if slot >= 14 { slot + 2 } else { slot }
}

/// Methods only present in newer title command queue vtables (`0x70`/`0x78`).
const NEWER_METHODS: [(usize, *const ()); 2] = [
    (14, insert_gpu_marker as *const ()),
    (15, insert_timing_marker as *const ()),
];

/// The table has the newer queues' length, 38 methods (to 0x128): a call of
/// one we do not have is answered and said, not a jump past the table.
const fn queue_table(newer: bool) -> [*const (); 38] {
    let mut f = object::d3d12_object(object::missing_table::<QUEUE, 38>());
    let mut i = 0;
    while i < METHODS.len() {
        let (slot, method) = METHODS[i];
        f[if newer { newer_slot(slot) } else { slot }] = method;
        i += 1;
    }
    let mut i = 0;
    while newer && i < NEWER_METHODS.len() {
        f[NEWER_METHODS[i].0] = NEWER_METHODS[i].1;
        i += 1;
    }
    f
}

static FUNCTIONS: Table<38> = Table(queue_table(false));
static NEWER_FUNCTIONS: Table<38> = Table(queue_table(true));

#[cfg(test)]
mod tests {
    use super::*;

    const SRGB: u32 = 0; // DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709

    fn plane(colour_space: u32, resource: &This) -> Plane {
        Plane {
            token: 0,
            count: 1,
            resources: resource,
            _source: std::ptr::null(),
            _placement: std::ptr::null(),
            colour_space,
            _rest: [0; 7],
        }
    }

    #[test]
    fn the_first_plane_is_the_base_in_sdr() {
        let resource: This = std::ptr::null();
        // The scene, then the interface: both sRGB.
        assert_eq!(
            base_plane(&[plane(SRGB, &resource), plane(SRGB, &resource)]),
            0
        );
        assert_eq!(base_plane(&[plane(SRGB, &resource)]), 0);
    }

    #[test]
    fn the_hdr10_scene_is_the_base_when_the_interface_comes_first() {
        let resource: This = std::ptr::null();
        let planes = [plane(SRGB, &resource), plane(HDR10_COLOUR_SPACE, &resource)];
        assert_eq!(base_plane(&planes), 1);
    }

    #[test]
    fn an_hdr10_scene_given_first_stays_the_base() {
        let resource: This = std::ptr::null();
        let planes = [plane(HDR10_COLOUR_SPACE, &resource), plane(SRGB, &resource)];
        assert_eq!(base_plane(&planes), 0);
        assert_eq!(base_plane(&[plane(HDR10_COLOUR_SPACE, &resource)]), 0);
    }

    #[test]
    fn an_hdr10_plane_without_a_resource_is_not_the_base() {
        let resource: This = std::ptr::null();
        let mut empty = plane(HDR10_COLOUR_SPACE, &resource);
        empty.count = 0;
        assert_eq!(base_plane(&[plane(SRGB, &resource), empty]), 0);
        let mut unlisted = plane(HDR10_COLOUR_SPACE, &resource);
        unlisted.resources = std::ptr::null();
        assert_eq!(base_plane(&[plane(SRGB, &resource), unlisted]), 0);
    }

    #[test]
    fn no_plane_gives_the_first() {
        assert_eq!(base_plane(&[]), 0);
    }

    /// Suspend and resume answer where the title calls them in newer
    /// queues (0xb8, 0xc0), and are a success.
    #[test]
    fn suspend_and_resume_are_in_the_newer_table() {
        let newer = queue_table(true);
        assert_eq!(newer[0xb8 / 8], suspend as *const ());
        assert_eq!(newer[0xc0 / 8], resume as *const ());
        assert_eq!(resume(std::ptr::null_mut()), S_OK);
    }

    #[test]
    fn old_and_newer_queue_marker_slots_match_title_layout() {
        let older = queue_table(false);
        assert_eq!(older[11], set_marker as *const ());
        assert_eq!(older[12], begin_event as *const ());
        assert_eq!(older[13], end_event as *const ());
        assert_eq!(older[14], signal as *const ());
        assert_eq!(older[15], wait as *const ());

        let newer = queue_table(true);
        assert_eq!(newer[11], set_marker as *const ());
        assert_eq!(newer[12], begin_event as *const ());
        assert_eq!(newer[13], end_event as *const ());
        assert_eq!(newer[14], insert_gpu_marker as *const ());
        assert_eq!(newer[15], insert_timing_marker as *const ());
        assert_eq!(newer[16], signal as *const ());
        assert_eq!(newer[17], wait as *const ());
    }

    #[test]
    fn two_same_kind_queues_interleave_pix_begin_end_and_drop_safely() {
        let desc = QueueDesc {
            kind: 0,
            priority: 0,
            flags: 0,
            nodes: 0,
        };
        let mut q1 = Queue {
            object: Object::new(&FUNCTIONS),
            kind: desc.kind,
            desc,
            held: Default::default(),
            pix_owner: next_pix_owner(),
            pix_active: AtomicBool::new(false),
        };
        let mut q2 = Queue {
            object: Object::new(&FUNCTIONS),
            kind: desc.kind,
            desc,
            held: Default::default(),
            pix_owner: next_pix_owner(),
            pix_active: AtomicBool::new(false),
        };
        assert_eq!(q1.kind, 0);
        assert_eq!(q2.kind, 0);
        assert_eq!(
            crate::queues::for_kind(q1.kind),
            crate::queues::for_kind(q2.kind)
        );
        assert_ne!(q1.pix_owner, q2.pix_owner);

        let mut stack = crate::pix::QueueEventStack::default();
        let emitted: std::cell::RefCell<Vec<&'static str>> = std::cell::RefCell::new(Vec::new());
        let on_begin = |n: &str| {
            emitted.borrow_mut().push(match n {
                "Frame" => "B:Frame",
                "Compute" => "B:Compute",
                "Shadows" => "B:Shadows",
                _ => unreachable!(),
            });
        };
        let on_end = || emitted.borrow_mut().push("E");

        q1.record_pix_begin(|owner| stack.begin(owner, "Frame", on_begin));
        q2.record_pix_begin(|owner| stack.begin(owner, "Compute", on_begin));
        q1.record_pix_begin(|owner| stack.begin(owner, "Shadows", on_begin));
        assert!(q1.pix_active.load(Ordering::Acquire));
        assert!(q2.pix_active.load(Ordering::Acquire));

        q2.record_pix_end(|owner| {
            assert!(stack.end(owner, on_begin, on_end));
        });
        assert_eq!(
            *emitted.borrow(),
            vec!["B:Frame", "B:Compute", "B:Shadows", "E", "E", "B:Shadows"]
        );
        assert_eq!(stack.depth(), 2);

        q2.record_pix_begin(|owner| stack.begin(owner, "Compute", on_begin));
        assert_eq!(stack.depth(), 3);
        let mut closed_q1 = 0;
        q1.drop_pix_owner(|owner, _| {
            closed_q1 = stack.drop_owner(owner, on_begin, on_end);
        });
        assert_eq!(closed_q1, 2);
        assert_eq!(stack.depth(), 1);

        let mut closed_q2 = 0;
        q2.drop_pix_owner(|owner, _| {
            closed_q2 = stack.drop_owner(
                owner,
                |_| unreachable!("no remaining scopes after q2 drops"),
                on_end,
            );
        });
        assert_eq!(closed_q2, 1);
        assert_eq!(stack.depth(), 0);

        let log = emitted.borrow();
        let begins = log.iter().filter(|op| op.starts_with("B:")).count();
        let ends = log.iter().filter(|op| **op == "E").count();
        assert_eq!(begins, ends);
    }

    #[test]
    fn same_kind_queues_track_overflow_begin_end_and_drop_without_corrupting_peer_scopes() {
        let desc = QueueDesc {
            kind: 0,
            priority: 0,
            flags: 0,
            nodes: 0,
        };
        let mut q1 = Queue {
            object: Object::new(&FUNCTIONS),
            kind: desc.kind,
            desc,
            held: Default::default(),
            pix_owner: next_pix_owner(),
            pix_active: AtomicBool::new(false),
        };
        let mut q2 = Queue {
            object: Object::new(&FUNCTIONS),
            kind: desc.kind,
            desc,
            held: Default::default(),
            pix_owner: next_pix_owner(),
            pix_active: AtomicBool::new(false),
        };
        assert_eq!(q1.kind, 0);
        assert_eq!(q2.kind, 0);
        assert_eq!(
            crate::queues::for_kind(q1.kind),
            crate::queues::for_kind(q2.kind)
        );
        assert_ne!(q1.pix_owner, q2.pix_owner);

        let mut stack = crate::pix::QueueEventStack::default();
        let host_begins = std::cell::Cell::new(0usize);
        let host_ends = std::cell::Cell::new(0usize);
        let on_begin = |_: &str| host_begins.set(host_begins.get() + 1);
        let on_end = || host_ends.set(host_ends.get() + 1);

        // q1 fills the shared host queue stack to MAX_QUEUE_EVENT_DEPTH (1024).
        for i in 0..crate::pix::MAX_QUEUE_EVENT_DEPTH {
            let name = format!("q1-{i}");
            q1.record_pix_begin(|owner| {
                let out = stack.begin(owner, &name, on_begin);
                assert_eq!(out, crate::pix::BeginOutcome::Pushed);
                out
            });
        }
        assert!(q1.pix_active.load(Ordering::Acquire));
        assert!(!q2.pix_active.load(Ordering::Acquire));
        assert_eq!(stack.depth(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
        assert_eq!(stack.top(), Some((q1.pix_owner, "q1-1023")));
        assert_eq!(host_begins.get(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
        assert_eq!(host_ends.get(), 0);

        // Single-owner overflow through q1's queue forwarding path: 1025th begin
        // is absorbed and its matching end leaves all 1024 q1 scopes intact.
        q1.record_pix_begin(|owner| {
            let out = stack.begin(owner, "q1-overflow", on_begin);
            assert_eq!(out, crate::pix::BeginOutcome::Overflowed);
            out
        });
        assert_eq!(stack.overflow_count(q1.pix_owner), 1);
        assert_eq!(host_begins.get(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
        q1.record_pix_end(|owner| {
            assert!(stack.end(owner, on_begin, on_end));
        });
        assert_eq!(stack.overflow_count(q1.pix_owner), 0);
        assert_eq!(stack.depth(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
        assert_eq!(stack.top(), Some((q1.pix_owner, "q1-1023")));
        assert_eq!(host_ends.get(), 0);

        // Cross-owner overflow: q2 (with 0 tracked scopes!) calls BeginEvent while
        // q1 holds all 1024 slots. q2 becomes pix_active so its EndEvent / Drop
        // consumes q2's overflow without touching q1 or emitting host EndEvent.
        q2.record_pix_begin(|owner| {
            let out = stack.begin(owner, "q2-overflow-1", on_begin);
            assert_eq!(out, crate::pix::BeginOutcome::Overflowed);
            out
        });
        assert!(q2.pix_active.load(Ordering::Acquire));
        assert_eq!(stack.overflow_count(q2.pix_owner), 1);
        assert_eq!(host_begins.get(), crate::pix::MAX_QUEUE_EVENT_DEPTH);

        q2.record_pix_end(|owner| {
            assert!(stack.end(owner, on_begin, on_end));
        });
        assert_eq!(stack.overflow_count(q2.pix_owner), 0);
        assert_eq!(stack.overflow_owners(), 0);
        assert_eq!(stack.depth(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
        assert_eq!(stack.top(), Some((q1.pix_owner, "q1-1023")));
        assert_eq!(host_ends.get(), 0);

        // q2 overflows again and drops before calling EndEvent: drop_owner clears
        // q2's overflow count cleanly while leaving q1's 1024 scopes untouched.
        for _ in 0..2 {
            q2.record_pix_begin(|owner| {
                let out = stack.begin(owner, "q2-overflow-leaked", on_begin);
                assert_eq!(out, crate::pix::BeginOutcome::Overflowed);
                out
            });
        }
        assert_eq!(stack.overflow_count(q2.pix_owner), 2);
        let mut closed_q2 = usize::MAX;
        q2.drop_pix_owner(|owner, _| {
            closed_q2 = stack.drop_owner(owner, on_begin, on_end);
        });
        assert_eq!(closed_q2, 0);
        assert!(!q2.pix_active.load(Ordering::Acquire));
        assert_eq!(stack.overflow_count(q2.pix_owner), 0);
        assert_eq!(stack.overflow_owners(), 0);
        assert_eq!(stack.depth(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
        assert_eq!(stack.top(), Some((q1.pix_owner, "q1-1023")));
        assert_eq!(host_ends.get(), 0);

        // Dropping q1 closes all 1024 tracked scopes and balances host begins/ends.
        let mut closed_q1 = 0;
        q1.drop_pix_owner(|owner, _| {
            closed_q1 = stack.drop_owner(owner, on_begin, on_end);
        });
        assert_eq!(closed_q1, crate::pix::MAX_QUEUE_EVENT_DEPTH);
        assert_eq!(stack.depth(), 0);
        assert_eq!(host_begins.get(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
        assert_eq!(host_ends.get(), crate::pix::MAX_QUEUE_EVENT_DEPTH);
    }

    #[test]
    fn dropping_pix_active_queue_without_host_never_initializes_d3d12() {
        let empty: std::sync::OnceLock<Option<crate::host::Host>> = std::sync::OnceLock::new();
        let desc = QueueDesc {
            kind: 0,
            priority: 0,
            flags: 0,
            nodes: 0,
        };
        let mut q = Queue {
            object: Object::new(&FUNCTIONS),
            kind: desc.kind,
            desc,
            held: Default::default(),
            pix_owner: next_pix_owner(),
            pix_active: AtomicBool::new(true),
        };
        q.drop_pix_with_cell(&empty);
        assert!(empty.get().is_none());
        assert!(!q.pix_active.load(std::sync::atomic::Ordering::Relaxed));
        drop(q);
    }

    #[test]
    fn held_pix_drains_in_strict_order_behind_fence_waits_and_signals() {
        use crate::pix::{DecodedMarker, EventKind, MarkerColor};

        let make_fence = |initial: u64| -> This {
            let mut out: This = std::ptr::null();
            assert_eq!(
                crate::fence::create(
                    std::ptr::null(),
                    initial,
                    0,
                    &crate::fence::FENCE_IIDS[0],
                    &mut out,
                ),
                S_OK
            );
            out
        };
        let release_com = |obj: This| {
            let rel: extern "system" fn(This) -> u32 =
                unsafe { std::mem::transmute(*(*obj).table().add(2)) };
            rel(obj);
        };

        let desc = QueueDesc {
            kind: 0,
            priority: 0,
            flags: 0,
            nodes: 0,
        };
        let mut q: This = std::ptr::null();
        assert_eq!(
            create(std::ptr::null(), &raw const desc, &QUEUE_IIDS[0], &mut q),
            S_OK
        );
        let gate1 = make_fence(0);
        let gate2 = make_fence(0);
        let progress = make_fence(0);

        let mk = |kind: EventKind, name: &str| DecodedMarker {
            kind,
            name: name.to_owned(),
            color: MarkerColor::None,
            timestamp: 0,
        };

        // Queue stands at `gate1 == 1`; subsequent PIX ops and signals queue in `held`.
        assert_eq!(wait(q, gate1, 1), S_OK);
        apply_pix_marker_with(q, mk(EventKind::BeginEvent, "Frame"), true, |_, _| {
            panic!("must be held behind gate1");
        });
        assert_eq!(signal(q, progress, 10), S_OK);
        apply_pix_marker_with(q, mk(EventKind::SetMarker, "AfterTen"), true, |_, _| {
            panic!("must be held behind gate1");
        });
        assert_eq!(wait(q, gate2, 2), S_OK);
        apply_pix_marker_with(q, DecodedMarker::end_event(), true, |_, _| {
            panic!("must be held behind gate2");
        });
        assert_eq!(signal(q, progress, 20), S_OK);

        let mut drained: Vec<(PixOp, u64)> = Vec::new();
        {
            let _guard = releasing(Releaser::Fence);

            // While gate1 is still 0, nothing drains.
            drain_held_with(false, |_, op| {
                drained.push((op, crate::fence::value(progress)));
            });
            assert!(drained.is_empty());
            assert_eq!(crate::fence::value(progress), 0);

            // Satisfy gate1 -> drains BeginEvent("Frame") (progress==0), Signal(10),
            // SetMarker("AfterTen") (progress==10), then stops at gate2 == 2.
            crate::fence::set(gate1, 1);
            drain_held_with(false, |_, op| {
                drained.push((op, crate::fence::value(progress)));
            });
            assert_eq!(
                drained,
                vec![
                    (PixOp::BeginEvent("Frame".to_owned()), 0),
                    (PixOp::SetMarker("AfterTen".to_owned()), 10),
                ]
            );
            assert_eq!(crate::fence::value(progress), 10);

            // Satisfy gate2 -> drains EndEvent (progress==10), then Signal(20),
            // leaving the queue empty and off WAITING.
            crate::fence::set(gate2, 2);
            drain_held_with(false, |_, op| {
                drained.push((op, crate::fence::value(progress)));
            });
        }

        assert_eq!(
            drained,
            vec![
                (PixOp::BeginEvent("Frame".to_owned()), 0),
                (PixOp::SetMarker("AfterTen".to_owned()), 10),
                (PixOp::EndEvent, 10),
            ]
        );
        assert_eq!(crate::fence::value(progress), 20);
        assert!(!lock(&WAITING).contains(&(q as usize)));

        release_com(q);
        release_com(gate1);
        release_com(gate2);
        release_com(progress);
    }

    #[test]
    fn queued_wait_and_signal_retain_fence_until_drained_or_queue_released() {
        let make_fence = |initial: u64| -> This {
            let mut out: This = std::ptr::null();
            assert_eq!(
                crate::fence::create(
                    std::ptr::null(),
                    initial,
                    0,
                    &crate::fence::FENCE_IIDS[0],
                    &mut out,
                ),
                S_OK
            );
            out
        };
        let make_queue = || -> This {
            let desc = QueueDesc {
                kind: 0,
                priority: 0,
                flags: 0,
                nodes: 0,
            };
            let mut q: This = std::ptr::null();
            assert_eq!(
                create(std::ptr::null(), &raw const desc, &QUEUE_IIDS[0], &mut q),
                S_OK
            );
            q
        };
        let release_com = |obj: This| -> u32 {
            let rel: extern "system" fn(This) -> u32 =
                unsafe { std::mem::transmute(*(*obj).table().add(2)) };
            rel(obj)
        };
        let refs = |obj: This| -> u32 {
            object::add_ref(obj);
            release_com(obj)
        };

        let (q, gate, signalled) = (make_queue(), make_fence(0), make_fence(0));
        assert_eq!(refs(gate), 1);
        assert_eq!(wait(q, gate, 1), S_OK);
        assert_eq!(refs(gate), 2, "held wait must retain its fence");
        assert_eq!(signal(q, signalled, 3), S_OK);
        assert_eq!(refs(signalled), 2, "held signal must retain its fence");

        // Title releases its own reference while the wait is still queued:
        // the fence stays alive until the wait is drained.
        assert_eq!(release_com(gate), 1);
        assert_eq!(crate::fence::value(gate), 0);

        crate::fence::set(gate, 1);
        {
            let _guard = releasing(Releaser::Fence);
            drain_held_with(false, |_, _| {});
        }
        assert_eq!(crate::fence::value(signalled), 3);
        assert_eq!(refs(signalled), 1, "drained signal must drop its fence reference");
        assert!(lock(&queue(q).held).is_empty());
        assert_eq!(release_com(signalled), 0);
        assert_eq!(release_com(q), 0);

        // Releasing a queue that still holds a pending wait drops its fence reference.
        let (q, gate) = (make_queue(), make_fence(0));
        assert_eq!(wait(q, gate, 1), S_OK);
        assert_eq!(refs(gate), 2);
        assert_eq!(release_com(q), 0);
        assert_eq!(refs(gate), 1, "releasing the queue must drop held fence references");
        assert_eq!(release_com(gate), 0);
    }

    /// While a pass sends a queue's front submission with the queue's lock
    /// let go (`Held::Sending` in its place), the title's queue calls go
    /// behind it at once: a signal is held, not set ahead of the submission
    /// it follows, and is set when the pass has taken its place back.
    #[test]
    fn calls_during_a_send_go_behind_it_without_waiting() {
        let mut fence: This = std::ptr::null();
        assert_eq!(
            crate::fence::create(std::ptr::null(), 0, 0, &crate::fence::FENCE_IIDS[0], &mut fence),
            S_OK
        );
        let desc = QueueDesc {
            kind: 0,
            priority: 0,
            flags: 0,
            nodes: 0,
        };
        let mut q: This = std::ptr::null();
        assert_eq!(create(std::ptr::null(), &raw const desc, &QUEUE_IIDS[0], &mut q), S_OK);
        let release_com = |obj: This| -> u32 {
            let rel: extern "system" fn(This) -> u32 = unsafe { std::mem::transmute(*(*obj).table().add(2)) };
            rel(obj)
        };

        // A pass is sending the front submission (its lock let go).
        lock(&queue(q).held).push(Held::Sending);
        lock(&WAITING).push(q as usize);
        let (qa, fa) = (q as usize, fence as usize);
        let called = std::thread::spawn(move || {
            let (q, fence) = (qa as This, fa as This);
            assert_eq!(signal(q, fence, 7), S_OK);
        });
        called.join().unwrap();
        assert_eq!(crate::fence::value(fence), 0, "a signal must not pass the submission being sent");
        // A pass meanwhile stops at the place being sent.
        {
            let _guard = releasing(Releaser::Fence);
            drain_held_with(false, |_, _| {});
        }
        assert_eq!(crate::fence::value(fence), 0, "a pass must not run past the submission being sent");
        {
            let held = lock(&queue(q).held);
            assert!(matches!(
                held.as_slice(),
                [Held::Sending, Held::Signal(_, 7)]
            ));
        }

        // The pass takes its place back; the next pass runs what is behind it.
        lock(&queue(q).held).remove(0);
        {
            let _guard = releasing(Releaser::Fence);
            drain_held_with(false, |_, _| {});
        }
        assert_eq!(crate::fence::value(fence), 7);
        assert!(lock(&queue(q).held).is_empty());
        assert!(!lock(&WAITING).contains(&(q as usize)));
        assert_eq!(release_com(q), 0);
        assert_eq!(release_com(fence), 0);
    }

    /// Suspend returns only once what was sent to the card has landed: with
    /// a flight being landed, it waits for the landing to end.
    #[test]
    #[ignore = "requires a D3D12 adapter"]
    fn suspend_returns_once_the_flights_in_the_air_have_landed() {
        use std::time::{Duration, Instant};
        const LANDING: Duration = Duration::from_millis(150);
        crate::host::host().expect("a D3D12 device");
        assert!(crate::host::late(), "flights are settled only with late submission (MOONSHINE_GPU_TIMING unset)");
        crate::host::set_line_landing(true);
        let landed = std::thread::spawn(|| {
            std::thread::sleep(LANDING);
            crate::host::set_line_landing(false);
        });
        let asked = Instant::now();
        assert_eq!(suspend(std::ptr::null_mut()), S_OK);
        assert!(asked.elapsed() >= LANDING, "suspend returned while a flight was still landing");
        landed.join().unwrap();
        // Nothing in the air: it does not wait (a wait with nothing to land
        // would never end, so a loose bound tells; a tight one could fail
        // on a busy machine).
        let asked = Instant::now();
        assert_eq!(suspend(std::ptr::null_mut()), S_OK);
        assert!(asked.elapsed() < Duration::from_secs(2));
    }
}

#[cfg(test)]
mod play_tests {
    use super::*;

    #[test]
    fn the_switch_reads_play_by_default() {
        for v in [None, Some(""), Some("play"), Some("auto"), Some("nonsense")] {
            assert_eq!(async_mode_of(v), ASYNC_PLAY, "{v:?}");
        }
        for v in ["1", "on", " YES "] {
            assert_eq!(async_mode_of(Some(v)), ASYNC_ON, "{v}");
        }
        for v in ["0", "off", "no"] {
            assert_eq!(async_mode_of(Some(v)), ASYNC_OFF, "{v}");
        }
    }

    /// Ten seconds of play in a row after the world is built turn it on; a
    /// load turns it off at once and the count starts over.
    #[test]
    fn play_comes_after_ten_seconds_of_play_and_goes_at_a_load() {
        let mut ms = 0;
        // Before the world is built: nothing counts.
        for _ in 0..20 {
            (_, ms) = play_step(ms, 5000.0, 1.0, false);
        }
        assert_eq!(ms, 0);
        let mut playing;
        for second in 1..=10 {
            (playing, ms) = play_step(ms, 5000.0, 1.0, true);
            assert_eq!(playing, second == 10, "second {second}");
        }
        // Between a load and play (a quiet spot): kept, not counted.
        (playing, ms) = play_step(ms, 600.0, 1.0, true);
        assert!(playing);
        // A loading screen.
        (playing, ms) = play_step(ms, 11.0, 1.0, true);
        assert!(!playing);
        assert_eq!(ms, 0);
        // The frame line every five seconds counts as five.
        (playing, ms) = play_step(ms, 5000.0, 5.1, true);
        assert!(!playing);
        assert!(play_step(ms, 5000.0, 5.1, true).0);
    }
}
