//! Every Rust bench and gate, never shipped. The library holds [`V2`], an editing trace replayed
//! through the v2 engine (`crates/sequence`) as the deployment sequences a device's text records,
//! each patch a record resolved at the head and placed there (a patch's update is the record's
//! resolved edits; a save is the field's text); and, built for the browser, the merge race's and
//! the LSM bench's C ABIs (`wasm.rs`). The measures themselves are the binary's (`main.rs`).
//!
//! Architecture: `docs/content/architecture/crates/heap-and-bench/+page.md`.
#![expect(
    clippy::panic,
    reason = "a bench harness: an engine that refuses a trace ends the race loudly"
)]

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm;

use sequence::v2::codec::Writers;
use sequence::v2::{EditForm, Mint, Placing, Text, TextEdit};
use sequence::{Change, Writer};

/// One text field on the v2 engine: each patch a record of the one
/// writer resolved at the head (its `B`) and placed there, as the sequencer places a record whose
/// base is the head. Its update is the record's resolved edits.
pub struct V2 {
    text: Text,
    mint: Mint,
    seq: u64,
    /// The last record's bytes, its buffer kept from one patch to the next.
    record: value::Writer<'static>,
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
            record: value::Writer::with_capacity(64),
        }
    }

    /// Place one patch, `remove` chars at `index` and then `insert` there; answers the bytes of
    /// its record.
    pub fn apply(&mut self, index: usize, remove: usize, insert: &str) -> usize {
        let at = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
        self.seq += 1;
        let placing = Placing {
            writer: self.mint.writer,
            base: self.seq - 1,
            pin: 0,
            seq: self.seq,
            own: true,
            names: false,
        };
        self.record.clear();
        let mut ids = Writers::default();
        let mut op = 0;
        let changes = [
            (remove > 0).then(|| Change::Delete {
                rank: at(index),
                len: at(remove),
            }),
            (!insert.is_empty()).then(|| Change::Insert {
                rank: at(index),
                text: insert.to_owned(),
            }),
        ];
        for (number, change) in (0u32..).zip(changes.into_iter().flatten()) {
            let edit =
                match self
                    .text
                    .resolve_one(number, change, &placing, &mut self.mint, &mut op)
                {
                    Ok(edit) => edit,
                    Err(error) => panic!("the v2 engine refused a patch: {error}"),
                };
            if let Some(EditForm::Text(edit)) = edit {
                TextEdit::write(&edit, &mut self.record, &mut ids);
            }
        }
        self.record.size()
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
