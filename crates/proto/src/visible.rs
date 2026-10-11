//! The visible identity-bearing state of a text field and its digest (protocol §2.5): runs of
//! id-consecutive scalars, cut into leaves of at most 256 at every offset that is a multiple of
//! 256, grouped into pages by content-defined levels, and hashed to one root.

use value::{Reader, Refusal, Writer as Bytes};

use crate::id::{Hash, Scalar};

const LEAF: u32 = 256;
const LEVEL_CAP: u8 = 51;
const TEXT: u8 = 0x01;

/// Scalars `first..` holding `text`, one scalar a character.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Run {
    pub first: Scalar,
    pub text: String,
}

impl Run {
    #[must_use]
    pub fn len(&self) -> u32 {
        u32::try_from(self.text.chars().count()).unwrap_or(u32::MAX)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    fn byte(&self, at: u32) -> usize {
        self.text
            .char_indices()
            .nth(at as usize)
            .map_or(self.text.len(), |(byte, _)| byte)
    }

    fn split(&mut self, at: u32) -> Self {
        let byte = self.byte(at);
        let tail = Self {
            first: self.first.add(at),
            text: self.text[byte..].to_owned(),
        };
        self.text.truncate(byte);
        tail
    }

    fn joins(&self, next: &Self) -> bool {
        !self.is_empty() && self.first.add(self.len() - 1).precedes(&next.first)
    }
}

/// Runs in visible order: a whole field's on the deployment, one page's on the device.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Runs(pub Vec<Run>);

impl Runs {
    #[must_use]
    pub fn len(&self) -> u32 {
        self.0.iter().map(Run::len).sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn text(&self) -> String {
        self.0.iter().map(|run| run.text.as_str()).collect()
    }

    /// The run holding scalar `rank` and the scalar's offset in it.
    fn at(&self, rank: u32) -> Option<(usize, u32)> {
        let mut left = rank;
        for (index, run) in self.0.iter().enumerate() {
            let len = run.len();
            if left < len {
                return Some((index, left));
            }
            left -= len;
        }
        None
    }

    #[must_use]
    pub fn id(&self, rank: u32) -> Option<Scalar> {
        self.at(rank)
            .map(|(index, offset)| self.0[index].first.add(offset))
    }

    /// Split so a run starts at `rank`; answers that run's index.
    fn cut(&mut self, rank: u32) -> usize {
        match self.at(rank) {
            None => self.0.len(),
            Some((index, 0)) => index,
            Some((index, offset)) => {
                let tail = self.0[index].split(offset);
                self.0.insert(index + 1, tail);
                index + 1
            }
        }
    }

    /// Place `text`, its scalars from `first`, before scalar `rank`.
    pub fn insert(&mut self, rank: u32, first: Scalar, text: &str) {
        let index = self.cut(rank);
        self.0.insert(
            index,
            Run {
                first,
                text: text.to_owned(),
            },
        );
        self.join(index);
    }

    /// Remove `len` scalars from `rank`; answers the first one's id.
    pub fn delete(&mut self, rank: u32, len: u32) -> Option<Scalar> {
        let first = self.id(rank)?;
        let start = self.cut(rank);
        let end = self.cut(rank + len);
        self.0.drain(start..end);
        if start > 0 {
            self.join(start - 1);
        }
        Some(first)
    }

    /// Join run `index` with its neighbours where they continue each other.
    fn join(&mut self, index: usize) {
        let mut index = index;
        if index > 0 && self.0[index - 1].joins(&self.0[index]) {
            let run = self.0.remove(index);
            self.0[index - 1].text.push_str(&run.text);
            index -= 1;
        }
        if index + 1 < self.0.len() && self.0[index].joins(&self.0[index + 1]) {
            let run = self.0.remove(index + 1);
            self.0[index].text.push_str(&run.text);
        }
    }

    /// Split off the runs past the first half of the scalars.
    #[must_use]
    pub fn halve(&mut self) -> Self {
        let index = self.cut(self.len() / 2);
        Self(self.0.split_off(index))
    }

    pub fn write(&self, out: &mut Bytes) {
        out.count(self.0.len());
        for run in &self.0 {
            out.bytes(&run.first.bytes());
            out.str(&run.text);
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        let count = reader.count()?;
        let mut runs = Vec::with_capacity(count.min(1024));
        for _ in 0..count {
            let at = reader.at();
            let first = Scalar::decode(reader.slice()?)
                .ok_or_else(|| reader.refusal_at(at, "a scalar id"))?;
            runs.push(Run {
                first,
                text: reader.str()?,
            });
        }
        Ok(Self(runs))
    }

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        self.write(&mut out);
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let runs = Self::read(&mut reader)?;
        reader.finish()?;
        Ok(runs)
    }
}

/// A page's child: its key and its digest.
type Child = ([u8; 29], [u8; 32]);

/// The visible digest, built from the field's runs in visible order, a page of runs at a time.
#[derive(Default)]
pub struct Digest {
    /// The run being gathered: maximal and id-consecutive across the runs fed.
    pending: Option<Run>,
    /// Per level, the open page's children (key and digest) and how many pages closed there.
    levels: Vec<(Vec<Child>, usize)>,
}

impl Digest {
    pub fn feed(&mut self, runs: &[Run]) {
        for run in runs {
            match &mut self.pending {
                Some(pending) if pending.joins(run) => pending.text.push_str(&run.text),
                _ => {
                    if let Some(done) = self.pending.replace(run.clone()) {
                        self.leaves(&done);
                    }
                }
            }
        }
    }

    /// Cut a maximal run into leaves at offsets that are multiples of 256.
    fn leaves(&mut self, run: &Run) {
        let mut at = 0u32;
        let len = run.len();
        let chars: Vec<(usize, char)> = run.text.char_indices().collect();
        while at < len {
            let offset = u32::from(run.first.offset) + at;
            let take = (LEAF - offset % LEAF).min(len - at);
            let start = chars[at as usize].0;
            let end = chars
                .get((at + take) as usize)
                .map_or(run.text.len(), |(byte, _)| *byte);
            let first = run.first.add(at);
            let mut leaf = vec![TEXT];
            leaf.extend_from_slice(&first.bytes());
            leaf.extend_from_slice(&u16::try_from(take).unwrap_or(u16::MAX).to_be_bytes());
            leaf.extend_from_slice(&Hash::lp(&run.text.as_bytes()[start..end]));
            self.push(0, first.bytes(), Hash::of("leaf", &[&leaf]));
            at += take;
        }
    }

    fn level(key: &[u8; 29]) -> u8 {
        let hash = Hash::of("level", &[key]);
        let mut zeros = 0u32;
        for byte in hash {
            if byte == 0 {
                zeros += 8;
            } else {
                zeros += byte.leading_zeros();
                break;
            }
        }
        u8::try_from(zeros / 5).unwrap_or(LEVEL_CAP).min(LEVEL_CAP)
    }

    fn push(&mut self, level: usize, key: [u8; 29], digest: [u8; 32]) {
        if self.levels.len() <= level {
            self.levels.push((Vec::new(), 0));
        }
        self.levels[level].0.push((key, digest));
        if usize::from(Self::level(&key)) > level {
            self.close(level);
        }
    }

    fn page(level: usize, children: &[Child]) -> [u8; 32] {
        let mut bytes = vec![u8::try_from(level).unwrap_or(u8::MAX)];
        bytes.extend_from_slice(
            &u32::try_from(children.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        for (_, digest) in children {
            bytes.extend_from_slice(digest);
        }
        Hash::of("page", &[&bytes])
    }

    fn close(&mut self, level: usize) {
        let children = std::mem::take(&mut self.levels[level].0);
        self.levels[level].1 += 1;
        if let Some((key, _)) = children.last() {
            let key = *key;
            self.push(level + 1, key, Self::page(level, &children));
        }
    }

    /// The field's root: `H(root, 0x01 ‖ tree)`.
    #[must_use]
    pub fn finish(mut self) -> [u8; 32] {
        if let Some(done) = self.pending.take() {
            self.leaves(&done);
        }
        let mut level = 0;
        let tree = loop {
            let Some((open, closed)) = self.levels.get(level) else {
                break Hash::of("tree", &[&[0xFF]]);
            };
            if *closed == 0 {
                let top = Self::page(level, open);
                break Hash::of("tree", &[&[u8::try_from(level).unwrap_or(u8::MAX)], &top]);
            }
            if !open.is_empty() {
                self.close(level);
            }
            level += 1;
        };
        Hash::of("root", &[&[TEXT], &tree])
    }

    #[must_use]
    pub fn of(runs: &[Run]) -> [u8; 32] {
        let mut digest = Self::default();
        digest.feed(runs);
        digest.finish()
    }
}
