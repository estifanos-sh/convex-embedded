//! docs/spec/fields/kinds.yaml, Diff

use rustc_hash::FxHashMap;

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
    let phrases = Automaton::new(old).phrases(now);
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

/// docs/spec/fields/kinds.yaml, Diff
struct Automaton {
    len: Vec<usize>,
    link: Vec<Option<usize>>,
    first: Vec<usize>,
    next: Vec<FxHashMap<char, usize>>,
}

impl Automaton {
    fn new(text: &[char]) -> Self {
        let mut automaton = Self {
            len: vec![0],
            link: vec![None],
            first: vec![0],
            next: vec![FxHashMap::default()],
        };
        let mut last = 0;
        for (at, &ch) in text.iter().enumerate() {
            last = automaton.extend(last, ch, at);
        }
        automaton
    }

    fn state(&mut self, len: usize, link: Option<usize>, first: usize) -> usize {
        self.len.push(len);
        self.link.push(link);
        self.first.push(first);
        self.next.push(FxHashMap::default());
        self.len.len() - 1
    }

    fn step(&self, state: usize, ch: char) -> Option<usize> {
        self.next.get(state).and_then(|next| next.get(&ch)).copied()
    }

    fn extend(&mut self, last: usize, ch: char, at: usize) -> usize {
        let len = self.len.get(last).copied().unwrap_or_default();
        let cur = self.state(len + 1, None, at);
        let mut walk = Some(last);
        while let Some(p) = walk
            && self.step(p, ch).is_none()
        {
            if let Some(next) = self.next.get_mut(p) {
                next.insert(ch, cur);
            }
            walk = self.link.get(p).copied().flatten();
        }
        let link = match walk.map(|p| (p, self.step(p, ch))) {
            Some((p, Some(q))) => {
                let len = self.len.get(p).copied().unwrap_or_default() + 1;
                if self.len.get(q) == Some(&len) {
                    q
                } else {
                    let (link, first) = (
                        self.link.get(q).copied().flatten(),
                        self.first.get(q).copied().unwrap_or_default(),
                    );
                    let clone = self.state(len, link, first);
                    let moves = self.next.get(q).cloned().unwrap_or_default();
                    if let Some(next) = self.next.get_mut(clone) {
                        *next = moves;
                    }
                    let mut walk = Some(p);
                    while let Some(p) = walk
                        && self.step(p, ch) == Some(q)
                    {
                        if let Some(next) = self.next.get_mut(p) {
                            next.insert(ch, clone);
                        }
                        walk = self.link.get(p).copied().flatten();
                    }
                    if let Some(link) = self.link.get_mut(q) {
                        *link = Some(clone);
                    }
                    clone
                }
            }
            Some((_, None)) | None => 0,
        };
        if let Some(slot) = self.link.get_mut(cur) {
            *slot = Some(link);
        }
        cur
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn phrases(&self, written: &[char]) -> Vec<Phrase> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < written.len() {
            let (mut state, mut len) = (0, 0);
            while let Some(&ch) = written.get(at + len)
                && let Some(next) = self.step(state, ch)
            {
                state = next;
                len += 1;
            }
            if len == 0 {
                at += 1;
                continue;
            }
            let end = self.first.get(state).copied().unwrap_or_default() + 1;
            out.push(Phrase {
                at,
                base: end - len,
                len,
            });
            at += len;
        }
        out
    }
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
