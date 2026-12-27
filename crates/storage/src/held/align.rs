//! docs/spec/fields/held.yaml, Aligned

/// docs/spec/fields/held.yaml, Aligned
#[derive(Default)]
pub(super) struct Snakes {
    forward: Vec<isize>,
    backward: Vec<isize>,
    pub(super) counted: Counted,
}

#[derive(Default)]
pub(super) struct Counted {
    pub(super) aligned: u64,
    pub(super) keyed: u64,
    pub(super) span: u64,
    pub(super) edits: u64,
    pub(super) steps: u64,
}

impl Counted {
    pub(super) fn add(&self, folds: &mut crate::held::Folds) {
        folds.aligned += self.aligned;
        folds.keyed += self.keyed;
        folds.span += self.span;
        folds.edits += self.edits;
        folds.steps += self.steps;
    }
}

impl Snakes {
    /// docs/spec/fields/held.yaml, Aligned
    pub(super) fn align(
        &mut self,
        (ours, mine): (&[u32], usize),
        (theirs, landed): (&[u32], usize),
        matched: &mut Vec<(usize, usize, usize)>,
    ) {
        let whole = ours.len() + theirs.len();
        let mut kept = 0;
        let mut pending = vec![(0, ours.len(), 0, theirs.len())];
        while let Some((mut lo, mut hi, mut from, mut to)) = pending.pop() {
            let same =
                |at: usize, by: usize| ours.get(at).is_some() && ours.get(at) == theirs.get(by);
            let head = (0..(hi - lo).min(to - from))
                .take_while(|i| same(lo + i, from + i))
                .count();
            kept += head;
            if head > 0 {
                matched.push((mine + lo, landed + from, head));
                (lo, from) = (lo + head, from + head);
            }
            let tail = (0..(hi - lo).min(to - from))
                .take_while(|i| same(hi - 1 - i, to - 1 - i))
                .count();
            kept += tail;
            if tail > 0 {
                matched.push((mine + hi - tail, landed + to - tail, tail));
                (hi, to) = (hi - tail, to - tail);
            }
            if lo == hi || from == to {
                continue;
            }
            let Some((across, down)) = self.split(
                ours.get(lo..hi).unwrap_or_default(),
                theirs.get(from..to).unwrap_or_default(),
            ) else {
                continue;
            };
            pending.push((lo, lo + across, from, from + down));
            pending.push((lo + across, hi, from + down, to));
        }
        self.counted.span += whole as u64;
        self.counted.edits += (whole - 2 * kept) as u64;
    }

    fn split(&mut self, ours: &[u32], theirs: &[u32]) -> Option<(usize, usize)> {
        let (wide, tall) = (ours.len().cast_signed(), theirs.len().cast_signed());
        let most = (wide + tall + 1) / 2;
        let width = (2 * most).cast_unsigned();
        let delta = wide - tall;
        let front = delta % 2 != 0;
        self.forward.clear();
        self.forward.resize(width, -1);
        self.backward.clear();
        self.backward.resize(width, -1);
        let at = |v: &[isize], k: isize| v.get((most + k).cast_unsigned()).copied().unwrap_or(-1);
        let set = |v: &mut [isize], k: isize, x: isize| {
            if let Some(slot) = v.get_mut((most + k).cast_unsigned()) {
                *slot = x;
            }
        };
        let char_of = |chars: &[u32], at: isize| chars.get(at.cast_unsigned()).copied();
        let next = |v: &[isize], k: isize, step: isize| {
            if k == -step || (k != step && at(v, k - 1) < at(v, k + 1)) {
                at(v, k + 1)
            } else {
                at(v, k - 1) + 1
            }
        };
        set(&mut self.forward, 1, 0);
        set(&mut self.backward, 1, 0);
        let (mut start, mut end, mut back_start, mut back_end) = (0, 0, 0, 0);
        for step in 0..most {
            let mut diagonal = -step + start;
            while diagonal <= step - end {
                self.counted.steps += 1;
                let mut across = next(&self.forward, diagonal, step);
                let mut down = across - diagonal;
                while across < wide && down < tall && char_of(ours, across) == char_of(theirs, down)
                {
                    (across, down) = (across + 1, down + 1);
                }
                set(&mut self.forward, diagonal, across);
                if across > wide {
                    end += 2;
                } else if down > tall {
                    start += 2;
                } else if front {
                    let reached = at(&self.backward, delta - diagonal);
                    if reached != -1 && across >= wide - reached {
                        return inside((across, down), (wide, tall));
                    }
                }
                diagonal += 2;
            }
            let mut diagonal = -step + back_start;
            while diagonal <= step - back_end {
                self.counted.steps += 1;
                let mut across = next(&self.backward, diagonal, step);
                let mut down = across - diagonal;
                while across < wide
                    && down < tall
                    && char_of(ours, wide - across - 1) == char_of(theirs, tall - down - 1)
                {
                    (across, down) = (across + 1, down + 1);
                }
                set(&mut self.backward, diagonal, across);
                if across > wide {
                    back_end += 2;
                } else if down > tall {
                    back_start += 2;
                } else if !front {
                    let ahead = at(&self.forward, delta - diagonal);
                    if ahead != -1 && ahead >= wide - across {
                        return inside((ahead, ahead - (delta - diagonal)), (wide, tall));
                    }
                }
                diagonal += 2;
            }
        }
        None
    }
}

fn inside((across, down): (isize, isize), (wide, tall): (isize, isize)) -> Option<(usize, usize)> {
    let whole = (across <= 0 && down <= 0) || (across >= wide && down >= tall);
    let within = across >= 0 && down >= 0 && across <= wide && down <= tall;
    (!whole && within).then(|| (across.cast_unsigned(), down.cast_unsigned()))
}
