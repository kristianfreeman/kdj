//! Steps: the deck as a drum machine. Eight voices, each a sample, play a
//! pattern of sixteen steps, sixteenth notes in one bar.
//!
//! There's no clock of its own. Each block it's handed the shared
//! timeline's beat and tempo (Ableton Link's, or the local session's), and
//! step 1 falls on the timeline's bar line, so the pattern sits in time with
//! the other deck wherever it's playing. It starts on the next beat.
//!
//! A fill is a second layer of steps, as on an Elektron: they play only
//! while FILL is on, on top of the pattern, and while it's on a tap on a
//! step sets or clears a fill step instead.
//!
//! A roll repeats one voice: held, at a fixed rate; or as a build over a
//! number of bars from the next bar line, quarter notes doubling up to
//! thirty-seconds and getting louder, ending on the downbeat after it (the
//! drop). Rolls play whether or not the pattern is running, so a stopped
//! drum deck can roll into a track on the other deck.
//!
//! Realtime-safe: `render` and every setter only touch what's already here.
//! A sample replaced by `set_sample` is handed back for the caller to free
//! off the audio thread.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, ensure};

use crate::analysis::{decode, resample};

pub const VOICES: usize = 8;
pub const STEPS: usize = 16;
/// The clock ticks in thirty-seconds, the fastest roll; a step is two ticks.
const TICKS_PER_BEAT: f64 = 8.0;
const TICKS_PER_STEP: i64 = 2;
/// Ticks in the pattern, which repeats every bar.
const TICKS_PER_BAR: i64 = 32;
/// Beats in a bar.
const BAR: f64 = 4.0;
/// Ticks a clock may step forward between blocks and still have them all
/// played: a sixteenth.
const MAX_SKIP: i64 = 2;
/// A hit that cuts off the one before it fades that one out over this many
/// frames (~1.3 ms at 48 kHz), so it never clicks.
const FADE: usize = 64;
/// A build starts this loud and rises to full.
const BUILD_FROM_GAIN: f32 = 0.35;
/// The longest sample a voice takes: a one-shot, not a track.
const MAX_SAMPLE_SECS: u32 = 20;

/// The decays a voice can have, in seconds: the whole sample, then long to short.
pub const DECAYS: [Option<f64>; 4] = [None, Some(0.6), Some(0.25), Some(0.08)];
/// Held rolls, in beats: eighths, sixteenths, thirty-seconds.
pub const ROLLS: [f64; 3] = [0.5, 0.25, 0.125];
/// Builds, in bars.
pub const BUILDS: [u32; 3] = [4, 8, 16];

/// One step of one voice: it plays, at the voice's level, or it doesn't.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hit {
    #[default]
    Off,
    On,
}

impl Hit {
    /// What a tap on the step makes it: on if off, off if on.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::On,
            Self::On => Self::Off,
        }
    }
}

/// Every voice's steps.
pub type Pattern = [[Hit; STEPS]; VOICES];

/// A one-shot, decoded and at the device's sample rate.
pub struct Sample {
    /// Changes on every load, so the screen can tell samples apart.
    pub id: u64,
    /// The file's name, without its extension.
    pub name: String,
    /// Interleaved stereo.
    pub samples: Vec<f32>,
}

impl std::fmt::Debug for Sample {
    // Not derived: the samples.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sample")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("frames", &self.frames())
            .finish_non_exhaustive()
    }
}

impl Sample {
    #[must_use]
    pub const fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    /// Load the audio file at `path` for playing at `sample_rate`. Not on the
    /// audio thread.
    ///
    /// # Errors
    ///
    /// If it can't be decoded or resampled, or runs past twenty seconds.
    pub fn load(path: &Path, sample_rate: u32) -> Result<Self> {
        let name = path.file_stem().map_or_else(|| "sample".into(), |s| s.to_string_lossy().into_owned());
        let max = (MAX_SAMPLE_SECS * sample_rate) as usize;
        let decoded = decode::decode(path, Some(max)).with_context(|| format!("loading the sample {name}"))?;
        let samples = resample::resample(decoded.samples, decoded.sample_rate, sample_rate)?;
        Ok(Self::new(name, samples))
    }

    /// From interleaved stereo already at the device's rate.
    #[must_use]
    pub fn new(name: String, samples: Vec<f32>) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self { id: NEXT.fetch_add(1, Ordering::Relaxed), name, samples }
    }

    /// From the bytes of a whole file (a sample on another kdj, or one built
    /// in). `ext` hints at the format.
    ///
    /// # Errors
    ///
    /// As `load`.
    pub fn from_bytes(name: String, bytes: Vec<u8>, ext: Option<&str>, sample_rate: u32) -> Result<Self> {
        let max = (MAX_SAMPLE_SECS * sample_rate) as usize;
        let decoded = decode::decode_bytes(bytes, ext, Some(max))?;
        ensure!(!decoded.samples.is_empty(), "the sample {name} is empty");
        let samples = resample::resample(decoded.samples, decoded.sample_rate, sample_rate)?;
        Ok(Self::new(name, samples))
    }
}

/// How a voice's hits sound over time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Envelope {
    /// Seconds to fade in, softening a sample's click.
    pub attack: f64,
    /// Seconds from the hit to silence, falling away faster at first; None
    /// plays the whole sample.
    pub decay: Option<f64>,
}

impl Default for Envelope {
    fn default() -> Self {
        Self { attack: 0.0, decay: None }
    }
}

impl Envelope {
    /// The gain `frame` frames into a hit; None once it's over.
    #[expect(clippy::cast_precision_loss, reason = "frame counts within a one-shot, far below 2^24")]
    fn gain(self, frame: usize, sample_rate: f64) -> Option<f32> {
        let t = frame as f64 / sample_rate;
        let mut g = if self.attack > 0.0 && t < self.attack { t / self.attack } else { 1.0 };
        if let Some(d) = self.decay {
            if t >= d {
                return None;
            }
            let left = 1.0 - t / d;
            g *= left * left;
        }
        #[expect(clippy::cast_possible_truncation, reason = "a gain between 0 and 1")]
        Some(g as f32)
    }
}

/// A hit sounding: where it's got to in the sample, and how loud.
#[derive(Clone, Copy, Debug)]
struct Sounding {
    frame: usize,
    gain: f32,
}

#[derive(Debug)]
struct Voice {
    sample: Option<Arc<Sample>>,
    level: f32,
    envelope: Envelope,
    muted: bool,
    now: Option<Sounding>,
    /// The hit before, fading out under the new one: frames of fade left.
    tail: Option<(Sounding, usize)>,
}

impl Voice {
    const fn new() -> Self {
        Self {
            sample: None,
            level: 1.0,
            envelope: Envelope { attack: 0.0, decay: None },
            muted: false,
            now: None,
            tail: None,
        }
    }

    fn trigger(&mut self, gain: f32) {
        if self.sample.is_none() {
            return;
        }
        if let Some(old) = self.now.take() {
            self.tail = Some((old, FADE));
        }
        self.now = Some(Sounding { frame: 0, gain: gain * self.level });
    }

    /// Add this voice to `out` (interleaved stereo).
    fn mix(&mut self, out: &mut [f32], sample_rate: f64) {
        let Some(sample) = self.sample.as_deref() else {
            self.now = None;
            self.tail = None;
            return;
        };
        let env = self.envelope;
        if let Some(s) = &mut self.now
            && !play(sample, s, env, sample_rate, out, None)
        {
            self.now = None;
        }
        if let Some((s, left)) = &mut self.tail
            && !play(sample, s, env, sample_rate, out, Some(left))
        {
            self.tail = None;
        }
    }
}

/// Play `s` of `sample` into `out`, fading out over `fade` frames if given.
/// Whether it's still sounding after.
#[expect(clippy::cast_precision_loss, reason = "a fade is at most FADE (64) frames, exact in f32")]
fn play(
    sample: &Sample,
    s: &mut Sounding,
    env: Envelope,
    sample_rate: f64,
    out: &mut [f32],
    mut fade: Option<&mut usize>,
) -> bool {
    for frame in out.as_chunks_mut::<2>().0 {
        let at = s.frame * 2;
        let Some(&[left, right]) = sample.samples.get(at..at + 2).and_then(|x| x.as_array::<2>()) else {
            return false;
        };
        let Some(shape) = env.gain(s.frame, sample_rate) else { return false };
        let mut gain = s.gain * shape;
        if let Some(rest) = fade.as_deref_mut() {
            if *rest == 0 {
                return false;
            }
            gain *= *rest as f32 / FADE as f32;
            *rest -= 1;
        }
        frame[0] = left.mul_add(gain, frame[0]);
        frame[1] = right.mul_add(gain, frame[1]);
        s.frame += 1;
    }
    true
}

/// A held roll: `voice` every `every` beats.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Roll {
    pub voice: usize,
    pub every: f64,
}

/// A build: a roll on `voice` from beat `from` to `to`, speeding up and
/// getting louder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Build {
    pub voice: usize,
    pub from: f64,
    pub to: f64,
}

impl Build {
    /// How far through it `beat` is, 0 to 1.
    fn progress(self, beat: f64) -> f64 {
        ((beat - self.from) / (self.to - self.from)).clamp(0.0, 1.0)
    }

    /// The roll at `beat`: quarters for the first quarter of the build, then
    /// eighths, sixteenths and thirty-seconds.
    fn roll(self, beat: f64) -> (Roll, f32) {
        let p = self.progress(beat);
        let every = if p < 0.25 {
            1.0
        } else if p < 0.5 {
            0.5
        } else if p < 0.75 {
            0.25
        } else {
            0.125
        };
        #[expect(clippy::cast_possible_truncation, reason = "progress is between 0 and 1")]
        let gain = (1.0 - BUILD_FROM_GAIN).mul_add(p as f32, BUILD_FROM_GAIN);
        (Roll { voice: self.voice, every }, gain)
    }
}

/// What the screen shows of the drum machine. Copied out every block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StepsView {
    pub pattern: Pattern,
    /// The fill's steps: they play only while `fill` is on.
    pub fill_pattern: Pattern,
    /// FILL is on: the fill plays, and taps edit it.
    pub fill: bool,
    /// Muted voices, a bit each (voice 0 is bit 0).
    pub muted: u8,
    /// Voices with a sample, a bit each.
    pub loaded: u8,
    /// The pattern's playing.
    pub running: bool,
    /// It's been started and plays from the next beat.
    pub starting: bool,
    /// The step last played, while running.
    pub step: Option<usize>,
    pub roll: Option<Roll>,
    pub build: Option<Build>,
    /// The beat it plays on (the followed deck's, or the timeline's), as of the last block.
    pub beat: f64,
    /// The tempo it plays at.
    pub bpm: f64,
    /// The voice picked: the one the decay, rolls and builds are for.
    pub selected: usize,
    /// Each voice's decay, as an index into `DECAYS`.
    pub decay: [usize; VOICES],
    /// The next build's length, as an index into `BUILDS`.
    pub build_length: usize,
}

#[derive(Debug)]
pub struct Steps {
    pattern: Pattern,
    fill_pattern: Pattern,
    fill: bool,
    voices: [Voice; VOICES],
    running: bool,
    /// Started: the beat it plays from.
    start_at: Option<f64>,
    roll: Option<Roll>,
    build: Option<Build>,
    /// The last tick played, so a block that starts on one doesn't play it twice.
    last_tick: Option<i64>,
    step: Option<usize>,
    /// The beat and tempo at the start of the last block.
    beat: f64,
    bpm: f64,
    sample_rate: f64,
    selected: usize,
    decay: [usize; VOICES],
    build_length: usize,
}

impl Steps {
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        Self {
            pattern: [[Hit::Off; STEPS]; VOICES],
            fill_pattern: [[Hit::Off; STEPS]; VOICES],
            fill: false,
            voices: [const { Voice::new() }; VOICES],
            running: false,
            start_at: None,
            roll: None,
            build: None,
            last_tick: None,
            step: None,
            beat: 0.0,
            bpm: 0.0,
            sample_rate: f64::from(sample_rate),
            selected: 0,
            decay: [0; VOICES],
            build_length: 1,
        }
    }

    /// Fill `out` (interleaved stereo) with the next block, which is heard
    /// from the timeline's `beat` at `bpm`.
    pub fn render(&mut self, out: &mut [f32], beat: f64, bpm: f64) {
        out.fill(0.0);
        (self.beat, self.bpm) = (beat, bpm);
        let frames = out.len() / 2;
        let per_frame = bpm / 60.0 / self.sample_rate;
        if !(per_frame.is_finite() && per_frame > 0.0 && beat.is_finite()) {
            self.mix(out);
            return;
        }
        let end = frames_f64(frames).mul_add(per_frame, beat);
        let mut at = 0;
        // A clock that steps a little forward between blocks (a followed
        // deck's beat trimmed) would skip a tick: play it at the start instead.
        let first = ticks_at(beat);
        let first = self
            .last_tick
            .map_or(first, |last| if (first - MAX_SKIP..first).contains(&last) { last + 1 } else { first });
        for tick in first..ticks_at(end) {
            let frame = frame_of(tick_beat(tick), beat, per_frame).min(frames);
            self.mix(&mut out[at * 2..frame * 2]);
            at = frame;
            self.tick(tick);
        }
        self.mix(&mut out[at * 2..]);
    }

    fn mix(&mut self, out: &mut [f32]) {
        for v in &mut self.voices {
            v.mix(out, self.sample_rate);
        }
    }

    /// Play what falls on `tick`.
    fn tick(&mut self, tick: i64) {
        // A timeline that jumps back more than a bar (Link realigning) starts afresh.
        if self.last_tick.is_some_and(|last| tick <= last && tick > last - TICKS_PER_BAR) {
            return;
        }
        self.last_tick = Some(tick);
        let beat = tick_beat(tick);
        if self.start_at.is_some_and(|s| beat >= s - 1e-9) {
            self.start_at = None;
            self.running = true;
        }
        if self.build.is_some_and(|b| beat >= b.to - 1e-9) {
            self.build = None;
        }
        let roll = match self.build {
            Some(b) if beat >= b.from - 1e-9 => Some(b.roll(beat)),
            _ => self.roll.map(|r| (r, 1.0)),
        };
        if self.running && tick.rem_euclid(TICKS_PER_STEP) == 0 {
            let step = step_of(tick);
            self.step = Some(step);
            for (v, voice) in self.voices.iter_mut().enumerate() {
                let fill = self.fill && self.fill_pattern[v][step] == Hit::On;
                let hit = self.pattern[v][step] == Hit::On || fill;
                if !hit || voice.muted || roll.is_some_and(|(r, _)| r.voice == v) {
                    continue;
                }
                voice.trigger(1.0);
            }
        }
        if let Some((r, gain)) = roll
            && tick.rem_euclid(ticks_in(r.every)) == 0
            && let Some(voice) = self.voices.get_mut(r.voice)
        {
            voice.trigger(gain);
        }
    }

    /// Start from the next beat, in time with the timeline.
    pub fn play(&mut self) {
        if !self.running {
            self.start_at = Some((self.next_beat() - 1e-9).ceil());
        }
    }

    /// The first beat not yet played: where the last block left off, or
    /// the tick after the last one played if that's later (a block that
    /// started on a tick has played it).
    fn next_beat(&self) -> f64 {
        let after = self.last_tick.map_or(self.beat, |t| tick_beat(t + 1));
        if after >= self.beat && after - self.beat < BAR { after } else { self.beat }
    }

    /// Stop the pattern; what's sounding rings out.
    pub const fn stop(&mut self) {
        self.running = false;
        self.start_at = None;
        self.step = None;
    }

    pub fn play_pause(&mut self) {
        if self.running || self.start_at.is_some() {
            self.stop();
        } else {
            self.play();
        }
    }

    /// Set a step. Out of range does nothing.
    pub fn set(&mut self, voice: usize, step: usize, hit: Hit) {
        if let Some(h) = self.pattern.get_mut(voice).and_then(|v| v.get_mut(step)) {
            *h = hit;
        }
    }

    /// Set a fill step. Out of range does nothing.
    pub fn set_fill_step(&mut self, voice: usize, step: usize, hit: Hit) {
        if let Some(h) = self.fill_pattern.get_mut(voice).and_then(|v| v.get_mut(step)) {
            *h = hit;
        }
    }

    /// A tap on the step: on if off, off if on; in the fill while FILL's on.
    pub fn cycle(&mut self, voice: usize, step: usize) {
        let layer = if self.fill { &mut self.fill_pattern } else { &mut self.pattern };
        if let Some(h) = layer.get_mut(voice).and_then(|v| v.get_mut(step)) {
            *h = h.next();
        }
    }

    /// Clear a voice's steps (its fill's, while FILL's on).
    pub fn clear(&mut self, voice: usize) {
        let layer = if self.fill { &mut self.fill_pattern } else { &mut self.pattern };
        if let Some(v) = layer.get_mut(voice) {
            *v = [Hit::Off; STEPS];
        }
    }

    /// FILL on (the fill plays, taps edit it) or off.
    pub const fn set_fill(&mut self, on: bool) {
        self.fill = on;
    }

    #[must_use]
    pub const fn fill(&self) -> bool {
        self.fill
    }

    pub fn set_muted(&mut self, voice: usize, muted: bool) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.muted = muted;
        }
    }

    pub fn toggle_mute(&mut self, voice: usize) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.muted = !v.muted;
        }
    }

    /// Level, 0 to 1 (and a little over).
    pub fn set_level(&mut self, voice: usize, level: f32) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.level = level.clamp(0.0, 2.0);
        }
    }

    pub fn set_envelope(&mut self, voice: usize, envelope: Envelope) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.envelope = envelope;
        }
    }

    /// Give `voice` a sample (or none); hands back the one it had, to be
    /// freed off the audio thread. What was sounding stops.
    pub fn set_sample(&mut self, voice: usize, sample: Option<Arc<Sample>>) -> Option<Arc<Sample>> {
        let v = self.voices.get_mut(voice)?;
        v.now = None;
        v.tail = None;
        std::mem::replace(&mut v.sample, sample)
    }

    /// Roll `voice` every `every` beats (a quarter, an eighth…) while held.
    pub fn hold_roll(&mut self, voice: usize, every: f64) {
        if voice < VOICES && every.is_finite() && every > 0.0 {
            self.roll = Some(Roll { voice, every });
        }
    }

    pub const fn release_roll(&mut self) {
        self.roll = None;
    }

    /// Pick a voice: the one the decay, rolls and builds are for.
    pub const fn select(&mut self, voice: usize) {
        if voice < VOICES {
            self.selected = voice;
        }
    }

    /// Pick the voice `by` rows down (up if negative), stopping at the ends.
    pub fn select_by(&mut self, by: isize) {
        self.selected = self.selected.saturating_add_signed(by).min(VOICES - 1);
    }

    /// The picked voice's decay: one of `DECAYS`, by index.
    pub fn set_decay(&mut self, index: usize) {
        let Some(&decay) = DECAYS.get(index) else { return };
        self.decay[self.selected] = index;
        self.set_envelope(self.selected, Envelope { attack: 0.0, decay });
    }

    /// The picked voice's decay `by` steps shorter (longer if negative).
    pub fn decay_by(&mut self, by: isize) {
        self.set_decay(self.decay[self.selected].saturating_add_signed(by).min(DECAYS.len() - 1));
    }

    /// The next build's length `by` steps longer (shorter if negative).
    pub fn build_length_by(&mut self, by: isize) {
        self.build_length = self.build_length.saturating_add_signed(by).min(BUILDS.len() - 1);
    }

    /// Mute or unmute the picked voice.
    pub fn toggle_mute_selected(&mut self) {
        self.toggle_mute(self.selected);
    }

    /// Hit `voice` now, at full, as a pad would; it becomes the one picked.
    pub fn hit(&mut self, voice: usize) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.trigger(1.0);
            self.selected = voice;
        }
    }

    /// Roll the picked voice every `every` beats while held.
    pub fn roll_selected(&mut self, every: f64) {
        self.hold_roll(self.selected, every);
    }

    /// Build on the picked voice, over `bars` (or, with None, the length
    /// set); again while one's on calls it off.
    pub fn build_selected(&mut self, bars: Option<u32>) {
        let bars = bars.or_else(|| BUILDS.get(self.build_length).copied()).unwrap_or(8);
        self.build(self.selected, bars);
    }

    /// Build on `voice` over `bars`, from the next bar line; the drop is the
    /// downbeat after. Again while one's on calls it off.
    pub fn build(&mut self, voice: usize, bars: u32) {
        if self.build.take().is_some() || voice >= VOICES || bars == 0 {
            return;
        }
        let from = ((self.next_beat() - 1e-9) / BAR).ceil() * BAR;
        self.build = Some(Build { voice, from, to: f64::from(bars).mul_add(BAR, from) });
    }

    #[must_use]
    pub fn view(&self) -> StepsView {
        let bits = |f: &dyn Fn(&Voice) -> bool| {
            self.voices.iter().enumerate().filter(|(_, v)| f(v)).fold(0u8, |acc, (i, _)| acc | (1 << i))
        };
        StepsView {
            pattern: self.pattern,
            fill_pattern: self.fill_pattern,
            fill: self.fill,
            muted: bits(&|v| v.muted),
            loaded: bits(&|v| v.sample.is_some()),
            running: self.running,
            starting: self.start_at.is_some(),
            step: self.step.filter(|_| self.running),
            roll: self.roll,
            build: self.build,
            beat: self.beat,
            bpm: self.bpm,
            selected: self.selected,
            decay: self.decay,
            build_length: self.build_length,
        }
    }
}

/// The first tick at or after `beat`.
#[expect(clippy::cast_possible_truncation, reason = "beats on a timeline stay far inside i64")]
const fn ticks_at(beat: f64) -> i64 {
    beat.mul_add(TICKS_PER_BEAT, -1e-9).ceil() as i64
}

#[expect(clippy::cast_precision_loss, reason = "tick counts stay far below 2^52")]
fn tick_beat(tick: i64) -> f64 {
    tick as f64 / TICKS_PER_BEAT
}

/// The pattern step on `tick` (which must be on a step).
#[expect(clippy::cast_possible_truncation, reason = "rem_euclid of the bar is 0..32")]
const fn step_of(tick: i64) -> usize {
    (tick.rem_euclid(TICKS_PER_BAR) / TICKS_PER_STEP) as usize
}

/// A roll rate in beats, as ticks between hits: at least one.
#[expect(clippy::cast_possible_truncation, reason = "a roll rate of a few beats at most")]
fn ticks_in(every: f64) -> i64 {
    ((every * TICKS_PER_BEAT).round() as i64).max(1)
}

/// The frame in a block starting at `start` where `beat` falls.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a frame within one block, never negative")]
fn frame_of(beat: f64, start: f64, per_frame: f64) -> usize {
    ((beat - start) / per_frame).round().max(0.0) as usize
}

#[expect(clippy::cast_precision_loss, reason = "a block's frame count")]
const fn frames_f64(frames: usize) -> f64 {
    frames as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;
    /// 120 BPM: a beat is half a second, 24,000 frames; a step is 6,000.
    const BPM: f64 = 120.0;
    const BLOCK: usize = 128;

    /// A click: one frame at 1, then silence.
    fn click() -> Arc<Sample> {
        let mut s = vec![0.0; 200];
        s[0] = 1.0;
        s[1] = 1.0;
        Arc::new(Sample::new("click".into(), s))
    }

    /// Run `beats` of blocks from `from`, returning the frames (counted from
    /// `from`) where voice output starts a click, and the left channel.
    fn run(steps: &mut Steps, from: f64, beats: f64) -> Vec<f32> {
        let per_frame = BPM / 60.0 / f64::from(SR);
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a few beats of frames")]
        let frames = (beats / per_frame).round() as usize;
        let mut left = Vec::with_capacity(frames);
        let mut out = vec![0.0; BLOCK * 2];
        let mut done = 0;
        while done < frames {
            steps.render(&mut out, frames_f64(done).mul_add(per_frame, from), BPM);
            left.extend(out.as_chunks::<2>().0.iter().map(|f| f[0]));
            done += BLOCK;
        }
        left.truncate(frames);
        left
    }

    fn onsets(left: &[f32]) -> Vec<(usize, f32)> {
        left.iter().enumerate().filter(|(_, v)| v.abs() > 1e-6).map(|(i, v)| (i, *v)).collect()
    }

    #[test]
    fn steps_land_on_their_sixteenths_of_the_bar() {
        let mut s = Steps::new(SR);
        s.set_sample(0, Some(click()));
        s.set(0, 0, Hit::On);
        s.set(0, 6, Hit::On);
        s.play();
        // Starts on beat 0, where it is, so plays step 0 and step 6.
        let hits = onsets(&run(&mut s, 0.0, 4.0));
        assert_eq!(hits, vec![(0, 1.0), (6 * 6000, 1.0)]);
    }

    #[test]
    fn it_starts_on_the_next_beat_in_step_with_the_bar() {
        let mut s = Steps::new(SR);
        s.set_sample(0, Some(click()));
        for step in 0..STEPS {
            s.set(0, step, Hit::On);
        }
        // Half a beat into bar 3: the next beat is 9, which is step 4.
        s.render(&mut [0.0; 2], 8.5, BPM);
        s.play();
        let hits = onsets(&run(&mut s, 8.5, 1.0));
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), vec![12_000, 18_000], "from beat 9");
        assert_eq!(s.view().step, Some(6), "beat 9.5, where the run left off, is step 6");
    }

    #[test]
    fn fill_steps_play_only_while_fill_is_on_and_taps_then_edit_them() {
        let mut s = Steps::new(SR);
        s.set_sample(0, Some(click()));
        s.set(0, 0, Hit::On);
        s.set_fill(true);
        s.cycle(0, 8);
        s.set_fill(false);
        assert_eq!(s.view().pattern[0][8], Hit::Off, "the tap went to the fill");
        assert_eq!(s.view().fill_pattern[0][8], Hit::On);
        s.play();
        let at = |hits: Vec<(usize, f32)>| hits.into_iter().map(|h| h.0).collect::<Vec<_>>();
        assert_eq!(at(onsets(&run(&mut s, 0.0, 4.0))), vec![0], "fill off: the pattern alone");
        s.set_fill(true);
        assert_eq!(at(onsets(&run(&mut s, 4.0, 4.0))), vec![0, 48_000], "fill on: and step 9");
    }

    #[test]
    fn muted_and_empty_voices_stay_quiet() {
        let mut s = Steps::new(SR);
        s.set_sample(0, Some(click()));
        s.set(0, 0, Hit::On);
        s.set(1, 0, Hit::On); // no sample
        s.set_muted(0, true);
        s.play();
        assert_eq!(onsets(&run(&mut s, 0.0, 4.0)), Vec::new());
        assert_eq!(s.view().muted, 1);
        assert_eq!(s.view().loaded, 1);
    }

    #[test]
    fn a_held_roll_repeats_the_voice_without_the_pattern_running() {
        let mut s = Steps::new(SR);
        s.set_sample(2, Some(click()));
        s.hold_roll(2, 0.25);
        let hits = onsets(&run(&mut s, 0.0, 1.0));
        assert_eq!(hits.iter().map(|h| h.0).collect::<Vec<_>>(), vec![0, 6000, 12_000, 18_000]);
        s.release_roll();
        assert_eq!(onsets(&run(&mut s, 1.0, 1.0)), Vec::new());
    }

    #[test]
    fn a_build_doubles_up_from_the_next_bar_and_stops_at_the_drop() {
        let mut s = Steps::new(SR);
        s.set_sample(1, Some(click()));
        s.render(&mut [0.0; 2], 2.5, BPM);
        s.build(1, 4);
        assert_eq!(s.view().build, Some(Build { voice: 1, from: 4.0, to: 20.0 }));
        let left = run(&mut s, 2.5, 18.5);
        let hits = onsets(&left);
        // Bar by bar: 4 quarters, 8 eighths, 16 sixteenths, 32 thirty-seconds.
        assert_eq!(hits.len(), 4 + 8 + 16 + 32);
        // The first hit is on beat 4, a beat and a half in; the last just before the drop.
        assert_eq!(hits.first().map(|h| h.0), Some(36_000));
        assert_eq!(hits.last().map(|h| h.0), Some(36_000 + 16 * 24_000 - 3000));
        // It gets louder.
        let (first, last) = (hits.first().map_or(0.0, |h| h.1), hits.last().map_or(0.0, |h| h.1));
        assert!(first < 0.4 && last > 0.95, "{first} → {last}");
        assert_eq!(s.view().build, None, "over at the drop");
    }

    #[test]
    fn a_retrigger_fades_the_hit_before_instead_of_cutting_it() {
        let mut s = Steps::new(SR);
        // A long, steady sample: a cut would jump straight to 0.
        s.set_sample(0, Some(Arc::new(Sample::new("hum".into(), vec![0.5; 48_000]))));
        s.set(0, 0, Hit::On);
        s.set(0, 1, Hit::On);
        s.play();
        let left = run(&mut s, 0.0, 0.5);
        // At step 1 the old hit is still there, fading, under the new one.
        assert!((left[6000] - 1.0).abs() < 0.02, "{}", left[6000]);
        assert!((left[6000 + FADE + 10] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn the_envelope_shapes_each_hit() {
        let env = Envelope { attack: 0.01, decay: Some(0.1) };
        let sr = f64::from(SR);
        assert_eq!(env.gain(0, sr), Some(0.0));
        assert!(env.gain(240, sr).is_some_and(|g| (g - 0.451_25).abs() < 1e-3));
        assert_eq!(env.gain(4800, sr), None);
        assert_eq!(Envelope::default().gain(1_000_000, sr), Some(1.0));
    }

    #[test]
    fn a_clock_stepping_forward_a_little_still_plays_every_step() {
        let mut s = Steps::new(SR);
        s.set_sample(0, Some(click()));
        for step in 0..STEPS {
            s.set(0, step, Hit::On);
        }
        s.play();
        let mut out = vec![0.0; BLOCK * 2];
        let mut hits = 0;
        let per_block = 120.0 / 60.0 / f64::from(SR) * frames_f64(BLOCK);
        let mut beat = 0.0;
        for i in 0..2000 {
            s.render(&mut out, beat, BPM);
            hits += out.as_chunks::<2>().0.iter().filter(|f| f[0] != 0.0).count();
            // Every so often the clock is trimmed a fraction of a step ahead.
            beat += per_block + if i % 50 == 49 { 0.07 } else { 0.0 };
        }
        let sixteenths = (beat * 4.0).floor();
        assert!((f64::from(u32::try_from(hits).unwrap_or(0)) - sixteenths).abs() <= 1.0, "{hits} of {sixteenths}");
    }

    #[test]
    fn a_timeline_jumping_back_doesnt_stall_it() {
        let mut s = Steps::new(SR);
        s.set_sample(0, Some(click()));
        s.set(0, 0, Hit::On);
        s.play();
        let _ = run(&mut s, 0.0, 8.0);
        // Link realigns two bars back: the pattern carries on from there.
        assert_eq!(onsets(&run(&mut s, 0.0, 1.0)).len(), 1);
    }
}
