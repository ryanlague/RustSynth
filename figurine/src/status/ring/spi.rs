//! One continuous GRB transfer per frame. See the Raspberry Pi SPI bench notes.
#[cfg(test)]
use super::COUNT;
use super::Frame;
use crate::config::ring::CHANNEL_LIMIT;

// One three-bit SPI symbol per NeoPixel bit expands each byte to three.
const SYMBOL_BITS: usize = 3;
const HZ: u32 = 800_000 * SYMBOL_BITS as u32;
const RESET_BYTES: usize = 120; // 400 µs low at 2.4 MHz, before and after the data.
const FRAME_BYTES: usize = RESET_BYTES * 2 + size_of::<Frame>() * SYMBOL_BITS;

fn encode(frame: &Frame) -> [u8; FRAME_BYTES] {
    let mut bytes = [0; FRAME_BYTES];
    let mut offset = RESET_BYTES;
    for &[r, g, b] in frame {
        for channel in [g, r, b] {
            // Cap each channel below 10% on the bench, even on the brightest frame.
            let full = u16::from(u8::MAX);
            let value = (u16::from(channel) * u16::from(CHANNEL_LIMIT) + full / 2) / full;
            let mut encoded = 0u32;
            for bit in (0..8).rev() {
                // Three SPI bits per 800 kHz pixel bit: short or long high pulse.
                encoded = (encoded << SYMBOL_BITS)
                    | if value & (1 << bit) == 0 {
                        0b100
                    } else {
                        0b110
                    };
            }
            bytes[offset..offset + SYMBOL_BITS]
                .copy_from_slice(&encoded.to_be_bytes()[size_of::<u32>() - SYMBOL_BITS..]);
            offset += SYMBOL_BITS;
        }
    }
    bytes
}

#[cfg(target_os = "linux")]
pub(super) use driver::NeoPixelRing;

#[cfg(target_os = "linux")]
mod driver {
    use super::{HZ, encode};
    use crate::status::ring::{DARK, Frame, LightRing};
    use spidev::{SpiModeFlags, Spidev, SpidevOptions};
    use std::io::{self, Write};

    pub(crate) struct NeoPixelRing(Spidev);

    impl NeoPixelRing {
        pub(crate) fn open() -> io::Result<Self> {
            let mut spi = Spidev::open(crate::config::hardware::RING_SPI)?;
            spi.configure(
                &SpidevOptions::new()
                    .bits_per_word(8)
                    .max_speed_hz(HZ)
                    .mode(SpiModeFlags::SPI_MODE_0)
                    .build(),
            )?;
            let mut ring = Self(spi);
            ring.set_pixels(&DARK)?;
            Ok(ring)
        }

        fn set_pixels(&mut self, frame: &Frame) -> io::Result<()> {
            let bytes = encode(frame);
            if self.0.write(&bytes)? != bytes.len() {
                return Err(io::Error::other("Partial NeoPixel SPI frame"));
            }
            Ok(())
        }
    }

    impl LightRing for NeoPixelRing {
        fn display(&mut self, frame: &Frame, _: &crate::status::FigurineStatus) -> io::Result<()> {
            self.set_pixels(frame)
        }
    }

    impl Drop for NeoPixelRing {
        fn drop(&mut self) {
            if let Err(error) = self.set_pixels(&DARK) {
                log::warn!("Could not turn off ring: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_grb_with_reset_gaps_and_brightness_limit() {
        let mut pixels = [[0; 3]; COUNT];
        pixels[0] = [255, 0, 10];
        let bytes = encode(&pixels);
        assert!(bytes[..RESET_BYTES].iter().all(|b| *b == 0));
        assert!(bytes[FRAME_BYTES - RESET_BYTES..].iter().all(|b| *b == 0));
        assert_eq!(HZ / SYMBOL_BITS as u32, 800_000);
        let data = &bytes[RESET_BYTES..FRAME_BYTES - RESET_BYTES];
        let decoded: Vec<u8> = data
            .as_chunks::<SYMBOL_BITS>()
            .0
            .iter()
            .map(|b| {
                let bits = u32::from_be_bytes([0, b[0], b[1], b[2]]);
                (0..8).rev().fold(0, |v, i| {
                    (v << 1)
                        | match (bits >> (i * SYMBOL_BITS)) & 7 {
                            4 => 0,
                            6 => 1,
                            _ => panic!("bad SPI symbol"),
                        }
                })
            })
            .collect();
        assert_eq!(&decoded[..3], &[0, 25, 1]);
        assert!(decoded[3..].iter().all(|v| *v == 0));
    }
}
