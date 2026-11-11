//! A deck as a drum machine, from the app's side: switching a deck over,
//! finding the stick's samples and loading them in the background, and the
//! steps screen's touches.
//!
//! The samples are the audio files (WAV, AIFF, FLAC, MP3, Ogg, M4A) in a
//! `samples` folder at the top of a stick, or the folder given with
//! `--samples`: the first eight by name, one a voice. With no such folder
//! here, they come from another kdj's stick over the network (see
//! `share`'s `/samples`). The engine's own side is `kdj_engine::steps`.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use kdj_engine::steps::{BUILDS, ROLLS, Sample, VOICES};
use kdj_engine::{Follow, Mode, StepsCommand};
use kdj_library::library;
use kdj_ui::touch::Target;

use crate::App;

/// Audio files a voice can take, by extension.
const EXTENSIONS: [&str; 7] = ["wav", "aif", "aiff", "flac", "mp3", "ogg", "m4a"];
/// What the folder on a stick is called.
const FOLDERS: [&str; 3] = ["samples", "Samples", "SAMPLES"];

pub const NO_SAMPLES: &str = "No samples: put a samples folder of audio files on a stick";
/// A sample from another kdj, at most (20 s of 96 kHz 32-bit stereo is 15 MB).
pub const MAX_SAMPLE_BYTES: u64 = 64 << 20;
const STOP_FIRST: &str = "Stop the track to make this deck drums";

/// A deck's samples, loaded: each voice's, or why it couldn't be.
pub struct Loaded {
    deck: usize,
    /// Where they came from, to say so; None if nowhere had any.
    from: Option<String>,
    voices: Vec<Result<Sample, String>>,
}

/// The folder to take samples from: `given`, else the first stick with one.
fn folder(given: Option<&Path>) -> Option<PathBuf> {
    let sticks = library::sources().into_iter().filter_map(|s| s.root);
    let on_sticks = sticks.flat_map(|root| FOLDERS.map(|name| root.join(name)));
    given.map(Path::to_path_buf).into_iter().chain(on_sticks).find(|d| d.is_dir())
}

/// The first `VOICES` audio files in `dir`, by name, skipping hidden ones
/// (macOS leaves `._` files on sticks).
fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let audio = |p: &Path| {
        let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
        p.is_file() && !hidden && EXTENSIONS.contains(&ext.as_str())
    };
    let mut out: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| audio(p)).collect();
    out.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out.truncate(VOICES);
    out
}

/// The samples this kdj shares with the others: its own sticks' only.
pub fn shared_files() -> Vec<PathBuf> {
    folder(None).map(|d| files(&d)).unwrap_or_default()
}

/// Load the samples in `local`, or failing that from the first of `peers`
/// (their names and library services) that shares some.
fn load_in_background(
    deck: usize,
    local: Option<PathBuf>,
    peers: Vec<(String, SocketAddr)>,
    sample_rate: u32,
    tx: mpsc::Sender<Loaded>,
) {
    std::thread::spawn(move || {
        let from_peers = || {
            peers
                .iter()
                .find_map(|(who, addr)| {
                    let voices = fetch(*addr, sample_rate)?;
                    Some(Loaded { deck, from: Some(format!("{who}'s stick")), voices })
                })
                .unwrap_or(Loaded { deck, from: None, voices: Vec::new() })
        };
        let from_here = |dir: PathBuf| {
            let voices =
                files(&dir).iter().map(|p| Sample::load(p, sample_rate).map_err(|e| format!("{e:#}"))).collect();
            Loaded { deck, from: Some(dir.display().to_string()), voices }
        };
        let loaded = local.map_or_else(from_peers, from_here);
        let _ = tx.send(loaded);
    });
}

/// Another kdj's samples, if it shares any.
fn fetch(addr: SocketAddr, sample_rate: u32) -> Option<Vec<Result<Sample, String>>> {
    let names: Vec<String> = crate::share::get(addr, "/samples", 1 << 20)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(|n: &Vec<String>| !n.is_empty())?;
    let one = |n: usize, file: &str| {
        let path = Path::new(file);
        let name = path.file_stem().map_or_else(|| file.to_owned(), |s| s.to_string_lossy().into_owned());
        let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
        let bytes = crate::share::get(addr, &format!("/samples/{n}"), MAX_SAMPLE_BYTES)?;
        Sample::from_bytes(name, bytes, ext.as_deref(), sample_rate)
    };
    Some(names.iter().enumerate().map(|(n, file)| one(n, file).map_err(|e| format!("{file}: {e:#}"))).collect())
}

impl App {
    /// Keep every drum machine and riser here in time with a track playing
    /// on another deck, here or on another kdj: the MASTER if it's playing,
    /// else the first playing. With none playing they carry on from the last.
    pub fn keep_time(&mut self) {
        let first = self.net.as_ref().map_or(0, |n| n.decks().start);
        let stamps = self.net.as_ref().map_or_else(Vec::new, |n| n.beats_elsewhere());
        let snaps: Vec<_> = self.slots.iter_mut().map(|s| s.deck.snapshot()).collect();
        let letter = |i: usize| char::from(b'A' + u8::try_from(i.min(25)).unwrap_or(0));
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let me = &snaps[i];
            if me.mode == Mode::Track {
                continue;
            }
            let Some(link_bpm) = me.link_bpm.filter(|b| *b > 0.0) else { continue };
            let here = snaps.iter().enumerate().filter(|&(j, s)| j != i && s.playing && s.mode == Mode::Track);
            let here = here.map(|(j, s)| {
                let f = s.link_beat.map(|lb| Follow {
                    beat: s.grid.beat_at(s.pos),
                    link_beat: lb,
                    ratio: s.bpm() / link_bpm,
                });
                (s.sync == kdj_engine::sync::SyncMode::Lead, letter(first + j), f)
            });
            let elsewhere = stamps.iter().filter(|s| s.playing).map(|s| {
                (
                    false,
                    letter(usize::from(s.deck)),
                    Some(Follow { beat: s.beat, link_beat: s.link_beat, ratio: s.bpm / link_bpm }),
                )
            });
            let pick = here
                .chain(elsewhere)
                .filter_map(|(m, l, f)| Some((m, l, f?)))
                .max_by_key(|(m, l, _)| (*m, std::cmp::Reverse(*l)));
            if let Some((_, l, f)) = pick {
                slot.deck.follow(f);
                slot.drums.follow = Some(l);
                slot.shepard.follow = Some(l);
            }
        }
    }

    /// Make deck `target` a drum machine, or a track player again. The
    /// first time, its samples load from the stick.
    pub fn toggle_drums(&mut self, target: usize) {
        let Some(slot) = self.slots.get_mut(target) else { return };
        let snap = slot.deck.snapshot();
        if snap.mode == Mode::Steps {
            slot.deck.steps(StepsCommand::Leave);
            self.status.clear();
            return;
        }
        if snap.playing {
            STOP_FIRST.clone_into(&mut self.status);
            return;
        }
        slot.deck.steps(StepsCommand::Enter);
        self.browser.open = false;
        self.sync_view.open = false;
        if slot.drums.names.iter().any(|n| !n.is_empty()) {
            return;
        }
        let local = folder(self.samples_dir.as_deref());
        let peers: Vec<_> = self.net.as_ref().map_or_else(Vec::new, |n| n.peers());
        let peers: Vec<_> = peers.iter().filter_map(|p| Some((crate::share::label(p), p.library?.0))).collect();
        if local.is_none() && peers.is_empty() {
            NO_SAMPLES.clone_into(&mut self.status);
            return;
        }
        "Loading samples…".clone_into(&mut self.status);
        load_in_background(target, local, peers, self.sample_rate, self.samples.0.clone());
    }

    /// Give a deck the samples that finished loading.
    pub fn take_samples(&mut self) {
        while let Ok(loaded) = self.samples.1.try_recv() {
            let Some(slot) = self.slots.get_mut(loaded.deck) else { continue };
            let mut problems = Vec::new();
            let mut count = 0;
            for (voice, result) in loaded.voices.into_iter().enumerate() {
                match result {
                    Ok(sample) => {
                        slot.drums.names[voice].clone_from(&sample.name);
                        slot.deck.steps(StepsCommand::Sample(voice, Some(Arc::new(sample))));
                        count += 1;
                    }
                    Err(e) => problems.push(e),
                }
            }
            let from = loaded.from.as_deref().unwrap_or_default();
            self.status = match (count, problems.first()) {
                _ if loaded.from.is_none() => NO_SAMPLES.to_owned(),
                (0, None) => format!("No audio files in {from}"),
                (_, Some(e)) => format!("Couldn't load a sample: {e}"),
                (n, None) => format!("{n} samples from {from}"),
            };
        }
    }

    /// A touch on the steps screen of deck `deck` went down.
    pub fn drums_down(&mut self, deck: usize, target: Target) {
        let Some(slot) = self.slots.get_mut(deck) else { return };
        let command = match target {
            Target::Step(voice, step) => {
                slot.deck.steps(StepsCommand::Select(voice));
                StepsCommand::Cycle { voice, step }
            }
            Target::Voice(voice) => StepsCommand::Select(voice),
            Target::Mute(voice) => StepsCommand::ToggleMute(voice),
            Target::Decay(i) => StepsCommand::Decay(i),
            Target::Roll(i) => {
                let Some(&every) = ROLLS.get(i) else { return };
                StepsCommand::Roll(Some(every))
            }
            Target::Build(i) => {
                let Some(&bars) = BUILDS.get(i) else { return };
                StepsCommand::Build(bars)
            }
            _ => return,
        };
        slot.deck.steps(command);
    }

    /// A touch on the steps screen lifted: a held roll lets go.
    pub fn drums_up(&mut self, deck: usize, target: Target) {
        if let (Target::Roll(_), Some(slot)) = (target, self.slots.get_mut(deck)) {
            slot.deck.steps(StepsCommand::Roll(None));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_eight_audio_files_by_name_hidden_ones_skipped() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("kdj-samples-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let names =
            ["b.wav", "A.WAV", "._a.wav", "notes.txt", "c.aif", "d.mp3", "e.flac", "f.wav", "g.wav", "h.wav", "i.wav"];
        for n in names {
            std::fs::write(dir.join(n), b"")?;
        }
        let got: Vec<String> =
            files(&dir).iter().filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned())).collect();
        std::fs::remove_dir_all(&dir)?;
        assert_eq!(got, ["A.WAV", "b.wav", "c.aif", "d.mp3", "e.flac", "f.wav", "g.wav", "h.wav"]);
        Ok(())
    }
}
