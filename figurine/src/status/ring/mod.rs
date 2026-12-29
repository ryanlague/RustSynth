//! The animation produces one RGB frame for either output.
mod simulated;
#[cfg(any(target_os = "linux", test))]
mod spi;
use super::{ConnectionState, FigurineStatus, PlaybackState, StatusReporter};
use std::{io, time::Instant};

const COUNT: usize = 24;
type Color = [u8; 3];
type Frame = [Color; COUNT];
#[cfg(target_os = "linux")]
const DARK: Frame = [[0; 3]; COUNT];

trait LightRing: Send {
    fn display(&mut self, frame: &Frame, status: &FigurineStatus) -> io::Result<()>;
}

pub(crate) use simulated::simulated;

#[cfg(target_os = "linux")]
pub(crate) fn neopixel() -> io::Result<Box<dyn StatusReporter>> {
    Ok(LightRingReporter::new(spi::NeoPixelRing::open()?))
}

struct LightRingReporter<R> {
    ring: R,
    start: Instant,
    animator: LightAnimator,
}

impl<R: LightRing + 'static> LightRingReporter<R> {
    fn new(ring: R) -> Box<Self> {
        Box::new(Self {
            ring,
            start: Instant::now(),
            animator: LightAnimator::default(),
        })
    }
}

impl<R: LightRing> StatusReporter for LightRingReporter<R> {
    fn update(&mut self, status: &FigurineStatus) -> io::Result<()> {
        let frame = self
            .animator
            .frame(status, self.start.elapsed().as_secs_f32());
        self.ring.display(&frame, status)
    }
}

#[derive(Default)]
struct LightAnimator {
    level: f32,
    error_until: f32,
}

fn shade(rgb: Color, level: f32) -> Color {
    rgb.map(|v| (f32::from(v) * level).round() as u8)
}

impl LightAnimator {
    fn frame(&mut self, status: &FigurineStatus, seconds: f32) -> Frame {
        if status.connection == ConnectionState::Error {
            self.error_until = seconds + 1.;
        }
        if seconds < self.error_until {
            return [shade([255, 16, 8], 0.6 + 0.4 * (seconds * 10.).cos()); COUNT];
        }
        if status.connection == ConnectionState::Connecting {
            self.level = 0.;
            let head = (seconds * 16.) as usize % COUNT;
            return std::array::from_fn(|i| {
                let distance = (head + COUNT - i) % COUNT;
                shade([32, 140, 255], (1. - distance as f32 / 8.).max(0.))
            });
        }
        if status.playback != PlaybackState::Playing {
            self.level = 0.;
            return match status.playback {
                PlaybackState::Held => [[24, 12, 3]; COUNT],
                _ => [[4, 40, 96]; COUNT],
            };
        }
        // Beat stays visible even if this player has several bars of silence.
        let pulse = (1. - status.beat_position.fract() as f32).powi(4);
        self.level = (self.level * 0.78).max(status.amplitude.sqrt());
        let level = (0.09 + 0.19 * pulse + self.level).min(1.);
        [shade([12, 240, 184], level); COUNT]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sweep_ready_rest_sound_hold_and_error_are_distinct() {
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let mut animator = LightAnimator::default();
        let sweep = animator.frame(&sample(), 0.);
        assert_ne!(sweep, animator.frame(&sample(), 0.25));
        feed.connected();
        let ready = animator.frame(&sample(), 1.);
        assert!(ready.iter().all(|p| *p == ready[0]));
        feed.rendered(&[0.], || 0.);
        let beat = animator.frame(&sample(), 2.);
        feed.rendered(&[0.], || 0.75);
        let rest = animator.frame(&sample(), 2.25);
        assert!(beat[0][1] > rest[0][1] && rest[0][1] > 0);
        feed.rendered(&[-0.8], || 0.75);
        assert!(animator.frame(&sample(), 2.3)[0][1] > beat[0][1]);
        feed.hold();
        let held = animator.frame(&sample(), 3.);
        assert_ne!(ready, held);
        feed.audio_error();
        assert!(animator.frame(&sample(), 4.)[0][0] > held[0][0]);
        assert_eq!(animator.frame(&sample(), 5.1), held);
    }
}
