//! One continuous GRB transfer per frame. See the Raspberry Pi SPI bench notes.
#[cfg(test)]
use super::COUNT;
use super::Frame;
use crate::config::ring::CHANNEL_LIMIT;

// Each NeoPixel bit is one three-bit SPI symbol, so a channel occupies three bytes.
const HZ: u32 = 2_400_000;
const RESET_BYTES: usize = 120; // 400 µs low before and after the data.
const FRAME_BYTES: usize = RESET_BYTES * 2 + size_of::<Frame>() * 3;

fn encode_channel(channel: u8) -> [u8; 3] {
    // Scale to the bench limit, rounding to the nearest output level.
    let full = u16::from(u8::MAX);
    let value = (u16::from(channel) * u16::from(CHANNEL_LIMIT) + full / 2) / full;
    let mut encoded = 0u32;
    for bit in (0..8).rev() {
        let symbol = if value & (1 << bit) == 0 {
            0b100
        } else {
            0b110
        };
        encoded = (encoded << 3) | symbol;
    }
    let [_, high, middle, low] = encoded.to_be_bytes();
    [high, middle, low]
}

fn encode(frame: &Frame) -> [u8; FRAME_BYTES] {
    let mut bytes = [0; FRAME_BYTES];
    let data = &mut bytes[RESET_BYTES..FRAME_BYTES - RESET_BYTES];
    let channels = frame.iter().flat_map(|&[r, g, b]| [g, r, b]);
    let (chunks, _) = data.as_chunks_mut::<3>();
    for (chunk, channel) in chunks.iter_mut().zip(channels) {
        *chunk = encode_channel(channel);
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
            let mut spi = Spidev::open(crate::installation::hardware().ring.spi)?;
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

        pub(in crate::status::ring) fn set_pixels(&mut self, frame: &Frame) -> io::Result<()> {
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
        pixels[0] = [255, 0, 128];
        let bytes = encode(&pixels);
        assert!(bytes[..RESET_BYTES].iter().all(|b| *b == 0));
        assert!(bytes[FRAME_BYTES - RESET_BYTES..].iter().all(|b| *b == 0));
        assert_eq!(HZ / 3, 800_000);
        let data = &bytes[RESET_BYTES..FRAME_BYTES - RESET_BYTES];
        let decoded: Vec<u8> = data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|b| {
                let bits = u32::from_be_bytes([0, b[0], b[1], b[2]]);
                (0..8).rev().fold(0, |v, i| {
                    (v << 1)
                        | match (bits >> (i * 3)) & 7 {
                            4 => 0,
                            6 => 1,
                            _ => panic!("bad SPI symbol"),
                        }
                })
            })
            .collect();
        assert_eq!(
            &decoded[..3],
            &[0, CHANNEL_LIMIT, CHANNEL_LIMIT.div_ceil(2)]
        );
        assert!(decoded[3..].iter().all(|v| *v == 0));
    }
}
