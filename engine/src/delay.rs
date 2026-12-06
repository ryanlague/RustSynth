//! Sample delays allocated before audio rendering; zero delay is a passthrough.
pub(crate) struct Delay<const CHANNELS: usize> {
    frames: Box<[[f64; CHANNELS]]>,
    cursor: usize,
}
impl<const CHANNELS: usize> Delay<CHANNELS> {
    pub fn new(ms: f32, rate: u32) -> Self {
        let frames = (f64::from(ms) * f64::from(rate) / 1000.0).round() as usize;
        Self {
            frames: vec![[0.0; CHANNELS]; frames].into_boxed_slice(),
            cursor: 0,
        }
    }
    pub fn same_length(&self, other: &Self) -> bool {
        self.frames.len() == other.frames.len()
    }
    pub fn process(&mut self, input: [f64; CHANNELS]) -> [f64; CHANNELS] {
        if self.frames.is_empty() {
            return input;
        }
        let output = std::mem::replace(&mut self.frames[self.cursor], input);
        self.cursor += 1;
        if self.cursor == self.frames.len() {
            self.cursor = 0;
        }
        output
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delays_stereo_impulse_and_wraps_without_crosstalk() {
        let mut delay = Delay::new(2.0, 1000);
        assert_eq!(delay.process([1.0, -0.5]), [0.0, 0.0]);
        assert_eq!(delay.process([0.0, 0.0]), [0.0, 0.0]);
        assert_eq!(delay.process([0.0, 0.0]), [1.0, -0.5]);
        assert_eq!(delay.process([0.0, 0.0]), [0.0, 0.0]);
        assert_eq!(Delay::new(0.0, 44100).process([0.123]), [0.123]);
    }
}
