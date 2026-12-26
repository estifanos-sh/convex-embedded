//! docs/spec/fields/kinds.yaml, Diff

use std::collections::{BTreeMap, BTreeSet};

use value::Value;

use crate::error::Error;
use crate::op::Change;
use crate::schema::Kind;
use crate::values::Values;
use crate::windows::{Windows, streamed, texts};

/// docs/spec/fields/kinds.yaml, Diff
fn cut<'b>(
    base: &dyn Fn() -> Box<dyn Iterator<Item = char> + 'b>,
    written: &str,
    change: &mut dyn FnMut(Change),
) -> Windows<u64> {
    let (windows, old, new) = streamed(base, written);
    let inserted = texts(written, &windows);
    let rank = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    let (mut cuts, mut minted) = (Vec::new(), 0);
    for (window, text) in windows.into_iter().zip(inserted) {
        if window.to > window.from {
            change(Change::Delete {
                rank: rank(window.at),
                len: rank(window.to - window.from),
            });
        }
        if window.len > 0 {
            change(Change::Insert {
                rank: rank(window.at),
                text: text.to_owned(),
            });
        }
        let first = minted;
        minted += window.len as u64;
        cuts.push((window, first));
    }
    Windows { old, new, cuts }
}

type Marked<'v> = (usize, usize, &'v str, Option<Value>);

#[derive(Default)]
struct Paint(BTreeMap<usize, (usize, Value)>);

impl Paint {
    fn paint(&mut self, from: usize, to: usize, value: &Value) {
        if from >= to {
            return;
        }
        let mut hit: Vec<usize> = self
            .0
            .range(..from)
            .next_back()
            .filter(|(_, (end, _))| *end > from)
            .map(|(start, _)| *start)
            .into_iter()
            .collect();
        hit.extend(self.0.range(from..to).map(|(start, _)| *start));
        for start in hit {
            if let Some((end, held)) = self.0.remove(&start) {
                if start < from {
                    self.0.insert(start, (from, held.clone()));
                }
                if end > to {
                    self.0.insert(to, (end, held));
                }
            }
        }
        self.0.insert(from, (to, value.clone()));
    }

    fn at(&self, at: usize) -> Option<&Value> {
        self.0
            .range(..=at)
            .next_back()
            .filter(|(_, (end, _))| *end > at)
            .map(|(_, (_, value))| value)
    }
}

/// docs/spec/fields/kinds.yaml, Diff
pub(crate) fn prose(
    kind: &Kind,
    base: &Value,
    written: &Value,
    change: &mut dyn FnMut(Change),
) -> Result<(), Error> {
    if matches!(kind, Kind::Text) {
        let held = Values::text(base);
        cut(&|| Box::new(held.chars()), Values::text(written), change);
        return Ok(());
    }
    if !matches!(written, Value::Object(_)) {
        return Err(unrich());
    }
    let old = text_of(base);
    let cut = cut(&|| Box::new(old.chars()), text_of(written), change);
    let mut held = Vec::new();
    for mark in marks(base) {
        let at = |key| index(Values::get(mark, key)).map(|at| at as u64);
        let key = Values::text(Values::get(mark, "key").unwrap_or(&Value::Null)).to_owned();
        let value = Values::get(mark, "value").cloned().unwrap_or(Value::Null);
        held.push((at("from")?, at("to")?, key, value));
    }
    let rank = |at: usize| u32::try_from(at).unwrap_or(u32::MAX);
    for (from, to, key, value) in marked(&cut, &held, written)? {
        change(Change::Mark {
            from: rank(from),
            to: rank(to),
            key: key.to_owned(),
            value,
            covers: Vec::new(),
        });
    }
    Ok(())
}

/// docs/spec/fields/kinds.yaml, Diff
fn marked<'v>(
    cut: &Windows<u64>,
    held: &'v [crate::marks::Rendered],
    written: &'v Value,
) -> Result<Vec<Marked<'v>>, Error> {
    let new = cut.new;
    let mut shown: BTreeMap<&str, Paint> = BTreeMap::new();
    for (from, to, key, value) in held {
        let at = |rank: u64| usize::try_from(rank).unwrap_or(usize::MAX);
        let paint = shown.entry(key.as_str()).or_default();
        cut.kept(at(*from), at(*to), &mut |from, to| {
            paint.paint(from, to, value);
        });
    }
    let mut wanted: BTreeMap<&str, Paint> = BTreeMap::new();
    for mark in marks(written) {
        let from = index(Values::get(mark, "from"))?;
        let to = index(Values::get(mark, "to"))?.min(new);
        let key = Values::text(Values::get(mark, "key").unwrap_or(&Value::Null));
        let value = Values::get(mark, "value").cloned().unwrap_or(Value::Null);
        wanted.entry(key).or_default().paint(from, to, &value);
    }
    let none = Paint::default();
    let keys: BTreeSet<&str> = shown.keys().chain(wanted.keys()).copied().collect();
    let same = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
        (Some(a), Some(b)) => Values::same(a, b),
        (a, b) => a.is_none() && b.is_none(),
    };
    let mut out = Vec::new();
    for key in keys {
        let (has, want) = (
            shown.get(key).unwrap_or(&none),
            wanted.get(key).unwrap_or(&none),
        );
        let mut cuts: BTreeSet<usize> = BTreeSet::from([0, new]);
        for (from, (to, _)) in has.0.iter().chain(&want.0) {
            cuts.insert((*from).min(new));
            cuts.insert((*to).min(new));
        }
        let mut run: Option<(usize, usize, Option<&Value>)> = None;
        let mut flush = |run: &mut Option<(usize, usize, Option<&Value>)>| {
            if let Some((from, to, value)) = run.take() {
                out.push((from, to, key, value.cloned()));
            }
        };
        let cuts: Vec<usize> = cuts.into_iter().collect();
        for &[from, to] in cuts.array_windows() {
            let wants = want.at(from);
            if same(wants, has.at(from)) {
                flush(&mut run);
                continue;
            }
            match &mut run {
                Some((_, end, value)) if same(*value, wants) => *end = to,
                _ => {
                    flush(&mut run);
                    run = Some((from, to, wants));
                }
            }
        }
        flush(&mut run);
    }
    Ok(out)
}

fn text_of(value: &Value) -> &str {
    Values::text(Values::get(value, "text").unwrap_or(&Value::Null))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrich() -> Error {
    Error::invalid("a rich text's value is { text, marks }")
}

fn marks(value: &Value) -> &[Value] {
    Values::get(value, "marks").map_or(&[][..], Values::items)
}

fn index(value: Option<&Value>) -> Result<usize, Error> {
    match value {
        Some(Value::Float64(number))
            if *number >= 0.0 && number.fract() == 0.0 && *number < 4_294_967_296.0 =>
        {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "docs/spec/fields/kinds.yaml, Rich"
            )]
            Ok(*number as usize)
        }
        _ => Err(Error::invalid(
            "a mark's from and to are character offsets: nonnegative integers",
        )),
    }
}
