//! Shared physical and simulated light ring settings.
use std::time::Duration;

pub type Color = [u8; 3];

/// Number of pixels clockwise from twelve o'clock.
pub const COUNT: usize = device::PIXELS;
/// Update interval for animation and shutdown.
pub const FRAME_INTERVAL: Duration = Duration::from_millis(33);
/// Fade steps including the final dark frame.
pub const SHUTDOWN_FRAMES: usize = 6;
/// Maximum physical channel value on the bench, out of 255.
#[cfg(any(target_os = "linux", test))]
pub const CHANNEL_LIMIT: u8 = 25;

/// Conductor and leadership transfer.
pub const CONDUCTOR_COLOR: Color = [12, 240, 184];
/// Connected bandmate.
pub const BANDMATE_COLOR: Color = [8, 78, 255];
/// Searching for a conductor.
pub const CONNECTING_COLOR: Color = [32, 140, 255];
/// Connection error.
pub const ERROR_COLOR: Color = [255, 16, 8];
/// Power-off countdown and fade.
pub const POWER_OFF_COLOR: Color = [255, 96, 0];
/// Button flashes and song sweeps.
pub const FEEDBACK_COLOR: Color = [255; 3];
/// Charging meter and full charge.
pub const CHARGING_COLOR: Color = [6, 255, 48];
/// Green added to full red from 1% up to the low battery threshold.
pub const LOW_BATTERY_GREEN: &[u8] = &[0, 1, 2, 4, 8, 23, 52, 96, 154, 225];
/// Last percentage shown on the low battery meter.
pub const LOW_BATTERY_PERCENT: u8 = LOW_BATTERY_GREEN.len() as u8;
/// Seconds for one full charging pulse.
pub const CHARGE_PERIOD_SEC: f32 = 2.0;
/// Brightness swing around the midpoint of a charging pulse.
pub const CHARGE_AMPLITUDE: f32 = 0.42;

/// Ready conductor brightness, from 0 to 1.
pub const CONDUCTOR_READY: f32 = 0.38;
/// Ready bandmate brightness, from 0 to 1.
pub const BANDMATE_READY: f32 = 0.18;
/// Minimum brightness during playback and while held.
pub const PLAYBACK_FLOOR: f32 = 0.09;
/// Extra brightness on the beat, even during rests.
pub const BEAT_BOOST: f32 = 0.19;
/// Fraction of the previous audio peak retained per frame.
pub const PEAK_DECAY: f32 = 0.78;
/// Time to keep displaying an error after it clears.
pub const ERROR_LINGER_SEC: f32 = 1.0;
/// Clockwise search speed in pixels per second.
pub const SEARCH_SPEED: f32 = 16.0;

/// Trail length in pixels for discovery and song changes.
pub const SWEEP_TRAIL: f32 = 8.0;
/// Trail length in pixels when taking over as conductor.
pub const LEADERSHIP_TRAIL: f32 = 7.0;
/// Angular speed of the error pulse in radians per second.
pub const ERROR_RADIANS_PER_SEC: f32 = 10.0;
/// Brightness swing around the midpoint of an error pulse.
pub const ERROR_AMPLITUDE: f32 = 0.4;
/// Background brightness of the unfilled countdown pixels.
pub const COUNTDOWN_BACKGROUND: f32 = 0.06;

/// Duration of a single or final tap flash.
pub const TAP_FLASH_SEC: f32 = 0.165;
/// Shorter flash when another tap is queued.
pub const REPEAT_FLASH_SEC: f32 = 0.065;
/// Minimum pause between consecutive tap flashes.
pub const FLASH_GAP_SEC: f32 = 0.06;
/// Delay before white pulses begin on a held button.
pub const HOLD_PULSE_DELAY_SEC: f32 = 0.25;
/// Time per white pulse before the countdown.
pub const HOLD_PULSE_PERIOD_SEC: f32 = 0.20;

// Invalid timing would stall animations or spin the reporting thread.
const _: () = assert!(!FRAME_INTERVAL.is_zero() && SHUTDOWN_FRAMES > 0);
const _: () = assert!(HOLD_PULSE_PERIOD_SEC > 0. && CHARGE_PERIOD_SEC > 0.);
const _: () = assert!(COUNT >= 2 && !LOW_BATTERY_GREEN.is_empty() && LOW_BATTERY_GREEN.len() < 100);
