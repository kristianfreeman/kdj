//! Storybook: every screen the deck has, in the states that matter, rendered
//! by the real UI code into one HTML page.
//!
//!   kdj-sim story [DIR] [--scale N]   (default target/storybook at 2×;
//!                                      open index.html)
//!
//! Reproducible, to the byte: synthetic tracks, the bundled test exports
//! for the browser (not your own collection), fixed times. Each screen's
//! file is named after it (`deck-playing.png`), and a screen that's gone
//! takes its file with it, so a folder of them can live in git and show what
//! a change did to every screen: `make screens` keeps `docs/screens` (at the
//! panel's own 800×480), with a `README.md` GitHub shows as a gallery.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Result;
use kdj_engine::analysis::{self, synth::SynthSpec};
use kdj_engine::device::Diagram;
use kdj_engine::midimap::{MidiConfig, MidiMap};
use kdj_engine::session::{LocalSession, Session};
use kdj_engine::{Action, Edge, Snapshot, Track};
use kdj_library::library;
use kdj_ui::settings::{self, Prefs, Settings, SystemInfo};

use crate::screen::{Screen, write_png};
use crate::sim::Sim;
use crate::{Opts, SAMPLE_RATE, browse_to, fake_stick, silent_track, workspace_root};

struct Story {
    group: &'static str,
    name: &'static str,
    note: &'static str,
    file: String,
}

struct Book {
    out: PathBuf,
    screen: Screen,
    stories: Vec<Story>,
}

impl Book {
    fn add(&mut self, group: &'static str, name: &'static str, note: &'static str) -> PathBuf {
        let file = format!("{}-{}.png", slug(group), slug(name));
        assert!(!self.stories.iter().any(|s| s.file == file), "two screens called {group} / {name}");
        let path = self.out.join(&file);
        self.stories.push(Story { group, name, note, file });
        path
    }

    fn deck(&mut self, name: &'static str, note: &'static str, sim: &mut Sim, status: &str) -> Result<()> {
        let snap = sim.snapshot();
        let (w, h, px) = self.screen.render_status(&snap, None, &sim.track, None, status)?;
        let path = self.add("Deck", name, note);
        write_png(&path, w, h, &px)
    }
}

pub fn run(opts: &Opts) -> Result<bool> {
    let out = PathBuf::from(opts.positional.first().map_or("target/storybook", String::as_str));
    let scale: f32 = opts.flag("scale").unwrap_or("2").parse()?;
    std::fs::create_dir_all(&out)?;
    let t = std::time::Instant::now();
    let mut book = Book { out: out.clone(), screen: Screen::new(scale)?, stories: Vec::new() };
    deck_stories(&mut book)?;
    browser_stories(&mut book)?;
    settings_stories(&mut book)?;
    sync_view_stories(&mut book)?;
    drums_stories(&mut book)?;
    shepard_stories(&mut book)?;
    mapping_stories(&mut book)?;
    // Screens that are gone go too (and files from before names were stable).
    for e in std::fs::read_dir(&out)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let png = e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("png"));
        if png && !book.stories.iter().any(|s| s.file == name) {
            std::fs::remove_file(e.path())?;
        }
    }
    // Live (tools/story-live.sh, served over HTTP): the page reloads itself
    // when stamp.txt changes, i.e. every time the screens are redrawn.
    let live = std::env::var_os("KDJ_STORY_LIVE").is_some();
    let mut page = html(&book.stories);
    if live {
        page = page.replace("</body>", LIVE_RELOAD);
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        std::fs::write(out.join("stamp.txt"), stamp.to_string())?;
    }
    std::fs::write(out.join("index.html"), page)?;
    std::fs::write(out.join("README.md"), markdown(&book.stories))?;
    println!(
        "wrote {} stories to {} in {:.1} s",
        book.stories.len(),
        out.join("index.html").display(),
        t.elapsed().as_secs_f64()
    );
    Ok(true)
}

/// A deck with a track from another kdj's stick, one lending its stick, and
/// a locked one.
fn shared_and_locked_stories(book: &mut Book, track: &Arc<Track>) -> Result<()> {
    let mut sim = playing(track, 42.0)?;
    book.screen.ui.view.from = Some("B".into());
    book.deck("A track from deck B's stick", "Loaded across the network; it plays from memory.", &mut sim, "")?;
    book.screen.ui.view.from = None;
    book.screen.ui.view.lending = Some("KRISTIAN in use by B: leave it in".into());
    book.deck("Lending this stick", "Deck B has a track from the stick in this kdj: bright, not dim.", &mut sim, "")?;
    book.screen.ui.view.lending = None;

    let mut sim = playing(track, 42.0)?;
    press(&mut sim, Action::Lock);
    book.deck("Locked", "No loading until SHIFT + LOCK: the badge shows only while it's locked.", &mut sim, "")?;
    Ok(())
}

fn synth(bpm: f64, seed: u32) -> Arc<Track> {
    let spec = SynthSpec { bars: 120, bpm, seed, ..Default::default() };
    Arc::new(analysis::build(format!("Synthetic hardgroove {bpm} bpm"), analysis::synth::render(&spec), SAMPLE_RATE).0)
}

fn press(sim: &mut Sim, a: Action) {
    sim.send(a, Edge::Press);
    sim.send(a, Edge::Release);
    sim.step();
}

fn playing(track: &Arc<Track>, at: f64) -> Result<Sim> {
    let mut sim = Sim::new(Arc::clone(track), 128)?;
    press(&mut sim, Action::PlayPause);
    sim.run_until(at);
    Ok(sim)
}

/// One playing deck in each layout of the deck screen.
fn layout_stories(book: &mut Book, sim: &mut Sim) -> Result<()> {
    book.screen.ui.view.key = kdj_library::key::Camelot::parse("Am");
    let layouts = [
        (
            kdj_ui::Layout::Middle,
            "Split, waveform in the middle",
            "The default: the track's numbers left, its buttons right.",
        ),
        (kdj_ui::Layout::Left, "Split, waveform on the left", "Settings › Display › Deck layout: Left."),
        (kdj_ui::Layout::Classic, "Across", "Settings › Display › Deck layout: Across, the first layout."),
    ];
    for (layout, name, note) in layouts {
        book.screen.ui.view.layout = layout;
        let snap = sim.snapshot();
        let (w, h, px) = book.screen.render(&snap, None, &sim.track, Some(('B', true)))?;
        write_png(&book.add("Deck", name, note), w, h, &px)?;
    }
    book.screen.ui.view.layout = kdj_ui::Layout::Middle;
    book.screen.ui.view.key = None;
    Ok(())
}

fn deck_stories(book: &mut Book) -> Result<()> {
    let track = synth(134.0, 1);

    let mut sim = Sim::new(Arc::clone(&track), 128)?;
    let snap = Snapshot { track_frames: 0, ..sim.snapshot() };
    let (w, h, px) = book.screen.render_status(&snap, None, &track, None, "Tap here or press Tab to browse")?;
    write_png(&book.add("Deck", "No track", "First start: tapping anywhere opens the browser."), w, h, &px)?;

    sim.run_until(0.2);
    book.deck("Stopped at the cue", "Paused, parked on the cue: CUE lit, play outlined.", &mut sim, "")?;

    let mut sim = playing(&track, 42.0)?;
    book.deck("Playing", "Auto grid (no Rekordbox analysis), key lock and quantize on.", &mut sim, "")?;
    layout_stories(book, &mut sim)?;

    let mut sim = playing(&track, 40.5)?;
    press(&mut sim, Action::BeatLoop4);
    sim.run_until(42.0);
    book.deck("Loop, 4 beats", "Hatched on both waveforms, bracketed; 4 and LOOP filled.", &mut sim, "")?;

    let mut sim = playing(&track, 39.0)?;
    press(&mut sim, Action::HotCue1);
    sim.run_until(40.8);
    press(&mut sim, Action::HotCue2);
    sim.run_until(42.0);
    book.deck("Hot cues A and B", "Flags on the detail waveform, ticks on the overview.", &mut sim, "")?;

    let mut sim = playing(&track, 1.0)?;
    for a in [Action::TempoRange, Action::KeyLock] {
        press(&mut sim, a);
    }
    for _ in 0..6 {
        press(&mut sim, Action::TempoUpCoarse);
    }
    sim.run_until(42.0);
    book.deck("+6% on ±16, key lock off", "KEY outlined; the range badge reads ±16.", &mut sim, "")?;

    let mut sim = playing(&track, 1.0)?;
    let mut session = LocalSession::new(136.0, SAMPLE_RATE);
    session.force_beat(0.3);
    sim.join(session, Some(1));
    press(&mut sim, Action::Sync);
    sim.run_until(42.0);
    book.deck("SYNC to Link", "Following a 136 BPM session with one peer: locked, the meter at zero.", &mut sim, "")?;

    let mut sim = playing(&track, 1.0)?;
    sim.join(LocalSession::new(120.0, SAMPLE_RATE), Some(2));
    press(&mut sim, Action::Master);
    sim.run_until(42.0);
    book.deck("MASTER on Link", "This deck sets the session's tempo for two peers.", &mut sim, "")?;

    let mut sim = playing(&track, 1.0)?;
    let mut session = LocalSession::new(135.0, SAMPLE_RATE);
    session.force_beat(0.08);
    sim.join(session, Some(1));
    sim.run_until(42.0);
    book.deck("Alone on Link, not synced", "The phase meter reads against the session.", &mut sim, "")?;

    shared_and_locked_stories(book, &track)?;

    let mut sim = playing(&track, 41.0)?;
    if let Some(c) = sim.controller.as_mut() {
        c.tempo_fader(-5.0 / 8.0);
    }
    sim.run_until(42.0);
    book.deck("Tempo fader catching up", "Hollow: where the hardware fader is; solid: the tempo.", &mut sim, "")?;

    #[expect(clippy::cast_precision_loss, reason = "a few minutes of frames")]
    let end = sim.track.frames() as f64 / f64::from(SAMPLE_RATE);
    let mut sim = playing(&track, end - 20.0)?;
    // Just after a beat, when the time flashes.
    let snap = sim.snapshot();
    let next = snap.grid.frame_of(snap.grid.beat_at(snap.pos).ceil() + 0.2);
    sim.run_until((next - snap.pos).mul_add(1.0 / f64::from(SAMPLE_RATE), sim.secs()));
    book.deck("Last 30 seconds", "Time remaining flashes inverted on the beat.", &mut sim, "")?;

    let mut sim = playing(&track, 42.0)?;
    book.deck("Loading", "Status bottom right while the next track loads.", &mut sim, "Loading Skid Row…")?;

    let mut sim = Sim::new(
        Arc::new(Track {
            title: "An Extremely Long Track Title (Extended Club Mix) [Remastered 2026]".into(),
            ..silent_track(240)
        }),
        128,
    )?;
    sim.run_until(0.2);
    let long =
        "Couldn't load /Volumes/USB/Contents/Some Artist/Some Album/01 Some Track.mp3: unrecognised audio format";
    book.deck("Long title, long error", "Both cut short, never off screen.", &mut sim, long)?;

    two_decks(book, &track)
}

fn two_decks(book: &mut Book, a: &Arc<Track>) -> Result<()> {
    let b = synth(135.0, 2);
    let mut sa = playing(a, 1.0)?;
    press(&mut sa, Action::TempoUpCoarse);
    press(&mut sa, Action::TempoUp);
    let mut sb = playing(&b, 1.0)?;
    press(&mut sb, Action::TempoDownCoarse);
    sa.run_until(42.0);
    sb.run_until(42.0);
    let (snap_a, snap_b) = (sa.snapshot(), sb.snapshot());
    let (w, h1, mut px) = book.screen.render(&snap_a, Some(&snap_b), &sa.track, Some(('A', true)))?;
    let (_, h2, px2) = book.screen.render(&snap_b, Some(&snap_a), &sb.track, Some(('B', false)))?;
    px.extend_from_slice(&px2);
    let path = book.add(
        "Deck",
        "Two decks",
        "The software beatmatching harness: A has the keyboard; phase meters read each other.",
    );
    write_png(&path, w, h1 + h2, &px)
}

fn browser_stories(book: &mut Book) -> Result<()> {
    let demo = workspace_root()?.join("crates/kdj-library/tests/fixtures/demo_export");
    let demo = library::Source {
        name: "USB · DEMO".into(),
        usbanlz: demo.join("PIONEER/USBANLZ"),
        pdb: Some(demo.join("PIONEER/rekordbox/export.pdb")),
        root: Some(demo),
        remote: None,
    };
    let libs: Vec<_> = [fake_stick(150)?, demo].iter().map(library::scan).collect();
    let mut sim = playing(&Arc::new(silent_track(240)), 0.5)?;
    let snap = sim.snapshot();
    let playlists = "USB · REKORDBOX/PBAR CURRENT/HOUSE NYC/HOUSE PLAYLISTS";
    let stories: [(&str, &str, &str, isize); 7] = [
        ("Sources", "Two sticks plugged in.", "", 0),
        ("A stick's top level", "All tracks, then its playlist folders.", "USB · REKORDBOX", 1),
        ("Playlist folder", "Tracks found on the stick, and how many are missing.", playlists, 1),
        ("Track list", "All tracks: the loaded one is marked, the highlight filled.", "USB · REKORDBOX/All tracks", 3),
        (
            "Mixing in key",
            "Keys on the Camelot wheel; ones that go with the playing track's (beside KEY) marked: the same key on a block, a neighbour boxed.",
            "USB · REKORDBOX/All tracks",
            7,
        ),
        ("Empty playlist", "Says so instead of a blank screen.", &format!("{playlists}/Pbar Nov 23"), 0),
        ("Deep path", "The path is trimmed from the left.", &format!("{playlists}/Horoom April 24"), 0),
    ];
    for (name, note, path, cursor) in stories {
        let mut b = browse_to(&libs, path)?;
        b.move_by(cursor);
        if name == "Track list" {
            b.loaded = libs.first().and_then(|l| l.entries.get(1)).map(kdj_library::nav::track_id);
        }
        if name == "Mixing in key" {
            b.mixing_into = kdj_library::key::Camelot::parse("Am");
        }
        let file = book.add("Browser", name, note);
        book.screen.save_browser_png(&file, &mut b, &snap)?;
    }
    for (name, note, libs) in [
        ("Home", "The top: the drive, the drum sequencer, the Shepard riser.", &libs[..1]),
        ("Home, no stick", "The drum sequencer and riser need no stick here.", &[][..]),
    ] {
        let (level, _) = kdj_ui::browser::level_for(libs, kdj_library::nav::Node::Home);
        let mut b = kdj_ui::browser::Browser::new(true);
        b.scanning = false;
        b.reset(level);
        let file = book.add("Browser", name, note);
        book.screen.save_browser_png(&file, &mut b, &snap)?;
    }
    let mut b = kdj_ui::browser::Browser::new(true);
    let file = book.add("Browser", "Reading the library", "Right after start, or a stick going in.");
    book.screen.save_browser_png(&file, &mut b, &snap)?;
    b.scanning = false;
    let file = book.add("Browser", "Nothing to browse", "No collection, no stick.");
    book.screen.save_browser_status_png(&file, &mut b, &snap, "")?;
    Ok(())
}

/// The sync view as two decks come together: deck A at 124, deck B
/// arriving at it.
fn sync_view_stories(book: &mut Book) -> Result<()> {
    use kdj_ui::syncview::{DeckBeat, SyncView};
    let deck = |letter, beat, bpm| DeckBeat { letter, beat, bpm, playing: true };
    let a = deck('A', 64.0, 124.0);
    let stories = [
        ("Tempos apart", "B is 0.6 BPM fast: the figure keeps turning.", Some(deck('B', 31.82, 124.6))),
        ("Quarter of a beat out", "Same tempo, B 121 ms ahead: a circle.", Some(deck('B', 32.25, 124.0))),
        ("Nearly there", "Same tempo, B 15 ms behind: closing on the diagonal.", Some(deck('B', 31.97, 124.0))),
        (
            "In phase",
            "Matched: the figure folds onto the diagonal and pulses on the beat.",
            Some(deck('B', 32.0, 124.0)),
        ),
        ("Alone", "No other deck playing.", None),
    ];
    for (name, note, other) in stories {
        let mut v = SyncView::default();
        (v.mine, v.other) = (Some(a), other);
        let file = book.add("Sync view", name, note);
        book.screen.save_sync_view_png(&file, &mut v)?;
    }
    Ok(())
}

const DRUM_KIT: [&str; 8] = ["kick 909", "snare 909", "clap", "closed hat", "open hat", "ride", "low tom", "hey"];

/// The storybook's drum machine: eight samples and a pattern, and with
/// `fill`, a fill (a snare run into the next bar, and toms).
fn drum_kit(fill: bool) -> kdj_engine::steps::Steps {
    use std::sync::Arc;

    use kdj_engine::steps::{Hit, Sample, Steps};

    const ROWS: [&str; 8] = [
        "A...o...o...o...",
        ".......o......o.",
        "....A.......A...",
        "o.o.o.o.o.o.o.oo",
        "..A...A...A...A.",
        "o..o..o..o..o...",
        ".............o.o",
        "..........o.....",
    ];
    let mut s = Steps::new(48_000);
    for (voice, name) in DRUM_KIT.iter().enumerate() {
        s.set_sample(voice, Some(Arc::new(Sample::new((*name).into(), vec![0.0; 2]))));
        for (step, c) in ROWS[voice].chars().enumerate() {
            s.set(voice, step, if c == '.' { Hit::Off } else { Hit::On });
        }
    }
    if fill {
        for (voice, step) in [(1, 12), (1, 13), (1, 14), (1, 15), (6, 10), (6, 14)] {
            s.set_fill_step(voice, step, Hit::On);
        }
    }
    s
}

/// A deck as a drum machine: a kit of eight samples and a pattern.
fn drums_stories(book: &mut Book) -> Result<()> {
    use kdj_engine::Mode;
    use kdj_engine::steps::Steps;
    use kdj_ui::drums::Drums;

    let kit = || drum_kit(false);
    let names = || DRUM_KIT.map(String::from);
    let snap =
        |s: &Steps| Snapshot { mode: Mode::Steps, steps: Some(s.view()), link_bpm: Some(126.0), ..Snapshot::default() };
    let mut out = [0.0; 256];

    let mut s = kit();
    s.toggle_mute(5);
    s.play();
    s.render(&mut out, 66.25, 126.0);
    let mut d = Drums::default();
    (d.names, d.letter) = (names(), 'B');
    let file =
        book.add("Drums", "A pattern", "Playing step 10; the ride muted; the kick picked, its whole sample playing.");
    book.screen.save_drums_png(&file, &mut d, &snap(&s), "")?;

    let mut s = drum_kit(true);
    s.play();
    s.render(&mut out, 66.75, 126.0);
    s.set_fill(true);
    let file = book.add(
        "Drums",
        "Fill",
        "FILL on: the fill's hatched steps play on top, taps edit them, the pattern's own steps dim.",
    );
    book.screen.save_drums_png(&file, &mut d, &snap(&s), "")?;

    let mut s = kit();
    s.render(&mut out, 61.0, 126.0);
    s.play();
    let file =
        book.add("Drums", "Starting on the beat", "Play pressed: it starts on the next beat, in time with Link.");
    book.screen.save_drums_png(&file, &mut d, &snap(&s), "")?;

    let mut s = kit();
    s.play();
    s.render(&mut out, 62.5, 126.0);
    s.select(1);
    s.set_decay(2);
    s.build_selected(Some(8));
    s.render(&mut out, 79.5, 126.0);
    let file = book.add(
        "Drums",
        "Building",
        "An 8-bar build on the snare, halfway: rolling in sixteenths, the drop 4 bars off.",
    );
    book.screen.save_drums_png(&file, &mut d, &snap(&s), "")?;

    let s = Steps::new(48_000);
    let mut empty = Drums::default();
    empty.letter = 'B';
    let file = book.add("Drums", "No samples", "No samples folder on the stick.");
    let status = "No samples: put a samples folder of WAVs on the stick";
    book.screen.save_drums_png(&file, &mut empty, &snap(&s), status)?;
    Ok(())
}

/// A deck as a Shepard riser.
fn shepard_stories(book: &mut Book) -> Result<()> {
    use kdj_engine::Mode;
    use kdj_engine::shepard::{Shepard, Wave};
    use kdj_ui::shepard::ShepardScreen;

    let mut screen = ShepardScreen::default();
    screen.letter = 'B';
    let mut out = [0.0; 256];
    let snap = |s: &Shepard| Snapshot {
        mode: Mode::Shepard,
        shepard: Some(s.view()),
        link_bpm: Some(126.0),
        ..Snapshot::default()
    };
    let mut s = Shepard::new(48_000);
    s.play_pause();
    s.render(&mut out, 37.0, 126.0);
    let file =
        book.add("Shepard", "Rising", "An octave every 2 bars, saw: each tone loudest mid-range, gone at the ends.");
    book.screen.save_shepard_png(&file, &mut screen, &snap(&s))?;

    let mut s = Shepard::new(48_000);
    s.set_rising(false);
    s.set_bars(8);
    s.set_wave(Wave::Triangle);
    s.render(&mut out, 37.0, 126.0);
    let file =
        book.add("Shepard", "Stopped, set to fall", "Falling an octave every 8 bars, triangle; dim until played.");
    book.screen.save_shepard_png(&file, &mut screen, &snap(&s))?;
    Ok(())
}

fn settings_stories(book: &mut Book) -> Result<()> {
    let info = SystemInfo {
        hostname: "kdj-warm-lark".into(),
        output: "snd_rpi_hifiberry_dacplus".into(),
        sample_rate: 48_000,
        link_peers: Some(1),
        controller: "XONE:K3 · connected".into(),
        deck: 0,
        decks: "kdj-oak-pike deck B (controller)".into(),
        wifi_on: Some(true),
        wifi: "Home · 72% · 192.168.1.31".into(),
        ethernet: "192.168.1.20".into(),
        audio_errors: 0,
    };
    let fresh = || Settings::new(settings::pages(&Prefs::default(), &info));
    let mut s = fresh();
    let file = book.add("Settings", "Choosing a page", "Arrows move through the pages; the current one is filled.");
    book.screen.save_settings_png(&file, &mut s, "")?;
    let mut s = fresh();
    s.sideways(1);
    s.sideways(1);
    let file = book.add(
        "Settings",
        "Playback: changing a setting",
        "In the rows: the page is outlined, the row highlighted, help below.",
    );
    book.screen.save_settings_png(&file, &mut s, "")?;
    for (page, name, note) in [
        (1, "Audio", "Buffer sizes with their latency at the output's rate."),
        (2, "Sync", "Ableton Link, how SYNC lines up, and this deck's letter."),
        (3, "Network", "Wi-Fi on or off, its network and address, and Ethernet's."),
        (4, "Controller", "LED colour for the K3, the mapping drawn, and MIDI learn."),
        (5, "Display", "Zoom, phase meter, perf overlay."),
        (6, "System", "Version and library rescan."),
    ] {
        let mut s = fresh();
        s.move_by(page);
        s.sideways(1);
        let file = book.add("Settings", name, note);
        book.screen.save_settings_png(&file, &mut s, "")?;
    }
    Ok(())
}

/// Settings › Controller › Mapping for the bundled mappings.
fn mapping_stories(book: &mut Book) -> Result<()> {
    let root = workspace_root()?;
    let read = |file: &str| -> Result<MidiConfig> {
        Ok(MidiMap::from_toml(&std::fs::read_to_string(root.join("config").join(file))?)?.1)
    };
    let k3 = read("xone-k3.toml")?;
    let example = read("midi-example.toml")?;
    let unknown = MidiConfig { port: Some("nanoKONTROL2".into()), ..example.clone() };
    let stories: [(&str, &str, Option<&MidiConfig>); 4] = [
        (
            "Xone:K3",
            "config/xone-k3.toml: deck A's columns filled, deck B's outlined; unused pots and faders faint.",
            Some(&k3),
        ),
        (
            "Focused deck",
            "config/midi-example.toml on the K3: no deck given, so they follow the focused deck (dark fill).",
            Some(&example),
        ),
        ("Unknown controller", "No drawing for its port: the bindings as a table.", Some(&unknown)),
        ("No mapping", "Started without --midi.", None),
    ];
    for (name, note, cfg) in stories {
        let mut s = Settings::new(settings::pages(&Prefs::default(), &SystemInfo::default()));
        if let Some(cfg) = cfg {
            s.set_mapping(&Diagram::new(cfg));
        }
        // Controller › Mapping › Show, wherever that page is.
        assert!(s.go_to(settings::Key::Mapping), "a Mapping row");
        s.enter();
        let file = book.add("Mapping", name, note);
        book.screen.save_settings_png(&file, &mut s, "")?;
    }
    Ok(())
}

/// "+6% on ±16, key lock off" is `6-on-16-key-lock-off`.
fn slug(name: &str) -> String {
    let dashed: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    dashed.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-")
}

/// Reload when the screens are redrawn, keeping the scroll position.
const LIVE_RELOAD: &str = concat!(
    "<script>let seen;setInterval(async()=>{try{const s=await (await fetch('stamp.txt',{cache:'no-store'})).text();",
    "if(seen&&s!==seen){sessionStorage.y=scrollY;location.reload()}seen=s}catch(e){}},1000);",
    "addEventListener('load',()=>{if(sessionStorage.y)scrollTo(0,+sessionStorage.y)})</script></body>"
);

/// The same screens as a Markdown page: a gallery on GitHub, next to them.
fn markdown(stories: &[Story]) -> String {
    let mut m = String::from(
        "# Screens\n\nEvery screen of the deck at the panel's own 800×480, drawn by the real UI code \
         (`kdj-sim story`). `make screens` redraws them; the pre-commit hook does when the UI changes, \
         so each commit shows what it did to them.\n",
    );
    let mut group = "";
    for s in stories {
        if s.group != group {
            group = s.group;
            let _ = write!(m, "\n## {group}\n");
        }
        let _ = write!(m, "\n**{}**: {}\n\n![{}]({})\n", s.name, s.note, s.name, s.file);
    }
    m
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn html(stories: &[Story]) -> String {
    let mut h = String::from(concat!(
        "<!doctype html><html lang=en><head><meta charset=utf-8>",
        "<meta name=viewport content='width=device-width,initial-scale=1'><title>deck storybook</title><style>",
        ":root{color-scheme:dark}body{margin:0;background:#050505;color:#eee;font:15px/1.45 system-ui,sans-serif}",
        "header{padding:20px 24px 4px}h1{font-size:20px;margin:0}header p{color:#999;margin:4px 0 0}",
        "nav{position:sticky;top:0;background:#050505ee;padding:10px 24px;display:flex;gap:16px;z-index:1;border-bottom:1px solid #222}",
        "nav a{color:#ccc;text-decoration:none}nav a:hover{color:#fff}",
        "h2{font-size:16px;margin:28px 24px 12px;color:#ccc;font-weight:600}",
        ".grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,420px),1fr));gap:20px;padding:0 24px 24px}",
        "figure{margin:0}figure img{width:100%;display:block;border-radius:6px;border:1px solid #2a2a2a}",
        "figcaption{margin-top:8px}figcaption b{display:block;font-weight:600}figcaption span{color:#999;font-size:14px}",
        "</style></head><body><header><h1>deck storybook</h1>",
        "<p>800×480 screens rendered by the real UI code. Regenerate: <code>cargo run --release -p kdj-sim -- story</code></p></header><nav>"
    ));
    let mut groups: Vec<&str> = Vec::new();
    for s in stories {
        if !groups.contains(&s.group) {
            groups.push(s.group);
        }
    }
    for g in &groups {
        let _ = write!(h, "<a href='#{}'>{g}</a>", slug(g));
    }
    h.push_str("</nav>");
    for g in &groups {
        let _ = write!(h, "<h2 id='{}'>{g}</h2><div class=grid>", slug(g));
        for s in stories.iter().filter(|s| s.group == *g) {
            let _ = write!(
                h,
                "<figure><a href='{f}'><img src='{f}' alt='{n}' loading=lazy></a><figcaption><b>{n}</b><span>{d}</span></figcaption></figure>",
                f = s.file,
                n = esc(s.name),
                d = esc(s.note)
            );
        }
        h.push_str("</div>");
    }
    h.push_str("</body></html>\n");
    h
}
