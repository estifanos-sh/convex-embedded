use crate::{Reader, Refusal, Tag, Value};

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
