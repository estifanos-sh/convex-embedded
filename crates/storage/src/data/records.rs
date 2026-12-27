//! docs/spec/storage/layout.md, Data

use std::sync::Arc;

use value::{Minted, Parts, Reader, Refusal, Tag, Writer};

use crate::chunks::Chunks;
use crate::objects::Objects;

pub(crate) trait Sink {
    fn push(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal>;
}

impl Sink for Objects {
    fn push(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal> {
        self.object(names, id, creation_time, bytes, set)
    }
}

const TEXT_LENGTH: usize = 4;

type Opened = (bool, usize);

pub(crate) struct Records {
    text: Chunks,
    rows: Vec<u8>,
}

impl Default for Records {
    fn default() -> Self {
        let mut text = Chunks::default();
        text.push(&[0; TEXT_LENGTH]);
        Self {
            text,
            rows: Vec::new(),
        }
    }
}

impl Sink for Records {
    fn push(
        &mut self,
        names: &[Arc<str>],
        id: &str,
        creation_time: f64,
        bytes: &[u8],
        set: &[(&str, &[u8])],
    ) -> Result<usize, Refusal> {
        self.string(id.as_bytes());
        self.rows.extend_from_slice(&creation_time.to_le_bytes());
        let framed = self.rows.len();
        self.rows.extend_from_slice(&[0; 4]);
        let mut input = Reader::new(bytes);
        let bitmap = input.take(names.len().div_ceil(8))?;
        let at = self.rows.len();
        self.rows.extend_from_slice(bitmap);
        let mut size = 2;
        let mut given = set.iter().peekable();
        for (index, name) in names.iter().enumerate() {
            let stored = bitmap[index / 8] & (1 << (index % 8)) != 0;
            if let Some((_, value)) = given.next_if(|(given, _)| *given == &**name) {
                self.rows[at + index / 8] |= 1 << (index % 8);
                if stored {
                    self.skip(&mut input, bytes)?;
                }
                size += name.len() + 1 + self.value(&mut Reader::new(value), value)?;
            } else if stored {
                size += name.len() + 1 + self.value(&mut input, bytes)?;
            }
        }
        if given.peek().is_some() {
            return Err(input.refusal_at(0, "a shape naming each field rendered into its row"));
        }
        let at = input.at();
        let extras = input.count()?;
        self.rows.extend_from_slice(&bytes[at..input.at()]);
        for _ in 0..extras {
            let at = input.at();
            size += input.slice()?.len() + 1;
            self.rows.extend_from_slice(&bytes[at..input.at()]);
            size += self.value(&mut input, bytes)?;
        }
        input.finish()?;
        let length = u32::try_from(self.rows.len() - framed - 4)
            .map_err(|_| input.refusal_at(0, "a row within four gigabytes"))?;
        self.rows[framed..framed + 4].copy_from_slice(&length.to_le_bytes());
        Ok(size)
    }
}

impl Records {
    fn skip(&mut self, input: &mut Reader<'_>, bytes: &[u8]) -> Result<(), Refusal> {
        let (text, rows) = (self.text.mark(), self.rows.len());
        self.value(input, bytes)?;
        self.text.truncate(text);
        self.rows.truncate(rows);
        Ok(())
    }

    pub(crate) fn finish(self) -> Parts {
        let Self { text, rows } = self;
        let length = u32::try_from(text.len() - TEXT_LENGTH).unwrap_or(u32::MAX);
        let mut pieces = text.finish();
        if let Some(first) = pieces.first_mut() {
            first[..TEXT_LENGTH].copy_from_slice(&length.to_le_bytes());
        }
        pieces.push(rows);
        Parts::new(pieces)
    }

    fn value(&mut self, input: &mut Reader<'_>, bytes: &[u8]) -> Result<usize, Refusal> {
        let (mut size, opened) = self.item(input, bytes, input.at())?;
        let mut open: Vec<Opened> = opened.into_iter().collect();
        while let Some((named, left)) = open.pop() {
            let Some(left) = left.checked_sub(1) else {
                continue;
            };
            open.push((named, left));
            let at = input.at();
            if named {
                size += input.slice()?.len() + 1;
            }
            let (item, opened) = self.item(input, bytes, at)?;
            size += item;
            open.extend(opened);
        }
        Ok(size)
    }

    fn item(
        &mut self,
        input: &mut Reader<'_>,
        bytes: &[u8],
        at: usize,
    ) -> Result<(usize, Option<Opened>), Refusal> {
        let tag_at = input.at();
        let (size, opened) = match input.byte()? {
            Tag::STRING => {
                self.rows.extend_from_slice(&bytes[at..input.at()]);
                let string = input.slice()?;
                self.string(string);
                return Ok((2 + string.len(), None));
            }
            Tag::ID => {
                self.rows.extend_from_slice(&bytes[at..tag_at]);
                self.rows.push(Tag::STRING);
                let string = Minted::read(input)?.text();
                self.string(string.as_bytes());
                return Ok((2 + string.len(), None));
            }
            Tag::INT64 => input.i64().map(|_| (9, None))?,
            Tag::FLOAT64 => input.f64().map(|_| (9, None))?,
            Tag::BYTES => (2 + input.slice()?.len(), None),
            Tag::ARRAY => (2, Some((false, input.count()?))),
            Tag::OBJECT => (2, Some((true, input.count()?))),
            Tag::COMMIT_TS => (9, None),
            Tag::NULL | Tag::FALSE | Tag::TRUE => (1, None),
            _ => return Err(input.refusal_at(tag_at, "a value tag")),
        };
        self.rows.extend_from_slice(&bytes[at..input.at()]);
        Ok((size, opened))
    }

    fn string(&mut self, string: &[u8]) {
        let units = if string.is_ascii() {
            string.len()
        } else {
            (string.iter())
                .map(|&byte| usize::from(byte & 0xc0 != 0x80) + usize::from(byte >= 0xf0))
                .sum()
        };
        Writer::varint(&mut self.rows, string.len() as u64);
        Writer::varint(&mut self.rows, units as u64);
        self.text.push(string);
    }
}
