//! The walker's order-independence probe: a merge is a function of the event set, so every path
//! that reaches one version shows one content, whatever order its replica learned the events in.
//!
//! `order <first seed> <histories> [events] [max writers]` generates concurrent histories (2 to
//! `max writers`, 8 by default; each over a snapshot's root of 0–5 items, writers often typing
//! into one gap, deleting, replacing, and merging each other's branches or everything at random)
//! and checks, at every step of every writer:
//!
//! - its incremental branch (`Branch::merge`, its own edits applied directly or merged, as a
//!   device's view holds them) against a fresh merge of its version into an empty branch;
//! - a render of that version from the log's heads (`Walker::render`) against the fresh merge;
//! - a render, from the writer's new edit, of the version it stood on;
//!
//! and, once every writer has merged everything, each writer's branch, a fresh merge, a
//! `checkout` (over an empty root), and fresh merges of the same events appended in four other
//! topological orders, ranked by their place in the first, against each other. It prints the
//! first failures and a summary line, and fails when any check did.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::process::ExitCode;

use sequence::{Branch, Entries, Event as Edit, Length, Log, Lv, Run, Source, Walker};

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

    fn pick(&mut self, bound: usize) -> usize {
        usize::try_from(self.below(bound as u64)).unwrap_or(0)
    }
}

/// A log in another topological order, ranking each event by its version in the original: the
/// same event set, learned in another order.
struct Permuted {
    log: Log<char>,
    /// Each event's version in the original log, by its version here.
    original: Vec<Lv>,
}

impl Source<char> for Permuted {
    fn entries(&self) -> &dyn Entries {
        self.log.entries()
    }

    fn run(&self, version: Lv) -> Cow<'_, Run<char>> {
        self.log.run(version)
    }

    fn rank(&self, version: Lv) -> (u32, Lv) {
        (0, self.original[version as usize])
    }
}

fn width(root: &[char]) -> u32 {
    u32::try_from(root.len()).unwrap_or(0)
}

fn text(content: &[char]) -> String {
    content.iter().collect()
}

fn fresh(log: &dyn Source<char>, root: &[char], version: &[Lv]) -> String {
    let mut branch: Branch<Vec<char>> = Branch::rooted(root.to_vec(), Vec::new(), width(root));
    branch.merge(log, version);
    text(&branch.content)
}

fn render(
    log: &dyn Source<char>,
    root: &[char],
    head: &[Lv],
    content: &[char],
    version: &[Lv],
) -> Option<String> {
    let length = Length::Rooted {
        shown: content.len(),
        root: width(root),
    };
    Walker::render(log, head, content, length, version).map(|chars| text(&chars))
}

/// The original log's events, one a run, appended in a random topological order.
fn permute(log: &Log<char>, random: &mut Random) -> Permuted {
    let next = log.graph().next();
    let source: &dyn Source<char> = log;
    let mut parents: Vec<Vec<Lv>> = Vec::with_capacity(next as usize);
    source.history().pieces(0, next, |from, to, first| {
        for version in from..to {
            parents.push(if version == from {
                first.to_vec()
            } else {
                vec![version - 1]
            });
        }
    });
    let edits: Vec<Edit<char>> = (0..next)
        .map(|version| {
            let run = log.run(version);
            let at = version - run.start;
            match &run.edit {
                Edit::Insert { pos, content } => Edit::Insert {
                    pos: pos + at,
                    content: vec![content[at as usize]],
                },
                Edit::Delete {
                    pos,
                    forward,
                    content,
                    ..
                } => Edit::Delete {
                    pos: if *forward { *pos } else { pos - at },
                    len: 1,
                    forward: true,
                    content: content.get(at as usize).map_or_else(Vec::new, |c| vec![*c]),
                },
            }
        })
        .collect();
    let mut children: Vec<Vec<Lv>> = vec![Vec::new(); next as usize];
    for version in 0..next {
        for parent in &parents[version as usize] {
            children[*parent as usize].push(version);
        }
    }
    let mut placed: Vec<Option<Lv>> = vec![None; next as usize];
    let mut ready: BTreeSet<Lv> = (0..next)
        .filter(|version| parents[*version as usize].is_empty())
        .collect();
    let mut out = Permuted {
        log: Log::new(),
        original: Vec::new(),
    };
    while !ready.is_empty() {
        let list: Vec<Lv> = ready.iter().copied().collect();
        let version = list[random.pick(list.len())];
        ready.remove(&version);
        let named: Vec<Lv> = parents[version as usize]
            .iter()
            .filter_map(|parent| placed[*parent as usize])
            .collect();
        placed[version as usize] = Some(out.log.push(&named, edits[version as usize].clone()));
        out.original.push(version);
        for child in &children[version as usize] {
            if parents[*child as usize]
                .iter()
                .all(|parent| placed[*parent as usize].is_some())
            {
                ready.insert(*child);
            }
        }
    }
    out
}

struct Writer {
    branch: Branch<Vec<char>>,
    cursor: u32,
}

/// A writer's next record: a deletion, an insertion of one to three characters (now and then up
/// to twelve), or both at one place, as a replacement authors them.
fn edits(
    writer: &mut Writer,
    random: &mut Random,
    letter: &mut usize,
) -> (Vec<Edit<char>>, Vec<char>) {
    let mut content = writer.branch.content.clone();
    let len = width(&content);
    let gap = match random.below(3) {
        0 => writer.cursor.min(len),
        1 => len,
        _ => u32::try_from(random.below(u64::from(len) + 1)).unwrap_or(0),
    };
    let shape = random.below(4);
    let mut out = Vec::new();
    if len > 0 && shape != 0 {
        let pos = gap.min(len - 1);
        let remove = u32::try_from(random.below(u64::from((len - pos).min(6))) + 1).unwrap_or(1);
        let removed: Vec<char> = content
            .drain(pos as usize..(pos + remove) as usize)
            .collect();
        writer.cursor = pos;
        out.push(Edit::Delete {
            pos,
            len: remove,
            forward: true,
            content: removed,
        });
    }
    if shape != 1 || len == 0 {
        let gap = gap.min(width(&content));
        let count = if random.below(4) == 0 {
            random.below(12) + 1
        } else {
            random.below(3) + 1
        };
        let inserted: Vec<char> = (0..count)
            .map(|_| {
                *letter += 1;
                char::from(b'a' + u8::try_from(*letter % 26).unwrap_or(0))
            })
            .collect();
        content.splice(gap as usize..gap as usize, inserted.iter().copied());
        writer.cursor = gap + u32::try_from(count).unwrap_or(0);
        out.push(Edit::Insert {
            pos: gap,
            content: inserted,
        });
    }
    (out, content)
}

/// One history: how many checks passed, or its first failure.
fn history(seed: u64, events: u32, writers: usize) -> Result<u32, String> {
    let mut random = Random(seed.max(1));
    let root: Vec<char> = "ABCDE".chars().take(random.pick(6)).collect();
    let mut log: Log<char> = Log::new();
    let mut team: Vec<Writer> = (0..writers)
        .map(|_| Writer {
            branch: Branch::rooted(root.clone(), Vec::new(), width(&root)),
            cursor: 0,
        })
        .collect();
    let mut letter = 0;
    let mut checks = 0u32;
    let mut step = 0u32;
    let mut check = |held: Option<String>, expected: &str, what: &str, step: u32| {
        checks += 1;
        if held.as_deref() == Some(expected) {
            Ok(())
        } else {
            Err(format!(
                "seed {seed} step {step}: {what} {held:?}, fresh {expected:?}"
            ))
        }
    };
    while log.graph().next() < events {
        step += 1;
        let who = random.pick(writers);
        match random.below(6) {
            0 | 1 => {
                let heads = log.graph().heads().to_vec();
                team[who].branch.merge(&log, &heads);
            }
            2 => {
                let other = random.pick(writers);
                let version = team[other].branch.version.clone();
                team[who].branch.merge(&log, &version);
            }
            _ => {}
        }
        let version = team[who].branch.version.clone();
        let expected = fresh(&log, &root, &version);
        check(
            Some(text(&team[who].branch.content)),
            &expected,
            "incremental",
            step,
        )?;
        let heads = log.graph().heads().to_vec();
        let head: Vec<char> = fresh(&log, &root, &heads).chars().collect();
        let rendered = render(&log, &root, &heads, &head, &version);
        check(rendered, &expected, "render from the heads", step)?;
        let (authored, written) = edits(&mut team[who], &mut random, &mut letter);
        let mut parents = version.clone();
        for edit in authored {
            let len = edit.len();
            let start = log.push(&parents, edit);
            parents = vec![start + len - 1];
        }
        let writer = &mut team[who];
        if random.below(2) == 0 {
            writer.branch.content.clone_from(&written);
            writer.branch.version.clone_from(&parents);
        } else {
            writer.branch.merge(&log, &parents);
        }
        check(
            Some(text(&writer.branch.content)),
            &text(&written),
            "own edit",
            step,
        )?;
        let rendered = render(&log, &root, &parents, &written, &version);
        check(rendered, &expected, "render back from the edit", step)?;
    }
    let heads = log.graph().heads().to_vec();
    let whole = fresh(&log, &root, &heads);
    if root.is_empty() {
        let mut outs = Vec::new();
        let checkout: Branch<Vec<char>> = Branch::checkout(&log, Vec::new(), &mut outs);
        check(Some(text(&checkout.content)), &whole, "checkout", step)?;
    }
    for writer in &mut team {
        writer.branch.merge(&log, &heads);
        check(
            Some(text(&writer.branch.content)),
            &whole,
            "every writer merged",
            step,
        )?;
    }
    for _ in 0..4 {
        let permuted = permute(&log, &mut random);
        let heads = permuted.log.graph().heads().to_vec();
        let again = fresh(&permuted, &root, &heads);
        check(Some(again), &whole, "another order", step)?;
    }
    Ok(checks)
}

fn main() -> ExitCode {
    let arguments: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|argument| argument.parse().ok())
        .collect();
    let first = arguments.first().copied().unwrap_or(1);
    let count = arguments.get(1).copied().unwrap_or(1000);
    let events = u32::try_from(arguments.get(2).copied().unwrap_or(120)).unwrap_or(120);
    let most = usize::try_from(arguments.get(3).copied().unwrap_or(8).max(2)).unwrap_or(8);
    let mut failed = 0u64;
    let mut checks = 0u64;
    for seed in first..first + count {
        let writers = 2 + usize::try_from(seed).unwrap_or(0) % (most - 1);
        match history(seed, events, writers) {
            Ok(done) => checks += u64::from(done),
            Err(failure) => {
                failed += 1;
                if failed <= 5 {
                    println!("{failure}");
                }
            }
        }
    }
    println!("{count} histories, {checks} checks passed, {failed} failed");
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
