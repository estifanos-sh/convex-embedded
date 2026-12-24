//! `naming <pack> <socket> [dir]`: a collaborative text whose whole value is the id of a row the same
//! push inserts, over the bench application's deployment in process as `paired.rs` plays it. The
//! device's run writes the id it minted and the deployment's the hosted one, so the device's own seed
//! names another value than the deployment's, and a record keyed on it runs at head
//! (docs/spec/fields/merge.yaml, Assigned). Bob types twice, before that push goes or once it
//! settled: every device and the deployment read the hosted id with each edit once, an edit placed
//! past the hosted id's end standing at the end, as its handler places it there.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::CallKind;
use value::Value;

use super::parked::{booted, drive, text};
use super::{World, object, page_rows, paginated};

const RUN: &str = "naming";
const NAMED: &str = "naming-named";
const EDITS: [&str; 2] = [" one", " two"];

/// The one title of `run` as device `at` reads it: its id and its text.
fn title(world: &mut World, at: usize, run: &str) -> Result<(Value, String), String> {
    let args = paginated(&[("run", text(run))]);
    let page = world
        .loaded(at, CallKind::Query, "titles:paged", &args)?
        .ok_or_else(|| format!("device {at}'s {run} never loads"))?;
    let rows = page_rows(page).ok_or("titles:paged answered no page")?;
    let [row] = rows.as_slice() else {
        return Err(format!("device {at} lists {} titles of {run}", rows.len()));
    };
    let title = row.get("title").and_then(Value::as_str).map(str::to_owned);
    row.get("_id")
        .cloned()
        .zip(title)
        .ok_or_else(|| format!("{run}'s title reads {row:?}"))
}

/// When Bob types his two edits, and where the second lands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Typed {
    /// Both once the push settled, each at the end.
    Settled,
    /// The first before the push goes, each at the end.
    Queued,
    /// Both before the push goes, the second ahead of the first.
    Ahead,
}

impl Typed {
    const fn when(self) -> &'static str {
        match self {
            Self::Settled => "at its end twice once its push settled",
            Self::Queued => "at its end before its push goes and again after",
            Self::Ahead => "twice before its push goes, the second edit ahead of the first",
        }
    }
}

/// Bob types `edit` in his title of the run, `back` characters before its end.
fn typed(world: &mut World, edit: &str, back: usize) -> Result<(), String> {
    let (id, held) = title(world, 1, RUN)?;
    let args = object(&[
        ("id", id),
        (
            "pos",
            Value::Float64(u32::try_from(held.len() - back).map_or(0.0, f64::from)),
        ),
        ("remove", Value::Float64(0.0)),
        ("text", text(edit)),
    ]);
    drive(world, CallKind::Mutation, "titles:edit", &args)?;
    world.settle()
}

/// The deployment's text of the run's title and the id of the row it names.
fn stored(world: &mut World) -> Result<(String, String), String> {
    let rows = world.socket.rows("titles")?;
    let of = |run: &str, field: &str| {
        rows.iter()
            .find(|row| row["run"] == run)
            .and_then(|row| row[field].as_str().map(str::to_owned))
            .ok_or_else(|| format!("the deployment holds no title of {run}"))
    };
    Ok((of(RUN, "title")?, of(NAMED, "_id")?))
}

/// What went wrong of the text.
fn measured(pack: &str, program: &str, dir: &Path, case: Typed) -> Result<Vec<String>, String> {
    let mut world = booted(pack, program, dir)?;
    let ran = (|| {
        if case != Typed::Settled {
            world.network(1, false)?;
        }
        let args = object(&[
            ("run", text(RUN)),
            ("n", Value::Float64(0.0)),
            ("title", text("named")),
            ("named", text(NAMED)),
        ]);
        drive(&mut world, CallKind::Mutation, "titles:seed", &args)?;
        world.settle()?;
        typed(&mut world, EDITS[0], 0)?;
        match case {
            Typed::Settled => typed(&mut world, EDITS[1], 0)?,
            Typed::Queued => {
                world.network(1, true)?;
                typed(&mut world, EDITS[1], 0)?;
            }
            Typed::Ahead => {
                typed(&mut world, EDITS[1], EDITS[0].len())?;
                world.network(1, true)?;
                world.settle()?;
            }
        }
        let mut wrong = Vec::new();
        let (held, named) = stored(&mut world)?;
        let whole = format!("{named}{}", EDITS.concat());
        if held != whole {
            wrong.push(format!("the deployment holds {held:?}, not {whole:?}"));
        }
        for (at, who) in [(1, "bob"), (0, "alice")] {
            let shown = title(&mut world, at, RUN)?.1;
            if shown != whole {
                wrong.push(format!("{who} reads {shown:?}, not {whole:?}"));
            }
        }
        Ok(wrong)
    })();
    world.socket.close();
    ran
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale naming <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join(RUN),
        PathBuf::from,
    );
    let mut passed = true;
    for case in [Typed::Settled, Typed::Queued, Typed::Ahead] {
        let when = case.when();
        let wrong = measured(pack, program, &dir, case)
            .unwrap_or_else(|error| vec![format!("the row failed: {error}")]);
        std::fs::remove_dir_all(&dir).ok();
        for wrong in &wrong {
            eprintln!("naming: {when}: {wrong}");
        }
        passed &= bench_trace::exact(
            "",
            &format!(
                "a text whose whole value is the id of a row its push inserts, typed into {when}, reads the hosted id and then both edits in the order typed, on the deployment and every device"
            ),
            "checks",
            wrong.len() as u64,
            0,
        );
    }
    if passed {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
