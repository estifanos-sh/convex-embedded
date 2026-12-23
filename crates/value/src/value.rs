use std::sync::Arc;

use crate::{Fault, Large, Limits, Minted, Object, Reader, Refusal, Tag, Writer};

/// docs/spec/runtime/value.yaml, Encoded; docs/spec/runtime/value.yaml, Integers; docs/spec/runtime/value.yaml, Records
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int64(i64),
    Float64(f64),
    Boolean(bool),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<Value>),
    Object(Object),
    CommitTs,
}

impl Value {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut measured = Writer::measure();
        self.write(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        self.write(&mut out);
        out.finish()
    }

    /// docs/spec/runtime/value.yaml, Encoded
    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        Self::decode_with(bytes, &mut Names::default())
    }

    /// docs/spec/runtime/value.yaml, Encoded
    pub fn spelled(bytes: &[u8]) -> Result<Option<std::borrow::Cow<'_, str>>, Refusal> {
        let mut input = Reader::new(bytes);
        let spelled = match input.byte()? {
            Tag::STRING => Some(std::borrow::Cow::Borrowed(input.text()?)),
            Tag::ID => Some(std::borrow::Cow::Owned(Minted::read(&mut input)?.text())),
            _ => {
                input = Reader::new(bytes);
                Self::walk(&mut input, 0, true)?;
                None
            }
        };
        input.finish()?;
        Ok(spelled)
    }

    /// docs/spec/runtime/value.yaml, Names
    pub fn decode_with(bytes: &[u8], names: &mut Names) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let value = Self::nested(&mut input, 0, names)?;
        input.finish()?;
        Ok(value)
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn measure(bytes: &[u8]) -> Result<usize, Refusal> {
        Self::walk(&mut Reader::new(bytes), 0, false)
    }

    /// docs/spec/runtime/value.yaml, Encoded
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Null, Self::Null) | (Self::CommitTs, Self::CommitTs) => true,
            (Self::Int64(a), Self::Int64(b)) => a == b,
            (Self::Float64(a), Self::Float64(b)) => {
                (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
            }
            (Self::Boolean(a), Self::Boolean(b)) => a == b,
            (Self::String(a), Self::String(b)) => {
                a == b || Minted::decode(a).is_some_and(|id| Minted::decode(b) == Some(id))
            }
            (Self::Bytes(a), Self::Bytes(b)) => a == b,
            (Self::Array(a), Self::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same(b))
            }
            (Self::Object(a), Self::Object(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|((x, a), (y, b))| x == y && a.same(b))
            }
            _ => false,
        }
    }

    pub fn write(&self, out: &mut Writer) {
        match self {
            Self::Null => out.byte(Tag::NULL),
            Self::Int64(value) => {
                out.byte(Tag::INT64);
                out.i64(*value);
            }
            Self::Float64(value) => {
                out.byte(Tag::FLOAT64);
                out.f64(if value.is_nan() {
                    f64::from_bits(Tag::NAN)
                } else {
                    *value
                });
            }
            Self::Boolean(value) => out.byte(if *value { Tag::TRUE } else { Tag::FALSE }),
            Self::String(value) => Self::string(out, value),
            Self::Bytes(value) => {
                out.byte(Tag::BYTES);
                out.bytes(value);
            }
            Self::Array(items) => {
                out.byte(Tag::ARRAY);
                out.list(items, &mut |out, item| item.write(out));
            }
            Self::Object(fields) => Self::object(out, fields.len(), fields.iter()),
            Self::CommitTs => out.byte(Tag::COMMIT_TS),
        }
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn string(out: &mut Writer, value: &str) {
        #[cfg(feature = "counters")]
        crate::ENCODED.fetch_add(value.len() as u64, std::sync::atomic::Ordering::Relaxed);
        if let Some(id) = Minted::decode(value) {
            id.write(out);
        } else {
            out.byte(Tag::STRING);
            out.str(value);
        }
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    #[inline]
    pub fn object<'a>(
        out: &mut Writer,
        count: usize,
        fields: impl Iterator<Item = (&'a str, &'a Self)>,
    ) {
        out.byte(Tag::OBJECT);
        out.count(count);
        for (name, value) in fields {
            out.str(name);
            value.write(out);
        }
    }

    pub fn read(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        Self::nested(input, 0, &mut Names::default())
    }

    /// docs/spec/runtime/value.yaml, Names
    pub fn read_with(input: &mut Reader<'_>, names: &mut Names) -> Result<Self, Refusal> {
        Self::nested(input, 0, names)
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn skip(input: &mut Reader<'_>) -> Result<(), Refusal> {
        Self::walk(input, 0, false).map(drop)
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn span<'a>(input: &mut Reader<'a>) -> Result<&'a [u8], Refusal> {
        let start = input.at();
        Self::walk(input, 0, false)?;
        Ok(input.since(start))
    }

    /// docs/spec/runtime/value.yaml, Unbuilt; docs/spec/sync/link.yaml, Decoded
    #[must_use]
    pub fn located<'a>(value: &'a [u8], paths: &[&str], path: Path) -> Option<Vec<&'a [u8]>> {
        let steps = paths
            .iter()
            .map(|named| path.steps(named))
            .collect::<Option<Vec<_>>>()?;
        let mut order: Vec<usize> = (0..steps.len()).collect();
        order.sort_unstable_by(|left, right| steps.get(*left).cmp(&steps.get(*right)));
        let mut found = vec![None; steps.len()];
        Self::locate(value, 0, (&steps, &order, path), &mut found)?;
        found.into_iter().collect()
    }

    fn locate<'a>(
        at: &'a [u8],
        depth: usize,
        (steps, group, path): (&[Vec<std::borrow::Cow<'_, str>>], &[usize], Path),
        found: &mut [Option<&'a [u8]>],
    ) -> Option<()> {
        let step = |held: usize| steps.get(held)?.get(depth).map(|step| &**step);
        let ended = group.partition_point(|held| step(*held).is_none());
        for held in group.get(..ended)? {
            *found.get_mut(*held)? = Some(at);
        }
        let rest = group.get(ended..)?;
        if rest.is_empty() {
            return Some(());
        }
        let mut input = Reader::new(at);
        match input.byte().ok()? {
            Tag::OBJECT => {
                for _ in 0..input.count().ok()? {
                    let name = input.text().ok()?;
                    let value = Self::span(&mut input).ok()?;
                    let low = rest.partition_point(|held| step(*held) < Some(name));
                    let high = rest.partition_point(|held| step(*held) <= Some(name));
                    if low < high {
                        Self::locate(value, depth + 1, (steps, rest.get(low..high)?, path), found)?;
                    }
                }
                Some(())
            }
            Tag::ARRAY if path == Path::Pointer => {
                let mut wanted = Vec::new();
                let mut from = 0;
                while let Some(first) = rest.get(from) {
                    let token = step(*first);
                    let to = from
                        + rest
                            .get(from..)?
                            .partition_point(|held| step(*held) == token);
                    wanted.push((index(token?)?, rest.get(from..to)?));
                    from = to;
                }
                wanted.sort_unstable_by_key(|(at, _)| *at);
                let mut wanted = wanted.into_iter().peekable();
                for at in 0..input.count().ok()? {
                    let Some((next, _)) = wanted.peek() else {
                        break;
                    };
                    let item = Self::span(&mut input).ok()?;
                    if *next == at {
                        let (_, group) = wanted.next()?;
                        Self::locate(item, depth + 1, (steps, group, path), found)?;
                    }
                }
                Some(())
            }
            _ => None,
        }
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    #[must_use]
    pub fn spliced(value: &[u8], parts: &mut [(&[u8], &[u8])]) -> Option<Vec<u8>> {
        let base = value.as_ptr().addr();
        parts.sort_unstable_by_key(|(at, _)| at.as_ptr().addr());
        let grown = parts.iter().map(|(_, with)| with.len()).sum::<usize>();
        let mut out = Vec::with_capacity(value.len() + grown);
        let mut done = 0;
        for (at, with) in parts.iter() {
            let start = at.as_ptr().addr().checked_sub(base)?;
            out.extend_from_slice(value.get(done..start)?);
            out.extend_from_slice(with);
            done = start.checked_add(at.len())?;
        }
        out.extend_from_slice(value.get(done..)?);
        Some(out)
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn sized<'a>(input: &mut Reader<'a>) -> Result<(&'a [u8], usize), Refusal> {
        let start = input.at();
        let size = Self::walk(input, 0, false)?;
        Ok((input.since(start), size))
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn pending(bytes: &[u8]) -> Result<bool, Refusal> {
        let mut input = Reader::new(bytes);
        if Self::pends(&mut input, 0)? {
            return Ok(true);
        }
        input.finish()?;
        Ok(false)
    }

    fn pends(input: &mut Reader<'_>, depth: usize) -> Result<bool, Refusal> {
        let start = input.at();
        let named = match input.clone().byte()? {
            Tag::COMMIT_TS => return Ok(true),
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(start, "a value nested within the depth limit"));
            }
            Tag::ARRAY => false,
            Tag::OBJECT => true,
            _ => {
                Self::skip(input)?;
                return Ok(false);
            }
        };
        input.byte()?;
        for _ in 0..input.count()? {
            if named {
                input.slice()?;
            }
            if Self::pends(input, depth + 1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// docs/spec/runtime/kernel.yaml, Bounded
    pub fn crossed(bytes: &[u8]) -> Result<Option<String>, Refusal> {
        let mut input = Reader::new(bytes);
        let crossed = Self::crosses(&mut input, 0)?;
        if crossed.is_none() {
            input.finish()?;
        }
        Ok(crossed)
    }

    fn crosses(input: &mut Reader<'_>, depth: usize) -> Result<Option<String>, Refusal> {
        let start = input.at();
        let tag = input.clone().byte()?;
        if !matches!(tag, Tag::ARRAY | Tag::OBJECT) {
            return Self::skip(input).map(|()| None);
        }
        if depth >= Limits::VALUE_NESTING {
            return Err(input.refusal_at(start, "a value nested within the depth limit"));
        }
        input.byte()?;
        let count = input.count()?;
        for _ in 0..count {
            if tag == Tag::OBJECT {
                input.slice()?;
            }
            let crossed = Self::crosses(input, depth + 1)?;
            if crossed.is_some() {
                return Ok(crossed);
            }
        }
        Ok(if tag == Tag::ARRAY {
            Large::array(count)
        } else {
            Large::object(count)
        })
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn minted<'a>(bytes: &'a [u8], found: &mut dyn FnMut(Minted<'a>)) -> Result<(), Refusal> {
        let mut input = Reader::new(bytes);
        Self::mints(&mut input, 0, found)?;
        input.finish()
    }

    fn mints<'a>(
        input: &mut Reader<'a>,
        depth: usize,
        found: &mut dyn FnMut(Minted<'a>),
    ) -> Result<(), Refusal> {
        let start = input.at();
        let named = match input.clone().byte()? {
            Tag::ID => {
                input.byte()?;
                found(Minted::read(input)?);
                return Ok(());
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(start, "a value nested within the depth limit"));
            }
            Tag::ARRAY => false,
            Tag::OBJECT => true,
            _ => return Self::skip(input),
        };
        input.byte()?;
        for _ in 0..input.count()? {
            if named {
                let key = input.text()?;
                if let Some(id) = Minted::decode(key) {
                    found(id);
                }
            }
            Self::mints(input, depth + 1, found)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/value.yaml, Encoded
    pub fn held_minted<'v>(&'v self, found: &mut dyn FnMut(&'v str)) {
        match self {
            Self::String(text) if Minted::decode(text).is_some() => found(text),
            Self::Array(items) => items.iter().for_each(|item| item.held_minted(found)),
            Self::Object(fields) => {
                for (key, field) in fields.iter() {
                    if Minted::decode(key).is_some() {
                        found(key);
                    }
                    field.held_minted(found);
                }
            }
            _ => {}
        }
    }

    /// docs/spec/runtime/value.yaml, Encoded
    pub fn rename(&mut self, renamed: &dyn Fn(&str) -> Option<String>) -> bool {
        match self {
            Self::String(text) => renamed(text).map(|to| *text = to).is_some(),
            Self::Array(items) => items
                .iter_mut()
                .fold(false, |any, item| item.rename(renamed) | any),
            Self::Object(fields) => {
                let mut any = fields
                    .values_mut()
                    .fold(false, |any, field| field.rename(renamed) | any);
                let keys: Vec<(String, String)> = fields
                    .keys()
                    .filter_map(|key| renamed(key).map(|to| (key.to_owned(), to)))
                    .collect();
                for (from, to) in keys {
                    if let Some(held) = fields.remove(&from) {
                        fields.insert(to, held);
                        any = true;
                    }
                }
                any
            }
            _ => false,
        }
    }

    /// docs/spec/runtime/value.yaml, Unbuilt; docs/spec/mutations/commit/timestamps.yaml, Written
    pub fn resolve(bytes: &[u8], timestamp: i64) -> Result<Vec<u8>, Refusal> {
        let mut input = Reader::new(bytes);
        let mut out = Writer::with_capacity(bytes.len());
        Self::resolved(&mut input, &mut out, timestamp, 0)?;
        input.finish()?;
        Ok(out.finish())
    }

    fn resolved(
        input: &mut Reader<'_>,
        out: &mut Writer,
        timestamp: i64,
        depth: usize,
    ) -> Result<(), Refusal> {
        let start = input.at();
        let tag = input.clone().byte()?;
        let named = match tag {
            Tag::COMMIT_TS => {
                input.byte()?;
                out.byte(Tag::INT64);
                out.i64(timestamp);
                return Ok(());
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(start, "a value nested within the depth limit"));
            }
            Tag::ARRAY => false,
            Tag::OBJECT => true,
            _ => {
                Self::skip(input)?;
                out.raw(input.since(start));
                return Ok(());
            }
        };
        input.byte()?;
        let count = input.count()?;
        out.raw(input.since(start));
        for _ in 0..count {
            if named {
                let name = input.at();
                input.slice()?;
                out.raw(input.since(name));
            }
            Self::resolved(input, out, timestamp, depth + 1)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    pub(crate) fn walk(
        input: &mut Reader<'_>,
        depth: usize,
        check: bool,
    ) -> Result<usize, Refusal> {
        #[cfg(feature = "counters")]
        crate::WALKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let at = input.at();
        Ok(match input.byte()? {
            Tag::NULL | Tag::FALSE | Tag::TRUE => 1,
            Tag::COMMIT_TS => 9,
            Tag::INT64 => {
                input.i64()?;
                9
            }
            Tag::FLOAT64 => {
                let value = input.f64()?;
                if check && value.is_nan() && value.to_bits() != Tag::NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
                9
            }
            Tag::STRING if check => 2 + Self::text(input, at)?.len(),
            Tag::STRING | Tag::BYTES => 2 + input.slice()?.len(),
            Tag::ID if check => Minted::size(Minted::read(input)?.table.len()),
            Tag::ID => {
                let table = input.slice()?.len();
                input.take(16)?;
                Minted::size(table)
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => {
                let mut size = 2;
                let mut left = input.count()?;
                while left > 0 {
                    let floats = if check {
                        0
                    } else {
                        input
                            .rest()
                            .as_chunks::<9>()
                            .0
                            .iter()
                            .take(left)
                            .take_while(|[tag, ..]| *tag == Tag::FLOAT64)
                            .count()
                    };
                    if floats == 0 {
                        size += Self::walk(input, depth + 1, check)?;
                        left -= 1;
                    } else {
                        input.take(9 * floats)?;
                        size += 9 * floats;
                        left -= floats;
                    }
                }
                size
            }
            Tag::OBJECT => {
                let mut size = 2;
                let mut last: Option<&[u8]> = None;
                for _ in 0..input.count()? {
                    let at = input.at();
                    let name = if check {
                        input.text()?.as_bytes()
                    } else {
                        input.slice()?
                    };
                    if check && last.is_some_and(|last| last >= name) {
                        return Err(input.refusal_at(at, "map keys in ascending order"));
                    }
                    last = Some(name);
                    size += name.len() + 1 + Self::walk(input, depth + 1, check)?;
                }
                size
            }
            _ => return Err(input.refusal_at(at, "a value tag")),
        })
    }

    fn nested(input: &mut Reader<'_>, depth: usize, names: &mut Names) -> Result<Self, Refusal> {
        let at = input.at();
        Ok(match input.byte()? {
            Tag::NULL => Self::Null,
            Tag::INT64 => Self::Int64(input.i64()?),
            Tag::FLOAT64 => {
                let value = input.f64()?;
                if value.is_nan() && value.to_bits() != Tag::NAN {
                    return Err(input.refusal_at(at, "a canonical NaN"));
                }
                Self::Float64(value)
            }
            Tag::FALSE => Self::Boolean(false),
            Tag::TRUE => Self::Boolean(true),
            Tag::STRING => Self::String(Self::text(input, at)?.to_owned()),
            Tag::ID => Self::String(Minted::read(input)?.text()),
            Tag::BYTES => Self::Bytes(input.bytes()?),
            // docs/spec/runtime/limits/documents.yaml, Document
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(input.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => Self::Array(Self::items(input, depth + 1, names)?),
            Tag::OBJECT => Self::Object(Self::fields(input, depth + 1, names)?),
            Tag::COMMIT_TS => Self::CommitTs,
            Tag::RECORDS => {
                let mut one = Vec::with_capacity(1);
                if Self::records(input, depth, 1, &mut one, names)? != 1 {
                    return Err(input.refusal_at(at, "a run of one value standing as a value"));
                }
                one.pop().unwrap_or(Self::Null)
            }
            _ => return Err(input.refusal_at(at, "a value tag")),
        })
    }

    /// docs/spec/runtime/value.yaml, Records
    fn items(
        input: &mut Reader<'_>,
        depth: usize,
        names: &mut Names,
    ) -> Result<Vec<Self>, Refusal> {
        let count = input.count()?;
        let mut items = input.reserve(count);
        while items.len() < count {
            if input.clone().byte()? == Tag::RECORDS {
                input.byte()?;
                Self::records(input, depth, count - items.len(), &mut items, names)?;
            } else {
                items.push(Self::nested(input, depth, names)?);
            }
        }
        Ok(items)
    }

    /// docs/spec/runtime/value.yaml, Records
    fn records(
        input: &mut Reader<'_>,
        depth: usize,
        room: usize,
        out: &mut Vec<Self>,
        names: &mut Names,
    ) -> Result<usize, Refusal> {
        let at = input.at();
        let count = input.count()?;
        if count == 0 || count > room {
            return Err(input.refusal_at(at, "a run of values within its array"));
        }
        let mut rows = Reader::new(input.slice()?);
        let mut text = Reader::new(input.slice()?);
        for _ in 0..count {
            out.push(Self::record(&mut rows, &mut text, depth, names)?);
        }
        rows.finish()?;
        text.finish()?;
        Ok(count)
    }

    /// docs/spec/runtime/value.yaml, Records
    fn record(
        rows: &mut Reader<'_>,
        text: &mut Reader<'_>,
        depth: usize,
        names: &mut Names,
    ) -> Result<Self, Refusal> {
        let at = rows.at();
        let tag = rows.clone().byte()?;
        if !matches!(
            tag,
            Tag::STRING | Tag::ARRAY | Tag::OBJECT | Tag::ID | Tag::RECORDS
        ) {
            return Self::nested(rows, depth, names);
        }
        rows.byte()?;
        Ok(match tag {
            Tag::STRING => {
                // docs/spec/runtime/value.yaml, Records
                let length = rows.u64()?;
                let units = rows.u64()?;
                let start = text.at();
                let bytes = usize::try_from(length)
                    .map_err(|_| text.refusal_at(start, "a string within the run's text"))
                    .and_then(|length| text.take(length))?;
                let string =
                    std::str::from_utf8(bytes).map_err(|_| text.refusal_at(start, "UTF-8 text"))?;
                if u64::try_from(string.encode_utf16().count()).ok() != Some(units) {
                    return Err(rows.refusal_at(at, "a string's length in UTF-16 units"));
                }
                Self::String(string.to_owned())
            }
            Tag::ARRAY | Tag::OBJECT if depth >= Limits::VALUE_NESTING => {
                return Err(rows.refusal_at(at, "a value nested within the depth limit"));
            }
            Tag::ARRAY => {
                let count = rows.count()?;
                let mut items = rows.reserve(count);
                for _ in 0..count {
                    items.push(Self::record(rows, text, depth + 1, names)?);
                }
                Self::Array(items)
            }
            Tag::OBJECT => {
                let count = rows.count()?;
                let mut fields: Vec<(Arc<str>, Value)> = rows.reserve(count);
                for _ in 0..count {
                    let at = rows.at();
                    let name = rows.text()?;
                    if fields.last().is_some_and(|(last, _)| **last >= *name) {
                        return Err(rows.refusal_at(at, "map keys in ascending order"));
                    }
                    let name = names.name(depth, fields.len(), name);
                    fields.push((name, Self::record(rows, text, depth + 1, names)?));
                }
                Self::Object(Object::sorted(fields))
            }
            _ => return Err(rows.refusal_at(at, "a value a read's records hold")),
        })
    }

    /// docs/spec/runtime/value.yaml, Encoded
    fn text<'a>(input: &mut Reader<'a>, at: usize) -> Result<&'a str, Refusal> {
        let text = input.text()?;
        if Minted::decode(text).is_some() {
            return Err(Refusal {
                at,
                expected: "a minted id behind its own tag",
                fault: Fault::NonCanonical,
            });
        }
        Ok(text)
    }

    /// docs/spec/runtime/value.yaml, Names
    fn fields(input: &mut Reader<'_>, depth: usize, names: &mut Names) -> Result<Object, Refusal> {
        let count = input.count()?;
        let mut fields: Vec<(Arc<str>, Value)> = input.reserve(count);
        for _ in 0..count {
            let at = input.at();
            let name = input.text()?;
            if fields.last().is_some_and(|(last, _)| **last >= *name) {
                return Err(input.refusal_at(at, "map keys in ascending order"));
            }
            let name = names.name(depth, fields.len(), name);
            fields.push((name, Self::nested(input, depth, names)?));
        }
        Ok(Object::sorted(fields))
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    #[must_use]
    pub fn size(&self) -> usize {
        Self::sum(std::iter::once(self))
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    pub(crate) fn sum<'a>(values: impl Iterator<Item = &'a Self>) -> usize {
        let mut stack: Vec<&'a Self> = Vec::new();
        let mut bytes = 0;
        for value in values {
            let mut first = Some(value);
            while let Some(next) = first.take().or_else(|| stack.pop()) {
                bytes += match next {
                    Self::Null | Self::Boolean(_) => 1,
                    Self::Int64(_) | Self::Float64(_) | Self::CommitTs => 9,
                    Self::String(text) => 2 + text.len(),
                    Self::Bytes(data) => 2 + data.len(),
                    Self::Array(items) => {
                        stack.extend(items);
                        2
                    }
                    Self::Object(fields) => {
                        stack.extend(fields.values());
                        fields.node()
                    }
                };
            }
        }
        bytes
    }

    /// docs/spec/runtime/limits/documents.yaml, Document
    #[must_use]
    pub fn nesting(&self) -> usize {
        if !matches!(self, Self::Array(_) | Self::Object(_)) {
            return 0;
        }
        let mut deepest = 1;
        let mut stack: Vec<Open<'_>> = Vec::new();
        let mut open = Open { value: self, at: 0 };
        loop {
            match open.next() {
                Some(value @ (Self::Array(_) | Self::Object(_))) => {
                    stack.push(open);
                    open = Open { value, at: 0 };
                    deepest = deepest.max(stack.len() + 1);
                }
                Some(_) => {}
                None => match stack.pop() {
                    Some(outer) => open = outer,
                    None => return deepest,
                },
            }
        }
    }

    /// docs/spec/runtime/value.yaml, Encoded
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Object(fields) => fields.get(name),
            _ => None,
        }
    }

    /// docs/spec/runtime/value.yaml, Encoded
    pub fn get_mut(&mut self, name: &str) -> Option<&mut Self> {
        match self {
            Self::Object(fields) => fields.get_mut(name),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Boolean(value) => Some(*value),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_array(&self) -> Option<&[Self]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Self::Object(fields) => Some(fields),
            _ => None,
        }
    }

    /// docs/spec/runtime/value.yaml, Names
    #[must_use]
    pub fn pointer(&self, path: &str) -> Option<&Self> {
        if path.is_empty() {
            return Some(self);
        }
        path.strip_prefix('/')?
            .split('/')
            .try_fold(self, |target, token| match target {
                Self::Object(fields) => fields.get(&unescape(token)),
                Self::Array(items) => items.get(index(token)?),
                _ => None,
            })
    }

    /// docs/spec/runtime/value.yaml, Names
    pub fn pointer_mut(&mut self, path: &str) -> Option<&mut Self> {
        if path.is_empty() {
            return Some(self);
        }
        path.strip_prefix('/')?
            .split('/')
            .try_fold(self, |target, token| match target {
                Self::Object(fields) => fields.get_mut(&unescape(token)),
                Self::Array(items) => items.get_mut(index(token)?),
                _ => None,
            })
    }
}

/// docs/spec/runtime/value.yaml, Unbuilt
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// docs/spec/fields/lineage.yaml, Inline
    Pointer,
    /// docs/spec/fields/disclosure.yaml, Capability
    Dotted,
}

impl Path {
    fn steps(self, path: &str) -> Option<Vec<std::borrow::Cow<'_, str>>> {
        match self {
            Self::Pointer => Some(path.strip_prefix('/')?.split('/').map(unescape).collect()),
            Self::Dotted => Some(path.split('.').map(std::borrow::Cow::Borrowed).collect()),
        }
    }
}

fn unescape(token: &str) -> std::borrow::Cow<'_, str> {
    if token.contains('~') {
        std::borrow::Cow::Owned(token.replace("~1", "/").replace("~0", "~"))
    } else {
        std::borrow::Cow::Borrowed(token)
    }
}

fn index(token: &str) -> Option<usize> {
    let digits = token.bytes().all(|byte| byte.is_ascii_digit());
    (digits && !token.is_empty() && (token == "0" || !token.starts_with('0')))
        .then(|| token.parse().ok())
        .flatten()
}

/// docs/spec/runtime/value.yaml, Names
#[derive(Default)]
pub struct Names(Vec<Depth>);

#[derive(Default)]
struct Depth {
    names: Vec<Arc<str>>,
    read: usize,
}

impl Names {
    fn name(&mut self, depth: usize, at: usize, name: &str) -> Arc<str> {
        if self.0.len() <= depth {
            self.0.resize_with(depth + 1, Depth::default);
        }
        let Some(held) = self.0.get_mut(depth) else {
            return Arc::from(name);
        };
        held.read = held.read.max(at + 1);
        match held.names.get_mut(at) {
            Some(last) if **last == *name => Arc::clone(last),
            Some(last) => {
                *last = Arc::from(name);
                Arc::clone(last)
            }
            None => {
                let fresh: Arc<str> = Arc::from(name);
                if held.names.len() == at {
                    held.names.push(Arc::clone(&fresh));
                }
                fresh
            }
        }
    }

    pub fn keep(&mut self) {
        let depths = self
            .0
            .iter()
            .rposition(|depth| depth.read > 0)
            .map_or_default(|at| at + 1);
        self.0.truncate(depths);
        self.0.shrink_to_fit();
        for depth in &mut self.0 {
            depth.names.truncate(depth.read);
            depth.names.shrink_to_fit();
            depth.read = 0;
        }
    }
}

/// docs/spec/runtime/limits/documents.yaml, Measured
struct Open<'a> {
    value: &'a Value,
    at: usize,
}

impl<'a> Open<'a> {
    /// docs/spec/runtime/limits/documents.yaml, Measured
    fn next(&mut self) -> Option<&'a Value> {
        let next = match self.value {
            Value::Array(items) => items.get(self.at),
            Value::Object(fields) => fields.slots().get(self.at).map(|(_, value)| value),
            _ => None,
        };
        self.at += 1;
        next
    }
}
