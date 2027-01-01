//! Apply faults downstream of rendering so that music time keeps advancing.
use super::{Panel, silent::Silent};
use figurine::output::{AudioOutput, PlaybackClock, Render, Result, Speakers, StreamError};
use std::sync::{Arc, atomic::Ordering};

struct Speaker {
    output: Box<dyn AudioOutput>,
    panel: Arc<Panel>,
}

pub(super) fn open(panel: Arc<Panel>) -> Result<Box<dyn AudioOutput>> {
    let output = if panel.silent {
        Box::new(Silent) as Box<dyn AudioOutput>
    } else {
        Speakers::open()?
    };
    Ok(Box::new(Speaker { output, panel }))
}

impl AudioOutput for Speaker {
    fn channels(&self) -> usize {
        self.output.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.output.sample_rate()
    }
    fn start(
        self: Box<Self>,
        mut render: Render,
        error: StreamError,
    ) -> Result<Box<dyn PlaybackClock>> {
        let fault = error.clone();
        let panel = self.panel;
        self.output.start(
            Box::new(move |samples, ns| {
                if panel.silent {
                    let start = std::time::Instant::now();
                    render(samples, ns);
                    if start.elapsed() > super::silent::BLOCK {
                        panel.slow_blocks.fetch_add(1, Ordering::Relaxed);
                    }
                    panel.blocks.fetch_add(1, Ordering::Relaxed);
                } else {
                    render(samples, ns);
                }
                if panel.audio_failed.load(Ordering::Relaxed) {
                    samples.fill(0.);
                    fault();
                } else {
                    // Leave headroom when multiple figures share one laptop output.
                    for sample in samples {
                        *sample *= 0.35;
                    }
                }
            }),
            error,
        )
    }
}
