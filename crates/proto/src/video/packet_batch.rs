#[derive(Debug, Clone, Default)]
pub struct PacketBatch {
    buffer: Vec<u8>,
    packet_size: usize,
    packet_count: usize,
    block_packet_counts: Vec<usize>,
}

impl PacketBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.packet_count
    }

    pub fn is_empty(&self) -> bool {
        self.packet_count == 0
    }

    pub fn packet_size(&self) -> usize {
        self.packet_size
    }

    pub fn get(&self, index: usize) -> Option<&[u8]> {
        if index >= self.packet_count {
            return None;
        }
        let start = index * self.packet_size;
        Some(&self.buffer[start..start + self.packet_size])
    }

    pub fn iter(&self) -> impl Iterator<Item = &[u8]> {
        self.buffer.chunks_exact(self.packet_size.max(1))
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buffer
    }

    pub fn block_packet_counts(&self) -> &[usize] {
        &self.block_packet_counts
    }

    pub fn clear(&mut self) {
        self.buffer.clear();
        self.packet_size = 0;
        self.packet_count = 0;
        self.block_packet_counts.clear();
    }

    pub(crate) fn reset(&mut self, packet_size: usize, packet_count: usize) {
        self.buffer.clear();
        self.buffer.resize(packet_size * packet_count, 0);
        self.packet_size = packet_size;
        self.packet_count = packet_count;
        self.block_packet_counts.clear();
    }

    pub(crate) fn push_block(&mut self, packets: usize) {
        self.block_packet_counts.push(packets);
    }

    pub(crate) fn packets_mut(&mut self, first: usize, count: usize) -> &mut [u8] {
        let stride = self.packet_size;
        &mut self.buffer[first * stride..(first + count) * stride]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_batch_has_no_packets() {
        let batch = PacketBatch::new();
        assert!(batch.is_empty());
        assert_eq!(batch.len(), 0);
        assert_eq!(batch.iter().count(), 0);
        assert!(batch.get(0).is_none());
    }

    #[test]
    fn reset_zero_fills_and_indexes_packets() {
        let mut batch = PacketBatch::new();
        batch.reset(4, 3);
        assert_eq!(batch.len(), 3);
        assert_eq!(batch.packet_size(), 4);
        batch.packets_mut(1, 1).copy_from_slice(&[1, 2, 3, 4]);
        assert_eq!(batch.get(0), Some(&[0u8; 4][..]));
        assert_eq!(batch.get(1), Some(&[1u8, 2, 3, 4][..]));
        assert_eq!(batch.iter().count(), 3);
        assert!(batch.get(3).is_none());
        batch.clear();
        assert!(batch.is_empty());
    }
}
