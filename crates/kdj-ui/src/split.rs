//! The deck screen split down its length: the waveform runs top to bottom.
//!
//! The waveform is a column (now a third of the way down, what's coming
//! below it) with a thin overview of the whole track beside it, and the
//! track's numbers and buttons in the panels either side (`Layout::Middle`)
//! or to its right (`Layout::Left`).
//!
//! The same marks as the classic screen, turned: bars are long ticks on
//! both edges and a faint line across, hot cues lettered flags on the left
//! edge, the cue a hollow flag on the right, a loop hatched with brackets.

#![expect(
    clippy::many_single_char_names,
    reason = "geometry: x, y, w, h, and f for the frame, as throughout the screen code"
)]

use std::fmt::Write;

use kdj_engine::action::LOOP_SIZES;
use kdj_engine::sync::SyncMode;
use kdj_engine::{Action, Snapshot};

use crate::draw::{Frame, Wave, alpha, count_f32, count_f64, narrow, whole};
use crate::scene::{
    AMBER, BEAT_LOOPS, BG, DIM, FAINT, FG, HEIGHT, HOT_CUE_LETTERS, HOT_CUES, LOW_TIME_SECS, Layout, Scene, TrackInfo,
    View, ZOOM_BEATS, badge_box, beat_span, deck_phase, remaining_secs,
};
use crate::text::{Align, Atlas, Style};
use crate::touch::Target;

/// Where now sits down the waveform: a third of the way, so more of what's
/// coming shows than of what's gone.
const NOW_FROM_TOP: f32 = HEIGHT / 3.0;

/// Where everything goes, for one layout.
#[derive(Clone, Copy, Debug)]
struct Geometry {
    /// The waveform, and the overview strip beside it.
    wave: [f32; 4],
    overview: [f32; 4],
    /// The panels: numbers, and buttons. In `Left` they're one panel, the
    /// numbers above the buttons.
    numbers: [f32; 4],
    buttons: [f32; 4],
}

impl Geometry {
    const fn of(layout: Layout) -> Self {
        match layout {
            Layout::Left => Self {
                wave: [0.0, 0.0, 280.0, HEIGHT],
                overview: [286.0, 8.0, 16.0, HEIGHT - 16.0],
                numbers: [322.0, 0.0, 462.0, 240.0],
                buttons: [322.0, 240.0, 462.0, 240.0],
            },
            Layout::Middle | Layout::Classic => Self {
                wave: [256.0, 0.0, 244.0, HEIGHT],
                overview: [506.0, 8.0, 16.0, HEIGHT - 16.0],
                numbers: [16.0, 0.0, 224.0, HEIGHT],
                buttons: [544.0, 0.0, 240.0, HEIGHT],
            },
        }
    }
}

/// Track frames to y down the waveform, now at `NOW_FROM_TOP`.
#[derive(Clone, Copy)]
struct Down {
    top: f32,
    pos: f64,
    px_per_frame: f64,
}

impl Down {
    fn y_of(self, frame: f64) -> f32 {
        self.top + NOW_FROM_TOP + narrow((frame - self.pos) * self.px_per_frame)
    }

    fn frame_at(self, y: f32) -> f64 {
        self.pos + f64::from(y - self.top - NOW_FROM_TOP) / self.px_per_frame
    }
}

impl Scene {
    /// The deck, split down the screen.
    #[expect(clippy::too_many_arguments, reason = "everything one frame depends on, as `Scene::build`")]
    pub(crate) fn split(
        &mut self,
        atlas: &Atlas,
        s: &Snapshot,
        other: Option<&Snapshot>,
        t: TrackInfo,
        view: &View,
        status: &str,
    ) {
        let g = Geometry::of(view.layout);
        self.down_waveform(atlas, s, t, view, g.wave);
        self.down_overview(s, t, g.overview);
        if view.layout == Layout::Left {
            self.wide_numbers(atlas, s, other, t, view, g.numbers, status);
            self.wide_buttons(atlas, s, g.buttons);
        } else {
            self.numbers(atlas, s, other, t, view, g.numbers, status);
            self.buttons(atlas, s, g.buttons);
        }
    }

    fn down_waveform(&mut self, atlas: &Atlas, s: &Snapshot, t: TrackInfo, view: &View, rect: [f32; 4]) {
        let [x, y, w, h] = rect;
        let grid = &s.grid;
        let beats = ZOOM_BEATS[view.zoom.min(ZOOM_BEATS.len() - 1)];
        let down = Down { top: y, pos: s.pos, px_per_frame: f64::from(h) / (beats * grid.period()) };
        let hop = count_f64(t.hop as u64);
        self.frame.waves.push(Wave {
            overview: false,
            rect,
            col0: narrow(down.frame_at(y) / hop),
            cols_per_px: narrow(1.0 / (down.px_per_frame * hop)),
            played_col: narrow(s.pos / hop),
            vertical: true,
        });
        let f = &mut self.frame;
        if s.loop_active {
            let (top, bottom) = (down.y_of(s.loop_start).max(y - 4.0), down.y_of(s.loop_end).min(y + h + 4.0));
            if bottom > top {
                f.hatch(x, top, w, bottom - top, alpha(FG, 60));
                across_bracket(f, x, w, down.y_of(s.loop_start), 1.0);
                across_bracket(f, x, w, down.y_of(s.loop_end), -1.0);
            }
        }
        let (first, last) = beat_span(grid.beat_at(down.frame_at(y)), grid.beat_at(down.frame_at(y + h)));
        for beat in first..=last {
            let by = down.y_of(grid.frame_of(f64::from(beat)));
            if !(y..=y + h).contains(&by) {
                continue;
            }
            if beat.rem_euclid(4) == 0 {
                f.rect(x, by - 0.5, w, 1.0, alpha(FG, 70));
                let long = if beat.rem_euclid(64) == 0 { 26.0 } else { 16.0 };
                f.rect(x, by - 1.5, long, 3.0, FG);
                f.rect(x + w - long, by - 1.5, long, 3.0, FG);
            } else if beats <= 32.0 {
                f.rect(x, by - 0.75, 8.0, 1.5, DIM);
                f.rect(x + w - 8.0, by - 0.75, 8.0, 1.5, DIM);
            }
        }
        for (hc, letter) in s.hot_cues.iter().zip(HOT_CUE_LETTERS) {
            let Some(hc) = hc else { continue };
            let hy = down.y_of(hc.start);
            if !(y - 16.0..y + h).contains(&hy) {
                continue;
            }
            f.rect(x + 24.0, hy - 0.5, w - 24.0, 1.0, alpha(FG, 110));
            f.rect(x + 3.0, hy - 1.0, 18.0, 18.0, BG);
            f.rect(x + 4.0, hy, 16.0, 16.0, FG);
            atlas.draw(f, Style::Label, x + 12.0, hy + 13.0, Align::Center, letter, BG);
            if let Some(end) = hc.end {
                let ey = down.y_of(end).min(y + h);
                f.rect(x + 20.0, hy, 2.0, (ey - hy).max(0.0), FG);
            }
        }
        let cy = down.y_of(s.cue);
        if (y..y + h).contains(&cy) {
            let edge = x + w;
            f.tri([edge, cy - 11.0], [edge, cy + 11.0], [edge - 17.0, cy], BG);
            f.tri([edge, cy - 8.0], [edge, cy + 8.0], [edge - 13.0, cy], FG);
            f.rect(edge - 39.0, cy + 4.0, 18.0, 18.0, BG);
            f.outline([edge - 38.0, cy + 5.0, 16.0, 16.0], 1.0, FG);
            atlas.draw(f, Style::Label, edge - 30.0, cy + 18.0, Align::Center, "C", FG);
        }
        // Now: a line across with carets at both edges.
        let ny = y + NOW_FROM_TOP;
        f.rect(x, ny - 2.5, w, 5.0, BG);
        f.rect(x, ny - 1.5, w, 3.0, FG);
        f.tri([x, ny - 8.0], [x, ny + 8.0], [x + 9.0, ny], FG);
        f.tri([x + w, ny - 8.0], [x + w, ny + 8.0], [x + w - 9.0, ny], FG);
    }

    /// The whole track, top to bottom: tap or drag to needle search.
    fn down_overview(&mut self, s: &Snapshot, t: TrackInfo, rect: [f32; 4]) {
        let [x, y, w, h] = rect;
        let total = count_f64(s.track_frames);
        let cols = count_f32(t.overview_columns);
        let frac = |at: f64| narrow((at / total).clamp(0.0, 1.0));
        self.frame.waves.push(Wave {
            overview: true,
            rect,
            col0: 0.0,
            cols_per_px: cols / h,
            played_col: frac(s.pos) * cols,
            vertical: true,
        });
        let at = |frames: f64| frac(frames).mul_add(h, y);
        let f = &mut self.frame;
        f.touch.add([x - 6.0, y, w + 12.0, h], Target::Needle);
        if s.loop_active {
            let (l0, l1) = (at(s.loop_start), at(s.loop_end));
            f.hatch(x, l0, w, (l1 - l0).max(3.0), alpha(FG, 90));
        }
        let cy = at(s.cue);
        f.tri([x - 7.0, cy - 5.0], [x - 7.0, cy + 5.0], [x, cy], FG);
        for hc in s.hot_cues.iter().flatten() {
            let hy = at(hc.start);
            f.tri([x + w + 7.0, hy - 4.0], [x + w + 7.0, hy + 4.0], [x + w + 1.0, hy], FG);
        }
        let py = at(s.pos);
        f.rect(x - 3.0, py - 2.0, w + 6.0, 4.0, BG);
        f.rect(x - 3.0, py - 1.0, w + 6.0, 2.0, FG);
    }

    /// `Middle`'s left panel: who and what, tempo, time, phrase, phase.
    #[expect(clippy::too_many_arguments, reason = "the frame's inputs and where to draw")]
    fn numbers(
        &mut self,
        atlas: &Atlas,
        s: &Snapshot,
        other: Option<&Snapshot>,
        t: TrackInfo,
        view: &View,
        rect: [f32; 4],
        status: &str,
    ) {
        let [x, _, w, _] = rect;
        let right = self.tag_and_key(atlas, view, x, 8.0);
        let _ = right;
        let f = &mut self.frame;
        atlas.draw_clipped(f, Style::Body, x, 66.0, w, t.title, FG);
        f.touch.add([x, 44.0, w, 32.0], Target::Action(Action::Browse));
        self.source(atlas, s, t, view, (x, 88.0, Align::Left));
        self.tempo(atlas, s, (x, 152.0), w);
        self.time(atlas, s, (x, 270.0));
        phrase(&mut self.frame, s, x, 308.0);
        self.phase(atlas, s, other, [x, 352.0, w, 10.0]);
        if !status.is_empty() {
            atlas.draw_clipped(&mut self.frame, Style::Label, x, HEIGHT - 12.0, w, status, DIM);
        }
    }

    /// `Middle`'s right panel: the switches, hot cues, loops, CUE and PLAY.
    fn buttons(&mut self, atlas: &Atlas, s: &Snapshot, rect: [f32; 4]) {
        let [x, _, w, _] = rect;
        let f = &mut self.frame;
        let range = if s.wide_range { "±16" } else { "±8" };
        let switches = [
            ("MASTER", s.sync == SyncMode::Lead, Some(Action::Master)),
            ("SYNC", s.sync != SyncMode::Off, Some(Action::Sync)),
            ("KEY", s.keylock, Some(Action::KeyLock)),
            ("Q", s.quantize, Some(Action::Quantize)),
            (range, false, Some(Action::TempoRange)),
            ("LOCKED", s.locked, None),
        ];
        let cell = (w - 12.0) / 3.0;
        for (i, (label, on, action)) in switches.into_iter().enumerate() {
            let rect = [index(i % 3).mul_add(cell + 6.0, x), index(i / 3).mul_add(34.0, 8.0), cell, 28.0];
            // LOCKED only shows while locked: unlocking is SHIFT + LOCK, never a tap.
            if action.is_none() && !on {
                continue;
            }
            badge_box(f, atlas, rect, label, on);
            if let Some(a) = action {
                f.touch.add(rect, Target::Action(a));
            }
        }
        atlas.draw(f, Style::Label, x, 96.0, Align::Left, "HOT CUES", DIM);
        hot_cues(f, atlas, s, [x, 104.0, w, 86.0], 4);
        atlas.draw(f, Style::Label, x, 216.0, Align::Left, "LOOP", DIM);
        loops(f, atlas, &mut self.text, s, ([x, 224.0, w, 34.0], false));
        loop_toggle(f, atlas, s, [x, 264.0, w, 34.0]);
        cue_play(f, atlas, s, [x, HEIGHT - 80.0, w, 64.0]);
    }

    /// `Left`'s upper panel: who and what, switches, tempo and time side by
    /// side, phrase and phase.
    #[expect(clippy::too_many_arguments, reason = "the frame's inputs and where to draw")]
    fn wide_numbers(
        &mut self,
        atlas: &Atlas,
        s: &Snapshot,
        other: Option<&Snapshot>,
        t: TrackInfo,
        view: &View,
        rect: [f32; 4],
        status: &str,
    ) {
        let [x, _, w, _] = rect;
        let title_x = self.tag_and_key(atlas, view, x, 8.0);
        let f = &mut self.frame;
        atlas.draw_clipped(f, Style::Body, title_x, 28.0, x + w - title_x, t.title, FG);
        f.touch.add([title_x, 4.0, x + w - title_x, 36.0], Target::Action(Action::Browse));
        let range = if s.wide_range { "±16" } else { "±8" };
        let switches = [
            ("MASTER", s.sync == SyncMode::Lead, Action::Master),
            ("SYNC", s.sync != SyncMode::Off, Action::Sync),
            ("KEY", s.keylock, Action::KeyLock),
            ("Q", s.quantize, Action::Quantize),
            (range, false, Action::TempoRange),
        ];
        let mut bx = x;
        for (label, on, action) in switches {
            let bw = atlas.width_of(Style::Label, label) + 18.0;
            let rect = [bx, 46.0, bw, 26.0];
            badge_box(f, atlas, rect, label, on);
            f.touch.add(rect, Target::Action(action));
            bx += bw + 6.0;
        }
        if s.locked {
            let bw = atlas.width_of(Style::Label, "LOCKED") + 18.0;
            badge_box(f, atlas, [bx, 46.0, bw, 26.0], "LOCKED", true);
        }
        self.source(atlas, s, t, view, (x + w, 64.0, Align::Right));
        self.tempo(atlas, s, (x, 132.0), 220.0);
        self.time(atlas, s, (x + 240.0, 132.0));
        phrase(&mut self.frame, s, x + 240.0, 176.0);
        self.phase(atlas, s, other, [x, 214.0, w, 10.0]);
        if !status.is_empty() {
            atlas.draw_clipped(&mut self.frame, Style::Label, x, 380.0, w, status, DIM);
        }
    }

    /// `Left`'s lower panel: a row of hot cues, the loops, CUE and PLAY.
    fn wide_buttons(&mut self, atlas: &Atlas, s: &Snapshot, rect: [f32; 4]) {
        let [x, y, w, _] = rect;
        let f = &mut self.frame;
        hot_cues(f, atlas, s, [x, y + 10.0, w, 44.0], 8);
        loops(f, atlas, &mut self.text, s, ([x, y + 66.0, w, 38.0], true));
        cue_play(f, atlas, s, [x, HEIGHT - 84.0, w, 68.0]);
    }

    /// The deck letter (when there's more than one deck) and the track's key;
    /// returns where what follows them starts.
    fn tag_and_key(&mut self, atlas: &Atlas, view: &View, x: f32, y: f32) -> f32 {
        let f = &mut self.frame;
        let mut right = view.tag.map_or(x, |(letter, focused)| {
            let mut buf = [0u8; 4];
            badge_box(f, atlas, [x, y, 30.0, 28.0], letter.encode_utf8(&mut buf), focused) + 8.0
        });
        if let Some(key) = view.key {
            let text = &mut self.text;
            text.clear();
            if view.camelot {
                let _ = write!(text, "{key}");
            } else {
                text.push_str(key.name());
            }
            let kw = atlas.width_of(Style::Body, text) + 14.0;
            f.rect(right, y, kw, 28.0, AMBER);
            atlas.draw(f, Style::Body, right + kw / 2.0, y + 20.0, Align::Center, text, BG);
            right += kw + 10.0;
        }
        right
    }

    /// Where the track and grid came from and Link's peers, or (brightly) a
    /// stick lent to other decks.
    fn source(&mut self, atlas: &Atlas, s: &Snapshot, t: TrackInfo, view: &View, (x, y, align): (f32, f32, Align)) {
        let text = &mut self.text;
        text.clear();
        let colour = if let Some(lending) = &view.lending {
            text.push_str(lending);
            FG
        } else {
            if let Some(from) = &view.from {
                let _ = write!(text, "from {from} · ");
            }
            text.push_str(if t.rekordbox_grid { "RB grid" } else { "auto grid" });
            if let Some(peers) = s.link_peers {
                let _ = write!(text, " · Link {peers}");
            }
            DIM
        };
        atlas.draw(&mut self.frame, Style::Label, x, y, align, text, colour);
    }

    /// BPM, the track's own, the tempo and its fader, at baseline `y`.
    fn tempo(&mut self, atlas: &Atlas, s: &Snapshot, (x, y): (f32, f32), w: f32) {
        let f = &mut self.frame;
        let text = &mut self.text;
        text.clear();
        let _ = write!(text, "{:.2}", s.bpm());
        atlas.draw(f, Style::Huge, x, y, Align::Left, text, FG);
        text.clear();
        if s.tempo_pct.abs() < 0.005 {
            text.push_str("BPM · 0.00%");
        } else {
            let _ = write!(text, "BPM · {:+.2}%", s.tempo_pct);
        }
        let tw = atlas.draw(f, Style::Label, x, y + 20.0, Align::Left, text, DIM);
        if s.nudge != 0 {
            let dir = f32::from(s.nudge);
            for i in [0.0f32, 1.0] {
                let cx = (i * 9.0).mul_add(dir, x + tw + 16.0);
                let back = 5.0f32.mul_add(-dir, cx);
                f.tri([back, y + 8.0], [back, y + 22.0], [4.0f32.mul_add(dir, cx), y + 15.0], FG);
            }
        }
        // The tempo across its range; a fader not caught up yet, hollow.
        let range = if s.wide_range { 16.0 } else { 8.0 };
        let (by, bw) = (y + 30.0, w.min(200.0));
        f.outline([x, by, bw, 10.0], 1.0, FAINT);
        f.rect(x + bw / 2.0 - 0.5, by - 3.0, 1.0, 16.0, DIM);
        let x_of = |pct: f64| narrow((pct / range).clamp(-1.0, 1.0)).mul_add(bw / 2.0 - 3.0, x + bw / 2.0);
        if let Some(hw) = s.fader {
            f.outline([x_of(hw) - 4.0, by - 2.0, 8.0, 14.0], 1.5, FG);
        }
        f.rect(x_of(s.tempo_pct) - 3.0, by + 1.0, 6.0, 8.0, FG);
    }

    /// Time left (inverted on the beat in the last 30 seconds), and bar.beat.
    fn time(&mut self, atlas: &Atlas, s: &Snapshot, (x, y): (f32, f32)) {
        let f = &mut self.frame;
        let text = &mut self.text;
        let remaining = remaining_secs(s);
        text.clear();
        let _ = write!(
            text,
            "−{:02}:{:02}.{}",
            whole(remaining / 60.0),
            whole(remaining) % 60,
            whole(remaining.fract() * 10.0)
        );
        let warn = s.playing && remaining < LOW_TIME_SECS && s.grid.beat_at(s.pos).rem_euclid(1.0) < 0.5;
        if warn {
            f.rect(x - 6.0, y - 40.0, atlas.width_of(Style::Huge, text) + 12.0, 50.0, FG);
        }
        atlas.draw(f, Style::Huge, x, y, Align::Left, text, if warn { BG } else { FG });
        let (bar, beat) = s.grid.bar_beat(s.pos);
        text.clear();
        let _ = write!(text, "remaining · bar {bar}.{beat}");
        atlas.draw(f, Style::Label, x, y + 20.0, Align::Left, text, DIM);
    }

    /// Our beat against the other deck's (or Link's), across ±½ a beat, in
    /// `rect`, with the gap in words under it.
    fn phase(&mut self, atlas: &Atlas, s: &Snapshot, other: Option<&Snapshot>, rect: [f32; 4]) {
        let reading = match (other, s.link_bpm) {
            (Some(o), _) => Some(deck_phase(s, o).ok_or("other deck stopped")),
            (None, Some(bpm)) if s.link_peers.is_some_and(|n| n > 0) => {
                Some(s.link_phase.map(|p| (p, p * 60.0 / bpm * 1000.0, s.bpm() - bpm, " vs Link")).ok_or("Link"))
            }
            _ => None,
        };
        let Some(reading) = reading else { return };
        let [x, y, w, h] = rect;
        let f = &mut self.frame;
        let (cx, half) = (x + w / 2.0, w / 2.0);
        f.outline(rect, 1.0, DIM);
        for q in [-0.5f32, 0.5] {
            f.rect(q.mul_add(half, cx) - 0.5, y, 1.0, h, FAINT);
        }
        f.rect(cx - 1.0, y - 2.0, 2.0, h + 4.0, DIM);
        let text = &mut self.text;
        let (phase, ms, dbpm, against) = match reading {
            Ok(r) => r,
            Err(msg) => {
                atlas.draw(f, Style::Label, x, y + h + 18.0, Align::Left, msg, DIM);
                return;
            }
        };
        let mx = (narrow(phase) * 2.0).mul_add(half, cx);
        f.rect(mx - 4.0, y - 3.0, 8.0, h + 6.0, BG);
        f.rect(mx - 3.0, y - 2.0, 6.0, h + 4.0, FG);
        let ms = if ms.abs() < 0.05 { 0.0 } else { ms };
        let dbpm = if dbpm.abs() < 0.005 { 0.0 } else { dbpm };
        let sign = |v: f64| if v > 0.0 { "+" } else { "" };
        text.clear();
        let _ = write!(text, "{}{ms:.1} ms{against}  ·  {}{dbpm:.2} BPM", sign(ms), sign(dbpm));
        atlas.draw(f, Style::Label, x, y + h + 18.0, Align::Left, text, FG);
    }
}

/// Where the bar falls in a 16-bar phrase: a square a bar.
fn phrase(f: &mut Frame, s: &Snapshot, x: f32, y: f32) {
    let (bar, _) = s.grid.bar_beat(s.pos);
    let in_phrase = u8::try_from((bar - 1).rem_euclid(16)).unwrap_or(0);
    for i in 0..16u8 {
        let sx = f32::from(i).mul_add(12.0, x);
        if i <= in_phrase {
            f.rect(sx, y, 9.0, 9.0, FG);
        } else {
            f.outline([sx, y, 9.0, 9.0], 1.0, FAINT);
        }
    }
}

/// Hot cues A–H in `rect`, `across` to a row: a set one filled, an empty
/// one dashed-looking (outlined faint). Held while stopped, they preview.
fn hot_cues(f: &mut Frame, atlas: &Atlas, s: &Snapshot, rect: [f32; 4], across: usize) {
    let [x, y, w, h] = rect;
    let rows = HOT_CUES.len().div_ceil(across);
    let cw = (-6.0f32).mul_add(index(across - 1), w) / index(across);
    let ch = (-6.0f32).mul_add(index(rows - 1), h) / index(rows);
    for (i, (action, letter)) in HOT_CUES.iter().zip(HOT_CUE_LETTERS).enumerate() {
        let cell = [index(i % across).mul_add(cw + 6.0, x), index(i / across).mul_add(ch + 6.0, y), cw, ch];
        let set = s.hot_cues.get(i).is_some_and(Option::is_some);
        let [cx, cy, _, _] = cell;
        if set {
            f.rect(cx, cy, cw, ch, FG);
        } else {
            f.outline(cell, 1.0, FAINT);
        }
        atlas.draw(
            f,
            Style::Body,
            cx + cw / 2.0,
            cy + ch / 2.0 + 6.0,
            Align::Center,
            letter,
            if set { BG } else { DIM },
        );
        f.touch.add(cell, Target::Action(*action));
    }
}

/// The beat-loop sizes across `rect` (and, `with_toggle`, LOOP at the end).
fn loops(f: &mut Frame, atlas: &Atlas, label: &mut String, s: &Snapshot, (rect, with_toggle): ([f32; 4], bool)) {
    let [x, y, w, h] = rect;
    let n = LOOP_SIZES.len() + usize::from(with_toggle);
    let cw = (-6.0f32).mul_add(index(n - 1), w) / index(n);
    for (i, (size, action)) in LOOP_SIZES.iter().zip(BEAT_LOOPS).enumerate() {
        let cx = index(i).mul_add(cw + 6.0, x);
        #[expect(clippy::float_cmp, reason = "loop_beats is copied from LOOP_SIZES, so equality picks out the entry")]
        let selected = *size == s.loop_beats;
        label.clear();
        let _ = write!(label, "{size}");
        if selected && s.loop_active {
            f.rect(cx, y, cw, h, FG);
            atlas.draw(f, Style::Body, cx + cw / 2.0, y + h / 2.0 + 6.0, Align::Center, label, BG);
        } else {
            f.outline([cx, y, cw, h], if selected { 2.0 } else { 1.0 }, if selected { FG } else { FAINT });
            let c = if selected { FG } else { DIM };
            atlas.draw(f, Style::Body, cx + cw / 2.0, y + h / 2.0 + 6.0, Align::Center, label, c);
        }
        f.touch.add([cx, y, cw, h], Target::Action(action));
    }
    if with_toggle {
        let lx = index(LOOP_SIZES.len()).mul_add(cw + 6.0, x);
        loop_toggle(f, atlas, s, [lx, y, cw, h]);
    }
}

fn loop_toggle(f: &mut Frame, atlas: &Atlas, s: &Snapshot, rect: [f32; 4]) {
    let [x, y, w, h] = rect;
    if s.loop_active {
        f.rect(x, y, w, h, FG);
    } else {
        f.outline(rect, 1.0, FAINT);
    }
    let c = if s.loop_active { BG } else { DIM };
    atlas.draw(f, Style::Body, x + w / 2.0, y + h / 2.0 + 6.0, Align::Center, "LOOP", c);
    f.touch.add(rect, Target::Action(Action::LoopToggle));
}

/// CUE and PLAY, side by side in `rect`: big, for the thumb. CUE is filled
/// parked on the cue (or previewing); PLAY filled while playing.
fn cue_play(f: &mut Frame, atlas: &Atlas, s: &Snapshot, rect: [f32; 4]) {
    let [x, y, w, h] = rect;
    let half = (w - 10.0) / 2.0;
    let at_cue = s.previewing || (!s.playing && (s.pos - s.cue).abs() < 1.0);
    badge_box(f, atlas, [x, y, half, h], "CUE", at_cue);
    f.touch.add([x, y, half, h], Target::Action(Action::Cue));
    let px = x + half + 10.0;
    let play = [px, y, half, h];
    let (cx, cy) = (px + half / 2.0, y + h / 2.0);
    if s.playing {
        f.rect(px, y, half, h, FG);
        f.tri([cx - 10.0, cy - 13.0], [cx - 10.0, cy + 13.0], [cx + 13.0, cy], BG);
    } else {
        f.outline(play, 1.5, DIM);
        f.tri([cx - 10.0, cy - 13.0], [cx - 10.0, cy + 13.0], [cx + 13.0, cy], FG);
        f.tri([cx - 7.0, cy - 7.5], [cx - 7.0, cy + 7.5], [cx + 6.0, cy], BG);
    }
    f.touch.add(play, Target::Action(Action::PlayPause));
}

/// A loop end across the waveform: a thick line with short arms pointing
/// into the loop (`dir` 1 down, -1 up).
fn across_bracket(f: &mut Frame, x: f32, w: f32, y: f32, dir: f32) {
    f.rect(x, y - 1.5, w, 3.0, FG);
    let arm_y = if dir > 0.0 { y } else { y - 10.0 };
    f.rect(x, arm_y, 3.0, 10.0, FG);
    f.rect(x + w - 3.0, arm_y, 3.0, 10.0, FG);
}

#[expect(clippy::cast_precision_loss, reason = "a button index or count: tiny")]
const fn index(i: usize) -> f32 {
    i as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::WIDTH;

    fn loaded() -> Snapshot {
        use std::sync::Arc;

        use kdj_engine::grid::BeatGrid;
        use kdj_engine::track::{GridSource, HOT_CUES as N, Waveform};
        use kdj_engine::{Engine, EngineConfig, Track};
        let track = Track {
            id: 1,
            title: "t".into(),
            sample_rate: 48_000,
            samples: vec![0.0; 96_000],
            grid: BeatGrid::new(128.0, 0.0, 48_000),
            grid_source: GridSource::Detected,
            load_cue: None,
            hot_cues: [None; N],
            waveform: Waveform { hop: 320, columns: Vec::new() },
        };
        let (mut engine, mut handle, _) = Engine::new(EngineConfig::default());
        assert!(handle.load(Arc::new(track)).is_ok());
        engine.process(&mut [0.0; 256]);
        handle.snapshot()
    }

    fn built(layout: Layout) -> Scene {
        let atlas = Atlas::new(1.0);
        let mut scene = Scene::default();
        let info = TrackInfo { title: "t", hop: 320, columns: 0, overview_columns: 0, rekordbox_grid: false };
        let view = View { layout, ..View::default() };
        scene.build(&atlas, &loaded(), None, Some(info), &view, "", "");
        scene
    }

    #[test]
    fn every_control_is_where_its_drawn_in_both_splits() {
        for layout in [Layout::Middle, Layout::Left] {
            let scene = built(layout);
            let targets: Vec<Target> = scene.frame.touch.iter().collect();
            for a in
                [Action::PlayPause, Action::Cue, Action::HotCue8, Action::BeatLoop32, Action::LoopToggle, Action::Sync]
            {
                assert!(targets.contains(&Target::Action(a)), "{layout:?}: {a:?}");
            }
            assert!(targets.contains(&Target::Needle), "{layout:?}: the overview");
            let g = Geometry::of(layout);
            let mid = [g.wave[0] + g.wave[2] / 2.0, g.wave[1] + 300.0];
            assert_eq!(scene.frame.touch.hit(mid[0], mid[1]).map(|h| h.target), None, "the waveform isn't a control");
        }
    }

    #[test]
    fn the_waveform_runs_down_and_nothing_leaves_the_screen() {
        for layout in [Layout::Middle, Layout::Left] {
            let scene = built(layout);
            assert!(scene.frame.waves.iter().all(|w| w.vertical), "{layout:?}");
            for v in &scene.frame.verts {
                let [x, y] = v.pos;
                assert!(
                    (-12.0..=WIDTH + 12.0).contains(&x) && (-12.0..=HEIGHT + 12.0).contains(&y),
                    "{layout:?}: {x},{y}"
                );
            }
        }
    }
}
