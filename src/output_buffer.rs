//! Bounded single-producer/single-consumer frames between independent devices.
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub(crate) struct OutputBuffer {
    samples: Box<[AtomicU32]>,
    channels: usize,
    capacity: usize,
    written: AtomicUsize,
    read: AtomicUsize,
    dropped: AtomicUsize,
    underruns: AtomicUsize,
}
impl OutputBuffer {
    pub fn new(channels: usize, capacity: usize) -> Self {
        assert!(channels > 0 && capacity > 1);
        Self {
            samples: (0..channels * capacity)
                .map(|_| AtomicU32::new(0))
                .collect(),
            channels,
            capacity,
            written: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
            underruns: AtomicUsize::new(0),
        }
    }
    pub fn available(&self) -> usize {
        // UI diagnostics may observe both cursors while producer and consumer move.
        let read = self.read.load(Ordering::Acquire);
        self.written
            .load(Ordering::Acquire)
            .wrapping_sub(read)
            .min(self.capacity)
    }
    /// Called only by the engine's one producing callback.
    pub fn push(&self, frame: &[f32]) -> bool {
        assert_eq!(frame.len(), self.channels);
        let written = self.written.load(Ordering::Relaxed);
        if written.wrapping_sub(self.read.load(Ordering::Acquire)) >= self.capacity {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let start = (written % self.capacity) * self.channels;
        for (sample, value) in self.samples[start..start + self.channels].iter().zip(frame) {
            sample.store(value.to_bits(), Ordering::Relaxed);
        }
        self.written
            .store(written.wrapping_add(1), Ordering::Release);
        true
    }
    /// Called only by this device's consuming callback.
    pub fn pop(&self, frame: &mut [f32]) -> bool {
        assert_eq!(frame.len(), self.channels);
        let read = self.read.load(Ordering::Relaxed);
        if read == self.written.load(Ordering::Acquire) {
            frame.fill(0.0);
            self.underruns.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        let start = (read % self.capacity) * self.channels;
        for (value, sample) in frame
            .iter_mut()
            .zip(&self.samples[start..start + self.channels])
        {
            *value = f32::from_bits(sample.load(Ordering::Relaxed));
        }
        self.read.store(read.wrapping_add(1), Ordering::Release);
        true
    }
    pub fn take_errors(&self) -> (usize, usize) {
        (
            self.dropped.swap(0, Ordering::Relaxed),
            self.underruns.swap(0, Ordering::Relaxed),
        )
    }
    pub fn capacity(&self) -> usize {
        self.capacity
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn configured_reserve_absorbs_a_40_ms_producer_stall() {
        let buffer = OutputBuffer::new(2, crate::config::OUTPUT_BUFFER_FRAMES);
        let ready = crate::config::OUTPUT_BUFFER_TARGET
            + crate::config::OUTPUT_DEVICE_BUFFER_FRAMES as usize;
        for i in 0..ready {
            assert!(buffer.push(&[i as f32, -(i as f32)]));
        }
        // No producer activity while a 48 kHz consumer continues for 40 ms.
        for i in 0..48000 * 40 / 1000 {
            let mut frame = [0.0; 2];
            assert!(buffer.pop(&mut frame));
            assert_eq!(frame, [i as f32, -(i as f32)]);
        }
        assert_eq!(buffer.take_errors(), (0, 0));
    }

    #[test]
    fn bounded_frames_wrap_without_mixing_channels() {
        let buffer = OutputBuffer::new(2, 3);
        for i in 0..3 {
            assert!(buffer.push(&[i as f32, -(i as f32)]));
        }
        assert!(!buffer.push(&[99.0; 2]));
        for i in 0..1000 {
            let mut frame = [0.0; 2];
            assert!(buffer.pop(&mut frame));
            assert_eq!(frame, [i as f32, -(i as f32)]);
            assert!(buffer.push(&[(i + 3) as f32, -((i + 3) as f32)]));
        }
        assert_eq!(buffer.available(), 3);
    }
    #[test]
    fn independent_threads_preserve_frame_order() {
        let buffer = std::sync::Arc::new(OutputBuffer::new(2, 32));
        let producer = buffer.clone();
        let thread = std::thread::spawn(move || {
            for i in 0..10000 {
                while !producer.push(&[i as f32, -(i as f32)]) {
                    std::thread::yield_now();
                }
            }
        });
        for i in 0..10000 {
            let mut frame = [0.0; 2];
            while !buffer.pop(&mut frame) {
                std::thread::yield_now();
            }
            assert_eq!(frame, [i as f32, -(i as f32)]);
        }
        thread.join().unwrap();
    }
}
