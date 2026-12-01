//! Converts player and source data into the view types `ui` renders.

use crate::{player::LoopMode, sources::TrackMeta, ui};

pub(super) fn track(meta: &TrackMeta) -> ui::TrackView<'_> {
    ui::TrackView {
        title: &meta.title,
        url: &meta.url,
        duration_secs: meta.duration_secs,
    }
}

pub(super) fn repeat(mode: LoopMode) -> ui::Repeat {
    match mode {
        LoopMode::Off => ui::Repeat::Off,
        LoopMode::Track => ui::Repeat::Track,
        LoopMode::Queue => ui::Repeat::Queue,
    }
}
