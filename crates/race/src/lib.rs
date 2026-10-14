//! An editing trace replayed through the sequenced protocol's merge (`crates/sequence`) as the
//! deployment sequences a device's text records: each patch its events standing on the one before,
//! appended to the field's log and merged into its branch by Eg-walker's partial replay. A patch's
//! update is the feed entry a reader applies for it (`arch/protocol.md` §3.3); a save is the
//! field's text, which a replica installs as a snapshot's root.

#[cfg(target_arch = "wasm32")]
mod wasm;

use jumprope::JumpRope;
use sequence::{Branch, Event, Log, Lv};

/// One text field: its log and the branch its merges keep.
pub struct Ours {
    pub log: Log<char>,
    pub branch: Branch<JumpRope>,
    entry: Vec<u8>,
}

impl Default for Ours {
    fn default() -> Self {
        Self::new()
    }
}

impl Ours {
    #[must_use]
    pub fn new() -> Self {
        Self::rooted(JumpRope::new())
    }

    /// A field whose log stands on `content`, as on a snapshot's root.
    #[must_use]
    pub fn rooted(content: JumpRope) -> Self {
        Self {
            log: Log::new(),
            branch: Branch::new(content, Vec::new()),
            entry: Vec::with_capacity(64),
        }
    }

    /// Append one patch, `remove` chars at `index` and then `insert` there, as events standing
    /// on `parents`; answers the frontier after them.
    pub fn push(&mut self, parents: Vec<Lv>, index: usize, remove: usize, insert: &str) -> Vec<Lv> {
        let at = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        let mut parents = parents;
        if remove > 0 {
            let deleted = Event::Delete {
                pos: at(index),
                len: at(remove),
                forward: true,
                content: Vec::new(),
            };
            parents = vec![self.log.push(&parents, deleted) + at(remove) - 1];
        }
        if !insert.is_empty() {
            let content: Vec<char> = insert.chars().collect();
            let len = at(content.len());
            let inserted = Event::Insert {
                pos: at(index),
                content,
            };
            parents = vec![self.log.push(&parents, inserted) + len - 1];
        }
        parents
    }

    /// Merge every event of `version` the branch lacks.
    pub fn merge(&mut self, version: &[Lv]) {
        self.branch.merge(&self.log, version);
    }

    /// Sequence one patch against the head; answers the bytes of its feed entry.
    pub fn apply(&mut self, index: usize, remove: usize, insert: &str) -> usize {
        let version = self.push(self.branch.version.clone(), index, remove, insert);
        self.merge(&version);
        self.entry.clear();
        Self::entry(index, remove, insert, &mut self.entry);
        self.entry.len()
    }

    /// The entry a reader applies (§3.3): replica index, counter delta, base delta, then the op.
    pub fn entry(index: usize, remove: usize, insert: &str, out: &mut Vec<u8>) {
        let length = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
        value::Writer::varint(out, 0);
        value::Writer::varint(out, 1);
        value::Writer::varint(out, 0);
        let inserted = !insert.is_empty();
        value::Writer::varint(
            out,
            value::Writer::zigzag(i64::try_from(index).unwrap_or(i64::MAX)),
        );
        value::Writer::varint(out, (length(remove) << 1) | u64::from(inserted));
        if inserted {
            value::Writer::varint(out, length(insert.len()));
            out.extend_from_slice(insert.as_bytes());
        }
    }

    /// The field as a snapshot holds it: its text.
    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        self.text().into_bytes()
    }

    /// The field a save holds, its text the root its log stands on; none when it is not UTF-8.
    #[must_use]
    pub fn load(saved: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(saved).ok()?;
        Some(Self::rooted(JumpRope::from(text)))
    }

    /// The text the field renders.
    #[must_use]
    pub fn text(&self) -> String {
        self.branch.content.to_string()
    }
}
