use crate::{Reader, Refusal, Tag, Value, Writer};

/// The fields of an object's canonical encoding, read off its bytes in their ascending order:
/// each name and its value's own encoding, nothing built.
#[derive(Clone)]
pub struct Entries<'a> {
    input: Reader<'a>,
    left: usize,
}

impl<'a> Entries<'a> {
    /// The fields of the object `object` encodes, or where it stops being a value's canonical
    /// encoding of one: the whole object is checked before any field is handed out, so reading
    /// them cannot fail.
    pub fn new(object: &'a [u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(object);
        if input.byte()? != Tag::OBJECT {
            return Err(input.refusal_at(0, "an object"));
        }
        let left = input.count()?;
        let mut checked = Reader::new(object);
        Value::walk(&mut checked, 0, true)?;
        checked.finish()?;
        Ok(Self { input, left })
    }

    /// The object `object` encodes with each of `edits` in place, in one buffer sized once.
    pub fn patched(object: &[u8], edits: &mut [(&str, Option<&[u8]>)]) -> Result<Vec<u8>, Refusal> {
        edits.sort_unstable_by_key(|(name, _)| *name);
        let fields = Entries::new(object)?;
        let mut merged = Vec::with_capacity(fields.size_hint().1.unwrap_or(0) + edits.len());
        let mut edit = edits.iter().peekable();
        for (name, bytes) in fields {
            while let Some((at, set)) = edit.next_if(|(at, _)| *at < name) {
                merged.extend(set.map(|set| (*at, set)));
            }
            match edit.next_if(|(at, _)| *at == name) {
                Some((_, set)) => merged.extend(set.map(|set| (name, set))),
                None => merged.push((name, bytes)),
            }
        }
        merged.extend(edit.filter_map(|(at, set)| set.map(|set| (*at, set))));
        let write = |out: &mut Writer| {
            out.byte(Tag::OBJECT);
            out.count(merged.len());
            for (name, bytes) in &merged {
                out.str(name);
                out.raw(bytes);
            }
        };
        let mut measured = Writer::measure();
        write(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        write(&mut out);
        Ok(out.finish())
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = (&'a str, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        self.left = self.left.checked_sub(1)?;
        let name = self.input.text().ok()?;
        let start = self.input.at();
        Value::skip(&mut self.input).ok()?;
        Some((name, self.input.since(start)))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.left))
    }
}
