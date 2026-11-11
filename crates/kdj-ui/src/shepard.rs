//! The Shepard screen: the deck as an endless riser (see
//! `kdj_engine::shepard`).
//!
//! The tones are drawn as they move: time runs left to right, a couple of
//! octaves either side of now (the amber line), pitch bottom to top. Each
//! tone is a line climbing (or falling) an octave every so many bars,
//! brightest in the middle of the range where it's loudest and fading out
//! at both ends, which is the whole trick. Bar lines run along the bottom;
//! each octave starts on a bright one.

use std::fmt::Write;

use kdj_engine::Action;
use kdj_engine::shepard::{BARS, ShepardView, Wave};

use crate::browser::back_chevron;
use crate::draw::{Frame, Rgba, alpha, grey};
use crate::drums::button;
use crate::scene::{HEIGHT, WIDTH};
use crate::text::{Align, Atlas, Style};
use crate::touch::Target;

const BG: Rgba = grey(11);
const FG: Rgba = grey(242);
const DIM: Rgba = grey(140);
const FAINT: Rgba = grey(51);
const AMBER: Rgba = [255, 178, 36, 255];

const LEFT: f32 = 16.0;
const HEAD_H: f32 = 44.0;
/// The figure.
const TOP: f32 = 58.0;
const BOTTOM: f32 = 340.0;
const STRIP_Y: f32 = 388.0;
const BUTTON_Y: f32 = 414.0;
const BUTTON_H: f32 = 40.0;
/// Octaves of time shown either side of now.
const OCTAVES_SHOWN: f64 = 1.5;
/// Pieces each tone's line is drawn in, so its brightness can follow its loudness.
const PIECES: u16 = 48;

const BAR_NAMES: [&str; BARS.len()] = ["1", "2", "4", "8"];

/// What the screen keeps between frames.
#[derive(Debug, Default)]
pub struct ShepardScreen {
    /// The deck's letter.
    pub letter: char,
    /// The deck it keeps time with, if any (else Link's timeline).
    pub follow: Option<char>,
    text: String,
}

impl ShepardScreen {
    /// Draw the whole screen.
    pub fn draw(&mut self, f: &mut Frame, atlas: &Atlas, v: &ShepardView, status: &str) {
        f.rect(0.0, 0.0, WIDTH, HEIGHT, BG);
        self.header(f, atlas, v, status);
        figure(f, v);
        self.controls(f, atlas, v);
    }

    fn header(&mut self, f: &mut Frame, atlas: &Atlas, v: &ShepardView, status: &str) {
        back_chevron(f, LEFT, HEAD_H / 2.0);
        f.touch.add([0.0, 0.0, 150.0, HEAD_H], Target::Action(Action::BrowseBack));
        f.outline([40.0, 9.0, 26.0, 26.0], 2.0, FG);
        self.text.clear();
        self.text.push(self.letter);
        atlas.draw(f, Style::Body, 53.0, 28.0, Align::Center, &self.text, FG);
        let mut x = 78.0;
        x += atlas.draw(f, Style::Body, x, 28.0, Align::Left, "Shepard", FG) + 20.0;
        self.text.clear();
        if v.bpm > 0.0 {
            let _ = write!(self.text, "{:.2} BPM   ", v.bpm);
        }
        if let Some(d) = self.follow {
            let _ = write!(self.text, "with {d}   ");
        }
        let beat = v.beat.max(0.0);
        let _ = write!(self.text, "bar {}.{}", whole(beat / 4.0) + 1, whole(beat.rem_euclid(4.0)) + 1);
        x += atlas.draw(f, Style::Label, x, 27.0, Align::Left, &self.text, DIM) + 20.0;
        let play = [WIDTH - LEFT - 112.0, 7.0, 112.0, 30.0];
        if !status.is_empty() {
            atlas.draw_clipped(f, Style::Label, x, 27.0, play[0] - x - 12.0, status, FG);
        }
        button(f, atlas, play, if v.starting { "ON THE BEAT" } else { "PLAY" }, v.running);
        if v.starting {
            f.outline(play, 2.0, AMBER);
        }
        f.touch.add(play, Target::Action(Action::PlayPause));
    }

    fn controls(&mut self, f: &mut Frame, atlas: &Atlas, v: &ShepardView) {
        f.rect(0.0, STRIP_Y - 2.0, WIDTH, 1.0, FAINT);
        self.text.clear();
        let _ = write!(
            self.text,
            "{} an octave every {} bar{}",
            if v.rising { "Rising" } else { "Falling" },
            v.bars,
            if v.bars == 1 { "" } else { "s" }
        );
        atlas.draw(f, Style::Label, LEFT, 377.0, Align::Left, &self.text, DIM);

        atlas.draw(f, Style::Label, LEFT, 404.0, Align::Left, "DIRECTION", DIM);
        for (i, (label, up)) in [("UP", true), ("DOWN", false)].into_iter().enumerate() {
            let rect = [index_f32(i).mul_add(76.0, LEFT), BUTTON_Y, 72.0, BUTTON_H];
            button(f, atlas, rect, label, v.rising == up);
            f.touch.add(rect, Target::Rising(up));
        }
        atlas.draw(f, Style::Label, 200.0, 404.0, Align::Left, "OCTAVE EVERY · bars", DIM);
        for (i, label) in BAR_NAMES.iter().enumerate() {
            let rect = [index_f32(i).mul_add(60.0, 200.0), BUTTON_Y, 56.0, BUTTON_H];
            button(f, atlas, rect, label, BARS.get(i) == Some(&v.bars));
            f.touch.add(rect, Target::Bars(i));
        }
        atlas.draw(f, Style::Label, 480.0, 404.0, Align::Left, "WAVE", DIM);
        for (i, (label, w)) in [("SAW", Wave::Saw), ("TRIANGLE", Wave::Triangle)].into_iter().enumerate() {
            let rect = [index_f32(i).mul_add(100.0, 480.0), BUTTON_Y, 96.0, BUTTON_H];
            button(f, atlas, rect, label, v.wave == w);
            f.touch.add(rect, Target::Wave(i));
        }
    }
}

/// The tones over time around now, and the bar lines under them.
fn figure(f: &mut Frame, v: &ShepardView) {
    let (left, right) = (LEFT, WIDTH - LEFT);
    let width = f64::from(right - left);
    let beats_per_octave = f64::from(v.bars) * 4.0;
    let span = 2.0 * OCTAVES_SHOWN * beats_per_octave;
    let start = v.beat - span / 2.0;
    let x_of = |beat: f64| narrow(((beat - start) / span).mul_add(width, f64::from(left)));
    let tones = index_f64(ShepardView::tones());
    let y_of = |octaves: f64| narrow((-octaves / tones).mul_add(f64::from(BOTTOM - TOP), f64::from(BOTTOM)));

    // Bar lines, octave starts bright.
    let first_bar = (start / 4.0).ceil();
    for i in 0..=whole(span / 4.0) {
        let beat = index_f64(usize::try_from(i).unwrap_or(0)).mul_add(4.0, first_bar * 4.0);
        let octave_start = (beat / beats_per_octave).rem_euclid(1.0) < 1e-9;
        let (h, c) = if octave_start { (12.0, FG) } else { (6.0, DIM) };
        f.rect(x_of(beat) - 0.5, BOTTOM + 6.0, 1.0, h, c);
    }

    // Each line is one tone's path: k octaves up plus how far the stack has
    // moved, unwrapped, so it runs straight across the screen.
    let moved = |beat: f64| {
        let p = beat / beats_per_octave;
        if v.rising { p } else { -p }
    };
    let (lo, hi) = (moved(start).min(moved(start + span)), moved(start).max(moved(start + span)));
    let first = (-hi).floor() - 1.0;
    let lines = whole(tones - lo.floor() + 1.0 - first);
    let glow = if v.running || v.starting { 255.0 } else { 120.0 };
    for line in 0..=lines {
        let tone = first + index_f64(usize::try_from(line).unwrap_or(0));
        for piece in 0..PIECES {
            let (from, to) = (f64::from(piece) / f64::from(PIECES), f64::from(piece + 1) / f64::from(PIECES));
            let (beat_a, beat_b) = (span.mul_add(from, start), span.mul_add(to, start));
            let (oct_a, oct_b) = (tone + moved(beat_a), tone + moved(beat_b));
            if !(0.0..=tones).contains(&oct_a) || !(0.0..=tones).contains(&oct_b) {
                continue;
            }
            let loud = ShepardView::loudness(f64::midpoint(oct_a, oct_b));
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "0 to 255")]
            let a8 = (loud * glow).round().clamp(0.0, 255.0) as u8;
            f.line([x_of(beat_a), y_of(oct_a)], [x_of(beat_b), y_of(oct_b)], 2.5, alpha(FG, a8));
        }
    }
    let now = x_of(v.beat);
    f.rect(now - 1.0, TOP - 4.0, 2.0, BOTTOM - TOP + 8.0, AMBER);
}

#[expect(clippy::cast_precision_loss, reason = "a button or tone index: tiny")]
const fn index_f32(i: usize) -> f32 {
    i as f32
}

#[expect(clippy::cast_precision_loss, reason = "a tone or bar index: tiny")]
const fn index_f64(i: usize) -> f64 {
    i as f64
}

#[expect(clippy::cast_possible_truncation, reason = "screen coordinates")]
const fn narrow(x: f64) -> f32 {
    x as f32
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a bar or beat number, never negative here"
)]
const fn whole(x: f64) -> u64 {
    x as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_control_is_a_target() {
        let atlas = Atlas::new(1.0);
        let mut frame = Frame::default();
        let mut screen = ShepardScreen { letter: 'B', ..ShepardScreen::default() };
        let view = kdj_engine::shepard::Shepard::new(48_000).view();
        screen.draw(&mut frame, &atlas, &view, "");
        let targets: Vec<Target> = frame.touch.iter().collect();
        for t in [Target::Rising(true), Target::Rising(false), Target::Bars(3), Target::Wave(1)] {
            assert!(targets.contains(&t), "{t:?}");
        }
        assert!(targets.contains(&Target::Action(Action::BrowseBack)));
    }
}
