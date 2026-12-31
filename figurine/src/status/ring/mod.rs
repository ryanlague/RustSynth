//! The animation produces one RGB frame for either output.

mod battery;
pub use battery::BatteryStatus;

#[cfg(any(target_os = "linux", test))]
mod spi;
use super::{ConnectionState, FigurineStatus, PlaybackState, StatusReporter};
use crate::config::ring::{self, BANDMATE_COLOR, Color, FEEDBACK_COLOR, POWER_OFF_COLOR};
pub use crate::config::ring::{CONDUCTOR_COLOR, COUNT, LOW_BATTERY_PERCENT};
use std::{io, thread, time::Instant};

const SWEEP_SEC: f32 = crate::config::SKIP_SWEEP.as_secs_f32();
pub type Frame = [Color; COUNT];
#[cfg(target_os = "linux")]
const DARK: Frame = [[0; 3]; COUNT];

pub trait LightRing: Send {
    fn battery_status(&self) -> BatteryStatus {
        BatteryStatus::Normal
    }
    fn display(&mut self, frame: &Frame, status: &FigurineStatus) -> io::Result<()>;
}

#[cfg(target_os = "linux")]
pub fn neopixel() -> io::Result<Box<dyn StatusReporter>> {
    Ok(LightRingReporter::new(spi::NeoPixelRing::open()?))
}

/// Check channel order and pixel positions through the normal SPI brightness cap.
#[cfg(target_os = "linux")]
pub fn check_ring(stop: &std::sync::atomic::AtomicBool) -> io::Result<()> {
    let mut ring = spi::NeoPixelRing::open()?;
    for (name, color) in [
        ("Red", [255, 0, 0]),
        ("Green", [0, 255, 0]),
        ("Blue", [0, 0, 255]),
    ] {
        println!("{name} · clockwise from pixel 1");
        for pixel in 0..COUNT {
            if stop.load(std::sync::atomic::Ordering::Relaxed) {
                return ring.set_pixels(&DARK);
            }
            let mut frame = DARK;
            frame[pixel] = color;
            ring.set_pixels(&frame)?;
            thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    ring.set_pixels(&DARK)
}

pub struct LightRingReporter<R> {
    ring: R,
    start: Instant,
    animator: LightAnimator,
    attention: bool,
    next_check: Instant,
}

impl<R: LightRing + 'static> LightRingReporter<R> {
    pub fn new(ring: R) -> Box<Self> {
        Box::new(Self {
            ring,
            start: Instant::now(),
            animator: LightAnimator::default(),
            attention: false,
            next_check: Instant::now(),
        })
    }
}

impl<R: LightRing> StatusReporter for LightRingReporter<R> {
    fn power_off(&mut self, status: &FigurineStatus) -> io::Result<()> {
        // Only this device's output worker waits for the fade.
        for step in (0..ring::SHUTDOWN_FRAMES).rev() {
            let level = step as f32 / ring::SHUTDOWN_FRAMES as f32;
            self.ring
                .display(&[shade(POWER_OFF_COLOR, level); COUNT], status)?;
            if step > 0 {
                thread::sleep(ring::FRAME_INTERVAL);
            }
        }
        Ok(())
    }

    fn update(&mut self, status: &FigurineStatus) -> io::Result<()> {
        self.animator.battery = self.ring.battery_status();
        let frame = self
            .animator
            .frame(status, self.start.elapsed().as_secs_f32());
        let elapsed = self.start.elapsed().as_secs_f32();
        if Instant::now() >= self.next_check {
            self.next_check = Instant::now() + std::time::Duration::from_secs(30);
            self.attention = device::home().is_some() && crate::installation::report().attention;
        }
        if self.attention
            && status.playback == PlaybackState::Ready
            && status.connection == ConnectionState::Connected
            && !status.button_down
            && matches!(self.animator.battery, BatteryStatus::Normal)
            && matches!((elapsed * 5.) as u32 % 50, 0 | 2)
        {
            return self.ring.display(&[[150, 0, 180]; COUNT], status);
        }
        self.ring.display(&frame, status)
    }
}

#[derive(Default)]
struct LightAnimator {
    level: f32,
    battery: BatteryStatus,
    was_leader: bool,
    transfer_start: Option<f32>,
    error_until: f32,
    confirmation: Option<Confirmation>,
    pressed_at: Option<f32>,
    flashes: TapFlashes,
}

/// Keep fast taps distinct without adding a separate confirmation pulse.
#[derive(Default)]
struct TapFlashes {
    pending: u8,
    started: Option<f32>,
    next_allowed: f32,
}

impl TapFlashes {
    fn flash(&mut self, presses: u8, seconds: f32) -> bool {
        self.pending = self.pending.saturating_add(presses).min(3);
        if let Some(start) = self.started {
            let duration = if self.pending > 0 {
                ring::REPEAT_FLASH_SEC
            } else {
                ring::TAP_FLASH_SEC
            };
            if seconds - start < duration {
                return true;
            }
            self.started = None;
            self.next_allowed = seconds + ring::FLASH_GAP_SEC;
        }
        if self.pending == 0 || seconds < self.next_allowed {
            return false;
        }
        self.pending -= 1;
        self.started = Some(seconds);
        true
    }
}

fn shade(rgb: Color, level: f32) -> Color {
    rgb.map(|v| (f32::from(v) * level).round() as u8)
}

/// Clockwise trail shared by discovery and leadership changes.
fn clockwise_trail(head: usize, color: Color, length: f32) -> Frame {
    std::array::from_fn(|i| {
        let distance = (head + COUNT - i) % COUNT;
        shade(color, (1. - distance as f32 / length).max(0.))
    })
}

struct Confirmation {
    start: f32,
    taps: u8,
    deadline: Option<f32>,
}

impl Confirmation {
    fn frame(&self, seconds: f32, base: Frame) -> Option<Frame> {
        let elapsed = seconds - self.start;
        // During playback the sweep starts when the player receives its audio deadline.
        let Some(end) = self.deadline else {
            return Some(base);
        };
        if seconds >= end {
            return None;
        }
        let position = elapsed / (end - self.start);
        // Pixel zero is twelve o'clock. Mirror the whole trail for previous.
        let head = (position * COUNT as f32).round();
        Some(std::array::from_fn(|i| {
            let pixel = if self.taps == 2 {
                i
            } else {
                (COUNT - i) % COUNT
            };
            let behind = (head - pixel as f32).rem_euclid(COUNT as f32);
            shade(
                FEEDBACK_COLOR,
                (1. - behind / ring::SWEEP_TRAIL).max(0.).powi(2),
            )
        }))
    }
}

impl LightAnimator {
    fn frame(&mut self, status: &FigurineStatus, seconds: f32) -> Frame {
        let base = self.indicators(status, seconds);

        if status.hold_percent > 0 {
            self.pressed_at = None;
            self.flashes = TapFlashes::default();
            self.confirmation = None;
            let lit = (COUNT * usize::from(status.hold_percent)).div_ceil(100);
            let color = if status.claiming {
                CONDUCTOR_COLOR
            } else {
                POWER_OFF_COLOR
            };
            return std::array::from_fn(|i| {
                if i < lit {
                    color
                } else {
                    shade(color, ring::COUNTDOWN_BACKGROUND)
                }
            });
        }
        if status.presses > 0 {
            self.confirmation = None;
        }
        if matches!(status.accepted_taps, 2 | 3) {
            self.confirmation = Some(Confirmation {
                start: seconds,
                taps: status.accepted_taps,
                deadline: None,
            });
        }
        if status.button_down {
            self.pressed_at.get_or_insert(seconds);
        } else {
            self.pressed_at = None;
        }
        if self.flashes.flash(status.presses, seconds) {
            return [FEEDBACK_COLOR; COUNT];
        }
        if let Some(start) = self.pressed_at {
            self.confirmation = None;
            let elapsed = seconds - start;
            if elapsed < ring::HOLD_PULSE_DELAY_SEC {
                return base;
            }
            if (elapsed - ring::HOLD_PULSE_DELAY_SEC) % ring::HOLD_PULSE_PERIOD_SEC
                < ring::HOLD_PULSE_PERIOD_SEC / 2.
            {
                return [FEEDBACK_COLOR; COUNT];
            }
            return base;
        }
        if self.flashes.pending > 0 {
            return base;
        }
        if seconds < self.error_until || status.connection != ConnectionState::Connected {
            self.confirmation = None;
            return base;
        }
        if let Some(confirmation) = &mut self.confirmation {
            // Follow the actual device deadline even if clock sync or preparation took longer.
            if confirmation.deadline.is_none() {
                if status.playback == PlaybackState::Playing {
                    confirmation.start = seconds;
                    confirmation.deadline = status
                        .song_at
                        .and_then(|at| at.checked_duration_since(Instant::now()))
                        .map(|remaining| seconds + remaining.as_secs_f32());
                } else {
                    // A selection while stopped has no audio handoff to wait for.
                    confirmation.start = seconds;
                    confirmation.deadline = Some(seconds + SWEEP_SEC);
                }
            }
            if let Some(frame) = confirmation.frame(seconds, base) {
                return frame;
            }
            self.confirmation = None;
        }
        base
    }

    fn indicators(&mut self, status: &FigurineStatus, seconds: f32) -> Frame {
        let mut base = self.playback_frame(status, seconds);
        if self.was_leader != status.leader {
            self.was_leader = status.leader;
            self.transfer_start = status.leader.then_some(seconds);
        }
        if status.connection != ConnectionState::Connected || seconds < self.error_until {
            return base;
        }
        if let Some(start) = self.transfer_start {
            let progress = (seconds - start) / SWEEP_SEC;
            if progress < 1. {
                let head = (progress * COUNT as f32) as usize;
                return clockwise_trail(head, CONDUCTOR_COLOR, ring::LEADERSHIP_TRAIL);
            }
            self.transfer_start = None;
        }
        self.battery.indicate(&mut base, seconds);
        base
    }

    fn playback_frame(&mut self, status: &FigurineStatus, seconds: f32) -> Frame {
        if status.connection == ConnectionState::Error {
            self.error_until = seconds + ring::ERROR_LINGER_SEC;
        }
        if seconds < self.error_until {
            let phase = seconds * ring::ERROR_RADIANS_PER_SEC;
            let pulse = (1. - ring::ERROR_AMPLITUDE) + ring::ERROR_AMPLITUDE * phase.cos();
            return [shade(ring::ERROR_COLOR, pulse); COUNT];
        }
        if status.connection == ConnectionState::Connecting {
            self.level = 0.;
            let head = (seconds * ring::SEARCH_SPEED) as usize % COUNT;
            return clockwise_trail(head, ring::CONNECTING_COLOR, ring::SWEEP_TRAIL);
        }
        let color = if status.leader {
            CONDUCTOR_COLOR
        } else {
            BANDMATE_COLOR
        };
        let level = if status.playback == PlaybackState::Playing {
            // Keep a faint beat visible through rests. Local audio drives the brighter pulses.
            let pulse = (1. - status.beat_position.fract() as f32).powi(4);
            self.level = (self.level * ring::PEAK_DECAY).max(status.amplitude.sqrt());
            (ring::PLAYBACK_FLOOR + ring::BEAT_BOOST * pulse + self.level).min(1.)
        } else {
            self.level = 0.;
            match status.playback {
                PlaybackState::Held => ring::PLAYBACK_FLOOR,
                _ if status.leader => ring::CONDUCTOR_READY,
                _ => ring::BANDMATE_READY,
            }
        };
        [shade(color, level); COUNT]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shutdown_fades_amber_to_black_before_releasing_the_ring() {
        struct Capture(std::sync::mpsc::Sender<Color>);
        impl LightRing for Capture {
            fn display(&mut self, frame: &Frame, _: &FigurineStatus) -> io::Result<()> {
                self.0.send(frame[0]).unwrap();
                Ok(())
            }
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = crate::status::Reporting::start(LightRingReporter::new(Capture(tx))).unwrap();
        worker.feed.button_feedback()(crate::input::ButtonEvent::PowerOff);
        drop(worker);
        let frames: Vec<_> = rx.into_iter().collect();
        let fade = &frames[frames.len() - ring::SHUTDOWN_FRAMES..];
        assert!(
            fade.windows(2)
                .all(|pair| pair[0][0] > pair[1][0] && pair[0][1] > pair[1][1])
        );
        assert_eq!(fade.last(), Some(&[0, 0, 0]));
    }

    #[test]
    fn skips_start_with_opposite_sweeps_without_flashing() {
        for taps in [2, 3] {
            let (feed, sample) = crate::status::StatusFeed::monitor();
            feed.connected();
            let mut animator = LightAnimator::default();
            feed.button_feedback()(crate::input::ButtonEvent::AcceptedTaps(taps));
            let start = 0.;
            for quarter in 0..4 {
                let frame = animator.frame(&sample(), start + quarter as f32 * SWEEP_SEC / 4.);
                assert_ne!(frame, [FEEDBACK_COLOR; COUNT]);
                let brightest = (0..COUNT).max_by_key(|&i| frame[i][0]).unwrap();
                let clockwise = (quarter as f32 * COUNT as f32 / 4.).round() as usize;
                assert_eq!(
                    brightest,
                    if taps == 2 {
                        clockwise
                    } else {
                        (COUNT - clockwise) % COUNT
                    }
                );
            }
            feed.hold();
            let held = sample();
            let steady = LightAnimator::default().frame(&held, start + SWEEP_SEC);
            assert_eq!(animator.frame(&held, start + SWEEP_SEC), steady);
        }
    }

    #[test]
    fn delayed_handoff_finishes_the_sweep_at_the_audio_deadline() {
        let base = [shade(BANDMATE_COLOR, ring::BANDMATE_READY); COUNT];
        let mut confirmation = Confirmation {
            start: 0.,
            taps: 2,
            deadline: None,
        };
        assert_eq!(confirmation.frame(1.2, base), Some(base));
        confirmation.deadline = Some(2.);
        assert_ne!(confirmation.frame(1.99, base), Some(base));
        assert_eq!(confirmation.frame(2., base), None);
    }

    #[test]
    fn each_press_flashes_once_even_when_taps_arrive_between_frames() {
        use crate::input::ButtonEvent;
        for taps in 1..=3 {
            let (feed, sample) = crate::status::StatusFeed::monitor();
            let report = feed.button_feedback();
            feed.connected();
            let mut animator = LightAnimator::default();
            for _ in 0..taps {
                report(ButtonEvent::Pressed);
                report(ButtonEvent::Released);
            }
            if taps > 1 {
                report(ButtonEvent::AcceptedTaps(taps));
            }
            let mut flashes = 0;
            let mut was_flashing = false;
            let mut swept = false;
            let interval = ring::FRAME_INTERVAL.as_secs_f32();
            let mut time = 0.;
            while time < 2. * SWEEP_SEC + ring::TAP_FLASH_SEC {
                let pixels = animator.frame(&sample(), time);
                time += interval;
                swept |= pixels[0] != pixels[COUNT / 2];
                let flashing = pixels == [FEEDBACK_COLOR; COUNT];
                if flashing && !was_flashing {
                    flashes += 1;
                }
                was_flashing = flashing;
            }
            assert_eq!(flashes, taps);
            assert_eq!(swept, taps > 1);
        }
    }

    #[test]
    fn sustained_press_pulses_until_release_or_amber_countdown() {
        use crate::input::ButtonEvent;
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let report = feed.button_feedback();
        feed.connected();
        let mut animator = LightAnimator::default();
        report(ButtonEvent::Pressed);
        assert_eq!(animator.frame(&sample(), 0.), [FEEDBACK_COLOR; COUNT]);
        let countdown = crate::config::button::HOLD.as_secs_f32();
        let period = ring::HOLD_PULSE_PERIOD_SEC;
        let mut time = ring::HOLD_PULSE_DELAY_SEC + period / 4.;
        assert!(time < countdown);
        while time < countdown {
            assert_eq!(animator.frame(&sample(), time), [FEEDBACK_COLOR; COUNT]);
            let gap = time + period / 2.;
            if gap < countdown {
                assert_ne!(animator.frame(&sample(), gap), [FEEDBACK_COLOR; COUNT]);
            }
            time += period;
        }
        report(ButtonEvent::Hold(1));
        assert_eq!(animator.frame(&sample(), countdown)[0], POWER_OFF_COLOR);
        report(ButtonEvent::Released);
        report(ButtonEvent::Hold(0));
        assert_eq!(
            animator.frame(&sample(), countdown + period),
            [shade(BANDMATE_COLOR, ring::BANDMATE_READY); COUNT]
        );
    }

    #[test]
    fn leader_color_and_battery_coexist_but_errors_and_holds_take_priority() {
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let mut animator = LightAnimator {
            battery: BatteryStatus::from_level(LOW_BATTERY_PERCENT, false),
            ..Default::default()
        };
        feed.connected();
        feed.leadership(true);
        animator.frame(&sample(), 0.);
        assert_eq!(
            animator.frame(&sample(), SWEEP_SEC / 4.)[COUNT / 4],
            CONDUCTOR_COLOR
        );
        for i in 1..=3 {
            if i == 2 {
                feed.rendered(&[0.5], || 0.25);
            }
            if i == 3 {
                feed.hold();
            }
            let frame = animator.frame(&sample(), i as f32);
            let (meter, playback) = frame.split_at(COUNT / 2);
            assert!(meter.iter().all(|&[r, g, b]| r == 255 && g > 200 && b == 0));
            let [r, g, b] = playback[0];
            assert!(g > b && b > r);
            assert!(playback.iter().all(|&pixel| pixel == playback[0]));
        }
        feed.audio_error();
        let error = animator.frame(&sample(), 4.);
        assert!(error.iter().all(|p| p == &error[0]));
        feed.button_feedback()(crate::input::ButtonEvent::Claim(50));
        assert_eq!(
            animator.frame(&sample(), 4.1)[..COUNT / 2],
            [CONDUCTOR_COLOR; COUNT / 2]
        );
    }
    #[test]
    fn sweep_ready_rest_sound_hold_and_error_are_distinct() {
        let (feed, sample) = crate::status::StatusFeed::monitor();
        let mut animator = LightAnimator::default();
        let sweep = animator.frame(&sample(), 0.);
        assert_ne!(sweep, animator.frame(&sample(), 0.25));
        feed.connected();
        let ready = animator.frame(&sample(), 1.);
        assert_eq!(ready, [shade(BANDMATE_COLOR, ring::BANDMATE_READY); COUNT]);
        assert_eq!(ready, animator.frame(&sample(), 1.5));
        feed.rendered(&[0.], || 0.);
        let beat = animator.frame(&sample(), 2.);
        feed.rendered(&[0.], || 0.75);
        let rest = animator.frame(&sample(), 2.25);
        assert!(beat[0][1] > rest[0][1] && rest[0][1] > 0);
        feed.rendered(&[-0.8], || 0.75);
        let sound = animator.frame(&sample(), 2.3);
        for [r, g, b] in [ready[0], beat[0], rest[0], sound[0]] {
            assert!(b > g && g > r);
        }
        assert!(sound[0][2] > beat[0][2]);
        feed.rendered(&[0.], || 0.75);
        assert!(animator.frame(&sample(), 2.4)[0][2] < sound[0][2]);
        feed.hold();
        let held = animator.frame(&sample(), 3.);
        assert_ne!(ready, held);
        feed.audio_error();
        assert!(animator.frame(&sample(), 4.)[0][0] > held[0][0]);
        assert_eq!(animator.frame(&sample(), 5.1), held);
    }
}
