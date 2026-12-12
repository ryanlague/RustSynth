use super::session_song::SessionSong;
use clap::ValueEnum;
use rust_synth_engine::looper::LoopNoteEvent;

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum HandoffPolicy {
    NextNote,
    LoopBoundary,
}

impl HandoffPolicy {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NextNote => "next-note",
            Self::LoopBoundary => "loop-boundary",
        }
    }

    /// Return a clock deadline and its musical position in beats.
    pub(super) fn handoff(self, song: &SessionSong, earliest: u64, position: u64) -> (u64, f64) {
        let length = song.loop_length_us();
        let deadline = |offset| earliest + (length + offset - position) % length;
        let boundary = deadline(0);
        if matches!(self, Self::LoopBoundary) {
            return (boundary, 0.0);
        }
        song.score
            .tracks
            .iter()
            .flat_map(|track| &track.events)
            .filter(|e| matches!(e.event, LoopNoteEvent::On { .. }))
            .map(|e| (deadline(song.offset_us(e.position_beats)), e.position_beats))
            .min_by_key(|(time, _)| *time)
            .unwrap_or((boundary, 0.0))
    }
}
