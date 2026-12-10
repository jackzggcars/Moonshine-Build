//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);

struct Clock {
    start: Instant,
    interval: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);

/// When the last frame began, for even pacing ([`even_pacing`]).
static LAST_BEGIN: Mutex<Option<Instant>> = Mutex::new(None);

/// [`even_pacing`]: not read yet, off, on.
static EVEN: AtomicU8 = AtomicU8::new(0);

/// `MOONSHINE_EVEN_PACING=1` (or the F10 row Even frame pacing): a frame
/// begins one interval after the last one began, or at once if it is late,
/// but never sooner to catch up (see [`wait`]). On the grid a late frame is
/// followed by one begun at once: in heavy scenes frames went 60 ms then
/// 9 ms, which looks like a stutter though the average is kept. Off unless
/// set. Ported from LarpCity (GPL-3.0), after Zelbrad/VIda-LARP 6426a77.
fn even_pacing() -> bool {
    match EVEN.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let on = even_pacing_asked(std::env::var("MOONSHINE_EVEN_PACING").ok().as_deref());
            tracing::info!(on, "frame pacing: even, a frame begins at least one interval after the last, never sooner to catch up (MOONSHINE_EVEN_PACING=1)");
            let _ = EVEN.compare_exchange(0, 1 + u8::from(on), Ordering::Relaxed, Ordering::Relaxed);
            EVEN.load(Ordering::Relaxed) == 2
        }
    }
}

fn even_pacing_asked(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"))
}

/// Even pacing switched while the title runs (the menu).
pub fn set_even_pacing(on: bool) {
    EVEN.store(1 + u8::from(on), Ordering::Relaxed);
    *LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    tracing::info!(on, "frame pacing: even, switched in the menu");
}

/// Whether even pacing is on now (the menu shows it).
pub fn even_pacing_on() -> bool {
    even_pacing()
}

fn clock() -> std::sync::MutexGuard<'static, Option<Clock>> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let interval = match length {
        0 => SIXTIETH,
        us => Duration::from_micros(u64::from(us)),
    };
    tracing::info!(?interval, "frame interval: asked by the title");
    // A new interval starts from now, after the last tick handed out.
    let first = LAST
        .iter()
        .map(|t| t.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    *clock() = Some(Clock {
        start: Instant::now(),
        interval,
        first,
    });
    S_OK
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// The frame interval the title asked for, if it has asked ([`set_interval`]).
pub(crate) fn interval() -> Option<Duration> {
    clock().as_ref().map(|c| c.interval)
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

/// The next tick after now and after the last one a wait for `kind` ended
/// on (an event happens once per tick: a wait woken a little early must not
/// let the next one end on the same tick), and how long until it.
fn next_tick(kind: u32) -> (u64, Duration, Duration) {
    let mut clock = clock();
    let c = clock.get_or_insert_with(|| Clock {
        start: Instant::now(),
        interval: SIXTIETH,
        first: 0,
    });
    let elapsed = c.start.elapsed().as_nanos();
    let interval = c.interval;
    let interval_ns = interval.as_nanos().max(1);
    let tick =
        (c.first + (elapsed / interval_ns + 1) as u64).max(last(kind).load(Ordering::Relaxed) + 1);
    let at = u128::from(tick - c.first) * interval_ns;
    (
        tick,
        Duration::from_nanos(at.saturating_sub(elapsed) as u64),
        interval,
    )
}
/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    moonshine_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let (mut tick, mut wait, interval) = next_tick(kind);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    // A poll: its time is up before the clock's next tick can come.
    let _timed = crate::framewaits::call(if limit < interval {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    // A blocking wait for an event that has happened since the last wait
    // for it ended (a frame took longer than a tick) ends at once, on the
    // tick that passed: sleeping on to the next one cost 17 ms of every
    // 730 ms frame (one run: "2.0 frame waits sleeping 16.8 ms"). Polls (a
    // time-out shorter than a tick) answer as before.
    let even = origin && limit >= interval && even_pacing();
    if even {
        // A frame begins one interval after the last one began, or at once
        // if it is late, but never sooner ([`even_pacing`]).
        let begun = *LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner());
        wait = begun.map_or(Duration::ZERO, |b| (b + interval).saturating_duration_since(Instant::now()));
    } else if limit >= wait && tick > last(kind).load(Ordering::Relaxed) + 1 {
        tick -= 1;
        wait = Duration::ZERO;
    }
    crate::framewaits::slept(wait.min(limit).as_micros() as u64);
    let hr = if wait > limit {
        std::thread::sleep(limit);
        TIMEOUT
    } else {
        // The tick paces every frame: it is slept to closely ([`sleep_until`]).
        sleep_until(Instant::now() + wait);
        last(kind).fetch_max(tick, Ordering::Relaxed);
        if even {
            // Kept on the even schedule when on time (the sleep's few
            // microseconds over do not add up), moved to now when late.
            let now = Instant::now();
            let mut begun = LAST_BEGIN.lock().unwrap_or_else(|e| e.into_inner());
            *begun = Some(even_begin(*begun, interval, now));
        }
        S_OK
    };
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait.min(limit).as_micros() as u64);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        moonshine_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick,
        wait_us = wait.as_micros() as u64,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// When a frame begun at `now` counts as begun for even pacing: on the
/// schedule (`last` plus `interval`) when within 2 ms of it, else now.
fn even_begin(last: Option<Instant>, interval: Duration, now: Instant) -> Instant {
    let target = last.map_or(now, |b| b + interval);
    if now.saturating_duration_since(target) < Duration::from_millis(2) { target } else { now }
}

/// What of a wait for a tick is not left to the system's timer: the last
/// part is waited by yielding the processor, then by spinning.
const TAIL: Duration = Duration::from_micros(750);
/// Within this of the deadline the wait spins instead of yielding.
const SPIN: Duration = Duration::from_micros(150);

/// Sleeps until `deadline`, to within tens of microseconds.
///
/// `std::thread::sleep` is a `Sleep` of whole milliseconds rounded up, and
/// even at the 1 ms timer resolution the runtime asks for
/// (`moonshine_hle` `runtime::use_console_timers`) it wakes 0.5 to 2 ms late at
/// random: every frame the flip clock paces lands that much off its tick,
/// so a 33.3 ms cap showed as frames of 32 to 36 ms. Here a
/// high-resolution waitable timer (one per thread, Windows 10 1803 and
/// later) sleeps to [`TAIL`] before the deadline, and the rest is waited
/// by yielding and, for the last [`SPIN`], by spinning: under a
/// millisecond of one thread's time per tick. Where no such timer can be
/// made (older systems, some Wine builds), `Sleep` does it as before.
fn sleep_until(deadline: Instant) {
    let now = Instant::now();
    if deadline <= now {
        return;
    }
    let coarse = (deadline - now).saturating_sub(TAIL);
    if !coarse.is_zero() && !timer_sleep(coarse) {
        // No high-resolution timer: as before this module waited.
        std::thread::sleep(deadline - now);
        return;
    }
    loop {
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        if deadline - now > SPIN {
            std::thread::yield_now();
        } else {
            std::hint::spin_loop();
        }
    }
}

/// Sleeps `d` on this thread's high-resolution waitable timer; `false`:
/// there is none, nothing was slept.
fn timer_sleep(d: Duration) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
        TIMER_ALL_ACCESS, WaitForSingleObject,
    };

    /// The thread's timer, closed when the thread ends; null: none could be made.
    struct Timer(HANDLE);
    impl Drop for Timer {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: a handle this thread made and owns.
                unsafe { CloseHandle(self.0) };
            }
        }
    }
    thread_local! {
        static TIMER: Timer = Timer(
            // SAFETY: no name or security attributes; the flags and access are the documented ones.
            unsafe {
                CreateWaitableTimerExW(
                    std::ptr::null(),
                    std::ptr::null(),
                    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                    TIMER_ALL_ACCESS,
                )
            },
        );
    }
    TIMER
        .try_with(|t| {
            if t.0.is_null() {
                return false;
            }
            // Relative due times are negative, in 100 ns units.
            let due = -i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX).max(1);
            // SAFETY: the thread's own live timer; `due` outlives the call.
            unsafe {
                SetWaitableTimer(t.0, &due, 0, None, std::ptr::null(), 0) != 0
                    && WaitForSingleObject(t.0, INFINITE) == WAIT_OBJECT_0
            }
        })
        .unwrap_or(false)
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tick_is_slept_to_and_not_far_past() {
        for ms in [1u64, 5, 17, 33] {
            // The best of five tries: with every other test running beside it
            // the thread is sometimes not scheduled in time, which no timer
            // can help (one such run was 2.4 ms late at 5 ms); `Sleep` alone
            // was up to 2 ms late on every try.
            let mut best = Duration::MAX;
            for _ in 0..5 {
                let deadline = Instant::now() + Duration::from_millis(ms);
                sleep_until(deadline);
                assert!(Instant::now() >= deadline, "{ms} ms: woke early");
                best = best.min(Instant::now().saturating_duration_since(deadline));
            }
            assert!(best < Duration::from_millis(1), "{ms} ms: {best:?} late at best");
        }
    }

    #[test]
    fn even_pacing_is_off_unless_asked() {
        assert!(!even_pacing_asked(None));
        assert!(!even_pacing_asked(Some("0")));
        assert!(!even_pacing_asked(Some("")));
        assert!(even_pacing_asked(Some("1")));
        assert!(even_pacing_asked(Some(" on ")));
    }

    #[test]
    fn an_even_begin_keeps_the_schedule_unless_late() {
        let t0 = Instant::now();
        let i = Duration::from_millis(33);
        assert_eq!(even_begin(None, i, t0), t0);
        // A little over: the schedule, so the overs do not add up.
        assert_eq!(even_begin(Some(t0), i, t0 + Duration::from_millis(34)), t0 + i);
        // Late: from now; the next frame gets a whole interval.
        let late = t0 + Duration::from_millis(60);
        assert_eq!(even_begin(Some(t0), i, late), late);
    }

    #[test]
    fn a_passed_deadline_returns_at_once() {
        let started = Instant::now();
        sleep_until(started - Duration::from_millis(5));
        assert!(started.elapsed() < Duration::from_millis(1));
    }
}
