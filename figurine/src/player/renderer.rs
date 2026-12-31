//! Apply an assignment at the first audio frame on or after its deadline.
use crate::status::StatusFeed;
use engine::live_engine::LiveEngine;
use std::sync::mpsc::{Receiver, SyncSender};

pub(super) struct EngineChange {
    pub time: u64,
    pub engine: Option<Box<LiveEngine>>,
    pub keep_voices: bool,
}

pub(super) struct Renderer {
    channels: usize,
    sample_rate: u32,
    incoming: Receiver<EngineChange>,
    completed: SyncSender<Option<Box<LiveEngine>>>,
    current: Option<Box<LiveEngine>>,
    pending: Option<EngineChange>,
    status: StatusFeed,
    volume: crate::volume::Ramp,
}

impl Renderer {
    pub fn new(
        channels: usize,
        sample_rate: u32,
        incoming: Receiver<EngineChange>,
        completed: SyncSender<Option<Box<LiveEngine>>>,
        status: StatusFeed,
        volume: crate::volume::Ramp,
    ) -> Self {
        Self {
            channels,
            sample_rate,
            incoming,
            completed,
            current: None,
            pending: None,
            status,
            volume,
        }
    }

    pub fn render(&mut self, output: &mut [f32], start_ns: u128) {
        self.volume.begin_block(self.current.is_none());
        // Only a stop can supersede a pending change. Return both engines to
        // the session thread in order, keeping deallocation off the audio thread.
        while let Ok(change) = self.incoming.try_recv() {
            if let Some(cancelled) = self.pending.replace(change) {
                let _ = self.completed.try_send(cancelled.engine);
            }
        }
        if let Some(change) = &self.pending {
            let remaining_ns = (u128::from(change.time) * 1000).saturating_sub(start_ns);
            let frame = (remaining_ns * u128::from(self.sample_rate)).div_ceil(1_000_000_000);
            if frame < (output.len() / self.channels) as u128 {
                let (before, after) = output.split_at_mut(frame as usize * self.channels);
                self.fill(before);
                self.apply_pending();
                self.fill(after);
                return;
            }
        }
        self.fill(output);
    }

    fn apply_pending(&mut self) {
        let mut change = self.pending.take().expect("scheduled change");
        if change.keep_voices
            && let (Some(next), Some(previous)) = (&mut change.engine, &mut self.current)
        {
            next.inherit_playing_voices(previous);
        }
        let previous = std::mem::replace(&mut self.current, change.engine);
        if self.current.is_none() {
            self.status.hold();
        }
        // Even the first start acknowledges with a message (None).
        let _ = self.completed.try_send(previous);
    }

    fn fill(&mut self, output: &mut [f32]) {
        if let Some(engine) = &mut self.current {
            for frame in output.chunks_exact_mut(self.channels) {
                engine.next_frame(frame);
                self.volume.apply(frame);
            }
            self.status.rendered(output, || engine.playback_beat());
        } else {
            output.fill(0.);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::storage::{characters, songs};
    use std::sync::mpsc::sync_channel;

    #[test]
    fn start_and_hold_split_stereo_buffers_at_the_first_due_frame() {
        let (changes, incoming) = sync_channel(1);
        let (completed, confirmations) = sync_channel(1);
        use crate::status::PlaybackState;
        let (feed, sample) = StatusFeed::monitor();
        let mut renderer = Renderer::new(
            2,
            48_000,
            incoming,
            completed,
            feed,
            crate::volume::Volume::default().ramp(48_000),
        );
        let song = songs::get("fur_elise").unwrap();
        let set = characters::get("Linnet").unwrap().instruments;
        let mut engine = song.prepare_playback(&[1], 48000, set).unwrap();
        engine.start_at_beat(0.);
        let mut output = [1.; 96];
        renderer.render(&mut output, 0);
        assert_eq!(output, [0.; 96]);
        changes
            .send(EngineChange {
                time: 1501,
                engine: Some(engine),
                keep_voices: false,
            })
            .unwrap();
        renderer.render(&mut output, 0);
        assert!(confirmations.try_recv().is_err());
        assert_eq!(sample().playback, PlaybackState::Ready);
        renderer.render(&mut output, 1_000_000);
        let status = sample();
        assert_eq!(status.playback, PlaybackState::Playing);
        assert_eq!(
            status.beat_position,
            renderer.current.as_ref().unwrap().playback_beat()
        );
        assert_eq!(
            status.amplitude,
            output.iter().fold(0f32, |a, v| a.max(v.abs()))
        );
        // 501 microseconds at 48 kHz falls just after frame 24.
        assert!(confirmations.try_recv().unwrap().is_none());
        assert_eq!(renderer.current.as_ref().unwrap().preview_position(), 23);
        assert!(output[..50].iter().all(|v| *v == 0.));
        changes
            .send(EngineChange {
                time: 3000,
                engine: None,
                keep_voices: false,
            })
            .unwrap();
        renderer.render(&mut output, 2_000_000);
        assert!(confirmations.try_recv().is_err());
        assert_eq!(sample().playback, PlaybackState::Playing);
        renderer.render(&mut output, 3_000_000);
        assert_eq!(sample().playback, PlaybackState::Held);
        assert_eq!(sample().amplitude, 0.);
        assert_eq!(output, [0.; 96]);
        assert_eq!(
            confirmations
                .try_recv()
                .unwrap()
                .unwrap()
                .preview_position(),
            71
        );
    }
}
