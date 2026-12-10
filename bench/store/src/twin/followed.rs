//! `bench-store twin followed`: an `_id` a read gave names its item in a write after a rename moved
//! the device's own writer's items to another index (docs/spec/sync/peers.yaml, Indexed), hand
//! built where the drawn histories cannot reach it: they write over a read taken just before the
//! write, never one a rename landed between. A tree of objects holds `n` items one own record
//! wrote, outside a session and as member 0 of one, and a write of the read with a child put
//! under its first node by that node's `_id` follows each rename:
//!
//! - `named after a reopen`: the store reopens with a fresh writer, which retires the writer of
//!   the items under a held index; the read names them there, then the dictionary names the
//!   retired writer;
//! - `retired at the write`: the read names the items under the writer's unindexed index, then the
//!   commit's fresh writer retires it;
//! - `own writer named`: the read names them unindexed, then the dictionary names the writer.
//!
//! Each write is held to the same write over a read taken after the rename: it lands, puts the
//! child under the item the read named, keeps every item's `_id`, and authors the same commands.
//! The allocations of both writes are counted.

use sequence::{Kind, Writer};
use storage::held::{Field, Mutation};
use value::{Object, Value};

use super::deployment::held;
use super::{Device, Out, at};

const SIZES: [usize; 2] = [40, 400];

#[derive(Clone, Copy)]
enum Rename {
    Reopened,
    Retired,
    Owned,
}

impl Rename {
    const fn name(self) -> &'static str {
        match self {
            Self::Reopened => "named after a reopen",
            Self::Retired => "retired at the write",
            Self::Owned => "own writer named",
        }
    }
}

fn item(k: &str, parent: Option<&Value>) -> Value {
    let mut object = Object::new();
    object.insert("k", Value::String(k.to_owned()));
    if let Some(parent) = parent {
        object.insert("parent", parent.clone());
    }
    Value::Object(object)
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        _ => &[],
    }
}

/// `read` with a child of its first node, named by that node's `_id`.
fn child(read: &Value) -> Value {
    let mut out = items(read).to_vec();
    let parent = out.first().and_then(|first| first.get("_id")).cloned();
    out.push(item("child", parent.as_ref()));
    Value::Array(out)
}

/// `value` without the `_id` of the item `k` names and without its `parent`'s spelling.
fn bare(value: &Value) -> Vec<(Option<Value>, Option<Value>)> {
    items(value)
        .iter()
        .map(|item| {
            let new = item.get("k") == Some(&Value::String("child".to_owned()));
            (
                (!new).then(|| item.get("_id").cloned()).flatten(),
                item.get("k").cloned(),
            )
        })
        .collect()
}

fn write(field: &mut Field, value: &Value) -> Result<(Option<i64>, heap::Usage), String> {
    let version = field.sequence();
    let (usage, written) = bench_trace::HEAP
        .measure(|| field.write(value, version, (0, Mutation::default()), &mut || Ok(true)));
    Ok((written.map_err(held)?, usage))
}

/// The field after `n` own items and the rename, the read taken before it, and the one after.
fn renamed(
    dir: &std::path::Path,
    rename: Rename,
    session: Option<u32>,
    n: usize,
) -> Out<(Field, Value, Value)> {
    let kind = Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let label = format!("{}-{session:?}-{n}", rename.name().replace(' ', "-"));
    let mut device = Device::new(&kind, &Value::Array(Vec::new()), 7, &dir.join(label))?;
    let (first, fresh) = (device.writer, Writer::replica("followed fresh"));
    let field = device.field()?;
    field.name(session).map_err(held)?;
    let written = Value::Array((0..n).map(|at| item(&format!("t{at}"), None)).collect());
    write(field, &written)?;
    let mut field = match rename {
        Rename::Reopened => {
            device.persist()?;
            let store = device.store.as_ref().ok_or("no store")?;
            let stored = store
                .held()
                .read(at())
                .map_err(held)?
                .ok_or("none stored")?;
            let mut field = Field::open(&kind, &stored, super::PRINCIPAL).map_err(held)?;
            field.write_as(fresh).map_err(held)?;
            field
        }
        Rename::Retired | Rename::Owned => {
            let fields = &mut device.fields;
            fields.remove(super::NAME).ok_or("no held field")?
        }
    };
    let before = field.read().map_err(held)?;
    match rename {
        Rename::Reopened | Rename::Owned => field.named_as(first, 5).map_err(held)?,
        Rename::Retired => {
            field.name(session).map_err(held)?;
            field.write_as(fresh).map_err(held)?;
        }
    }
    let after = field.read().map_err(held)?;
    if after == before {
        return Err(format!(
            "{}: the rename left every _id as it was",
            rename.name()
        ));
    }
    Ok((field, before, after))
}

/// One case at `n` items: the write over the stale read and over the fresh one, their commands
/// and allocations, or why they differ.
fn case(dir: &std::path::Path, rename: Rename, session: Option<u32>, n: usize) -> Out<[u64; 4]> {
    let (mut stale, before, _) = renamed(dir, rename, session, n)?;
    let (mut fresh, _, after) = renamed(dir, rename, session, n)?;
    let (Some(counter), stale_usage) = write(&mut stale, &child(&before))? else {
        return Err("the write over the stale read authored nothing".to_owned());
    };
    let (Some(control), fresh_usage) = write(&mut fresh, &child(&after))? else {
        return Err("the write over the fresh read authored nothing".to_owned());
    };
    let (shown, expected) = (stale.read().map_err(held)?, fresh.read().map_err(held)?);
    if bare(&shown) != bare(&expected) {
        return Err(format!(
            "the stale read's write shows {} items, the fresh read's {}, or another item's _id",
            items(&shown).len(),
            items(&expected).len()
        ));
    }
    let parent = |value: &Value| {
        items(value)
            .iter()
            .find(|item| item.get("k") == Some(&Value::String("child".to_owned())))
            .and_then(|child| child.get("parent"))
            .cloned()
    };
    if parent(&shown)
        != items(&after)
            .first()
            .and_then(|first| first.get("_id"))
            .cloned()
        || parent(&shown) != parent(&expected)
    {
        return Err("the child stands under another node than the read named".to_owned());
    }
    let commands = (stale.commands(counter), fresh.commands(control));
    if commands.0 != commands.1 {
        return Err(format!(
            "the stale read's write authored {} commands, the fresh read's {}",
            commands.0, commands.1
        ));
    }
    Ok([
        stale_usage.blocks,
        fresh_usage.blocks,
        stale_usage.allocated,
        fresh_usage.allocated,
    ])
}

/// Every case at both sizes; whether each held.
pub(super) fn followed() -> bool {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join("twin-followed");
    std::fs::remove_dir_all(&dir).ok();
    let mut held = true;
    for rename in [Rename::Reopened, Rename::Retired, Rename::Owned] {
        for session in [None, Some(0)] {
            let opened = session.map_or("no session", |_| "member 0");
            let mut counted = Vec::with_capacity(SIZES.len());
            for n in SIZES {
                match case(&dir, rename, session, n) {
                    Ok(usage) => counted.push((n, usage)),
                    Err(error) => {
                        held = false;
                        println!(
                            "followed: {}, {}, {n} items: {error}",
                            rename.name(),
                            opened
                        );
                    }
                }
            }
            for (n, [stale, fresh, stale_bytes, fresh_bytes]) in counted {
                println!(
                    "followed: {}, {}, {n} items: {stale} allocations ({stale_bytes} B) over the stale read, {fresh} ({fresh_bytes} B) over the fresh",
                    rename.name(),
                    opened
                );
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    held
}
