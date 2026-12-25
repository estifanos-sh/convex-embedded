//! docs/spec/fields/kinds.yaml, Diff

/// docs/spec/fields/kinds.yaml, Diff
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    pub from: usize,
    pub to: usize,
    pub at: usize,
    pub len: usize,
}

impl Window {
    #[must_use]
    pub const fn end(&self) -> usize {
        self.at + self.len
    }
}

/// docs/spec/fields/kinds.yaml, Diff
#[derive(Clone, Debug)]
pub struct Windows<T> {
    pub old: usize,
    pub new: usize,
    pub cuts: Vec<(Window, T)>,
}

/// docs/spec/fields/kinds.yaml, Diff
pub enum Piece<'a, T> {
    Kept { from: usize, to: usize },
    Inserted { cut: &'a T, off: usize, len: usize },
}

impl<T> Windows<T> {
    /// docs/spec/fields/kinds.yaml, Diff
    pub fn kept(&self, from: usize, to: usize, out: &mut dyn FnMut(usize, usize)) {
        let mut at = self.cuts.partition_point(|(window, _)| window.to <= from);
        let (mut base, mut shown) = self.start(at);
        while base < to {
            let end = self
                .cuts
                .get(at)
                .map_or(self.old, |(window, _)| window.from);
            let (lo, hi) = (from.max(base), to.min(end));
            if lo < hi {
                out(lo - base + shown, hi - base + shown);
            }
            let Some((window, _)) = self.cuts.get(at) else {
                break;
            };
            (base, shown) = (window.to, window.end());
            at += 1;
        }
    }

    /// docs/spec/fields/kinds.yaml, Diff
    pub fn shown(&self, from: usize, to: usize, out: &mut dyn FnMut(Piece<'_, T>)) {
        let mut at = self
            .cuts
            .partition_point(|(window, _)| window.end() <= from);
        let (mut base, mut shown) = self.start(at);
        while shown < to {
            let cut = self.cuts.get(at);
            let end = cut.map_or(self.new, |(window, _)| window.at);
            let (lo, hi) = (from.max(shown), to.min(end));
            if lo < hi {
                out(Piece::Kept {
                    from: lo - shown + base,
                    to: hi - shown + base,
                });
            }
            let Some((window, cut)) = cut else {
                break;
            };
            let (lo, hi) = (from.max(window.at), to.min(window.end()));
            if lo < hi {
                out(Piece::Inserted {
                    cut,
                    off: lo - window.at,
                    len: hi - lo,
                });
            }
            (base, shown) = (window.to, window.end());
            at += 1;
        }
    }

    fn start(&self, at: usize) -> (usize, usize) {
        at.checked_sub(1)
            .and_then(|before| self.cuts.get(before))
            .map_or((0, 0), |(window, _)| (window.to, window.end()))
    }
}

/// docs/spec/fields/kinds.yaml, Diff
#[must_use]
pub fn windows(base: &[char], written: &[char]) -> Vec<Window> {
    let (n, m) = (base.len(), written.len());
    let (prefix, suffix) = trim(base, written);
    let (old, now) = (
        base.get(prefix..n - suffix).unwrap_or_default(),
        written.get(prefix..m - suffix).unwrap_or_default(),
    );
    if old.is_empty() || now.is_empty() {
        if old.is_empty() && now.is_empty() {
            return Vec::new();
        }
        return vec![Window {
            from: prefix,
            to: n - suffix,
            at: prefix,
            len: now.len(),
        }];
    }
    let phrases = Suffixes::new(old).phrases(now);
    let mut out = Vec::new();
    let (mut was, mut is) = (0, 0);
    let ends = [Phrase {
        at: now.len(),
        base: old.len(),
        len: 0,
    }];
    for phrase in chain(&phrases, old.len()).iter().chain(&ends) {
        let gap = (
            old.get(was..phrase.base).unwrap_or_default(),
            now.get(is..phrase.at).unwrap_or_default(),
        );
        let (head, tail) = trim(gap.0, gap.1);
        if head + tail < gap.0.len().max(gap.1.len()) {
            out.push(Window {
                from: prefix + was + head,
                to: prefix + phrase.base - tail,
                at: prefix + is + head,
                len: gap.1.len() - head - tail,
            });
        }
        was = phrase.base + phrase.len;
        is = phrase.at + phrase.len;
    }
    out
}

/// docs/spec/fields/kinds.yaml, Diff; docs/spec/principles.yaml, Cost
#[must_use]
pub fn streamed<'b>(
    base: &dyn Fn() -> Box<dyn Iterator<Item = char> + 'b>,
    written: &str,
) -> (Vec<Window>, usize, usize) {
    let (n, m) = (base().count(), written.chars().count());
    let prefix = base()
        .zip(written.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let most = n.min(m) - prefix;
    let suffix = base()
        .skip(n - most)
        .zip(written.chars().skip(m - most))
        .fold(0, |run, (a, b)| if a == b { run + 1 } else { 0 });
    let old: Vec<char> = base().skip(prefix).take(n - prefix - suffix).collect();
    let now: Vec<char> = written
        .chars()
        .skip(prefix)
        .take(m - prefix - suffix)
        .collect();
    let cuts = windows(&old, &now)
        .into_iter()
        .map(|window| Window {
            from: window.from + prefix,
            to: window.to + prefix,
            at: window.at + prefix,
            len: window.len,
        })
        .collect();
    (cuts, n, m)
}

/// docs/spec/fields/kinds.yaml, Diff
#[must_use]
pub fn texts<'w>(written: &'w str, cuts: &[Window]) -> Vec<&'w str> {
    let mut offsets = written
        .char_indices()
        .map(|(byte, _)| byte)
        .chain(std::iter::once(written.len()));
    let (mut at, mut byte) = (0, offsets.next().unwrap_or(written.len()));
    let mut seek = |to: usize| {
        while at < to {
            byte = offsets.next().unwrap_or(written.len());
            at += 1;
        }
        byte
    };
    cuts.iter()
        .map(|window| {
            let start = seek(window.at);
            let end = seek(window.end());
            written.get(start..end).unwrap_or_default()
        })
        .collect()
}

fn trim(base: &[char], written: &[char]) -> (usize, usize) {
    let prefix = base.iter().zip(written).take_while(|(a, b)| a == b).count();
    let most = base.len().min(written.len()) - prefix;
    let suffix = base
        .iter()
        .rev()
        .zip(written.iter().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    (prefix, suffix)
}

#[derive(Clone, Copy)]
struct Phrase {
    at: usize,
    base: usize,
    len: usize,
}

/// docs/spec/fields/kinds.yaml, Diff; docs/spec/runtime/limits/fields.yaml, Fits
struct Suffixes<'a> {
    text: &'a [char],
    least: Vec<u32>,
}

impl<'a> Suffixes<'a> {
    fn new(text: &'a [char]) -> Self {
        let mut least = vec![0; text.len()];
        least.extend(sorted(text));
        for at in (1..text.len()).rev() {
            let under = least.get(2 * at).min(least.get(2 * at + 1)).copied();
            if let Some(slot) = least.get_mut(at) {
                *slot = under.unwrap_or_default();
            }
        }
        Self { text, least }
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn phrases(&self, written: &[char]) -> Vec<Phrase> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < written.len() {
            let Some((len, base)) = self.longest(written.get(at..).unwrap_or_default()) else {
                at += 1;
                continue;
            };
            out.push(Phrase { at, base, len });
            at += len;
        }
        out
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn longest(&self, written: &[char]) -> Option<(usize, usize)> {
        let order = self.least.get(self.text.len()..).unwrap_or_default();
        let (mut low, mut high, mut len) = (0, order.len(), 0);
        while let Some(&ch) = written.get(len) {
            let within = order.get(low..high).unwrap_or_default();
            let held = |start: &u32| self.text.get(*start as usize + len).copied();
            let from = within.partition_point(|start| held(start) < Some(ch));
            let to = within.partition_point(|start| held(start) <= Some(ch));
            if from == to {
                break;
            }
            (low, high, len) = (low + from, low + to, len + 1);
        }
        (len > 0).then(|| (len, self.first(low, high)))
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn first(&self, low: usize, high: usize) -> usize {
        let (mut low, mut high) = (low + self.text.len(), high + self.text.len());
        let mut first = u32::MAX;
        let held = |at: usize| self.least.get(at).copied().unwrap_or(u32::MAX);
        while low < high {
            if low % 2 == 1 {
                first = first.min(held(low));
                low += 1;
            }
            if high % 2 == 1 {
                high -= 1;
                first = first.min(held(high));
            }
            (low, high) = (low / 2, high / 2);
        }
        first as usize
    }
}

/// docs/spec/fields/kinds.yaml, Diff; docs/spec/principles.yaml, Cost
fn sorted(text: &[char]) -> Vec<u32> {
    let len = u32::try_from(text.len()).unwrap_or(u32::MAX);
    let mut order: Vec<u32> = (0..len).collect();
    order.sort_unstable_by_key(|&at| text.get(at as usize));
    let mut rank = vec![0; text.len()];
    let mut next = vec![0; text.len()];
    let mut classes = ranked(&order, &mut rank, |at| text.get(at));
    let mut tally = vec![0_u32; text.len()];
    let mut span = 1;
    while classes < len {
        next.clear();
        next.extend(len - span..len);
        next.extend(order.iter().filter_map(|&at| at.checked_sub(span)));
        tally.fill(0);
        for &held in &rank {
            if let Some(slot) = tally.get_mut(held as usize) {
                *slot += 1;
            }
        }
        let mut sum = 0;
        for slot in &mut tally {
            sum += *slot;
            *slot = sum;
        }
        for &at in next.iter().rev() {
            let held = rank.get(at as usize).copied().unwrap_or_default();
            if let Some(slot) = tally.get_mut(held as usize) {
                *slot -= 1;
                if let Some(place) = order.get_mut(*slot as usize) {
                    *place = at;
                }
            }
        }
        classes = ranked(&order, &mut next, |at| {
            (rank.get(at), rank.get(at + span as usize))
        });
        std::mem::swap(&mut rank, &mut next);
        span *= 2;
    }
    order
}

fn ranked<K: PartialEq>(order: &[u32], ranks: &mut [u32], key: impl Fn(usize) -> K) -> u32 {
    let mut classes = 0;
    let mut last = None;
    for &at in order {
        let key = Some(key(at as usize));
        if last != key {
            classes += 1;
            last = key;
        }
        if let Some(rank) = ranks.get_mut(at as usize) {
            *rank = classes - 1;
        }
    }
    classes
}

/// docs/spec/fields/kinds.yaml, Diff
fn chain(phrases: &[Phrase], old: usize) -> Vec<Phrase> {
    let better = |a: (usize, usize), b: (usize, usize)| a.0 > b.0 || (a.0 == b.0 && a.1 < b.1);
    let mut tree = vec![(0, 0); old + 1];
    let mut best = Vec::with_capacity(phrases.len());
    let mut top = (0, 0);
    for (index, phrase) in phrases.iter().enumerate() {
        let mut found = (0, 0);
        let mut at = phrase.base;
        while at > 0 {
            if let Some(&held) = tree.get(at)
                && better(held, found)
            {
                found = held;
            }
            at &= at - 1;
        }
        let here = (found.0 + phrase.len, index + 1);
        best.push(found.1);
        if better(here, top) {
            top = here;
        }
        let mut at = phrase.base + phrase.len;
        while at <= old {
            if let Some(slot) = tree.get_mut(at)
                && better(here, *slot)
            {
                *slot = here;
            }
            at += at.isolate_lowest_one();
        }
    }
    let mut out = Vec::new();
    let mut at = top.1;
    while let Some(index) = at.checked_sub(1) {
        if let Some(&phrase) = phrases.get(index) {
            out.push(phrase);
        }
        at = best.get(index).copied().unwrap_or_default();
    }
    out.reverse();
    out
}
