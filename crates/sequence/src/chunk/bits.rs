//! A set of places `0..n` as one bit a place, which a diff marks the entries it reached in: n/8
//! bytes, where a table of the entries themselves would be a word or more each.

pub struct Bits {
    words: Vec<u64>,
}

impl Bits {
    #[must_use]
    pub fn new(n: usize) -> Self {
        Self {
            words: vec![0; n.div_ceil(64)],
        }
    }

    #[must_use]
    pub fn get(&self, at: usize) -> bool {
        self.words
            .get(at / 64)
            .is_some_and(|word| word & (1 << (at % 64)) != 0)
    }

    /// Marks `at`, answering whether it was marked before.
    pub fn set(&mut self, at: usize) -> bool {
        let Some(word) = self.words.get_mut(at / 64) else {
            return false;
        };
        let bit = 1 << (at % 64);
        let was = *word & bit != 0;
        *word |= bit;
        was
    }
}
