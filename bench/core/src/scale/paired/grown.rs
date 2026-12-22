//! `grown <notes pack> <socket.mjs> [dir]`: the notes list held while its space grows at the top,
//! as the web demo's space list holds it (`demos/notes/web/src/space-list.tsx`): `pages:list` a
//! page of 64, held as `usePaginatedQuery` holds it, which replaces a page whose answer names a
//! `splitCursor` and asks for a split or lists more than twice its 64 rows by its two halves once
//! both answered (docs/spec/queries/pagination.yaml, Split).
//!
//! The deployment seeds one space and fills [`FILL`] pages into it [`FILLS`] times, each newer
//! than every page before, so each lands in the first held page. Gated (Principle 8): once the
//! hook settles after each fill, every page it holds answered, none splitting, together they list
//! the space's first 64 rows and every filled one, in order and once each, and none lists more
//! than twice its 64, so a page's reads stay the page's and never the space's.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use value::Value;

use super::followed::{alone, seeded};
use super::{World, object, request};

const SEEDED: usize = 1_000;
const FILL: usize = 250;
const FILLS: usize = 24;
const PAGE: u32 = 64;

/// A page the list holds: its watch, its cursor, and the halves replacing it until both answer.
struct Held {
    watch: u32,
    cursor: Value,
    /// The halves' watches and the split cursor between them.
    halves: Option<([u32; 2], Value)>,
}

/// The last answer the core published to `watch`, decoded.
fn answer(world: &World, watch: u32) -> Option<Value> {
    world
        .peers
        .first()?
        .driven
        .published
        .as_ref()?
        .iter()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

/// The pages `usePaginatedQuery` holds: each page in order, and the halves opened for it.
#[derive(Default)]
struct List {
    pages: Vec<Held>,
    next: u32,
    splits: u64,
}

impl List {
    fn open(
        &mut self,
        cursor: Value,
        end: Option<Value>,
        space: &Value,
        provider: u32,
    ) -> (u32, CoreInput<'static>) {
        let watch = self.next;
        self.next += 1;
        let mut opts = vec![
            ("numItems", Value::Float64(f64::from(PAGE))),
            ("cursor", cursor),
        ];
        if let Some(end) = end {
            opts.push(("endCursor", end));
        }
        (
            watch,
            CoreInput::Watch {
                watch,
                provider,
                request: request(
                    CallKind::Query,
                    "pages:list",
                    &object(&[("space", space.clone()), ("paginationOpts", object(&opts))]),
                ),
                hosted: true,
            },
        )
    }

    /// One round of the hook over every held page: a page whose halves both answered gives way to
    /// them, and a page whose answer asks for a split opens its halves. Whether anything changed.
    fn settle(&mut self, world: &mut World, space: &Value) -> Result<bool, String> {
        let provider = world.peers.first().ok_or("no device")?.provider;
        let mut inputs = Vec::new();
        let mut pages = Vec::new();
        let mut changed = false;
        for page in std::mem::take(&mut self.pages) {
            if let Some(([first, second], split)) = &page.halves {
                if answer(world, *first).is_some() && answer(world, *second).is_some() {
                    inputs.push(CoreInput::Unwatch { watch: page.watch });
                    pages.push(Held {
                        watch: *first,
                        cursor: page.cursor.clone(),
                        halves: None,
                    });
                    pages.push(Held {
                        watch: *second,
                        cursor: split.clone(),
                        halves: None,
                    });
                    changed = true;
                } else {
                    pages.push(page);
                }
                continue;
            }
            let Some(answered) = answer(world, page.watch) else {
                pages.push(page);
                continue;
            };
            let rows = match answered.get("page") {
                Some(Value::Array(rows)) => rows.len(),
                _ => 0,
            };
            let asked = matches!(answered.get("pageStatus"), Some(Value::String(status)) if status == "SplitRecommended" || status == "SplitRequired");
            let (Some(split @ Value::String(_)), Some(end @ Value::String(_))) =
                (answered.get("splitCursor"), answered.get("continueCursor"))
            else {
                pages.push(page);
                continue;
            };
            if !asked && rows <= 2 * PAGE as usize {
                pages.push(page);
                continue;
            }
            let (first, opened) =
                self.open(page.cursor.clone(), Some(split.clone()), space, provider);
            inputs.push(opened);
            let (second, opened) = self.open(split.clone(), Some(end.clone()), space, provider);
            inputs.push(opened);
            self.splits += 1;
            changed = true;
            pages.push(Held {
                halves: Some(([first, second], split.clone())),
                ..page
            });
        }
        self.pages = pages;
        if !inputs.is_empty() {
            world
                .peers
                .first_mut()
                .ok_or("no device")?
                .driven
                .drive(inputs)?;
            world.settle()?;
        }
        Ok(changed)
    }
}

/// The held list once the space grew: the documents its pages' runs read, the pages it holds, the
/// most rows a page listed once the hook settled after a fill, each fill after which a page was
/// unanswered or splitting or the pages did not list the space's first rows in order, and the
/// splits.
struct Grown {
    read: u64,
    held: usize,
    widest: usize,
    faults: Vec<String>,
    splits: u64,
}

/// The ids of the first `rows` pages of space `space` outside the trash, in `pages:list`'s order:
/// last edited first, then last made, as its index orders them.
fn listed(world: &mut World, space: &str, rows: usize) -> Result<Vec<String>, String> {
    let mut pages: Vec<serde_json::Value> = world
        .socket
        .rows("pages")?
        .into_iter()
        .filter(|page| page["space"].as_str() == Some(space) && page["trashedAt"].is_null())
        .collect();
    let at = |page: &serde_json::Value, field: &str| page[field].as_f64().unwrap_or(0.0);
    pages.sort_by(|a, b| {
        at(b, "updatedAt")
            .total_cmp(&at(a, "updatedAt"))
            .then(at(b, "_creationTime").total_cmp(&at(a, "_creationTime")))
    });
    Ok(pages
        .iter()
        .take(rows)
        .filter_map(|page| page["_id"].as_str().map(str::to_owned))
        .collect())
}

fn grown(pack: &str, program: &str, dir: &Path) -> Result<Grown, String> {
    let mut world = alone(pack, program, &dir.join("grown"))?;
    let (space, _) = seeded(&mut world, SEEDED)?;
    let Value::String(id) = &space else {
        return Err("a space id is a string".to_owned());
    };
    world.peers.first_mut().ok_or("no device")?.driven.published = Some(Vec::new());
    let provider = world.peers.first().ok_or("no device")?.provider;
    let mut list = List {
        next: 1000,
        ..List::default()
    };
    let (watch, opened) = list.open(Value::Null, None, &space, provider);
    list.pages.push(Held {
        watch,
        cursor: Value::Null,
        halves: None,
    });
    world
        .peers
        .first_mut()
        .ok_or("no device")?
        .driven
        .drive(vec![opened])?;
    world.settle()?;
    let mut widest = 0;
    let mut faults = Vec::new();
    for fill in 0..FILLS {
        world.socket.write(
            "samples:filled",
            &serde_json::json!({ "space": id, "from": SEEDED + fill * FILL, "count": FILL }),
        )?;
        world.settle()?;
        while list.settle(&mut world, &space)? {}
        let mut shown = Vec::new();
        let mut pending = 0;
        for page in &list.pages {
            let answered = answer(&world, page.watch);
            if page.halves.is_some() || answered.is_none() {
                pending += 1;
            }
            if let Some(Value::Array(rows)) = answered.as_ref().and_then(|value| value.get("page"))
            {
                widest = widest.max(rows.len());
                shown.extend(rows.iter().filter_map(|row| match row.get("_id") {
                    Some(Value::String(id)) => Some(id.clone()),
                    _ => None,
                }));
            }
        }
        let expected = listed(&mut world, id, PAGE as usize + FILL * (fill + 1))?;
        if pending > 0 || shown != expected {
            faults.push(format!(
                "after fill {fill} {pending} held pages were unanswered or splitting and they listed {} rows where the space's first {} are Convex's",
                shown.len(),
                expected.len()
            ));
        }
    }
    let read = world.socket.kinds()?["open"]["read"].as_u64().unwrap_or(0);
    world.socket.close();
    Ok(Grown {
        read,
        held: list.pages.len(),
        widest,
        faults,
        splits: list.splits,
    })
}

pub(in crate::scale) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale grown <notes pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args
        .get(2)
        .map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )
        .join(format!("grown-{}", std::process::id()));
    let outcome = grown(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let grown = match outcome {
        Ok(grown) => grown,
        Err(error) => {
            eprintln!("RED grown: {error}");
            return ExitCode::FAILURE;
        }
    };
    println!(
        "grown {}",
        serde_json::json!({ "fills": FILLS, "documents read": grown.read, "pages held": grown.held, "widest page": grown.widest, "faults": grown.faults.len(), "splits": grown.splits })
    );
    if grown.faults.is_empty() && grown.widest <= 2 * PAGE as usize {
        println!("grown: held");
        ExitCode::SUCCESS
    } else {
        for fault in grown.faults.iter().take(3) {
            eprintln!("RED grown: {fault}");
        }
        if grown.widest > 2 * PAGE as usize {
            eprintln!(
                "RED grown: once the hook settled a held page listed {} rows, where it lists at most {}",
                grown.widest,
                2 * PAGE
            );
        }
        ExitCode::FAILURE
    }
}
