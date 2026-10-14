//! A text's view as a record was authored on it (protocol §4.4): canonical(S) with the records
//! its writer showed on top, as the pieces of canonical(S) it keeps, by position, and the runs of
//! ids those records minted. Its root names the view's identity-bearing state as the visible
//! digest does, given canonical(S)'s: equal roots mean the same scalars, by id, in the same order.
//! A view that is canonical(S) itself has canonical(S)'s root. Neither side holds canonical(S)'s
//! ids past its head, so a canonical scalar is named by its position there, which its root fixes.
//! `packages/embedded/src/sequence/text/pieces.ts` is the same, byte for byte.

use value::Domain;

use crate::digest::Grammar;
use crate::id::Id;
use crate::text::visible::Run;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Piece {
    /// Scalars `from..from + len` of canonical(S).
    Kept { from: u32, len: u32 },
    /// Scalars a record minted.
    Fresh(Run),
}

impl Piece {
    fn len(&self) -> u32 {
        match self {
            Self::Kept { len, .. } => *len,
            Self::Fresh(run) => run.len(),
        }
    }

    fn split(&mut self, at: u32) -> Self {
        match self {
            Self::Kept { from, len } => {
                let tail = Self::Kept {
                    from: *from + at,
                    len: *len - at,
                };
                *len = at;
                tail
            }
            Self::Fresh(run) => Self::Fresh(run.split(at)),
        }
    }

    /// Takes `next` into this piece where it continues it.
    fn absorb(&mut self, next: &Self) -> bool {
        match (self, next) {
            (
                Self::Kept { from, len },
                Self::Kept {
                    from: at,
                    len: more,
                },
            ) if *from + *len == *at => {
                *len += more;
                true
            }
            (Self::Fresh(run), Self::Fresh(after)) if run.joins(after) => {
                run.text.push_str(&after.text);
                true
            }
            _ => false,
        }
    }
}

/// The view's pieces in visible order, maximal: no two neighbours continue each other.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pieces {
    canonical: u32,
    pieces: Vec<Piece>,
}

impl Pieces {
    /// canonical(S) itself, `canonical` scalars long.
    #[must_use]
    pub fn new(canonical: u32) -> Self {
        Self {
            canonical,
            pieces: if canonical == 0 {
                Vec::new()
            } else {
                vec![Piece::Kept {
                    from: 0,
                    len: canonical,
                }]
            },
        }
    }

    #[must_use]
    pub fn len(&self) -> u32 {
        self.pieces.iter().map(Piece::len).sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// Split so a piece starts at `rank`; answers that piece's index.
    fn cut(&mut self, rank: u32) -> usize {
        let mut left = rank;
        for index in 0..self.pieces.len() {
            let len = self.pieces[index].len();
            if left < len {
                if left == 0 {
                    return index;
                }
                let tail = self.pieces[index].split(left);
                self.pieces.insert(index + 1, tail);
                return index + 1;
            }
            left -= len;
        }
        self.pieces.len()
    }

    /// Join piece `index` with its neighbours where they continue each other.
    fn join(&mut self, index: usize) {
        let mut index = index;
        if index > 0 && index < self.pieces.len() {
            let piece = self.pieces[index].clone();
            if self.pieces[index - 1].absorb(&piece) {
                self.pieces.remove(index);
                index -= 1;
            }
        }
        if index + 1 < self.pieces.len() {
            let next = self.pieces[index + 1].clone();
            if self.pieces[index].absorb(&next) {
                self.pieces.remove(index + 1);
            }
        }
    }

    /// `text`, its scalars minted from `first`, before scalar `rank`.
    pub fn insert(&mut self, rank: u32, first: Id, text: &str) {
        if text.is_empty() {
            return;
        }
        let index = self.cut(rank);
        self.pieces.insert(
            index,
            Piece::Fresh(Run {
                first,
                text: text.to_owned(),
            }),
        );
        self.join(index);
    }

    /// Remove `len` scalars from `rank`.
    pub fn delete(&mut self, rank: u32, len: u32) {
        if len == 0 {
            return;
        }
        let start = self.cut(rank);
        let end = self.cut(rank + len);
        self.pieces.drain(start..end);
        if start > 0 {
            self.join(start - 1);
        }
    }

    /// The view's root, given canonical(S)'s: canonical(S)'s own when the view keeps it whole
    /// and adds nothing, else `H(visible/view, root(S) ‖ u32be(n) ‖ piece*)`, a piece
    /// `0x00 ‖ u32be(from) ‖ u32be(len)` of canonical(S) or `0x01 ‖ scalar(first) ‖ lp(utf8)`.
    #[must_use]
    pub fn root(&self, canonical: &[u8; 32]) -> [u8; 32] {
        if *self == Self::new(self.canonical) {
            return *canonical;
        }
        let mut out = Grammar::default();
        out.raw(canonical)
            .u32(u32::try_from(self.pieces.len()).unwrap_or(u32::MAX));
        for piece in &self.pieces {
            match piece {
                Piece::Kept { from, len } => {
                    out.byte(0).u32(*from).u32(*len);
                }
                Piece::Fresh(run) => {
                    out.byte(1).id(&run.first).lp(run.text.as_bytes());
                }
            }
        }
        Domain::VISIBLE_VIEW.hash(&out.0)
    }
}
