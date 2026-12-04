#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PacketContent<'a> {
    Audio(&'a [f32]),
    Silent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppendOutcome {
    Complete,
    Overflow,
}

pub struct SampleBuffer {
    samples: Vec<f32>,
    filled: usize,
}

impl SampleBuffer {
    pub fn new(device_frames: usize, frame_size: usize, channels: usize) -> Self {
        let capacity = device_frames.max(frame_size) * 2 * channels;
        Self {
            samples: vec![0.0; capacity],
            filled: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.samples.len()
    }

    pub fn filled(&self) -> usize {
        self.filled
    }

    pub fn append(&mut self, sample_count: usize, content: PacketContent<'_>) -> AppendOutcome {
        let free = self.samples.len() - self.filled;
        let count = free.min(sample_count);
        let destination = &mut self.samples[self.filled..self.filled + count];
        match content {
            PacketContent::Audio(source) => destination.copy_from_slice(&source[..count]),
            PacketContent::Silent => destination.fill(0.0),
        }
        self.filled += count;
        if count < sample_count {
            AppendOutcome::Overflow
        } else {
            AppendOutcome::Complete
        }
    }

    pub fn append_silence(&mut self, sample_count: usize) {
        let free = self.samples.len() - self.filled;
        let count = free.min(sample_count);
        self.samples[self.filled..self.filled + count].fill(0.0);
        self.filled += count;
    }

    pub fn take_frame(&mut self, out: &mut [f32]) -> bool {
        let wanted = out.len();
        if self.filled < wanted {
            return false;
        }
        out.copy_from_slice(&self.samples[..wanted]);
        self.samples.copy_within(wanted..self.filled, 0);
        self.filled -= wanted;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_fits_double_of_the_larger_of_device_buffer_and_frame() {
        assert_eq!(SampleBuffer::new(480, 240, 2).capacity(), 480 * 2 * 2);
        assert_eq!(SampleBuffer::new(100, 240, 6).capacity(), 240 * 2 * 6);
    }

    #[test]
    fn append_then_take_preserves_order_and_shifts_remainder() {
        let mut buffer = SampleBuffer::new(8, 4, 1);
        let source = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(
            buffer.append(6, PacketContent::Audio(&source)),
            AppendOutcome::Complete
        );
        let mut frame = [0.0; 4];
        assert!(buffer.take_frame(&mut frame));
        assert_eq!(frame, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(buffer.filled(), 2);
        let mut second = [0.0; 2];
        assert!(buffer.take_frame(&mut second));
        assert_eq!(second, [5.0, 6.0]);
        assert_eq!(buffer.filled(), 0);
    }

    #[test]
    fn take_frame_fails_without_enough_samples() {
        let mut buffer = SampleBuffer::new(8, 4, 1);
        buffer.append(2, PacketContent::Audio(&[1.0, 2.0]));
        let mut frame = [9.0; 4];
        assert!(!buffer.take_frame(&mut frame));
        assert_eq!(frame, [9.0; 4]);
        assert_eq!(buffer.filled(), 2);
    }

    #[test]
    fn silent_packets_write_zeros() {
        let mut buffer = SampleBuffer::new(8, 4, 1);
        buffer.append(3, PacketContent::Audio(&[1.0, 1.0, 1.0]));
        buffer.append(3, PacketContent::Silent);
        let mut frame = [7.0; 6];
        assert!(buffer.take_frame(&mut frame));
        assert_eq!(frame, [1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn overflow_keeps_what_fits_and_reports_it() {
        let mut buffer = SampleBuffer::new(2, 2, 1);
        assert_eq!(buffer.capacity(), 4);
        let source = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        assert_eq!(
            buffer.append(6, PacketContent::Audio(&source)),
            AppendOutcome::Overflow
        );
        assert_eq!(buffer.filled(), 4);
        let mut frame = [0.0; 4];
        assert!(buffer.take_frame(&mut frame));
        assert_eq!(frame, [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn continuous_audio_silence_fills_a_whole_frame() {
        let mut buffer = SampleBuffer::new(480, 240, 2);
        buffer.append_silence(480);
        let mut frame = [1.0; 480];
        assert!(buffer.take_frame(&mut frame));
        assert!(frame.iter().all(|sample| *sample == 0.0));
        assert_eq!(buffer.filled(), 0);
    }

    #[test]
    fn append_silence_is_clamped_to_free_space() {
        let mut buffer = SampleBuffer::new(1, 1, 1);
        buffer.append_silence(10);
        assert_eq!(buffer.filled(), buffer.capacity());
    }
}
