//! Model A for one text field, end to end over the walker, to check that the paths a sequenced
//! field replays its events by agree: the deployment's `B` (rendered back from the writer's
//! branch, as `sequence/proto/push.ts` reads it) and its sequencing merge, each device's view
//! (`Branch::merge`, incremental, as `crates/proto`'s device holds it) against a fresh merge, and
//! each record's after-image rendered back at settlement against the text the device wrote.
//!
//! The deployment keeps one log per pushing writer as `push.ts`'s `Logs` does: every other
//! writer's entry its canonical ops in seq order, the writer's own entries as authored at their
//! bases, the pushed record last. A device keeps one log as `crates/proto` does: its own records
//! as authored, and every other writer's entry, appended as the feed answers, its canonical ops on
//! the canonical frontier; once nothing is pending it drops its events and stands on the canonical
//! text. It ranks concurrent insertions into one gap as the deployment does (`Ranked`): another
//! writer's event by its place in the log, an own pending record after every other, and an own
//! record the feed sequenced at the place the log stood at then. `--authored` ranks every event by
//! its place in the device's log instead, as the device did before, to show what that costs.
//!
//! `sequenced <first seed> <histories> [steps] [--authored]` runs 2–5 devices authoring (a
//! character or a run of up to ten, or a deletion), pushing their oldest record and reading the
//! feed at random, and prints the pushes that merged and came back Head (no handler here writes
//! otherwise than its device did, so every Head is a disagreement), and every mismatch.

use std::borrow::Cow;
use std::collections::{BTreeMap, VecDeque};
use std::process::ExitCode;

use sequence::{Branch, Entries, Event as Edit, Length, Log, Lv, Out, Run, Source, Walker};

struct Random(u64);

impl Random {
    const fn next(&mut self) -> u64 {
        let mut value = self.0;
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        self.0 = value;
        value
    }

    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next() % bound
        }
    }
}

fn fresh(log: &dyn Source<char>, root: &[char], version: &[Lv]) -> Vec<char> {
    let mut branch: Branch<Vec<char>> = Branch::rooted(
        root.to_vec(),
        Vec::new(),
        u32::try_from(root.len()).unwrap_or(0),
    );
    branch.merge(log, version);
    branch.content
}

fn diff(base: &[char], written: &[char]) -> Vec<Edit<char>> {
    let prefix = base.iter().zip(written).take_while(|(a, b)| a == b).count();
    let suffix = base[prefix..]
        .iter()
        .rev()
        .zip(written[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let removed = &base[prefix..base.len() - suffix];
    let inserted = &written[prefix..written.len() - suffix];
    let mut out = Vec::new();
    let pos = u32::try_from(prefix).unwrap_or(0);
    if !removed.is_empty() {
        out.push(Edit::Delete {
            pos,
            len: u32::try_from(removed.len()).unwrap_or(0),
            forward: true,
            content: removed.to_vec(),
        });
    }
    if !inserted.is_empty() {
        out.push(Edit::Insert {
            pos,
            content: inserted.to_vec(),
        });
    }
    out
}

fn append(log: &mut Log<char>, parents: &[Lv], edits: Vec<Edit<char>>) -> Option<Lv> {
    let mut parents = parents.to_vec();
    let mut last = None;
    for edit in edits {
        let len = edit.len();
        if len == 0 {
            continue;
        }
        let start = log.push(&parents, edit);
        parents = vec![start + len - 1];
        last = Some(start + len - 1);
    }
    last
}

/// The device's log and the place each of its own records ranks at, as `crates/proto`'s `Ranked`.
#[derive(Default)]
struct Ranked {
    log: Log<char>,
    /// Each own record's first event, its last, and its place: `Lv::MAX` while pending.
    own: BTreeMap<Lv, (Lv, Lv)>,
    authored: bool,
}

impl Source<char> for Ranked {
    fn entries(&self) -> &dyn Entries {
        self.log.entries()
    }

    fn run(&self, version: Lv) -> Cow<'_, Run<char>> {
        self.log.run(version)
    }

    fn rank(&self, version: Lv) -> (u32, Lv) {
        if self.authored {
            return (0, version);
        }
        let place = self
            .own
            .range(..=version)
            .next_back()
            .filter(|(_, (last, _))| version <= *last)
            .map_or(version, |(_, (_, place))| *place);
        (place, version)
    }
}

impl Ranked {
    fn author(&mut self, parents: &[Lv], edits: Vec<Edit<char>>) -> Option<Lv> {
        let first = self.log.graph().next();
        let last = append(&mut self.log, parents, edits)?;
        self.own.insert(first, (last, Lv::MAX));
        Some(last)
    }

    fn sequence(&mut self, last: Lv) {
        let next = self.log.graph().next();
        if let Some((_, (_, place))) = self.own.range_mut(..=last).next_back() {
            *place = next;
        }
    }
}

struct Record {
    writer: usize,
    counter: u64,
    base: u64,
    view: Vec<char>,
    written: Vec<char>,
    edits: Vec<Edit<char>>,
}

struct Canon {
    writer: usize,
    counter: u64,
    base: u64,
    head: bool,
    /// What the writer's branch replays: the record's edits as authored, at its base.
    authored: Vec<Edit<char>>,
    ops: Vec<Edit<char>>,
}

#[derive(Default)]
struct Deployment {
    entries: Vec<Canon>,
    texts: Vec<Vec<char>>,
    heads: u64,
    merges: u64,
    renders: u64,
    render_bad: u64,
}

/// One writer's branch as `push.ts`'s `Logs` reads it: every other writer's entry its canonical
/// ops on the frontier, the writer's own entries as authored at their bases.
struct Logs {
    log: Log<char>,
    after: Vec<Vec<Lv>>,
    own: Vec<(u64, Lv)>,
    frontier: Vec<Lv>,
}

impl Logs {
    fn version(&self, seq: u64) -> Vec<Lv> {
        let mut heads = self.after[usize::try_from(seq).unwrap_or(0)].clone();
        heads.extend(
            self.own
                .iter()
                .filter(|(at, _)| *at > seq)
                .map(|(_, last)| *last),
        );
        (&self.log as &dyn Source<char>)
            .history()
            .dominators(&heads)
    }
}

impl Deployment {
    fn logs(&self, writer: usize) -> Logs {
        let mut logs = Logs {
            log: Log::new(),
            after: vec![Vec::new()],
            own: Vec::new(),
            frontier: Vec::new(),
        };
        for (at, entry) in self.entries.iter().enumerate() {
            let seq = at as u64 + 1;
            let last = if entry.writer == writer && !entry.head {
                let parents = logs.version(entry.base);
                let last = append(&mut logs.log, &parents, entry.authored.clone());
                if let Some(last) = last {
                    logs.own.push((seq, last));
                }
                last
            } else {
                let parents = logs.frontier.clone();
                append(&mut logs.log, &parents, entry.ops.clone())
            };
            if let Some(last) = last {
                let mut both = logs.frontier.clone();
                both.push(last);
                logs.frontier = (&logs.log as &dyn Source<char>).history().dominators(&both);
            }
            logs.after.push(logs.frontier.clone());
        }
        logs
    }

    fn push(&mut self, record: Record) {
        let mut logs = self.logs(record.writer);
        let head_text = self.texts.last().cloned().unwrap_or_default();
        let version = logs.version(record.base);
        let rendered = Walker::render(
            &logs.log,
            &logs.frontier,
            &head_text,
            Length::Root(0),
            &version,
        )
        .unwrap_or_default();
        let b = fresh(&logs.log, &[], &version);
        self.renders += 1;
        if rendered != b {
            self.render_bad += 1;
        }
        let head = rendered != record.view;
        let authored = if head {
            self.heads += 1;
            diff(&rendered, &record.written)
        } else {
            self.merges += 1;
            record.edits
        };
        let mut content = head_text;
        let mut ops = Vec::new();
        if let Some(last) = append(&mut logs.log, &version, authored.clone()) {
            let mut outs = Vec::new();
            Walker::merge(
                &logs.log,
                &logs.frontier,
                Length::Root(0),
                &[last],
                &mut outs,
            );
            for out in outs {
                match out {
                    Out::Insert { pos, content: text } => {
                        content.splice(pos as usize..pos as usize, text.iter().copied());
                        ops.push(Edit::Insert { pos, content: text });
                    }
                    Out::Delete { pos, len } => {
                        let removed: Vec<char> =
                            content.drain(pos as usize..(pos + len) as usize).collect();
                        ops.push(Edit::Delete {
                            pos,
                            len,
                            forward: true,
                            content: removed,
                        });
                    }
                }
            }
        }
        self.texts.push(content);
        self.entries.push(Canon {
            writer: record.writer,
            counter: record.counter,
            base: record.base,
            head,
            authored,
            ops,
        });
    }

    fn text(&self, seq: u64) -> Vec<char> {
        if seq == 0 {
            return Vec::new();
        }
        self.texts[usize::try_from(seq - 1).unwrap_or(0)].clone()
    }
}

struct Device {
    me: usize,
    log: Ranked,
    root: Vec<char>,
    view: Branch<Vec<char>>,
    frontier: Vec<Lv>,
    seq: u64,
    counter: u64,
    pending: BTreeMap<u64, (Lv, Vec<char>)>,
    dirty: bool,
    outbox: VecDeque<Record>,
}

#[derive(Default)]
struct Tally {
    merges: u64,
    heads: u64,
    renders: u64,
    render_bad: u64,
    panics: u64,
    views: u64,
    view_bad: u64,
    images: u64,
    image_bad: u64,
    divergences: u64,
    first: Option<String>,
}

impl Device {
    fn new(me: usize, authored: bool) -> Self {
        Self {
            me,
            log: Ranked {
                authored,
                ..Ranked::default()
            },
            root: Vec::new(),
            view: Branch::new(Vec::new(), Vec::new()),
            frontier: Vec::new(),
            seq: 0,
            counter: 0,
            pending: BTreeMap::new(),
            dirty: false,
            outbox: VecDeque::new(),
        }
    }

    fn root_len(&self) -> u32 {
        u32::try_from(self.root.len()).unwrap_or(0)
    }

    fn check(&self, tally: &mut Tally, at: &str) {
        tally.views += 1;
        let fresh = fresh(&self.log, &self.root, &self.view.version);
        if fresh != self.view.content {
            tally.view_bad += 1;
            if tally.first.is_none() {
                tally.first = Some(format!(
                    "{at}: view {:?} fresh {:?}",
                    self.view.content.iter().collect::<String>(),
                    fresh.iter().collect::<String>()
                ));
            }
        }
    }

    fn author(&mut self, random: &mut Random, letter: &mut u32) {
        let mut written = self.view.content.clone();
        let len = written.len();
        let pos = usize::try_from(random.below(len as u64 + 1)).unwrap_or(0);
        if len > 0 && random.below(3) == 0 {
            let at = pos.min(len - 1);
            let n = usize::try_from(random.below(3) + 1)
                .unwrap_or(1)
                .min(len - at);
            written.drain(at..at + n);
        } else {
            let n = if random.below(4) == 0 {
                random.below(10) + 1
            } else {
                1
            };
            let text: Vec<char> = (0..n)
                .map(|_| {
                    *letter += 1;
                    char::from_u32(0x61 + *letter % 26).unwrap_or('?')
                })
                .collect();
            written.splice(pos..pos, text);
        }
        let edits = diff(&self.view.content, &written);
        let parents = self.view.version.clone();
        let Some(last) = self.log.author(&parents, edits.clone()) else {
            return;
        };
        let view = self.view.content.clone();
        self.view.merge(&self.log, &[last]);
        assert_eq!(self.view.content, written, "own edit");
        self.pending.insert(self.counter, (last, written.clone()));
        self.outbox.push_back(Record {
            writer: self.me,
            counter: self.counter,
            base: self.seq,
            view,
            written,
            edits,
        });
        self.counter += 1;
    }

    fn settle(&mut self, tally: &mut Tally, counter: u64) {
        let Some((last, written)) = self.pending.remove(&counter) else {
            return;
        };
        tally.images += 1;
        let image = Walker::render(
            &self.log,
            &self.view.version,
            &self.view.content,
            Length::Rooted {
                shown: self.view.content.len(),
                root: self.root_len(),
            },
            &[last],
        );
        if image.as_ref() != Some(&written) {
            tally.image_bad += 1;
            if tally.first.is_none() {
                tally.first = Some(format!(
                    "image {:?} written {:?}",
                    image.map(|i| i.iter().collect::<String>()),
                    written.iter().collect::<String>()
                ));
            }
        }
    }

    fn answer(&mut self, deployment: &Deployment, tally: &mut Tally, upto: u64) {
        while self.seq < upto {
            let entry = &deployment.entries[usize::try_from(self.seq).unwrap_or(0)];
            self.seq += 1;
            let mine = entry.writer == self.me && self.pending.contains_key(&entry.counter);
            if mine && !entry.head {
                let last = self.pending[&entry.counter].0;
                self.settle(tally, entry.counter);
                self.log.sequence(last);
                let mut both = self.frontier.clone();
                both.push(last);
                self.frontier = (&self.log.log as &dyn Source<char>)
                    .history()
                    .dominators(&both);
            } else {
                if mine {
                    self.settle(tally, entry.counter);
                    self.dirty = true;
                }
                if !self.pending.is_empty() {
                    self.dirty = true;
                }
                let parents = self.frontier.clone();
                if let Some(last) = append(&mut self.log.log, &parents, entry.ops.clone()) {
                    self.frontier = vec![last];
                    self.view.merge(&self.log, &[last]);
                }
            }
            self.check(tally, "answer");
            if self.pending.is_empty() {
                let canonical = deployment.text(self.seq);
                if self.dirty && canonical != self.view.content {
                    tally.divergences += 1;
                }
                self.log = Ranked {
                    authored: self.log.authored,
                    ..Ranked::default()
                };
                self.root.clone_from(&canonical);
                self.frontier = Vec::new();
                self.dirty = false;
                self.view = Branch::rooted(canonical, Vec::new(), self.root_len());
            }
        }
    }
}

fn run(seed: u64, steps: u32, writers: usize, authored: bool, tally: &mut Tally) {
    let mut random = Random(seed.max(1));
    let mut deployment = Deployment::default();
    let mut devices: Vec<Device> = (0..writers).map(|me| Device::new(me, authored)).collect();
    let mut letter = 0;
    for _ in 0..steps {
        let who = usize::try_from(random.below(writers as u64)).unwrap_or(0);
        match random.below(10) {
            0..=3 => devices[who].author(&mut random, &mut letter),
            4..=6 => {
                if let Some(record) = devices[who].outbox.pop_front() {
                    deployment.push(record);
                }
            }
            _ => {
                let device = &mut devices[who];
                let behind = deployment.entries.len() as u64 - device.seq;
                let upto = device.seq + random.below(behind + 1);
                device.answer(&deployment, tally, upto);
            }
        }
    }
    tally.heads += deployment.heads;
    tally.merges += deployment.merges;
    tally.renders += deployment.renders;
    tally.render_bad += deployment.render_bad;
}

fn main() -> ExitCode {
    let authored = std::env::args().any(|argument| argument == "--authored");
    let arguments: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|argument| argument.parse().ok())
        .collect();
    let first = arguments.first().copied().unwrap_or(1);
    let count = arguments.get(1).copied().unwrap_or(100);
    let steps = u32::try_from(arguments.get(2).copied().unwrap_or(300)).unwrap_or(300);
    let mut tally = Tally::default();
    // A device whose log parts from the canonical order can hand the walker a length its events
    // contradict; that is counted as one more disagreement, not a crash of the probe.
    std::panic::set_hook(Box::new(|_| {}));
    for seed in first..first + count {
        let writers = 2 + usize::try_from(seed % 4).unwrap_or(0);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run(seed, steps, writers, authored, &mut tally);
        }));
        if ran.is_err() {
            tally.panics += 1;
        }
    }
    let Tally {
        merges,
        heads,
        renders,
        render_bad,
        panics,
        views,
        view_bad,
        images,
        image_bad,
        divergences,
        first,
    } = tally;
    println!(
        "{count} histories: {merges} pushes merged, {heads} Head; B rendered against merged \
         {render_bad}/{renders} apart; views {view_bad}/{views} apart from a fresh merge; \
         after-images {image_bad}/{images} apart from the write; {divergences} drains apart \
         from canonical; {panics} histories panicked"
    );
    if let Some(first) = first {
        println!("first: {first}");
    }
    if heads + render_bad + view_bad + image_bad + divergences + panics == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
