use crate::{RemoteError, RemoteResult, codec::Number, sync::Value};

/// An answer's fields read off its encoding ([`crate::sync::Returned`]): each a name and its
/// value's own bytes, so a page's rows are read from the bytes the frame was read into and only
/// what the device keeps is built (docs/spec/sync/pages.yaml, Lean).
#[derive(Clone)]
pub(crate) struct Spans<'a> {
    entries: ::value::Entries<'a>,
    what: &'static str,
}

/// The items of an array's encoding, each its own bytes.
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
    /// The items of the array `bytes` encode, `None` for any other value.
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
    /// The fields of the object `bytes` encode; `what` names it in a refusal.
    pub(crate) fn open(bytes: &'a [u8], what: &'static str) -> RemoteResult<Self> {
        ::value::Entries::new(bytes)
            .map(|entries| Self { entries, what })
            .map_err(|_| Self::refuse(what, "", "an object"))
    }

    /// The fields of `bytes`, an object naming no field outside `allowed`.
    pub(crate) fn exact(
        bytes: &'a [u8],
        what: &'static str,
        allowed: &[&str],
    ) -> RemoteResult<Self> {
        let fields = Self::open(bytes, what)?;
        fields.only(allowed)?;
        Ok(fields)
    }

    /// Refuses a field outside `allowed`.
    pub(crate) fn only(&self, allowed: &[&str]) -> RemoteResult<()> {
        match self
            .entries
            .clone()
            .find(|(name, _)| !allowed.contains(name))
        {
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

    /// Each field, a name and its value's bytes, in ascending order of names.
    pub(crate) fn entries(&self) -> ::value::Entries<'a> {
        self.entries.clone()
    }

    /// The field `name`'s bytes, `None` when it is absent; `null` is a value.
    pub(crate) fn present(&self, name: &str) -> Option<&'a [u8]> {
        self.entries
            .clone()
            .find(|(field, _)| *field == name)
            .map(|(_, value)| value)
    }

    /// The field `name`'s bytes, `None` when it is absent or `null`.
    pub(crate) fn optional(&self, name: &str) -> Option<&'a [u8]> {
        self.present(name)
            .filter(|value| *value != [::value::Tag::NULL])
    }

    pub(crate) fn required(&self, name: &str) -> RemoteResult<&'a [u8]> {
        self.present(name)
            .ok_or_else(|| RemoteError::Protocol(format!("{}: missing field `{name}`", self.what)))
    }

    /// The field `name` built, `None` when it is absent or `null`.
    pub(crate) fn value(&self, name: &str) -> RemoteResult<Option<Value>> {
        self.optional(name)
            .map(|bytes| Value::decode(bytes).map_err(|_| self.invalid(name, "a value")))
            .transpose()
    }

    /// The field `name` as the scalar it holds, `None` when it is absent or `null`.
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

    /// A word the protocol spells, such as an outcome or a verdict, read in place: a string
    /// never an id.
    pub(crate) fn word(&self, name: &str) -> RemoteResult<&'a str> {
        let bytes = self.required(name)?;
        match bytes.split_first() {
            Some((&::value::Tag::STRING, text)) => ::value::Reader::new(text).text().ok(),
            _ => None,
        }
        .ok_or_else(|| self.invalid(name, "a string"))
    }

    /// A string the result may omit, or spell as `null`.
    pub(crate) fn optional_string(&self, name: &str) -> RemoteResult<Option<String>> {
        match self.scalar(name)? {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(self.invalid(name, "a string")),
        }
    }

    /// A string the result may omit but never spell as `null`.
    pub(crate) fn present_string(&self, name: &str) -> RemoteResult<Option<String>> {
        match self.present(name) {
            None => Ok(None),
            Some(_) => self.string(name).map(Some),
        }
    }

    pub(crate) fn array(&self, name: &str) -> RemoteResult<Items<'a>> {
        Items::decode(self.required(name)?).ok_or_else(|| self.invalid(name, "an array"))
    }

    /// A list sent as pages of at most Convex's 8,192 items an array (docs/spec/sync/push.yaml,
    /// Sent): its items in order.
    pub(crate) fn pages(&self, name: &str) -> RemoteResult<Vec<&'a [u8]>> {
        let mut items = Vec::new();
        for page in self.array(name)? {
            items.extend(
                Items::decode(page).ok_or_else(|| self.invalid(name, "an array of pages"))?,
            );
        }
        Ok(items)
    }

    /// A list the result may omit, which then holds nothing, sent as pages when present; never
    /// `null`.
    pub(crate) fn paged(&self, name: &str) -> RemoteResult<Vec<&'a [u8]>> {
        match self.present(name) {
            None => Ok(Vec::new()),
            Some(_) => self.pages(name),
        }
    }

    /// An array the result may omit, which then holds nothing; never `null`.
    pub(crate) fn listed(&self, name: &str) -> RemoteResult<Option<Items<'a>>> {
        self.present(name)
            .map(|bytes| Items::decode(bytes).ok_or_else(|| self.invalid(name, "an array")))
            .transpose()
    }

    /// An array the result may omit, or spell as `null`.
    pub(crate) fn optional_array(&self, name: &str) -> RemoteResult<Option<Items<'a>>> {
        self.optional(name)
            .map(|bytes| Items::decode(bytes).ok_or_else(|| self.invalid(name, "an array")))
            .transpose()
    }

    /// An integral number, a double with no fraction or an `Int64`, of either sign.
    pub(crate) fn integer(&self, name: &str) -> RemoteResult<i64> {
        self.required(name)?;
        match self.scalar(name)? {
            Some(Value::Float64(number)) => Number::decode(number),
            Some(Value::Int64(integer)) => Some(integer),
            _ => None,
        }
        .ok_or_else(|| self.invalid(name, "an integer"))
    }

    /// An integral number that is nonnegative.
    pub(crate) fn index(&self, name: &str) -> RemoteResult<usize> {
        usize::try_from(self.integer(name)?)
            .map_err(|_| self.invalid(name, "a nonnegative integer"))
    }

    /// A counter, clock, seq or time in milliseconds: a nonnegative integer.
    pub(crate) fn count(&self, name: &str) -> RemoteResult<u64> {
        u64::try_from(self.integer(name)?).map_err(|_| self.invalid(name, "a count"))
    }

    /// A count the result may omit.
    pub(crate) fn optional_count(&self, name: &str) -> RemoteResult<Option<u64>> {
        if self.present(name).is_none() {
            return Ok(None);
        }
        self.count(name).map(Some)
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

    /// A boolean the result may omit, or spell as `null`.
    pub(crate) fn optional_boolean(&self, name: &str) -> RemoteResult<Option<bool>> {
        match self.optional(name).map(<[u8]>::first) {
            None => Ok(None),
            Some(Some(&::value::Tag::TRUE)) => Ok(Some(true)),
            Some(Some(&::value::Tag::FALSE)) => Ok(Some(false)),
            Some(_) => Err(self.invalid(name, "a boolean")),
        }
    }
}
