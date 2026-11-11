//! A deck as a drum machine, from the app's side: switching a deck over,
//! finding the stick's samples and loading them in the background, and the
//! steps screen's touches.
//!
//! The samples are the audio files in a `samples` folder at the top of a
//! stick (or the folder given with `--samples`): the first eight by name, one
//! a voice. The engine's own side is `kdj_engine::steps`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use kdj_engine::steps::{BUILDS, DECAYS, Envelope, ROLLS, Sample, VOICES};
use kdj_engine::{Mode, StepsCommand};
use kdj_library::library;
use kdj_ui::touch::Target;

use crate::App;

/// Audio files a voice can take, by extension.
const EXTENSIONS: [&str; 7] = ["wav", "aif", "aiff", "flac", "mp3", "ogg", "m4a"];
/// What the folder on a stick is called.
const FOLDERS: [&str; 3] = ["samples", "Samples", "SAMPLES"];

pub const NO_SAMPLES: &str = "No samples: put a samples folder of WAVs on the stick";
const STOP_FIRST: &str = "Stop the track to make this deck drums";

/// A deck's samples, loaded: each voice's, or why it couldn't be.
pub struct Loaded {
    deck: usize,
    from: PathBuf,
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

fn load_in_background(deck: usize, from: PathBuf, sample_rate: u32, tx: mpsc::Sender<Loaded>) {
    std::thread::spawn(move || {
        let voices = files(&from).iter().map(|p| Sample::load(p, sample_rate).map_err(|e| format!("{e:#}"))).collect();
        let _ = tx.send(Loaded { deck, from, voices });
    });
}

impl App {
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
        match folder(self.samples_dir.as_deref()) {
            Some(dir) => {
                self.status = format!("Loading samples from {}…", dir.display());
                load_in_background(target, dir, self.sample_rate, self.samples.0.clone());
            }
            None => NO_SAMPLES.clone_into(&mut self.status),
        }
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
            self.status = match (count, problems.first()) {
                (0, None) => format!("No audio files in {}", loaded.from.display()),
                (_, Some(e)) => format!("Couldn't load a sample: {e}"),
                (n, None) => format!("{n} samples from {}", loaded.from.display()),
            };
        }
    }

    /// A touch on the steps screen of deck `deck` went down.
    pub fn drums_down(&mut self, deck: usize, target: Target) {
        let Some(slot) = self.slots.get_mut(deck) else { return };
        let sel = slot.drums.selected;
        let command = match target {
            Target::Step(voice, step) => {
                slot.drums.selected = voice;
                StepsCommand::Cycle { voice, step }
            }
            Target::Voice(voice) => {
                slot.drums.selected = voice;
                return;
            }
            Target::Mute(voice) => StepsCommand::ToggleMute(voice),
            Target::Decay(i) => {
                let Some(&decay) = DECAYS.get(i) else { return };
                slot.drums.decay[sel] = i;
                StepsCommand::Envelope(sel, Envelope { attack: 0.0, decay })
            }
            Target::Roll(i) => {
                let Some(&every) = ROLLS.get(i) else { return };
                StepsCommand::Roll(Some((sel, every)))
            }
            Target::Build(i) => {
                let Some(&bars) = BUILDS.get(i) else { return };
                StepsCommand::Build { voice: sel, bars }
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
