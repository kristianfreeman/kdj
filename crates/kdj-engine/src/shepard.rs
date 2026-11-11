//! Shepard: the deck as an endless riser (or faller). Tones an octave
//! apart glide up together; each fades in at the bottom of the range and out
//! at the top, so the sound climbs forever and never arrives.
//!
//! The glide is on the shared timeline's beat: an octave takes a whole
//! number of bars, and every octave starts on a bar line, so the rise moves
//! with the music on the other deck. Saw (bright) or triangle (soft), like
//! a DJM's Mobius. Play starts it on the next beat with a short fade; stop
//! fades it out.
//!
//! Realtime-safe: `render` and the setters only touch what's here.

use std::f64::consts::TAU;

/// Tones in the stack, an octave apart: the range is this many octaves.
const TONES: usize = 8;
/// The bottom of the range, in Hz (A0); the top is eight octaves up.
const LOWEST: f64 = 27.5;
/// Fade in and out, in seconds: fast enough to start on the beat, slow
/// enough never to click.
const FADE_SECS: f64 = 0.03;
/// Overall level: the tones sum to about 4 at their loudest, a saw peaks at 1.
const GAIN: f64 = 0.18;

/// How many bars an octave takes.
pub const BARS: [u32; 4] = [1, 2, 4, 8];
const BEATS_PER_BAR: f64 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Wave {
    #[default]
    Saw,
    Triangle,
}

/// What the screen shows. Copied out every block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShepardView {
    pub running: bool,
    /// Started: sounds from the next beat.
    pub starting: bool,
    pub rising: bool,
    /// Bars an octave takes.
    pub bars: u32,
    pub wave: Wave,
    /// The beat it plays on (the followed deck's, or the timeline's), as of the last block.
    pub beat: f64,
    /// The tempo it plays at.
    pub bpm: f64,
}

impl ShepardView {
    /// Where the stack is in its octave at `beat`, 0 to 1: how far each tone
    /// has climbed (or fallen) since the last octave began.
    #[must_use]
    pub fn phase(&self, beat: f64) -> f64 {
        let p = (beat / (f64::from(self.bars) * BEATS_PER_BAR)).rem_euclid(1.0);
        if self.rising { p } else { 1.0 - p }
    }

    /// How loud a tone `octaves` up the range (0 to `TONES`) is, 0 to 1:
    /// silent at both ends, loudest in the middle.
    #[must_use]
    pub fn loudness(octaves: f64) -> f64 {
        (-0.5f64).mul_add((TAU * octaves / tones_f64()).cos(), 0.5)
    }

    /// Tones in the stack.
    #[must_use]
    pub const fn tones() -> usize {
        TONES
    }
}

#[derive(Debug)]
pub struct Shepard {
    running: bool,
    start_at: Option<f64>,
    rising: bool,
    bars: u32,
    wave: Wave,
    /// Each tone's oscillator phase, 0 to 1.
    phases: [f64; TONES],
    /// 0 silent to 1 full, moving towards `running`.
    level: f64,
    beat: f64,
    bpm: f64,
    sample_rate: f64,
}

impl Shepard {
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self {
            running: false,
            start_at: None,
            rising: true,
            bars: 2,
            wave: Wave::Saw,
            phases: [0.0; TONES],
            level: 0.0,
            beat: 0.0,
            bpm: 0.0,
            sample_rate: f64::from(sample_rate),
        }
    }

    /// Fill `out` (interleaved stereo) with the next block, heard from the
    /// timeline's `beat` at `bpm`. Silent and nearly free while stopped.
    pub fn render(&mut self, out: &mut [f32], beat: f64, bpm: f64) {
        out.fill(0.0);
        (self.beat, self.bpm) = (beat, bpm);
        if self.start_at.is_some_and(|s| beat >= s - 1e-9) {
            self.start_at = None;
            self.running = true;
        }
        if !self.running && self.level <= 0.0 {
            return;
        }
        let per_frame = if bpm.is_finite() && bpm > 0.0 { bpm / 60.0 / self.sample_rate } else { 0.0 };
        let fade = 1.0 / (FADE_SECS * self.sample_rate);
        let view = self.view();
        let mut b = beat;
        for frame in out.as_chunks_mut::<2>().0 {
            let target = if self.running { 1.0 } else { 0.0 };
            self.level = if self.level < target { (self.level + fade).min(1.0) } else { (self.level - fade).max(0.0) };
            let p = view.phase(b);
            let mut sum = 0.0;
            for (k, phase) in self.phases.iter_mut().enumerate() {
                let octaves = index_f64(k) + p;
                let freq = LOWEST * octaves.exp2();
                let dt = freq / self.sample_rate;
                sum = ShepardView::loudness(octaves).mul_add(wave(self.wave, *phase, dt), sum);
                *phase = (*phase + dt).fract();
            }
            #[expect(clippy::cast_possible_truncation, reason = "an audio sample, well inside f32")]
            let s = (sum * GAIN * self.level) as f32;
            frame[0] = s;
            frame[1] = s;
            b += per_frame;
        }
    }

    pub fn play_pause(&mut self) {
        if self.running || self.start_at.is_some() {
            self.stop();
        } else {
            self.start_at = Some((self.beat - 1e-9).ceil());
        }
    }

    /// Stop: it fades out.
    pub const fn stop(&mut self) {
        self.running = false;
        self.start_at = None;
    }

    pub const fn set_rising(&mut self, rising: bool) {
        self.rising = rising;
    }

    /// Bars an octave takes; one of `BARS`, anything else ignored.
    pub fn set_bars(&mut self, bars: u32) {
        if BARS.contains(&bars) {
            self.bars = bars;
        }
    }

    /// An octave `by` steps of `BARS` longer (shorter if negative).
    pub fn bars_by(&mut self, by: isize) {
        let at = BARS.iter().position(|&b| b == self.bars).unwrap_or(1);
        let to = at.saturating_add_signed(by).min(BARS.len() - 1);
        self.bars = BARS[to];
    }

    pub const fn set_wave(&mut self, wave: Wave) {
        self.wave = wave;
    }

    #[must_use]
    pub const fn view(&self) -> ShepardView {
        ShepardView {
            running: self.running,
            starting: self.start_at.is_some(),
            rising: self.rising,
            bars: self.bars,
            wave: self.wave,
            beat: self.beat,
            bpm: self.bpm,
        }
    }
}

/// One sample of `wave` at `phase` (0 to 1), stepping `dt` a sample. The
/// saw's jump is smoothed (`PolyBLEP`) so the high tones don't alias.
fn wave(w: Wave, phase: f64, dt: f64) -> f64 {
    match w {
        Wave::Saw => 2.0f64.mul_add(phase, -1.0) - blep(phase, dt),
        Wave::Triangle => (-4.0f64).mul_add((phase - 0.5).abs(), 1.0),
    }
}

/// The `PolyBLEP` correction around a saw's jump at phase 0.
fn blep(phase: f64, dt: f64) -> f64 {
    if dt <= 0.0 {
        0.0
    } else if phase < dt {
        let t = phase / dt;
        (-t).mul_add(t, t + t) - 1.0
    } else if phase > 1.0 - dt {
        let t = (phase - 1.0) / dt;
        t.mul_add(t, t + t) + 1.0
    } else {
        0.0
    }
}

#[expect(clippy::cast_precision_loss, reason = "a tone index: tiny")]
const fn index_f64(i: usize) -> f64 {
    i as f64
}

const fn tones_f64() -> f64 {
    index_f64(TONES)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;

    fn rms(x: &[f32]) -> f32 {
        let n = x.len().max(1);
        #[expect(clippy::cast_precision_loss, reason = "a block's length")]
        let n = n as f32;
        (x.iter().map(|v| v * v).sum::<f32>() / n).sqrt()
    }

    #[test]
    fn silent_until_the_next_beat_then_it_sounds() {
        let mut s = Shepard::new(SR);
        let mut out = vec![0.0; 256];
        s.render(&mut out, 3.5, 120.0);
        s.play_pause();
        s.render(&mut out, 3.6, 120.0);
        assert!(rms(&out) < 1e-9 && s.view().starting);
        s.render(&mut out, 4.0, 120.0);
        let mut loud = 0.0;
        for i in 0..40 {
            s.render(&mut out, f64::from(i).mul_add(0.0053, 4.0), 120.0);
            loud = rms(&out);
        }
        assert!(s.view().running && loud > 0.05, "{loud}");
    }

    #[test]
    fn stopping_fades_out_instead_of_cutting() {
        let mut s = Shepard::new(SR);
        let mut out = vec![0.0; 512];
        s.play_pause();
        for _ in 0..20 {
            s.render(&mut out, 0.0, 120.0);
        }
        s.play_pause();
        s.render(&mut out, 0.0, 120.0);
        // The first frames still sound, the fade under way.
        assert!(out[..64].iter().any(|v| v.abs() > 1e-3));
        for _ in 0..10 {
            s.render(&mut out, 0.0, 120.0);
        }
        assert!(rms(&out) < 1e-9);
    }

    #[test]
    fn an_octave_takes_its_bars_and_falling_runs_the_other_way() {
        let mut v = Shepard::new(SR).view();
        v.bars = 2;
        assert!((v.phase(4.0) - 0.5).abs() < 1e-12, "a bar in, halfway up");
        assert!(v.phase(8.0).abs() < 1e-12, "two bars: the octave starts again");
        v.rising = false;
        assert!((v.phase(2.0) - 0.75).abs() < 1e-12);
    }

    #[test]
    fn tones_fade_in_at_the_bottom_and_out_at_the_top() {
        assert!(ShepardView::loudness(0.0) < 1e-12);
        assert!((ShepardView::loudness(tones_f64() / 2.0) - 1.0).abs() < 1e-12);
        assert!(ShepardView::loudness(tones_f64()) < 1e-12);
    }

    #[test]
    fn it_never_clips() {
        for w in [Wave::Saw, Wave::Triangle] {
            let mut s = Shepard::new(SR);
            s.set_wave(w);
            s.play_pause();
            let mut out = vec![0.0; 1024];
            let mut peak = 0.0f32;
            for i in 0..400 {
                s.render(&mut out, f64::from(i) * 0.04, 120.0);
                peak = out.iter().fold(peak, |p, v| p.max(v.abs()));
            }
            assert!(peak < 0.99 && peak > 0.2, "{w:?} {peak}");
        }
    }
}
