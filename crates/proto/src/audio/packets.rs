use crate::audio::packetizer::RTPA_FEC_SHARDS;

#[derive(Debug, Clone, Default)]
pub struct AudioPackets {
    pub(crate) data: Vec<u8>,
    pub(crate) fec: [Vec<u8>; RTPA_FEC_SHARDS],
    pub(crate) fec_count: usize,
}

impl AudioPackets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn fec_packets(&self) -> &[Vec<u8>] {
        &self.fec[..self.fec_count]
    }

    pub fn len(&self) -> usize {
        if self.data.is_empty() {
            0
        } else {
            1 + self.fec_count
        }
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &[u8]> {
        let data = (!self.data.is_empty()).then_some(self.data.as_slice());
        data.into_iter()
            .chain(self.fec_packets().iter().map(Vec::as_slice))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_empty() {
        let packets = AudioPackets::new();
        assert!(packets.is_empty());
        assert_eq!(packets.len(), 0);
        assert_eq!(packets.iter().count(), 0);
        assert!(packets.fec_packets().is_empty());
    }

    #[test]
    fn iter_yields_data_then_fec() {
        let mut packets = AudioPackets::new();
        packets.data = vec![1];
        packets.fec[0] = vec![2];
        packets.fec[1] = vec![3];
        packets.fec_count = 2;
        let collected: Vec<&[u8]> = packets.iter().collect();
        assert_eq!(collected, vec![&[1u8][..], &[2u8][..], &[3u8][..]]);
        assert_eq!(packets.len(), 3);

        packets.fec_count = 0;
        assert_eq!(packets.len(), 1);
        assert_eq!(packets.iter().count(), 1);
    }
}
