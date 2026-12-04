use std::collections::HashMap;
use std::collections::hash_map::Entry;

use fec_rs::ReedSolomon;
use tracing::trace;

use crate::video::error::VideoError;
use crate::video::header::RS8_DATA_SHARDS_MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FecParameters {
    pub data_shards: usize,
    pub parity_shards: usize,
    pub percentage: usize,
}

impl FecParameters {
    pub fn total_shards(&self) -> usize {
        self.data_shards + self.parity_shards
    }
}

pub fn max_data_shards(percentage: usize) -> usize {
    (RS8_DATA_SHARDS_MAX * 100) / (100 + percentage)
}

pub fn parameters(
    data_shards: usize,
    percentage: usize,
    min_parity_shards: usize,
) -> FecParameters {
    let mut parity_shards = (data_shards * percentage).div_ceil(100);
    let mut percentage = percentage;

    if parity_shards < min_parity_shards && percentage != 0 {
        parity_shards = min_parity_shards;
        percentage = (100 * parity_shards) / data_shards;
        trace!(
            percentage,
            "Increasing FEC percentage to meet parity shard minimum"
        );
    }

    FecParameters {
        data_shards,
        parity_shards,
        percentage,
    }
}

#[derive(Default)]
pub struct FecEncoders {
    encoders: HashMap<(usize, usize), ReedSolomon>,
}

impl FecEncoders {
    pub fn get(
        &mut self,
        data_shards: usize,
        parity_shards: usize,
    ) -> Result<&ReedSolomon, VideoError> {
        match self.encoders.entry((data_shards, parity_shards)) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let encoder =
                    ReedSolomon::new(data_shards, parity_shards).map_err(VideoError::FecEncoder)?;
                Ok(entry.insert(encoder))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn max_data_shards_solves_for_255_total() {
        assert_eq!(max_data_shards(0), 255);
        assert_eq!(max_data_shards(20), 212);
        assert_eq!(max_data_shards(100), 127);
    }

    #[test]
    fn parity_rounds_up_to_the_percentage() {
        let p = parameters(10, 20, 0);
        assert_eq!((p.parity_shards, p.percentage), (2, 20));
        let p = parameters(11, 20, 0);
        assert_eq!((p.parity_shards, p.percentage), (3, 20));
        let p = parameters(1, 20, 0);
        assert_eq!((p.parity_shards, p.percentage), (1, 20));
    }

    #[test]
    fn zero_percentage_disables_parity_even_with_minimum() {
        let p = parameters(10, 0, 2);
        assert_eq!((p.parity_shards, p.percentage), (0, 0));
    }

    #[test]
    fn minimum_parity_raises_the_percentage() {
        let p = parameters(1, 20, 2);
        assert_eq!((p.parity_shards, p.percentage), (2, 200));
        let p = parameters(3, 20, 2);
        assert_eq!((p.parity_shards, p.percentage), (2, 66));
        let p = parameters(10, 20, 2);
        assert_eq!((p.parity_shards, p.percentage), (2, 20));
    }

    #[test]
    fn total_shards_adds_parity() {
        assert_eq!(parameters(10, 20, 0).total_shards(), 12);
    }

    #[test]
    fn encoder_cache_reuses_instances() {
        let mut encoders = FecEncoders::default();
        let first = encoders.get(4, 2).unwrap() as *const ReedSolomon;
        let second = encoders.get(4, 2).unwrap() as *const ReedSolomon;
        assert_eq!(first, second);
        assert!(encoders.get(0, 2).is_err());
    }
}
