//! Automatic resolution: the render size follows the card's load, so the
//! frame rate holds at the title's cap.
//!
//! While DLSS, FSR or DittoSR upscales (`crate::dlss::upscaling`), each
//! second's frame line ([`second`]) feeds the frames a second and the
//! card's busy share. When the frame rate stays under the cap for
//! [`DOWN_AFTER`] seconds with the card the limit (busy at least
//! [`DOWN_BUSY`]%), the render size steps down one mode (performance to
//! ultra performance, say). When the rate holds at the cap with the card
//! idle for a good part of every frame (busy at most [`UP_BUSY`]%) for
//! [`UP_AFTER`] seconds, it steps up one, never above the mode chosen in the
//! settings (`crate::dlss::chosen_scale`). A step makes the title remake
//! its renderer's resources at its next frame reset, a short hitch, so
//! steps are rare: after each there is a pause of [`SETTLE`] seconds, and a
//! step up that had to be taken back within [`BOUNCE`] seconds doubles the
//! wait for the next one (to at most [`UP_AFTER_MOST`]).
//!
//! A step down must pay: once settled, [`PROBE`] seconds at the new size
//! are compared with the seconds that asked for it, and a frame rate up by
//! less than [`LEAST_GAIN`] takes the step back (`Undo`) and allows no
//! step down for [`NO_GAIN_HOLD`] seconds. Where the card's busy share is
//! its waits for the processor's submissions and not its drawing, a
//! smaller picture costs sharpness and gains nothing (a run that went to
//! ultra performance at 26 fps stayed at 25 to 27 fps, the card as busy).
//!
//! `MOONSHINE_AUTO_RES=0` (or `auto_resolution = off` in the menu's file)
//! turns it off; `MOONSHINE_AUTO_RES_FLOOR` (a part of the output's size,
//! 0.333 to 1) is the least render size it goes to, performance (0.5) by
//! default ([`DEFAULT_FLOOR`]).

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

/// The render sizes it steps between, largest first: the settings' modes
/// (native, ultra quality, quality, balanced, performance, ultra
/// performance).
const LADDER: [f64; 6] = [1.0, 0.77, 2.0 / 3.0, 0.58, 0.5, 1.0 / 3.0];

/// The rung it steps down to at most unless `MOONSHINE_AUTO_RES_FLOOR` says
/// otherwise: performance (0.5). Ultra performance renders a 1080p output
/// at 640x368, too soft to be worth it; and the card's busy share it goes
/// by counts the card waiting for the processor's submissions as busy, so a
/// title held back by the processor looked card-bound and stepped down to it
/// mid-game, never to come back (a run at 0.333 stayed 80 to 94% 'busy',
/// as at 0.5).
const DEFAULT_FLOOR: usize = 4;

/// Seconds under the cap, the card the limit, before a step down.
const DOWN_AFTER: usize = 4;
/// Under the cap: below this part of it.
const DOWN_RATE: f64 = 0.93;
/// The card is the limit: busy at least this share on average (percent).
const DOWN_BUSY: f64 = 80.0;
/// Seconds at the cap with the card idle enough before a step up.
const UP_AFTER: usize = 20;
/// The longest wait for a step up after steps that bounced.
const UP_AFTER_MOST: usize = 160;
/// At the cap: at least this part of it.
const UP_RATE: f64 = 0.97;
/// Idle enough: busy at most this share in every second (percent).
const UP_BUSY: f64 = 60.0;
/// Seconds nothing is decided after a step (the remake, and the frames
/// it costs, are not the new size's).
const SETTLE: u32 = 8;
/// A step down this soon after a step up: the step up bounced.
const BOUNCE: u64 = 60;
/// Seconds at a new, smaller size that tell whether it paid.
const PROBE: usize = 6;
/// The least gain in frames a second, as a part, a step down must bring.
const LEAST_GAIN: f64 = 1.05;
/// Seconds no step down is made after one that gained nothing.
const NO_GAIN_HOLD: u64 = 300;
/// Fewer draws a frame than this: a menu or a load, nothing is decided.
const LEAST_DRAWS: f64 = 300.0;

/// One second of the frame line.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Second {
    pub(crate) fps: f64,
    pub(crate) busy: f64,
    pub(crate) draws: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Down,
    Up,
    /// A step down taken back: it gained nothing.
    Undo,
}

struct State {
    /// The rung of [`LADDER`] asked for now.
    rung: usize,
    /// The rung of the chosen size, the highest it steps to.
    top: usize,
    /// The chosen size it was worked out from ([`crate::dlss::chosen_scale`]).
    chosen: f64,
    seconds: Vec<Second>,
    settle: u32,
    up_after: usize,
    /// Seconds counted since the start, and when the last step up was.
    now: u64,
    last_up: Option<u64>,
    /// After a step down: the frames a second before it, until the new
    /// size has been measured.
    probe: Option<f64>,
    /// No step down before this second.
    down_after: u64,
}

impl State {
    fn new(chosen: f64) -> Self {
        let top = rung_of(chosen);
        Self { rung: top, top, chosen, seconds: Vec::new(), settle: 0, up_after: UP_AFTER, now: 0, last_up: None, probe: None, down_after: 0 }
    }

    /// Takes one second; returns a step to make, if any.
    fn take(&mut self, s: Second, cap: f64, floor: usize) -> Option<Step> {
        self.now += 1;
        if self.settle > 0 {
            self.settle -= 1;
            self.seconds.clear();
            return None;
        }
        if s.draws < LEAST_DRAWS {
            self.seconds.clear();
            return None;
        }
        self.seconds.push(s);
        if let Some(before) = self.probe {
            if self.seconds.len() < PROBE {
                return None;
            }
            self.probe = None;
            let after = self.seconds.iter().map(|s| s.fps).sum::<f64>() / self.seconds.len() as f64;
            if after < before * LEAST_GAIN && self.rung > self.top {
                self.rung -= 1;
                self.down_after = self.now + NO_GAIN_HOLD;
                self.settle = SETTLE;
                self.seconds.clear();
                return Some(Step::Undo);
            }
        }
        let keep = self.up_after.max(DOWN_AFTER);
        if self.seconds.len() > keep {
            self.seconds.drain(..self.seconds.len() - keep);
        }
        let floor = if self.now < self.down_after { self.rung } else { floor };
        let step = decide(&self.seconds, cap, self.rung, self.top, floor, self.up_after)?;
        match step {
            Step::Undo => {}
            Step::Down => {
                let last = &self.seconds[self.seconds.len() - DOWN_AFTER..];
                self.probe = Some(last.iter().map(|s| s.fps).sum::<f64>() / last.len() as f64);
                self.rung += 1;
                if self.last_up.is_some_and(|at| self.now - at <= BOUNCE) {
                    self.up_after = (self.up_after * 2).min(UP_AFTER_MOST);
                }
            }
            Step::Up => {
                self.rung -= 1;
                self.last_up = Some(self.now);
            }
        }
        self.settle = SETTLE;
        self.seconds.clear();
        Some(step)
    }
}

/// The rung of [`LADDER`] nearest `scale`.
fn rung_of(scale: f64) -> usize {
    LADDER
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - scale).abs().total_cmp(&(b.1 - scale).abs()))
        .map_or(4, |(i, _)| i)
}

/// What the last seconds (newest last) ask of the rung `rung`, the cap
/// being `cap` frames a second.
fn decide(seconds: &[Second], cap: f64, rung: usize, top: usize, floor: usize, up_after: usize) -> Option<Step> {
    if rung < floor && seconds.len() >= DOWN_AFTER {
        let last = &seconds[seconds.len() - DOWN_AFTER..];
        let slow = last.iter().all(|s| s.fps < cap * DOWN_RATE);
        let busy = last.iter().map(|s| s.busy).sum::<f64>() / last.len() as f64;
        if slow && busy >= DOWN_BUSY {
            return Some(Step::Down);
        }
    }
    if rung > top && seconds.len() >= up_after {
        let last = &seconds[seconds.len() - up_after..];
        if last.iter().all(|s| s.fps >= cap * UP_RATE && s.busy <= UP_BUSY) {
            return Some(Step::Up);
        }
    }
    None
}

/// `MOONSHINE_AUTO_RES`: on unless `0`, `off`, `false` or `no`.
fn on() -> bool {
    match ON.load(Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let off = std::env::var("MOONSHINE_AUTO_RES")
                .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
            let _ = ON.compare_exchange(0, if off { 1 } else { 2 }, Relaxed, Relaxed);
            !off
        }
    }
}

/// [`on`]'s state: 0 not read yet, 1 off, 2 on.
static ON: AtomicU32 = AtomicU32::new(0);

/// Switched while the title runs (the menu). Turned off, the render size
/// goes back to the chosen one at the title's next frame reset.
pub fn set_on(on: bool) {
    ON.store(if on { 2 } else { 1 }, Relaxed);
    if !on {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        *state = None;
        crate::dlss::ask_scale_auto(crate::dlss::chosen_scale());
    }
    tracing::info!(on, "automatic resolution: switched in the menu");
}

/// The rung of the least render size ([`MOONSHINE_AUTO_RES_FLOOR`]).
fn floor() -> usize {
    static FLOOR: OnceLock<usize> = OnceLock::new();
    *FLOOR.get_or_init(|| {
        std::env::var("MOONSHINE_AUTO_RES_FLOOR")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| (0.33..=1.0).contains(v))
            .map_or(DEFAULT_FLOOR, rung_of)
    })
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The render size the automatic resolution asks for now (`f32` bits; 0
/// before its first step), for the overlay and the log.
static ASKED: AtomicU32 = AtomicU32::new(0);

/// One second of the frame line: `fps` frames a second, the card `busy`
/// percent busy (`None` without the card's clock: nothing is decided),
/// `draws` a frame.
pub(crate) fn second(fps: f64, busy: Option<f64>, draws: f64) {
    if !on() || !crate::dlss::upscaling() {
        return;
    }
    let Some(busy) = busy else { return };
    let cap = crate::frame::interval().map_or(30.0, |i| 1.0 / i.as_secs_f64().max(1e-3));
    let chosen = crate::dlss::chosen_scale();
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let s = state.get_or_insert_with(|| {
        tracing::info!(
            chosen = format_args!("{chosen:.3}"),
            floor = format_args!("{:.3}", LADDER[floor()]),
            "automatic resolution: the render size follows the card's load to hold the frame cap (MOONSHINE_AUTO_RES=0: off)"
        );
        State::new(chosen)
    });
    if (s.chosen - chosen).abs() > 1e-3 {
        // The settings chose another size: start from it.
        *s = State::new(chosen);
        crate::dlss::ask_scale_auto(chosen);
        return;
    }
    let floor = floor().max(s.top);
    let from = LADDER[s.rung];
    let Some(step) = s.take(Second { fps, busy, draws }, cap, floor) else { return };
    let to = LADDER[s.rung];
    ASKED.store((to as f32).to_bits(), Relaxed);
    crate::dlss::ask_scale_auto(to);
    tracing::info!(
        step = ?step,
        fps = format_args!("{fps:.1}"),
        cap = format_args!("{cap:.1}"),
        busy = format_args!("{busy:.0}"),
        from = format_args!("{from:.3}"),
        to = format_args!("{to:.3}"),
        next_step_up_after_s = s.up_after,
        "automatic resolution: render size changed"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sec(fps: f64, busy: f64) -> Second {
        Second { fps, busy, draws: 5000.0 }
    }

    /// Unasked, it steps down to performance at most, never ultra performance:
    /// from performance, a slow, 'busy' stretch changes nothing.
    #[test]
    fn the_default_floor_is_performance() {
        assert_eq!(LADDER[DEFAULT_FLOOR], 0.5);
        let mut s = State::new(0.5);
        for _ in 0..30 {
            assert_eq!(s.take(sec(24.0, 95.0), 30.0, DEFAULT_FLOOR.max(s.top)), None);
        }
        assert_eq!(LADDER[s.rung], 0.5);
    }

    #[test]
    fn a_slow_card_bound_stretch_steps_down_once_then_settles() {
        let mut s = State::new(0.5);
        assert_eq!(s.rung, 4);
        for _ in 0..DOWN_AFTER - 1 {
            assert_eq!(s.take(sec(22.0, 85.0), 30.0, 5), None);
        }
        assert_eq!(s.take(sec(22.0, 85.0), 30.0, 5), Some(Step::Down));
        assert_eq!(s.rung, 5);
        // Nothing during the pause, and never below the floor (the step
        // paid: 22 to 25 fps, so it is kept).
        for _ in 0..SETTLE + DOWN_AFTER as u32 + PROBE as u32 + 5 {
            assert_eq!(s.take(sec(25.0, 95.0), 30.0, 5), None);
        }
    }

    #[test]
    fn a_step_down_that_gains_nothing_is_taken_back_and_held() {
        let mut s = State::new(0.5);
        for _ in 0..DOWN_AFTER - 1 {
            assert_eq!(s.take(sec(26.0, 85.0), 30.0, 5), None);
        }
        assert_eq!(s.take(sec(26.0, 85.0), 30.0, 5), Some(Step::Down));
        assert_eq!(s.rung, 5);
        for _ in 0..SETTLE as usize + PROBE - 1 {
            assert_eq!(s.take(sec(26.5, 85.0), 30.0, 5), None);
        }
        assert_eq!(s.take(sec(26.5, 85.0), 30.0, 5), Some(Step::Undo));
        assert_eq!(s.rung, 4);
        // Still slow and busy: no step down for the hold.
        for _ in 0..200 {
            assert_eq!(s.take(sec(26.0, 85.0), 30.0, 5), None);
        }
    }

    #[test]
    fn a_step_down_that_pays_is_kept() {
        let mut s = State::new(0.5);
        for _ in 0..DOWN_AFTER {
            s.take(sec(24.0, 90.0), 30.0, 5);
        }
        assert_eq!(s.rung, 5);
        for _ in 0..SETTLE as usize + PROBE + 10 {
            assert_eq!(s.take(sec(29.0, 85.0), 30.0, 5), None);
        }
        assert_eq!(s.rung, 5);
    }

    #[test]
    fn slow_but_not_card_bound_does_not_step() {
        let mut s = State::new(0.5);
        for _ in 0..30 {
            assert_eq!(s.take(sec(22.0, 60.0), 30.0, 5), None);
        }
    }

    #[test]
    fn menus_and_loads_decide_nothing() {
        let mut s = State::new(0.5);
        for _ in 0..30 {
            assert_eq!(s.take(Second { fps: 10.0, busy: 99.0, draws: 20.0 }, 30.0, 5), None);
        }
    }

    #[test]
    fn steps_up_only_after_a_long_idle_stretch_and_never_above_the_chosen() {
        let mut s = State::new(0.5);
        s.rung = 5;
        for _ in 0..UP_AFTER - 1 {
            assert_eq!(s.take(sec(30.0, 50.0), 30.0, 5), None);
        }
        assert_eq!(s.take(sec(30.0, 50.0), 30.0, 5), Some(Step::Up));
        assert_eq!(s.rung, 4);
        for _ in 0..200 {
            assert_eq!(s.take(sec(30.0, 20.0), 30.0, 5), None);
        }
    }

    #[test]
    fn a_step_up_taken_back_soon_doubles_the_next_wait() {
        let mut s = State::new(0.5);
        s.rung = 5;
        for _ in 0..UP_AFTER {
            s.take(sec(30.0, 50.0), 30.0, 5);
        }
        assert_eq!(s.rung, 4);
        for _ in 0..SETTLE {
            s.take(sec(22.0, 90.0), 30.0, 5);
        }
        let mut stepped = None;
        for _ in 0..DOWN_AFTER {
            stepped = s.take(sec(22.0, 90.0), 30.0, 5);
        }
        assert_eq!(stepped, Some(Step::Down));
        assert_eq!(s.up_after, UP_AFTER * 2);
    }

    #[test]
    fn rungs_follow_the_settings_modes() {
        assert_eq!(rung_of(0.5), 4);
        assert_eq!(rung_of(1.0 / 3.0), 5);
        assert_eq!(rung_of(2.0 / 3.0), 2);
        assert_eq!(rung_of(1.0), 0);
    }
}
