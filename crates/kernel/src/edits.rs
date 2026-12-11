//! docs/spec/runtime/kernel.yaml, Diffed; docs/spec/queries/watches.yaml, Publish, Shared

use std::borrow::Cow;
use std::collections::BTreeSet;

use binding::WatchEdit;
use value::{Minted, Reader, Refusal, Tag, Value, Writer};

/// docs/spec/runtime/kernel.yaml, Diffed
const FILE: &str = "/__convex_embedded/file/";

/// docs/spec/runtime/kernel.yaml, Diffed
pub(crate) struct Shape(Node);

enum Node {
    Leaf,
    /// docs/spec/runtime/kernel.yaml, Diffed
    Array {
        head: u32,
        ends: Vec<u32>,
    },
    Object(Vec<Slot>),
}

/// docs/spec/runtime/kernel.yaml, Diffed
struct Slot {
    name: u32,
    at: u32,
    end: u32,
    node: Node,
}

impl Shape {
    /// docs/spec/runtime/kernel.yaml, Diffed
    pub(crate) fn of(bytes: &[u8]) -> Option<Self> {
        let (node, end) = index(bytes).ok()?;
        (end == bytes.len()).then_some(Self(node))
    }
}

/// docs/spec/runtime/kernel.yaml, Diffed; docs/spec/queries/watches.yaml, Urls
pub(crate) fn between(
    previous: &[u8],
    shape: &mut Shape,
    next: &[u8],
) -> Option<(Vec<WatchEdit>, Vec<u8>, Vec<String>)> {
    let (out, _) = edit(previous, shape, next)?;
    match out.made.first() {
        Some(WatchEdit::Set { path }) if path.is_empty() => None,
        _ => Some((out.made, array(&out.puts), out.dropped)),
    }
}

/// docs/spec/runtime/kernel.yaml, Diffed, Gauged
#[cfg(feature = "counters")]
pub(crate) fn walked(previous: &[u8], next: &[u8]) -> Option<(usize, usize)> {
    let (out, walked) = edit(previous, &mut Shape::of(previous)?, next)?;
    Some((out.made.len(), walked))
}

fn edit<'a>(previous: &[u8], shape: &mut Shape, next: &'a [u8]) -> Option<(Edits<'a>, usize)> {
    let mut pair = Pair::new(previous, next);
    let mut out = Edits::default();
    let end = pair
        .at(
            (0, previous.len()),
            &mut shape.0,
            0,
            &mut Vec::new(),
            &mut out,
        )
        .ok()?;
    (end == next.len()).then_some((out, pair.walked))
}

fn offset(input: &Reader<'_>, at: usize) -> Result<u32, Refusal> {
    u32::try_from(at).map_err(|_| input.refusal_at(at, "an answer within 4 GiB"))
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn index(bytes: &[u8]) -> Result<(Node, usize), Refusal> {
    let mut input = Reader::new(bytes);
    match input.clone().byte()? {
        Tag::ARRAY => {
            input.byte()?;
            let count = input.count()?;
            let head = offset(&input, input.at())?;
            let mut ends = Vec::with_capacity(count);
            for _ in 0..count {
                item(&mut input)?;
                ends.push(offset(&input, input.at())?);
            }
            Ok((Node::Array { head, ends }, input.at()))
        }
        Tag::OBJECT => {
            input.byte()?;
            let count = input.count()?;
            let mut fields = Vec::with_capacity(count);
            for _ in 0..count {
                let name = offset(&input, input.at())?;
                input.text()?;
                let at = input.at();
                let (node, length) = index(input.rest())?;
                input.take(length)?;
                fields.push(Slot {
                    name,
                    at: offset(&input, at)?,
                    end: offset(&input, input.at())?,
                    node,
                });
            }
            Ok((Node::Object(fields), input.at()))
        }
        _ => {
            Value::skip(&mut input)?;
            Ok((Node::Leaf, input.at()))
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn item<'a>(input: &mut Reader<'a>) -> Result<&'a [u8], Refusal> {
    let at = input.at();
    if input.clone().byte()? == Tag::RECORDS {
        return Err(input.refusal_at(at, "an answer's item"));
    }
    Value::span(input)
}

/// docs/spec/runtime/kernel.yaml, Diffed
struct Pair<'p, 'a> {
    previous: &'p [u8],
    next: &'a [u8],
    tail: usize,
    /// docs/spec/runtime/kernel.yaml, Diffed, Gauged
    walked: usize,
}

impl<'p, 'a> Pair<'p, 'a> {
    fn new(previous: &'p [u8], next: &'a [u8]) -> Self {
        Self {
            previous,
            next,
            tail: suffix(previous, next),
            walked: 0,
        }
    }

    const fn walk(&mut self, bytes: usize) {
        self.walked += bytes;
    }

    /// docs/spec/runtime/kernel.yaml, Diffed
    fn at(
        &mut self,
        (from, length): (usize, usize),
        node: &mut Node,
        to: usize,
        path: &mut Vec<String>,
        edits: &mut Edits<'a>,
    ) -> Result<usize, Refusal> {
        let held = &self.previous[from..from + length];
        let rest = &self.next[to..];
        if rest.starts_with(held) {
            return Ok(to + length);
        }
        match (node, rest.first()) {
            (Node::Array { head, ends }, Some(&Tag::ARRAY)) => {
                self.array(from, (head, ends), to, path, edits)
            }
            (Node::Object(fields), Some(&Tag::OBJECT)) => {
                self.object(from, fields, to, path, edits)
            }
            (node, _) => {
                let value = Value::span(&mut Reader::new(rest))?;
                self.walk(value.len());
                leaf(held, value, path, edits)?;
                *node = index(value)?.0;
                Ok(to + value.len())
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Diffed
    fn array(
        &mut self,
        from: usize,
        (head, ends): (&mut u32, &mut Vec<u32>),
        to: usize,
        path: &mut Vec<String>,
        edits: &mut Edits<'a>,
    ) -> Result<usize, Refusal> {
        let mut input = Reader::new(&self.next[to..]);
        input.byte()?;
        let (before, after) = (ends.len(), input.count()?);
        let (origin, opened) = (*head as usize, input.at());
        let start = |item: usize| {
            item.checked_sub(1)
                .and_then(|last| ends.get(last))
                .map_or(origin, |end| *end as usize)
        };
        let length = start(before);
        let same = prefix(
            &self.previous[from + origin..from + length],
            &self.next[to + opened..],
        );
        let at = ends
            .partition_point(|end| *end as usize - origin <= same)
            .min(after);
        let first = opened + start(at) - origin;
        input.take(first - opened)?;
        let mut walked: Vec<u32> = Vec::new();
        let mut kept = None;
        for right in at..=after {
            let left = (before + right)
                .checked_sub(after)
                .filter(|left| *left >= at);
            if let Some(left) = left
                && self.aligned(to + input.at(), from + start(left))
            {
                kept = Some((right, left));
                break;
            }
            if right == after {
                break;
            }
            self.walk(item(&mut input)?.len());
            walked.push(offset(&input, input.at())?);
        }
        let next = self.next;
        let put = |item: usize| {
            let begin = item
                .checked_sub(at + 1)
                .map_or(first, |last| walked[last] as usize);
            &next[to + begin..to + walked[item - at] as usize]
        };
        let previous = self.previous;
        let cut = |item: usize| &previous[from + start(item)..from + ends[item] as usize];
        let (right, left) = kept.unwrap_or_else(|| {
            let mut tail = 0;
            while tail < before - at
                && tail < after - at
                && cut(before - 1 - tail) == put(after - 1 - tail)
            {
                tail += 1;
            }
            (after - tail, before - tail)
        });
        let olds: Vec<&[u8]> = (at..left).map(cut).collect();
        let news: Vec<&'a [u8]> = (at..right).map(put).collect();
        rows(&olds, &news, at, path, edits)?;
        let resumed = input.at();
        let moved = |end: &u32, (was, is): (usize, usize)| {
            u32::try_from(*end as usize + is - was).unwrap_or(u32::MAX)
        };
        let mut shaped = Vec::with_capacity(after);
        shaped.extend(ends[..at].iter().map(|end| moved(end, (origin, opened))));
        shaped.extend_from_slice(&walked);
        let end = match kept {
            Some((_, left)) => {
                let by = (start(left), resumed);
                shaped.extend(ends[left..].iter().map(|end| moved(end, by)));
                to + resumed + length - start(left)
            }
            None => to + resumed,
        };
        *head = offset(&input, opened)?;
        *ends = shaped;
        Ok(end)
    }

    /// docs/spec/runtime/kernel.yaml, Diffed
    const fn aligned(&self, right: usize, left: usize) -> bool {
        let (next, previous) = (self.next.len(), self.previous.len());
        right + self.tail >= next && left + next == right + previous
    }

    /// docs/spec/runtime/kernel.yaml, Diffed
    fn object(
        &mut self,
        from: usize,
        fields: &mut Vec<Slot>,
        to: usize,
        path: &mut Vec<String>,
        edits: &mut Edits<'a>,
    ) -> Result<usize, Refusal> {
        let previous = self.previous;
        let name = |slot: &Slot| Reader::new(&previous[from + slot.name as usize..]).text();
        let mut input = Reader::new(&self.next[to..]);
        input.byte()?;
        let count = input.count()?;
        let mut held = std::mem::take(fields).into_iter().peekable();
        let mut shaped = Vec::with_capacity(count);
        for _ in 0..count {
            let named = input.at();
            let field = input.text()?;
            let at = input.at();
            while let Some(gone) = held.next_if(|slot| name(slot).is_ok_and(|left| left < field)) {
                edits.took(&previous[from + gone.at as usize..from + gone.end as usize])?;
                path.push(name(&gone)?.to_owned());
                edits.made.push(WatchEdit::Remove { path: path.clone() });
                path.pop();
            }
            path.push(field.to_owned());
            let (end, node) = if let Some(mut slot) =
                held.next_if(|slot| name(slot).is_ok_and(|left| left == field))
            {
                let span = (from + slot.at as usize, (slot.end - slot.at) as usize);
                let end = self.at(span, &mut slot.node, to + at, path, edits)?;
                (end - to, slot.node)
            } else {
                let value = Value::span(&mut Reader::new(input.rest()))?;
                self.walk(value.len());
                edits.made.push(WatchEdit::Set { path: path.clone() });
                edits.puts.push(value);
                (at + value.len(), index(value)?.0)
            };
            path.pop();
            input.take(end - at)?;
            shaped.push(Slot {
                name: offset(&input, named)?,
                at: offset(&input, at)?,
                end: offset(&input, end)?,
                node,
            });
        }
        for gone in held {
            edits.took(&previous[from + gone.at as usize..from + gone.end as usize])?;
            path.push(name(&gone)?.to_owned());
            edits.made.push(WatchEdit::Remove { path: path.clone() });
            path.pop();
        }
        *fields = shaped;
        Ok(to + input.at())
    }
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn prefix(left: &[u8], right: &[u8]) -> usize {
    let mut same = 0;
    for (left, right) in left.chunks(64).zip(right.chunks(64)) {
        if left == right {
            same += left.len();
            continue;
        }
        return same + left.iter().zip(right).take_while(|(l, r)| l == r).count();
    }
    same
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn suffix(left: &[u8], right: &[u8]) -> usize {
    let mut same = 0;
    for (left, right) in left.rchunks(64).zip(right.rchunks(64)) {
        if left == right {
            same += left.len();
            continue;
        }
        return same
            + left
                .iter()
                .rev()
                .zip(right.iter().rev())
                .take_while(|(l, r)| l == r)
                .count();
    }
    same
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn leaf<'a>(
    previous: &[u8],
    next: &'a [u8],
    path: &[String],
    edits: &mut Edits<'a>,
) -> Result<(), Refusal> {
    match (text(previous)?, text(next)?) {
        (Some(before), Some(after)) if !before.contains(FILE) && !after.contains(FILE) => {
            splice(&before, &after, path, &mut edits.made);
        }
        _ => {
            edits.took(previous)?;
            edits.made.push(WatchEdit::Set {
                path: path.to_vec(),
            });
            edits.puts.push(next);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Edits<'a> {
    made: Vec<WatchEdit>,
    puts: Vec<&'a [u8]>,
    /// docs/spec/runtime/kernel.yaml, Diffed
    dropped: Vec<String>,
}

impl Edits<'_> {
    /// docs/spec/runtime/kernel.yaml, Diffed
    fn took(&mut self, gone: &[u8]) -> Result<(), Refusal> {
        files(&mut Reader::new(gone), &mut self.dropped)
    }
}

/// docs/spec/runtime/kernel.yaml, Diffed
pub(crate) fn named_files(value: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    if files(&mut Reader::new(value), &mut out).is_err() {
        out.clear();
    }
    out
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn files(input: &mut Reader<'_>, out: &mut Vec<String>) -> Result<(), Refusal> {
    match input.clone().byte()? {
        Tag::STRING => {
            input.byte()?;
            let text = input.text()?;
            if let Some(at) = text.find(FILE) {
                out.push(text[at + FILE.len()..].to_owned());
            }
        }
        Tag::ARRAY => {
            input.byte()?;
            for _ in 0..input.count()? {
                files(input, out)?;
            }
        }
        Tag::OBJECT => {
            input.byte()?;
            for _ in 0..input.count()? {
                input.text()?;
                files(input, out)?;
            }
        }
        _ => Value::skip(input)?,
    }
    Ok(())
}

fn diff<'a>(
    previous: &[u8],
    next: &'a [u8],
    path: &mut Vec<String>,
    edits: &mut Edits<'a>,
) -> Result<(), Refusal> {
    if previous == next {
        return Ok(());
    }
    match (previous.first(), next.first()) {
        (Some(&Tag::ARRAY), Some(&Tag::ARRAY)) => {
            let (before, after) = (items(previous)?, items(next)?);
            let (at, cut) = window(before.len(), after.len(), &|left, right| {
                before[left] == after[right]
            });
            let put = after.len() + cut - before.len();
            rows(&before[at..at + cut], &after[at..at + put], at, path, edits)
        }
        (Some(&Tag::OBJECT), Some(&Tag::OBJECT)) => {
            fields(&named(previous)?, &named(next)?, path, edits)
        }
        _ => leaf(previous, next, path, edits),
    }
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn splice(before: &str, after: &str, path: &[String], edits: &mut Vec<WatchEdit>) {
    let head: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(left, right)| left == right)
        .map(|(same, _)| same.len_utf8())
        .sum();
    let (kept, left) = before.split_at(head);
    let right = &after[head..];
    let tail: usize = left
        .chars()
        .rev()
        .zip(right.chars().rev())
        .take_while(|(left, right)| left == right)
        .map(|(same, _)| same.len_utf8())
        .sum();
    let units = |text: &str| text.encode_utf16().count();
    edits.push(WatchEdit::Text {
        path: path.to_vec(),
        at: count(units(kept)),
        cut: count(units(&left[..left.len() - tail])),
        put: right[..right.len() - tail].to_owned(),
    });
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn text(value: &[u8]) -> Result<Option<Cow<'_, str>>, Refusal> {
    let mut input = Reader::new(value);
    Ok(match input.byte()? {
        Tag::STRING => Some(Cow::Borrowed(input.text()?)),
        Tag::ID => Some(Cow::Owned(Minted::read(&mut input)?.text())),
        _ => None,
    })
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn items(value: &[u8]) -> Result<Vec<&[u8]>, Refusal> {
    let mut input = Reader::new(value);
    input.byte()?;
    let count = input.count()?;
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        items.push(item(&mut input)?);
    }
    Ok(items)
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn named(value: &[u8]) -> Result<Vec<(&str, &[u8])>, Refusal> {
    let mut input = Reader::new(value);
    input.byte()?;
    let count = input.count()?;
    let mut fields = Vec::with_capacity(count);
    for _ in 0..count {
        let name = input.text()?;
        fields.push((name, Value::span(&mut input)?));
    }
    Ok(fields)
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn fields<'a>(
    before: &[(&str, &[u8])],
    after: &[(&str, &'a [u8])],
    path: &mut Vec<String>,
    edits: &mut Edits<'a>,
) -> Result<(), Refusal> {
    let mut gone = before.iter().peekable();
    for &(name, value) in after {
        while let Some((left, old)) = gone.next_if(|(left, _)| *left < name) {
            edits.took(old)?;
            path.push((*left).to_owned());
            edits.made.push(WatchEdit::Remove { path: path.clone() });
            path.pop();
        }
        path.push(name.to_owned());
        if let Some((_, held)) = gone.next_if(|(left, _)| *left == name) {
            diff(held, value, path, edits)?;
        } else {
            edits.made.push(WatchEdit::Set { path: path.clone() });
            edits.puts.push(value);
        }
        path.pop();
    }
    for (left, old) in gone {
        edits.took(old)?;
        path.push((*left).to_owned());
        edits.made.push(WatchEdit::Remove { path: path.clone() });
        path.pop();
    }
    Ok(())
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn rows<'a>(
    before: &[&[u8]],
    after: &[&'a [u8]],
    at: usize,
    path: &mut Vec<String>,
    edits: &mut Edits<'a>,
) -> Result<(), Refusal> {
    if before.len() == after.len() {
        for (row, (held, came)) in before.iter().zip(after).enumerate() {
            path.push((at + row).to_string());
            diff(held, came, path, edits)?;
            path.pop();
        }
        return Ok(());
    }
    let olds = before
        .iter()
        .map(|item| id(item))
        .collect::<Result<Vec<_>, _>>()?;
    let news = after
        .iter()
        .map(|item| id(item))
        .collect::<Result<Vec<_>, _>>()?;
    let held: BTreeSet<&[u8]> = olds.iter().flatten().copied().collect();
    let came: BTreeSet<&[u8]> = news.iter().flatten().copied().collect();
    let absent =
        |ids: &BTreeSet<&[u8]>, item: Option<&[u8]>| item.is_none_or(|id| !ids.contains(id));
    let (cut, put) = (before.len(), after.len());
    let (mut left, mut right) = (0, 0);
    while left < cut || right < put {
        let matched =
            left < cut && right < put && olds[left].is_some_and(|held| news[right] == Some(held));
        if matched {
            path.push((at + right).to_string());
            diff(before[left], after[right], path, edits)?;
            path.pop();
            left += 1;
            right += 1;
            continue;
        }
        let (from, gone) = (right, left);
        while left < cut && absent(&came, olds[left]) {
            left += 1;
        }
        while right < put && absent(&held, news[right]) {
            right += 1;
        }
        if left == gone && right == from {
            for old in &before[left..] {
                edits.took(old)?;
            }
            edits.made.push(WatchEdit::Splice {
                path: path.clone(),
                at: count(at + from),
                cut: count(cut - left),
                put: count(put - from),
            });
            edits.puts.extend_from_slice(&after[from..]);
            return Ok(());
        }
        for old in &before[gone..left] {
            edits.took(old)?;
        }
        edits.made.push(WatchEdit::Splice {
            path: path.clone(),
            at: count(at + from),
            cut: count(left - gone),
            put: count(right - from),
        });
        edits.puts.extend_from_slice(&after[from..right]);
    }
    Ok(())
}

fn array(items: &[&[u8]]) -> Vec<u8> {
    let mut out = Writer::default();
    out.byte(Tag::ARRAY);
    out.count(items.len());
    for item in items {
        out.raw(item);
    }
    out.finish()
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn id(item: &[u8]) -> Result<Option<&[u8]>, Refusal> {
    if item.first() != Some(&Tag::OBJECT) {
        return Ok(None);
    }
    let mut input = Reader::new(item);
    input.byte()?;
    for _ in 0..input.count()? {
        let name = input.text()?;
        let value = Value::span(&mut input)?;
        if name == "_id" {
            return Ok(matches!(value.first(), Some(&(Tag::STRING | Tag::ID))).then_some(value));
        }
    }
    Ok(None)
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn window(before: usize, after: usize, same: &dyn Fn(usize, usize) -> bool) -> (usize, usize) {
    let mut at = 0;
    while at < before && at < after && same(at, at) {
        at += 1;
    }
    let mut tail = 0;
    while tail < before - at && tail < after - at && same(before - 1 - tail, after - 1 - tail) {
        tail += 1;
    }
    (at, before - at - tail)
}

/// docs/spec/runtime/kernel.yaml, Diffed
fn count(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}
