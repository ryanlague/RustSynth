use clap::ValueEnum;
use rust_synth_engine::{looper::LoopNoteEvent, project::Project};

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Schedule {
    NextNote,
    LoopBoundary,
}

impl Schedule {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::NextNote => "next-note",
            Self::LoopBoundary => "loop-boundary",
        }
    }

    /// Return a clock deadline and its musical position in beats.
    pub(crate) fn handoff(
        self,
        project: &Project,
        first: u64,
        earliest: u64,
        length: u64,
    ) -> (u64, f64) {
        let elapsed = earliest - first;
        let cycle = first + elapsed / length * length;
        let boundary = first + elapsed.div_ceil(length) * length;
        if matches!(self, Self::LoopBoundary) {
            return (boundary, 0.0);
        }
        project
            .tracks
            .iter()
            .flat_map(|track| &track.events)
            .filter(|e| matches!(e.event, LoopNoteEvent::On { .. }))
            .map(|e| {
                let offset = (e.position_beats / f64::from(project.settings.beats) * length as f64)
                    .round() as u64;
                let time = cycle + offset.min(length - 1);
                (
                    if time < earliest { time + length } else { time },
                    e.position_beats,
                )
            })
            .min_by_key(|(time, _)| *time)
            .unwrap_or((boundary, 0.0))
    }
}
