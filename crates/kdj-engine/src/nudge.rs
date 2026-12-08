//! Nudging: pushing a playing deck's phase into line with another.
//!
//! - Push (a NUDGE button): a press is a quick push of about 10 ms, like
//!   flicking a jog wheel, so a few taps fix a flam you can hear. Held past
//!   a moment it keeps pushing, building, to catch up a big drift.
//! - Jog: turned like a jog wheel's edge, an encoder bends the speed in
//!   step with how fast it turns: a slow turn a little, a fast one a lot,
//!   and when it stops turning the speed settles back. Its ticks' spacing
//!   gives the turning speed, so a steady turn is a steady bend.
//! - Step: an instant shift by a few milliseconds (handled by the engine as a
//!   jump), for exact trims.

/// A NUDGE press's push fades with this time constant.
const NUDGE_DECAY_SECS: f64 = 0.2;

#[derive(Clone, Copy, Debug)]
pub struct NudgeConfig {
    /// Speed a press adds, decaying like a jog tick's, as a fraction of
    /// speed (0.01 = 1%).
    pub push: f64,
    /// Held this long, a press keeps pushing.
    pub hold_after_secs: f64,
    /// Bend when it starts to, as a fraction of speed.
    pub hold_start: f64,
    /// Bend after holding for `hold_ramp_secs`.
    pub hold_max: f64,
    pub hold_ramp_secs: f64,
    /// Bend per jog tick a second of turning: at 10 ticks a second, ten times this.
    pub jog_gain: f64,
    /// A first tick, or one after a pause, counts as turning this fast (ticks a second).
    pub jog_start: f64,
    /// Once the ticks stop, the bend settles back with this time constant.
    pub jog_decay_secs: f64,
    /// The jog bends at most this much, either way.
    pub jog_max: f64,
    /// Size of a phase step.
    pub step_secs: f64,
    /// Total bend never exceeds this.
    pub max_bend: f64,
}

impl Default for NudgeConfig {
    fn default() -> Self {
        // A tap moves ~10 ms; a 1 s hold ~30 ms, 2 s ~90 ms. The jog: 10
        // ticks a second bends 2.5%, 30 a second 7.5%; a lone tick ~5 ms.
        Self {
            push: 0.05,
            hold_after_secs: 0.3,
            hold_start: 0.02,
            hold_max: 0.06,
            hold_ramp_secs: 1.0,
            jog_gain: 0.0025,
            jog_start: 8.0,
            jog_decay_secs: 0.08,
            jog_max: 0.16,
            step_secs: 0.002,
            max_bend: 0.16,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Nudge {
    pub cfg: NudgeConfig,
    forward: bool,
    back: bool,
    held_secs: f64,
    /// The push a NUDGE press gives, fading.
    jog: f64,
    /// How fast the jog's turning, ticks a second (negative: backwards).
    turning: f64,
    /// Seconds since its last tick.
    since_tick: f64,
    /// When, after its last tick, the next one was due: past it, the turning's stopped.
    due: f64,
}

impl Nudge {
    #[must_use]
    pub const fn new(cfg: NudgeConfig) -> Self {
        Self {
            cfg,
            forward: false,
            back: false,
            held_secs: 0.0,
            jog: 0.0,
            turning: 0.0,
            since_tick: f64::INFINITY,
            due: 0.0,
        }
    }

    pub fn hold(&mut self, dir: f64, held: bool) {
        if held {
            self.jog = dir.mul_add(self.cfg.push, self.jog);
        }
        if dir > 0.0 {
            self.forward = held;
        } else {
            self.back = held;
        }
        self.held_secs = 0.0;
    }

    /// A jog tick, `dir` 1 or -1. Ticks coming on in the same direction say
    /// how fast it's turning; a first one starts it at `jog_start`.
    pub fn jog(&mut self, dir: f64) {
        let same_way = self.turning * dir > 0.0;
        let spaced = 1.0 / self.since_tick.max(0.01);
        self.turning = if same_way && spaced > self.cfg.jog_start / 4.0 {
            // A tick every so often: average it in, so a steady turn reads steady.
            0.5f64.mul_add(self.turning, 0.5 * dir * spaced)
        } else {
            dir * self.cfg.jog_start
        };
        self.since_tick = 0.0;
        self.due = 1.5 / self.turning.abs();
    }

    /// Current bend, as a fraction of speed.
    #[must_use]
    pub fn bend(&self) -> f64 {
        let dir = i8::from(self.forward) - i8::from(self.back);
        let holding = self.held_secs - self.cfg.hold_after_secs;
        let ramp = (holding / self.cfg.hold_ramp_secs).min(1.0);
        let hold = if holding < 0.0 {
            0.0
        } else {
            f64::from(dir) * (self.cfg.hold_max - self.cfg.hold_start).mul_add(ramp, self.cfg.hold_start)
        };
        let jog = (self.turning * self.cfg.jog_gain).clamp(-self.cfg.jog_max, self.cfg.jog_max);
        (hold + self.jog + jog).clamp(-self.cfg.max_bend, self.cfg.max_bend)
    }

    /// Move time on by `secs` of playback: holds ramp up, jogs decay.
    pub fn advance(&mut self, secs: f64) {
        if self.forward != self.back {
            self.held_secs += secs;
        }
        self.jog *= (-secs / NUDGE_DECAY_SECS).exp();
        if self.jog.abs() < 1e-6 {
            self.jog = 0.0;
        }
        // Still turning while the next tick is about due; after that it settles back.
        self.since_tick += secs;
        if self.turning != 0.0 && self.since_tick > self.due {
            self.turning *= (-secs / self.cfg.jog_decay_secs).exp();
            if self.turning.abs() < 0.05 {
                self.turning = 0.0;
            }
        }
    }

    /// Forget any jog speed (e.g. on stop).
    pub const fn settle(&mut self) {
        self.jog = 0.0;
        self.turning = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Phase moved (seconds) by a nudge, integrated in 1 ms steps.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a short positive duration in 1 ms steps; truncation is the intended step count"
    )]
    fn phase_moved(n: &mut Nudge, secs: f64) -> f64 {
        let dt = 0.001;
        (0..(secs / dt) as usize)
            .map(|_| {
                let b = n.bend();
                n.advance(dt);
                b * dt
            })
            .sum()
    }

    #[test]
    fn a_tap_moves_about_ten_ms_and_a_hold_keeps_going() {
        let mut n = Nudge::new(NudgeConfig::default());
        n.hold(1.0, true);
        let mut tap = phase_moved(&mut n, 0.15);
        n.hold(1.0, false);
        tap += phase_moved(&mut n, 2.0);
        assert!((0.009..0.011).contains(&tap), "tap moved {:.1} ms", tap * 1000.0);
        let mut n = Nudge::new(NudgeConfig::default());
        n.hold(-1.0, true);
        let hold = phase_moved(&mut n, 1.0);
        assert!((-0.035..-0.025).contains(&hold), "1 s hold moved {:.1} ms", hold * 1000.0);
        let hold = hold + phase_moved(&mut n, 1.0);
        assert!((-0.1..-0.08).contains(&hold), "2 s hold moved {:.1} ms", hold * 1000.0);
    }

    #[test]
    fn a_lone_jog_tick_moves_a_few_milliseconds_and_settles() {
        let mut n = Nudge::new(NudgeConfig::default());
        n.jog(1.0);
        let moved = phase_moved(&mut n, 2.0);
        assert!((0.003..0.008).contains(&moved), "tick moved {:.2} ms", moved * 1000.0);
        assert!(n.bend().abs() < 1e-4);
    }

    /// Turn at `per_sec` ticks a second for `secs`, in 1 ms steps; the bend
    /// at every step.
    fn turn(n: &mut Nudge, per_sec: f64, secs: f64) -> Vec<f64> {
        let dt = 0.001;
        let every = 1.0 / per_sec;
        let mut next = 0.0;
        let steps = (0..).map(|i| f64::from(i) * dt).take_while(|t| *t < secs);
        steps
            .map(|t| {
                if t >= next {
                    n.jog(1.0);
                    next += every;
                }
                n.advance(dt);
                n.bend()
            })
            .collect()
    }

    fn last(bends: &[f64]) -> f64 {
        bends.last().copied().unwrap_or_default()
    }

    #[test]
    fn turning_faster_bends_more_and_letting_go_settles_back() {
        let slow = last(&turn(&mut Nudge::new(NudgeConfig::default()), 10.0, 1.0));
        let fast = last(&turn(&mut Nudge::new(NudgeConfig::default()), 30.0, 1.0));
        assert!((0.02..0.03).contains(&slow), "10 ticks/s: {slow}");
        assert!((0.065..0.085).contains(&fast), "30 ticks/s: {fast}");
        let mut n = Nudge::new(NudgeConfig::default());
        turn(&mut n, 30.0, 1.0);
        phase_moved(&mut n, 0.5);
        assert!(n.bend().abs() < 1e-3, "let go: {}", n.bend());
    }

    #[test]
    fn a_steady_turn_is_a_steady_bend() {
        let bends = turn(&mut Nudge::new(NudgeConfig::default()), 12.0, 1.0);
        let settled = bends.get(500..).unwrap_or_default();
        let lo = settled.iter().copied().fold(f64::MAX, f64::min);
        let hi = settled.iter().copied().fold(f64::MIN, f64::max);
        assert!(hi - lo < 0.003, "wobbles {lo}..{hi}");
    }

    #[test]
    fn releasing_stops_pushing() {
        let mut n = Nudge::new(NudgeConfig::default());
        n.hold(-1.0, true);
        phase_moved(&mut n, 1.5);
        n.hold(-1.0, false);
        phase_moved(&mut n, 2.0);
        assert!(n.bend().abs() < 1e-4, "only the press's push was left, and it's gone");
    }
}
