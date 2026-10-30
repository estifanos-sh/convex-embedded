//! The edits that turn the answer a watch last published into its next
//! (docs/spec/queries/watches.yaml, Publish). Strings are compared in UTF-16 units, a host's string
//! positions, and an array's items pairwise when both sides have as many. A file URL is set whole,
//! since a host swaps it for a local URL of its own. What the edits put travels beside them as
//! one encoded array, so a host holding the last answer decodes once, and only what changed.
//!
//! Both answers are read where they lie, as their encodings: an answer has one encoding, so two
//! values are the same exactly when their bytes are, and a part both answers hold alike is passed
//! over at the cost of comparing its bytes, never of building it.

use std::borrow::Cow;
use std::collections::BTreeSet;

use binding::WatchEdit;
use value::{Minted, Reader, Refusal, Tag, Value, Writer};

/// The path a file URL the core hands a handler names (`handlers/session.rs`).
const FILE: &str = "/__convex_embedded/file/";

/// The edits from the answer `previous` to `next`, both encoded values, and the encoding of the
/// array of the values its sets put and the items its splices put, in order: `None` when either
/// is not one value's encoding, holds a run of a read's records (`Tag::RECORDS`), which no answer
/// is written with, or `next` replaces `previous` at its root.
pub(crate) fn between(previous: &[u8], next: &[u8]) -> Option<(Vec<WatchEdit>, Vec<u8>)> {
    let (previous, next) = (whole(previous).ok()?, whole(next).ok()?);
    let mut out = Edits::default();
    diff(previous, next, &mut Vec::new(), &mut out).ok()?;
    match out.edits.first() {
        Some(WatchEdit::Set { path }) if path.is_empty() => None,
        _ => Some((out.edits, array(&out.puts))),
    }
}

#[derive(Default)]
struct Edits<'a> {
    edits: Vec<WatchEdit>,
    puts: Vec<&'a [u8]>,
}

/// `bytes`, when they are one value's encoding and nothing past it.
fn whole(bytes: &[u8]) -> Result<&[u8], Refusal> {
    let mut input = Reader::new(bytes);
    let value = Value::span(&mut input)?;
    input.finish()?;
    Ok(value)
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
            rows(&before, &after, (at, cut, put), path, edits)
        }
        (Some(&Tag::OBJECT), Some(&Tag::OBJECT)) => {
            fields(&named(previous)?, &named(next)?, path, edits)
        }
        _ => {
            match (text(previous)?, text(next)?) {
                (Some(before), Some(after)) if !before.contains(FILE) && !after.contains(FILE) => {
                    splice(&before, &after, path, &mut edits.edits);
                }
                _ => {
                    edits.edits.push(WatchEdit::Set { path: path.clone() });
                    edits.puts.push(next);
                }
            }
            Ok(())
        }
    }
}

/// The splice of the window by which the string `before` differs from `after`, at code point
/// boundaries and counted in UTF-16 units, so what it puts is whole text.
fn splice(before: &str, after: &str, path: &[String], edits: &mut Vec<WatchEdit>) {
    let (left, right): (Vec<char>, Vec<char>) = (before.chars().collect(), after.chars().collect());
    let (at, cut) = window(left.len(), right.len(), &|l, r| left[l] == right[r]);
    let put = right.len() + cut - left.len();
    let units = |chars: &[char]| chars.iter().map(|c| c.len_utf16()).sum::<usize>();
    edits.push(WatchEdit::Text {
        path: path.to_vec(),
        at: count(units(&left[..at])),
        cut: count(units(&left[at..at + cut])),
        put: right[at..at + put].iter().collect(),
    });
}

/// The text of the string `value` encodes, a minted id spelled out; `None` for any other value.
fn text(value: &[u8]) -> Result<Option<Cow<'_, str>>, Refusal> {
    let mut input = Reader::new(value);
    Ok(match input.byte()? {
        Tag::STRING => Some(Cow::Borrowed(input.text()?)),
        Tag::ID => Some(Cow::Owned(Minted::read(&mut input)?.text())),
        _ => None,
    })
}

/// The encodings of the items of the array `value` encodes; a run of records refuses.
fn items(value: &[u8]) -> Result<Vec<&[u8]>, Refusal> {
    let mut input = Reader::new(value);
    input.byte()?;
    let count = input.count()?;
    let mut items = Vec::with_capacity(count);
    for _ in 0..count {
        let at = input.at();
        if input.clone().byte()? == Tag::RECORDS {
            return Err(input.refusal_at(at, "an answer's item"));
        }
        items.push(Value::span(&mut input)?);
    }
    Ok(items)
}

/// The names and value encodings of the fields of the object `value` encodes, in its order.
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

/// The edits between two objects, whose fields both hold in ascending order of their names.
fn fields<'a>(
    before: &[(&str, &[u8])],
    after: &[(&str, &'a [u8])],
    path: &mut Vec<String>,
    edits: &mut Edits<'a>,
) -> Result<(), Refusal> {
    let mut gone = before.iter().peekable();
    for &(name, value) in after {
        while let Some((left, _)) = gone.next_if(|(left, _)| *left < name) {
            path.push((*left).to_owned());
            edits.edits.push(WatchEdit::Remove { path: path.clone() });
            path.pop();
        }
        path.push(name.to_owned());
        if let Some((_, held)) = gone.next_if(|(left, _)| *left == name) {
            diff(held, value, path, edits)?;
        } else {
            edits.edits.push(WatchEdit::Set { path: path.clone() });
            edits.puts.push(value);
        }
        path.pop();
    }
    for (left, _) in gone {
        path.push((*left).to_owned());
        edits.edits.push(WatchEdit::Remove { path: path.clone() });
        path.pop();
    }
    Ok(())
}

/// The edits for the array window `[at, at + cut)` of `before` that became `[at, at + put)` of
/// `after`. Each is addressed in `after`'s positions, since the edits before it have made
/// everything left of it equal to `after`.
fn rows<'a>(
    before: &[&[u8]],
    after: &[&'a [u8]],
    (at, cut, put): (usize, usize, usize),
    path: &mut Vec<String>,
    edits: &mut Edits<'a>,
) -> Result<(), Refusal> {
    if cut == put {
        for row in at..at + cut {
            path.push(row.to_string());
            diff(before[row], after[row], path, edits)?;
            path.pop();
        }
        return Ok(());
    }
    let olds = before[at..at + cut]
        .iter()
        .map(|item| id(item))
        .collect::<Result<Vec<_>, _>>()?;
    let news = after[at..at + put]
        .iter()
        .map(|item| id(item))
        .collect::<Result<Vec<_>, _>>()?;
    let held: BTreeSet<&[u8]> = olds.iter().flatten().copied().collect();
    let came: BTreeSet<&[u8]> = news.iter().flatten().copied().collect();
    let absent =
        |ids: &BTreeSet<&[u8]>, item: Option<&[u8]>| item.is_none_or(|id| !ids.contains(id));
    let (mut left, mut right) = (at, at);
    while left < at + cut || right < at + put {
        let matched = left < at + cut
            && right < at + put
            && olds[left - at].is_some_and(|held| news[right - at] == Some(held));
        if matched {
            path.push(right.to_string());
            diff(before[left], after[right], path, edits)?;
            path.pop();
            left += 1;
            right += 1;
            continue;
        }
        let (from, gone) = (right, left);
        while left < at + cut && absent(&came, olds[left - at]) {
            left += 1;
        }
        while right < at + put && absent(&held, news[right - at]) {
            right += 1;
        }
        if left == gone && right == from {
            edits.edits.push(WatchEdit::Splice {
                path: path.clone(),
                at: count(from),
                cut: count(at + cut - left),
                put: count(at + put - from),
            });
            edits.puts.extend_from_slice(&after[from..at + put]);
            return Ok(());
        }
        edits.edits.push(WatchEdit::Splice {
            path: path.clone(),
            at: count(from),
            cut: count(left - gone),
            put: count(right - from),
        });
        edits.puts.extend_from_slice(&after[from..right]);
    }
    Ok(())
}

/// The encoding of the array of the values `items` encode.
fn array(items: &[&[u8]]) -> Vec<u8> {
    let mut out = Writer::default();
    out.byte(Tag::ARRAY);
    out.count(items.len());
    for item in items {
        out.raw(item);
    }
    out.finish()
}

/// The encoding of the `_id` the object `item` encodes holds when it is a string: two ids are
/// the same text exactly when their encodings are the same bytes.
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

/// The window `[at, at + cut)` of a sequence of `before` items that differs from one of `after`:
/// past their common prefix and before their common suffix.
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

/// A position as the wire carries it: an answer is bounded by Convex's value size, far below.
fn count(position: usize) -> u32 {
    u32::try_from(position).unwrap_or(u32::MAX)
}
