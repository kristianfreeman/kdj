//! A deck as a Shepard riser, from the app's side: switching a deck over,
//! and its screen's touches. The sound is `kdj_engine::shepard`.

use kdj_engine::shepard::{BARS, Wave};
use kdj_engine::{Mode, ShepardCommand};
use kdj_ui::touch::Target;

use crate::App;

const STOP_FIRST: &str = "Stop the track to make this deck a riser";

impl App {
    /// Make deck `target` a Shepard riser, or a track player again.
    pub fn toggle_shepard(&mut self, target: usize) {
        let Some(slot) = self.slots.get_mut(target) else { return };
        let snap = slot.deck.snapshot();
        if snap.mode == Mode::Shepard {
            slot.deck.shepard(ShepardCommand::Leave);
        } else if snap.playing {
            STOP_FIRST.clone_into(&mut self.status);
            return;
        } else {
            slot.deck.shepard(ShepardCommand::Enter);
            self.browser.open = false;
            self.sync_view.open = false;
        }
        self.status.clear();
    }

    /// A touch went down on the Shepard screen of deck `deck`.
    pub fn shepard_down(&mut self, deck: usize, target: Target) {
        let Some(slot) = self.slots.get_mut(deck) else { return };
        let command = match target {
            Target::Rising(up) => ShepardCommand::Rising(up),
            Target::Bars(i) => {
                let Some(&bars) = BARS.get(i) else { return };
                ShepardCommand::Bars(bars)
            }
            Target::Wave(i) => ShepardCommand::Wave(if i == 0 { Wave::Saw } else { Wave::Triangle }),
            _ => return,
        };
        slot.deck.shepard(command);
    }
}
