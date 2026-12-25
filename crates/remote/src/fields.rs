use crate::{
    RemoteError, RemoteResult,
    codec::Number,
    sync::{Timestamp, Value},
};

/// docs/spec/sync/pages.yaml, Lean
#[derive(Clone)]
pub(crate) struct Spans<'a> {
    fields: Vec<(&'a str, &'a [u8])>,
    what: &'static str,
}

/// docs/spec/sync/link.yaml, Decoded
#[derive(Clone)]
pub(crate) struct Items<'a> {
    input: ::value::Reader<'a>,
    left: usize,
}

impl<'a> Iterator for Items<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<Self::Item> {
        self.left = self.left.checked_sub(1)?;
        Value::span(&mut self.input).ok()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl ExactSizeIterator for Items<'_> {}

impl<'a> Items<'a> {
    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn decode(bytes: &'a [u8]) -> Option<Self> {
        let mut input = ::value::Reader::new(bytes);
        if input.byte().ok()? != ::value::Tag::ARRAY {
            return None;
        }
        let left = input.count().ok()?;
        Some(Self { input, left })
    }
}

impl<'a> Spans<'a> {
    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn open(bytes: &'a [u8], what: &'static str) -> RemoteResult<Self> {
        let mut fields = Self {
            fields: Vec::new(),
            what,
        };
        fields.reopen(bytes)?;
        Ok(fields)
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) const fn unread(what: &'static str) -> Self {
        Self {
            fields: Vec::new(),
            what,
        }
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn reopen(&mut self, bytes: &'a [u8]) -> RemoteResult<()> {
        self.fields.clear();
        Self::read(bytes, &mut self.fields).ok_or_else(|| Self::refuse(self.what, "", "an object"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    fn read(bytes: &'a [u8], fields: &mut Vec<(&'a str, &'a [u8])>) -> Option<()> {
        let mut input = ::value::Reader::new(bytes);
        if input.byte().ok()? != ::value::Tag::OBJECT {
            return None;
        }
        let count = input.count().ok()?;
        fields.reserve(count);
        for _ in 0..count {
            let name = input.text().ok()?;
            if fields.last().is_some_and(|(last, _)| *last >= name) {
                return None;
            }
            fields.push((name, Value::span(&mut input).ok()?));
        }
        input.finish().ok()
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn exact(
        bytes: &'a [u8],
        what: &'static str,
        allowed: &[&str],
    ) -> RemoteResult<Self> {
        let fields = Self::open(bytes, what)?;
        fields.only(allowed)?;
        Ok(fields)
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn only(&self, allowed: &[&str]) -> RemoteResult<()> {
        match self.fields.iter().find(|(name, _)| !allowed.contains(name)) {
            Some((unknown, _)) => Err(RemoteError::Protocol(format!(
                "{}: unknown field `{unknown}`",
                self.what
            ))),
            None => Ok(()),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refuse(what: &str, name: &str, expected: &str) -> RemoteError {
        RemoteError::Protocol(format!("{what}: {name}: expected {expected}"))
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn invalid(&self, name: &str, expected: &str) -> RemoteError {
        Self::refuse(self.what, name, expected)
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&'a str, &'a [u8])> + '_ {
        self.fields.iter().copied()
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn present(&self, name: &str) -> Option<&'a [u8]> {
        self.fields
            .binary_search_by(|(field, _)| (*field).cmp(name))
            .ok()
            .and_then(|at| self.fields.get(at))
            .map(|(_, value)| *value)
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn optional(&self, name: &str) -> Option<&'a [u8]> {
        self.present(name)
            .filter(|value| *value != [::value::Tag::NULL])
    }

    pub(crate) fn required(&self, name: &str) -> RemoteResult<&'a [u8]> {
        self.present(name)
            .ok_or_else(|| RemoteError::Protocol(format!("{}: missing field `{name}`", self.what)))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn value(&self, name: &str) -> RemoteResult<Option<Value>> {
        self.optional(name)
            .map(|bytes| Value::decode(bytes).map_err(|_| self.invalid(name, "a value")))
            .transpose()
    }

    /// docs/spec/sync/link.yaml, Decoded
    fn scalar(&self, name: &str) -> RemoteResult<Option<Value>> {
        match self.optional(name).map(|bytes| bytes.first()) {
            Some(Some(&(::value::Tag::ARRAY | ::value::Tag::OBJECT))) => {
                Err(self.invalid(name, "a scalar"))
            }
            _ => self.value(name),
        }
    }

    pub(crate) fn string(&self, name: &str) -> RemoteResult<String> {
        self.required(name)?;
        self.optional_string(name)?
            .ok_or_else(|| self.invalid(name, "a string"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn word(&self, name: &str) -> RemoteResult<&'a str> {
        let bytes = self.required(name)?;
        match bytes.split_first() {
            Some((&::value::Tag::STRING, text)) => ::value::Reader::new(text).text().ok(),
            _ => None,
        }
        .ok_or_else(|| self.invalid(name, "a string"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn optional_string(&self, name: &str) -> RemoteResult<Option<String>> {
        match self.scalar(name)? {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn present_string(&self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(_) => self.string(name).map(Some),
        }
    }

    pub(crate) fn array(&self, name: &str) -> RemoteResult<Items<'a>> {
        Items::decode(self.required(name)?).ok_or_else(|| self.invalid(name, "an array"))
    }

    /// docs/spec/sync/push.yaml, Sent; docs/spec/sync/link.yaml, Decoded
    pub(crate) fn pages(&self, name: &str) -> RemoteResult<Vec<&'a [u8]>> {
        let mut items = Vec::new();
        for page in self.array(name)? {
            items.extend(
                Items::decode(page).ok_or_else(|| self.invalid(name, "an array of pages"))?,
            );
        }
        Ok(items)
    }

    /// docs/spec/sync/push.yaml, Sent; docs/spec/sync/link.yaml, Decoded
    pub(crate) fn paged(&self, name: &str) -> RemoteResult<Vec<&'a [u8]>> {
        match self.present(name) {
            None => Ok(Vec::new()),
            Some(_) => self.pages(name),
        }
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn listed(&self, name: &str) -> RemoteResult<Option<Items<'a>>> {
        self.present(name)
            .map(|bytes| Items::decode(bytes).ok_or_else(|| self.invalid(name, "an array")))
            .transpose()
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn optional_array(&self, name: &str) -> RemoteResult<Option<Items<'a>>> {
        self.optional(name)
            .map(|bytes| Items::decode(bytes).ok_or_else(|| self.invalid(name, "an array")))
            .transpose()
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn integer(&self, name: &str) -> RemoteResult<i64> {
        self.required(name)?;
        match self.scalar(name)? {
            Some(Value::Float64(number)) => Number::decode(number),
            Some(Value::Int64(integer)) => Some(integer),
            _ => None,
        }
        .ok_or_else(|| self.invalid(name, "an integer"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn index(&self, name: &str) -> RemoteResult<usize> {
        usize::try_from(self.integer(name)?)
            .map_err(|_| self.invalid(name, "a nonnegative integer"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn count(&self, name: &str) -> RemoteResult<u64> {
        u64::try_from(self.integer(name)?).map_err(|_| self.invalid(name, "a count"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn optional_count(&self, name: &str) -> RemoteResult<Option<u64>> {
        if self.present(name).is_none() {
            return Ok(None);
        }
        self.count(name).map(Some)
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn optional_timestamp(&self, name: &str) -> RemoteResult<Option<Timestamp>> {
        self.optional_count(name)?
            .map(Timestamp::decode)
            .transpose()
    }

    pub(crate) fn bytes(&self, name: &str) -> RemoteResult<Vec<u8>> {
        self.required(name)?;
        match self.scalar(name)? {
            Some(Value::Bytes(bytes)) => Ok(bytes),
            _ => Err(self.invalid(name, "bytes")),
        }
    }

    pub(crate) fn boolean(&self, name: &str) -> RemoteResult<bool> {
        self.required(name)?;
        self.optional_boolean(name)?
            .ok_or_else(|| self.invalid(name, "a boolean"))
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn truth(&self, name: &str) -> RemoteResult<()> {
        if self.boolean(name)? {
            Ok(())
        } else {
            Err(self.invalid(name, "true"))
        }
    }

    /// docs/spec/sync/link.yaml, Decoded
    pub(crate) fn optional_boolean(&self, name: &str) -> RemoteResult<Option<bool>> {
        match self.optional(name).map(<[u8]>::first) {
            None => Ok(None),
            Some(Some(&::value::Tag::TRUE)) => Ok(Some(true)),
            Some(Some(&::value::Tag::FALSE)) => Ok(Some(false)),
            Some(_) => Err(self.invalid(name, "a boolean")),
        }
    }
}
