//! Float owns only the two optional side rails. The phone surface stays
//! available for iOS gestures, regardless of pointer location or dwell time.
use super::*;
use std::cell::Cell;

mod rail_layout;
mod rail_style;
mod rails;
pub(super) use rails::{
    bring_here, has_hidden, load, message, register, save, set_both, sync, visible,
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Status {
    session: (usize, usize),
    pin: bool,
    study: bool,
    view_only: bool,
    theme: (bool, u8),
}
impl Status {
    fn of(a: &App) -> Option<Self> {
        Self::rail(a).filter(|_| !a.moving && !a.finger && !a.right)
    }
    fn rail(a: &App) -> Option<Self> {
        (a.ui.live()
            && a.ui.floating
            && !a.exiting
            && !a.covered()
            && !a.minimized
            && !a.ui.audio_only)
            .then_some(Self {
                session: (a.generation, a.epoch),
                pin: a.ui.pinned,
                study: a.ui.study,
                view_only: a.ui.view_only,
                theme: (crate::draw::light(), a.prefs.accent),
            })
    }
}
