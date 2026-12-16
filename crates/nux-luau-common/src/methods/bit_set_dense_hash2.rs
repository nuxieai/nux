use alloc::vec;

use crate::records::bit_set::BitSet;

impl BitSet {
    pub(crate) fn new(capacity: usize) -> Self {
        debug_assert_eq!(capacity & capacity.wrapping_sub(1), 0);

        let count = if capacity == 0 {
            0
        } else if capacity < Self::NUM_ELEMENTS {
            1
        } else {
            capacity >> Self::NUM_ELEMENTS_LOG2
        };

        Self {
            data: vec![0; count],
        }
    }

    pub(crate) fn contains(&self, bucket: usize) -> bool {
        let word = bucket >> Self::NUM_ELEMENTS_LOG2;
        let offset = bucket & Self::NUM_ELEMENTS.saturating_sub(1);
        self.data
            .get(word)
            .is_some_and(|w| ((w >> offset) & 1) != 0)
    }

    pub(crate) fn clear(&mut self) {
        self.data.fill(0);
    }

    pub(crate) fn set(&mut self, bucket: usize, value: bool) {
        let word = bucket >> Self::NUM_ELEMENTS_LOG2;
        let offset = bucket & Self::NUM_ELEMENTS.saturating_sub(1);
        let mask = 1u64 << offset;

        if let Some(slot) = self.data.get_mut(word) {
            if value {
                *slot |= mask;
            } else {
                *slot &= !mask;
            }
        }
    }

    pub(crate) fn word_at(&self, index: usize) -> u64 {
        self.data.get(index).copied().unwrap_or(0)
    }

    pub(crate) fn num_words(&self) -> usize {
        self.data.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.data.iter().enumerate().flat_map(|(word_index, word)| {
            let mut word = *word;
            core::iter::from_fn(move || {
                if word == 0 {
                    return None;
                }

                let bit = word.trailing_zeros() as usize;
                word &= word.wrapping_sub(1);
                Some(
                    word_index
                        .wrapping_mul(Self::NUM_ELEMENTS)
                        .wrapping_add(bit),
                )
            })
        })
    }
}

impl Default for BitSet {
    fn default() -> Self {
        Self::new(0)
    }
}
