//! `scrolled <notes pack> <socket.mjs> [dir]`: the notes list scrolled to its end, as the web
//! demo's space list reads it (`demos/notes/web/src/space-list.tsx`): `pages:list` and
//! `pages:edits` a page of 64 at a time, every page loaded held, as `usePaginatedQuery` holds them
//! (docs/spec/queries/pagination.yaml).
//!
//! The deployment seeds one space of `n` top-level pages through `samples:filled`, and Alice's
//! device loads the next page of both lists until both are done. Each step counts the core's
//! watch runs, its store operations and the deployment's pull runs, index ranges, point reads and
//! documents read. Gated (Principle 8): at every size the mean step of the last ten costs no more
//! than twice the mean of the first ten, and at 10n a step's mean costs no more than twice its
//! mean at n: a step's cost is the page it loads, never the pages loaded before it or the space.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::followed::{alone, seeded};
use super::{World, object, request};

const SIZES: [usize; 2] = [10_000, 100_000];
const PAGE: f64 = 64.0;
const LISTS: [&str; 2] = ["pages:list", "pages:edits"];
/// The first watch; step `k` holds list `i` as `WATCHES + 2k + i`.
const WATCHES: u32 = 1000;
/// The steps averaged at each end of the scroll.
const ENDS: usize = 10;
/// The least a red count grows by, so one more document is not red.
const SLACK: f64 = 2.0;
const COUNTS: [&str; 6] = [
    "watch runs",
    "store ops",
    "pull runs",
    "ranges",
    "gets",
    "read",
];

type Step = [u64; 6];

/// The deployment's pull counts so far, summed over every kind.
fn pulled(world: &mut World) -> Result<[u64; 4], String> {
    let all = world.socket.kinds()?;
    let mut sum = [0; 4];
    for kind in all.as_object().into_iter().flatten().map(|(_, kind)| kind) {
        for (at, key) in ["runs", "ranges", "gets", "read"].into_iter().enumerate() {
            if let Some(slot) = sum.get_mut(at) {
                *slot += kind[key].as_u64().unwrap_or(0);
            }
        }
    }
    Ok(sum)
}

fn counted(world: &mut World) -> Result<Step, String> {
    let [runs, ranges, gets, read] = pulled(world)?;
    let peer = world.peers.first().ok_or("no device")?;
    Ok([
        peer.driven.core.watch_runs(),
        peer.driven.core.store_operations(),
        runs,
        ranges,
        gets,
        read,
    ])
}

/// The last page the core published for `watch` among its publications from `from` on.
fn answered(world: &World, from: usize, watch: u32) -> Option<Value> {
    world
        .peers
        .first()?
        .driven
        .published
        .as_ref()?
        .get(from..)?
        .iter()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

/// Each step's counts over a space of `n` pages, and the rows both lists loaded.
fn scrolled(
    pack: &str,
    program: &str,
    dir: &Path,
    n: usize,
) -> Result<(Vec<Step>, [u64; 2]), String> {
    let mut world = alone(pack, program, &dir.join(format!("scrolled-{n}")))?;
    let (space, _) = seeded(&mut world, n)?;
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    let mut cursors = [Some(Value::Null), Some(Value::Null)];
    let mut loaded = [0; 2];
    let mut steps = Vec::new();
    for step in 0u32.. {
        if cursors.iter().all(Option::is_none) {
            break;
        }
        let before = counted(&mut world)?;
        let peer = world.peers.first_mut().ok_or("no device")?;
        let provider = peer.provider;
        let from = peer.driven.published.as_ref().map_or(0, Vec::len);
        let mut watches = Vec::new();
        for (at, name) in (0u32..).zip(LISTS) {
            let Some(Some(cursor)) = cursors.get(at as usize) else {
                continue;
            };
            let opts = object(&[
                ("numItems", Value::Float64(PAGE)),
                ("cursor", cursor.clone()),
            ]);
            watches.push(CoreInput::Watch {
                watch: WATCHES + 2 * step + at,
                provider,
                request: request(
                    CallKind::Query,
                    name,
                    &object(&[("space", space.clone()), ("paginationOpts", opts)]),
                ),
                hosted: true,
            });
        }
        peer.driven.drive(watches)?;
        world.settle()?;
        let after = counted(&mut world)?;
        let mut spent = [0; 6];
        for ((slot, to), from) in spent.iter_mut().zip(after).zip(before) {
            *slot = to.saturating_sub(from);
        }
        steps.push(spent);
        for (at, cursor) in (0u32..).zip(cursors.iter_mut()) {
            if cursor.is_none() {
                continue;
            }
            let page = answered(&world, from, WATCHES + 2 * step + at)
                .ok_or_else(|| format!("{} answered no page at step {step}", LISTS[at as usize]))?;
            if let (Some(Value::Array(rows)), Some(count)) =
                (page.get("page"), loaded.get_mut(at as usize))
            {
                *count += u64::try_from(rows.len()).unwrap_or(u64::MAX);
            }
            *cursor = match page.get("isDone") {
                Some(Value::Boolean(true)) => None,
                _ => Some(
                    page.get("continueCursor")
                        .cloned()
                        .ok_or("a page has no continueCursor")?,
                ),
            };
        }
    }
    world.socket.close();
    Ok((steps, loaded))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a mean of counts far below 2^52 is reported, not compared exactly"
)]
fn mean(steps: &[Step]) -> [f64; 6] {
    let mut sum = [0.0; 6];
    for step in steps {
        for (slot, count) in sum.iter_mut().zip(step) {
            *slot += *count as f64;
        }
    }
    sum.map(|total| total / steps.len().max(1) as f64)
}

/// The counts `to` grows from `from` by more than twofold and by at least [`SLACK`].
fn grown(from: &[f64; 6], to: &[f64; 6]) -> Vec<&'static str> {
    COUNTS
        .iter()
        .zip(from.iter().zip(to))
        .filter(|(_, (from, to))| **to > 2.0 * **from && **to - **from >= SLACK)
        .map(|(name, _)| *name)
        .collect()
}

fn shown(means: &[f64; 6]) -> serde_json::Value {
    COUNTS
        .iter()
        .zip(means)
        .map(|(name, mean)| {
            (
                (*name).to_owned(),
                serde_json::json!((mean * 10.0).round() / 10.0),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale scrolled <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/scrolled"),
        PathBuf::from,
    );
    let outcome = SIZES
        .iter()
        .map(|n| scrolled(pack, program, &dir, *n).map(|scrolled| (*n, scrolled)))
        .collect::<Result<Vec<_>, String>>();
    std::fs::remove_dir_all(&dir).ok();
    let sizes = match outcome {
        Ok(sizes) => sizes,
        Err(error) => {
            eprintln!("RED scrolled: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut red = Vec::new();
    let mut whole = Vec::new();
    for (n, (steps, loaded)) in &sizes {
        let first = mean(steps.get(..ENDS.min(steps.len())).unwrap_or_default());
        let last = mean(
            steps
                .get(steps.len().saturating_sub(ENDS)..)
                .unwrap_or_default(),
        );
        let all = mean(steps);
        println!(
            "scrolled {}",
            serde_json::json!({ "pages": n, "steps": steps.len(), "rows loaded": loaded, "first steps": shown(&first), "last steps": shown(&last), "every step": shown(&all) })
        );
        if loaded
            .iter()
            .any(|rows| usize::try_from(*rows).ok() != Some(*n))
        {
            red.push(format!("{n} pages: the lists loaded {loaded:?} rows"));
        }
        let grew = grown(&first, &last);
        if !grew.is_empty() {
            red.push(format!(
                "{n} pages: a last step costs more than twice a first in {grew:?}"
            ));
        }
        whole.push((n, all));
    }
    if let [(small, from), .., (large, to)] = whole.as_slice() {
        let grew = grown(from, to);
        if !grew.is_empty() {
            red.push(format!(
                "a step at {large} pages costs more than twice one at {small} in {grew:?}"
            ));
        }
    }
    if red.is_empty() {
        println!("scrolled: held");
        ExitCode::SUCCESS
    } else {
        for each in &red {
            eprintln!("RED scrolled: {each}");
        }
        ExitCode::FAILURE
    }
}
