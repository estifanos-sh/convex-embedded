//! The visible identity-bearing state of a text field and its digest's primitives (protocol
//! §2.5): runs of id-consecutive scalars, cut into leaves of at most 256 at every clock that is a
//! multiple of 256, which `pages` groups into content-defined pages hashed to one root.

use value::{Reader, Refusal, Writer as Bytes};

use crate::id::{Hash, Scalar, SCALAR};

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

    pub(crate) fn joins(&self, next: &Self) -> bool {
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

/// The digest's primitives (§2.5), which the paged tree (`pages`) composes.
pub struct Digest;

impl Digest {
    /// A leaf's digest: `H(leaf, 0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8))`.
    #[must_use]
    pub fn leaf(run: &Run) -> [u8; 32] {
        let mut leaf = vec![TEXT];
        leaf.extend_from_slice(&run.first.bytes());
        leaf.extend_from_slice(&u16::try_from(run.len()).unwrap_or(u16::MAX).to_be_bytes());
        leaf.extend_from_slice(&Hash::lp(run.text.as_bytes()));
        Hash::of("leaf", &[&leaf])
    }

    /// `⌊clz256(H(level, key))/5⌋`, capped at 51: the content-defined boundary a key makes.
    #[must_use]
    pub fn level(key: &[u8; SCALAR]) -> u8 {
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

    /// `H(page, u8(level) ‖ u32be(count) ‖ child digests)`.
    #[must_use]
    pub fn page(level: u8, digests: &[[u8; 32]]) -> [u8; 32] {
        let mut bytes = Vec::with_capacity(5 + 32 * digests.len());
        bytes.push(level);
        bytes.extend_from_slice(
            &u32::try_from(digests.len())
                .unwrap_or(u32::MAX)
                .to_be_bytes(),
        );
        for digest in digests {
            bytes.extend_from_slice(digest);
        }
        Hash::of("page", &[&bytes])
    }

    /// The field's root: `H(root, 0x01 ‖ tree)`, `tree = H(tree, u8(top) ‖ digest(top))`, or
    /// `H(tree, 0xFF)` for an empty field.
    #[must_use]
    pub fn root(top: Option<([u8; 32], u8)>) -> [u8; 32] {
        let tree = match top {
            None => Hash::of("tree", &[&[0xFF]]),
            Some((page, level)) => Hash::of("tree", &[&[level], &page]),
        };
        Hash::of("root", &[&[TEXT], &tree])
    }

    /// Cut a maximal run into leaves at clocks that are multiples of 256.
    pub fn cut(run: &Run, out: &mut Vec<Run>) {
        let bounds: Vec<usize> = run
            .text
            .char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(run.text.len()))
            .collect();
        let len = u32::try_from(bounds.len() - 1).unwrap_or(u32::MAX);
        let mut at = 0u32;
        while at < len {
            let offset =
                u32::try_from((run.first.clock + u64::from(at)) % u64::from(LEAF)).unwrap_or(0);
            let take = (LEAF - offset).min(len - at);
            out.push(Run {
                first: run.first.add(at),
                text: run.text[bounds[at as usize]..bounds[(at + take) as usize]].to_owned(),
            });
            at += take;
        }
    }
}
