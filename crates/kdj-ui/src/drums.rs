//! The steps screen: the deck as a drum machine (see `kdj_engine::steps`).
//!
//! Eight voices down, sixteen steps across, the step playing marked in amber
//! beneath. A step that's on is a filled block, one that's off an empty
//! box, a fill step a hatched one. A muted voice's steps go grey. While FILL
//! is on, taps edit the fill and the pattern's own steps dim behind it. Along the bottom, the highlighted voice: its decay, and a roll
//! or a build on it.

use std::fmt::Write;

use kdj_engine::Action;
use kdj_engine::steps::{BUILDS, DECAYS, Hit, ROLLS, STEPS, StepsView, VOICES};

use crate::browser::back_chevron;
use crate::draw::{Frame, Rgba, grey};
use crate::scene::WIDTH;
use crate::text::{Align, Atlas, Style};
use crate::touch::Target;

const BG: Rgba = grey(11);
const FG: Rgba = grey(242);
const DIM: Rgba = grey(140);
const FAINT: Rgba = grey(51);
/// The bar lines between groups of four, a little brighter than the rest.
const GROUP: Rgba = grey(80);
/// The step playing: the browser's amber.
const AMBER: Rgba = [255, 178, 36, 255];

const LEFT: f32 = 16.0;
const HEAD_H: f32 = 44.0;
const GRID_TOP: f32 = 68.0;
const ROW_H: f32 = 35.0;
const ROW_PITCH: f32 = 39.0;
const LABEL_W: f32 = 96.0;
const MUTE_X: f32 = LEFT + LABEL_W + 8.0;
const MUTE_W: f32 = 30.0;
const STEPS_X: f32 = MUTE_X + MUTE_W + 8.0;
const CELL: f32 = 35.0;
const CELL_GAP: f32 = 3.0;
/// Extra room between groups of four steps.
const GROUP_GAP: f32 = 7.0;
/// The bottom strip.
const STRIP_Y: f32 = 388.0;
const BUTTON_Y: f32 = 414.0;
const BUTTON_H: f32 = 40.0;

/// Names for `DECAYS`, `ROLLS` and `BUILDS`.
const DECAY_NAMES: [&str; DECAYS.len()] = ["FULL", "LONG", "MID", "SHORT"];
const ROLL_NAMES: [&str; ROLLS.len()] = ["1/8", "1/16", "1/32"];
const BUILD_NAMES: [&str; BUILDS.len()] = ["4", "8", "16"];

/// What the app knows of the drum machine that the engine doesn't.
#[derive(Debug, Default)]
pub struct Drums {
    /// Each voice's sample, by name; empty for none.
    pub names: [String; VOICES],
    /// The deck's letter.
    pub letter: char,
    /// The deck it keeps time with, if any (else Link's timeline).
    pub follow: Option<char>,
    text: String,
}

impl Drums {
    /// Draw the whole screen.
    pub fn draw(&mut self, f: &mut Frame, atlas: &Atlas, v: &StepsView, status: &str) {
        f.rect(0.0, 0.0, WIDTH, crate::scene::HEIGHT, BG);
        self.header(f, atlas, v, status);
        self.ruler(f, atlas, v);
        for voice in 0..VOICES {
            self.row(f, atlas, v, voice);
        }
        self.strip(f, atlas, v);
    }

    fn header(&mut self, f: &mut Frame, atlas: &Atlas, v: &StepsView, status: &str) {
        back_chevron(f, LEFT, HEAD_H / 2.0);
        f.touch.add([0.0, 0.0, 130.0, HEAD_H], Target::Action(Action::BrowseBack));
        f.outline([40.0, 9.0, 26.0, 26.0], 2.0, FG);
        self.text.clear();
        self.text.push(self.letter);
        atlas.draw(f, Style::Body, 53.0, 28.0, Align::Center, &self.text, FG);
        let mut x = 78.0;
        x += atlas.draw(f, Style::Body, x, 28.0, Align::Left, "Drums", FG) + 20.0;
        self.text.clear();
        if v.bpm > 0.0 {
            let _ = write!(self.text, "{:.2} BPM   ", v.bpm);
        }
        if let Some(d) = self.follow {
            let _ = write!(self.text, "with {d}   ");
        }
        // Bars and beats from 1, like a sequencer counts them.
        let beat = v.beat.max(0.0);
        let _ = write!(self.text, "bar {}.{}", whole(beat / 4.0) + 1, whole(beat.rem_euclid(4.0)) + 1);
        x += atlas.draw(f, Style::Label, x, 27.0, Align::Left, &self.text, DIM) + 20.0;
        let play = [WIDTH - LEFT - 112.0, 7.0, 112.0, 30.0];
        // FILL: tap to keep it on, hold to play it while held.
        let fill = [play[0] - 88.0, 7.0, 80.0, 30.0];
        if !status.is_empty() {
            atlas.draw_clipped(f, Style::Label, x, 27.0, fill[0] - x - 12.0, status, FG);
        }
        button(f, atlas, fill, "FILL", v.fill);
        f.touch.add(fill, Target::Action(Action::KeyLock));
        let label = if v.starting { "ON THE BEAT" } else { "PLAY" };
        button(f, atlas, play, label, v.running);
        if v.starting {
            // Waiting for the beat: outlined in amber, not lit.
            f.outline(play, 2.0, AMBER);
        }
        f.touch.add(play, Target::Action(Action::PlayPause));
    }

    /// Step numbers, the playing one on amber.
    fn ruler(&mut self, f: &mut Frame, atlas: &Atlas, v: &StepsView) {
        for step in 0..STEPS {
            let x = step_x(step);
            self.text.clear();
            let _ = write!(self.text, "{}", step + 1);
            let color = if v.step == Some(step) {
                f.rect(x, 50.0, CELL, 15.0, AMBER);
                BG
            } else if step % 4 == 0 {
                FG
            } else {
                DIM
            };
            atlas.draw(f, Style::Label, x + CELL / 2.0, 62.0, Align::Center, &self.text, color);
        }
    }

    fn row(&self, f: &mut Frame, atlas: &Atlas, view: &StepsView, voice: usize) {
        let top = row_y(voice);
        let muted = view.muted & (1 << voice) != 0;
        let selected = voice == view.selected;
        let name = self.names.get(voice).map_or("", String::as_str);
        let label = [LEFT, top, LABEL_W, ROW_H];
        if selected {
            f.rect(LEFT, top, LABEL_W, ROW_H, FG);
        } else {
            f.outline(label, 1.5, FAINT);
        }
        let (text, color) = match (name.is_empty(), selected) {
            (true, true) => ("empty", BG),
            (true, false) => ("empty", DIM),
            (false, true) => (name, BG),
            (false, false) => (name, FG),
        };
        atlas.draw_clipped(f, Style::Label, LEFT + 8.0, top + 22.0, LABEL_W - 14.0, text, color);
        f.touch.add(label, Target::Voice(voice));

        let mute = [MUTE_X, top, MUTE_W, ROW_H];
        if muted {
            f.rect(MUTE_X, top, MUTE_W, ROW_H, FG);
            atlas.draw(f, Style::Label, MUTE_X + MUTE_W / 2.0, top + 22.0, Align::Center, "M", BG);
        } else {
            f.outline(mute, 1.5, FAINT);
            atlas.draw(f, Style::Label, MUTE_X + MUTE_W / 2.0, top + 22.0, Align::Center, "M", DIM);
        }
        f.touch.add(mute, Target::Mute(voice));

        let pattern = view.pattern.get(voice).copied().unwrap_or_default();
        let fills = view.fill_pattern.get(voice).copied().unwrap_or_default();
        for (step, (hit, fill)) in pattern.iter().zip(fills).enumerate() {
            let left = step_x(step);
            let cell = [left, top, CELL, ROW_H];
            let (on, fill) = (*hit == Hit::On, fill == Hit::On);
            let edge = match (on || fill, muted) {
                (false, _) if step % 4 == 0 => GROUP,
                (false, _) => FAINT,
                (true, true) => DIM,
                (true, false) => FG,
            };
            f.outline(cell, 1.0, edge);
            let inner = CELL - 6.0;
            let bright = if muted { DIM } else { FG };
            // With FILL on the pattern steps step back; the fill's come forward.
            let solid = if view.fill { FAINT } else { bright };
            match (on, fill) {
                (true, true) => {
                    let h = (ROW_H - 6.0) * 0.55;
                    f.rect(left + 3.0, top + 3.0, inner, h, solid);
                    f.hatch(left + 3.0, top + 3.0 + h, inner, ROW_H - 6.0 - h, bright);
                }
                (true, false) => f.rect(left + 3.0, top + 3.0, inner, ROW_H - 6.0, solid),
                (false, true) => f.hatch(left + 3.0, top + 3.0, inner, ROW_H - 6.0, bright),
                (false, false) => {}
            }
            if view.step == Some(step) {
                f.rect(left - 1.0, top + ROW_H + 0.5, CELL + 2.0, 3.0, AMBER);
            }
            f.touch.add(cell, Target::Step(voice, step));
        }
    }

    /// The highlighted voice: its name, decay, and a roll or build on it.
    fn strip(&mut self, f: &mut Frame, atlas: &Atlas, v: &StepsView) {
        f.rect(0.0, STRIP_Y - 2.0, WIDTH, 1.0, FAINT);
        let sel = v.selected;
        let name = self.names.get(sel).map_or("", String::as_str);
        let name = if name.is_empty() { "empty" } else { name };
        atlas.draw_clipped(f, Style::Body, LEFT, 426.0, 150.0, name, FG);
        self.text.clear();
        let _ = write!(self.text, "voice {}", sel + 1);
        atlas.draw(f, Style::Label, LEFT, 448.0, Align::Left, &self.text, DIM);

        let decay = v.decay.get(sel).copied().unwrap_or(0);
        atlas.draw(f, Style::Label, 180.0, 404.0, Align::Left, "DECAY", DIM);
        for (i, label) in DECAY_NAMES.iter().enumerate() {
            let rect = [index_f32(i).mul_add(56.0, 180.0), BUTTON_Y, 52.0, BUTTON_H];
            button(f, atlas, rect, label, i == decay);
            f.touch.add(rect, Target::Decay(i));
        }

        atlas.draw(f, Style::Label, 420.0, 404.0, Align::Left, "ROLL · hold", DIM);
        for (i, label) in ROLL_NAMES.iter().enumerate() {
            let rect = [index_f32(i).mul_add(54.0, 420.0), BUTTON_Y, 50.0, BUTTON_H];
            let on = v.roll.is_some_and(|r| r.voice == sel && (r.every - ROLLS[i]).abs() < 1e-9);
            button(f, atlas, rect, label, on);
            f.touch.add(rect, Target::Roll(i));
        }

        atlas.draw(f, Style::Label, 600.0, 404.0, Align::Left, "BUILD · bars", DIM);
        for (i, label) in BUILD_NAMES.iter().enumerate() {
            let rect = [index_f32(i).mul_add(62.0, 600.0), BUTTON_Y, 58.0, BUTTON_H];
            let bars = f64::from(BUILDS[i]) * 4.0;
            let on = v.build.is_some_and(|b| b.voice == sel && (b.to - b.from - bars).abs() < 1e-9);
            // With no build on, the length the K3's push builds, outlined in amber.
            if i == v.build_length && v.build.is_none() {
                f.outline([rect[0] - 3.0, rect[1] - 3.0, rect[2] + 6.0, rect[3] + 6.0], 1.5, AMBER);
            }
            button(f, atlas, rect, label, on);
            f.touch.add(rect, Target::Build(i));
        }
        if let Some(b) = v.build {
            self.text.clear();
            if v.beat < b.from {
                let _ = write!(self.text, "starts in {:.1} beats", b.from - v.beat);
            } else {
                let _ = write!(self.text, "drop in {:.1} bars", (b.to - v.beat) / 4.0);
            }
            atlas.draw(f, Style::Label, 600.0, 472.0, Align::Left, &self.text, AMBER);
        }
    }
}

/// A button: lit is filled with dark text, unlit outlined with grey text.
pub fn button(f: &mut Frame, atlas: &Atlas, rect: [f32; 4], label: &str, lit: bool) {
    let [left, top, width, height] = rect;
    let (middle, baseline) = (left + width / 2.0, top + height / 2.0 + 4.5);
    if lit {
        f.rect(left, top, width, height, FG);
        atlas.draw(f, Style::Label, middle, baseline, Align::Center, label, BG);
    } else {
        f.outline(rect, 1.5, DIM);
        atlas.draw(f, Style::Label, middle, baseline, Align::Center, label, FG);
    }
}

fn step_x(step: usize) -> f32 {
    let group = index_f32(step / 4);
    index_f32(step).mul_add(CELL + CELL_GAP, group.mul_add(GROUP_GAP, STEPS_X))
}

const fn row_y(voice: usize) -> f32 {
    index_f32(voice).mul_add(ROW_PITCH, GRID_TOP)
}

#[expect(clippy::cast_precision_loss, reason = "a voice, step or button index: tiny")]
const fn index_f32(i: usize) -> f32 {
    i as f32
}

/// The whole part of a non-negative count of bars or beats, for display.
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
    fn the_grid_fits_the_screen() {
        assert!((step_x(STEPS - 1) + CELL - (WIDTH - LEFT)).abs() < 0.5, "{}", step_x(STEPS - 1) + CELL);
        assert!(row_y(VOICES - 1) + ROW_H + 4.0 < STRIP_Y);
    }

    #[test]
    fn every_step_is_a_target() {
        let atlas = Atlas::new(1.0);
        let mut frame = Frame::default();
        let mut drums = Drums { letter: 'B', ..Drums::default() };
        let view = kdj_engine::steps::Steps::new(48_000).view();
        drums.draw(&mut frame, &atlas, &view, "");
        let (across, down) = (step_x(5) + CELL / 2.0, row_y(2) + ROW_H / 2.0);
        assert_eq!(frame.touch.hit(across, down).map(|h| h.target), Some(Target::Step(2, 5)));
        assert_eq!(frame.touch.hit(10.0, 10.0).map(|h| h.target), Some(Target::Action(Action::BrowseBack)));
    }
}
