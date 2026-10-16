//! An editing trace replayed through the v2 engine (`crates/sequence`) as the deployment sequences
//! a device's text records: each patch a record resolved at the head and placed there. A patch's
//! update is the record's resolved edits; a save is the field's text.

#[cfg(target_arch = "wasm32")]
mod wasm;

use sequence::v2::{EditForm, Mint, Placing, Text, TextEdit};
use sequence::{Change, Writer};

/// One text field on the v2 engine (`arch/architecture-v2.md`): each patch a record of the one
/// writer resolved at the head (its `B`) and placed there, as the sequencer places a record whose
/// base is the head. Its update is the record's resolved edits.
pub struct V2 {
    text: Text,
    mint: Mint,
    seq: u64,
    record: Vec<u8>,
}

impl Default for V2 {
    fn default() -> Self {
        Self::new()
    }
}

impl V2 {
    #[must_use]
    pub fn new() -> Self {
        Self {
            text: Text::new(0),
            mint: Mint::new(Writer::replica("race"), 0),
            seq: 0,
            record: Vec::with_capacity(64),
        }
    }

    /// Place one patch, `remove` chars at `index` and then `insert` there; answers the bytes of
    /// its record.
    pub fn apply(&mut self, index: usize, remove: usize, insert: &str) -> usize {
        let at = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        let mut changes = Vec::with_capacity(2);
        if remove > 0 {
            changes.push(Change::Delete {
                rank: at(index),
                len: at(remove),
            });
        }
        if !insert.is_empty() {
            changes.push(Change::Insert {
                rank: at(index),
                text: insert.to_owned(),
            });
        }
        self.seq += 1;
        let placing = Placing {
            writer: self.mint.writer,
            base: self.seq - 1,
            pin: 0,
            seq: self.seq,
            own: true,
            names: false,
        };
        let edits = match self.text.resolve(&changes, &placing, &mut self.mint) {
            Ok(edits) => edits,
            Err(error) => panic!("the v2 engine refused a patch: {error}"),
        };
        self.record.clear();
        let mut out = value::Writer::new();
        for edit in &edits {
            if let EditForm::Text(edit) = edit {
                TextEdit::write(edit, &mut out);
            }
        }
        self.record = out.finish();
        self.record.len()
    }

    /// The text the field renders.
    #[must_use]
    pub fn text(&self) -> String {
        match self.text.render() {
            Ok(text) => text,
            Err(error) => panic!("the v2 engine cannot render its field: {error}"),
        }
    }

    /// The field as a snapshot holds it: its text.
    #[must_use]
    pub fn save(&self) -> Vec<u8> {
        self.text().into_bytes()
    }

    /// The field a save holds, its text placed as one record; none when it is not UTF-8.
    #[must_use]
    pub fn load(saved: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(saved).ok()?;
        let mut field = Self::new();
        if !text.is_empty() {
            field.apply(0, 0, text);
        }
        Some(field)
    }
}
