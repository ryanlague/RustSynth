//! Resolve musical boundaries on the outgoing song's clock, after synchronization.
use super::session_song::SessionSong;
use engine::looper::LoopNoteEvent;
use protocol::Schedule;

impl SessionSong {
    /// First eligible clock time and beat, including a boundary exactly at the deadline.
    pub(super) fn handoff(&self, schedule: Schedule, earliest: u64, position: u64) -> (u64, f64) {
        let length = self.loop_length_us();
        let at = |beat: f64| {
            let wait = (length + self.offset_us(beat) - position) % length;
            (earliest + wait, beat)
        };
        match schedule {
            Schedule::Immediate => (earliest, self.beat_at(position)),
            Schedule::LoopBoundary => at(0.0),
            Schedule::NextBeat => (0..self.score.settings.beats)
                .map(|beat| at(f64::from(beat)))
                .min_by_key(|(time, _)| *time)
                .unwrap_or_else(|| at(0.0)),
            Schedule::NextNote => self
                .score
                .playable_tracks()
                .flat_map(|track| &track.events)
                .filter(|e| matches!(e.event, LoopNoteEvent::On { .. }))
                .map(|e| at(e.position_beats))
                .chain(
                    self.score
                        .playable_tracks()
                        .any(|t| t.audio.is_some())
                        .then(|| at(0.0)),
                )
                .min_by_key(|(time, _)| *time)
                .unwrap_or_else(|| at(0.0)),
        }
    }
}
