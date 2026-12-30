//! Raspberry Pi wiring and bench limits.
use std::time::Duration;

/// GPIO controller for the physical button.
pub const CHIP: &str = "/dev/gpiochip0";
/// Button line offset on the GPIO controller.
pub const GPIO: u32 = 17;
/// Kernel filter for bouncing switch contacts.
pub const DEBOUNCE: Duration = Duration::from_millis(25);
/// SPI device driving the NeoPixel data line.
pub const RING_SPI: &str = "/dev/spidev0.0";
