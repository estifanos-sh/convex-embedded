//! `withheld <pack> <socket> [dir]` (docs/spec/queries/watches.yaml, Unreturned, Named, Upgraded):
//! `n` and `10n` hosted watches over the bench application's deployment behind one sync socket
//! (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`), each of a query that reads its run's
//! control row and returns none of it, so its result holds a withheld member. Offline the device
//! writes a row each returns; the watches then refused, shown any answer but the one they last
//! showed, or, once the deployment answers again, shown anything but what its handler returns over
//! the write. A case a row: the row's plain body rewritten; its collaborative title typed into,
//! then the store closed and opened offline and the query watched again, which must answer the
//! bytes the deployment sent; the same over a row whose tree the write appends to, as a handler
//! appends a page to its space's tree; a list the control row filters, a row of it rewritten below the
//! control; a count beside its rows, one deleted; a row its run's control admits, moved to a run
//! whose control does not; a row read by id beside a control read by id, the store reopened
//! offline with no write; and, as the control, the same query while a second watch returns the
//! control row whole, whose run answers the write at once (Upgraded).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

/// The runs one `titles:stand` call seeds.
const BATCH: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Rewritten,
    Typed,
    Reopened,
    Inclusion,
    Derived,
    Moved,
    Named,
    Closed,
}

impl Case {
    const fn name(self) -> &'static str {
        match self {
            Self::Rewritten => "rewritten",
            Self::Typed => "typed",
            Self::Reopened => "reopened",
            Self::Inclusion => "inclusion",
            Self::Derived => "derived",
            Self::Moved => "moved",
            Self::Named => "named",
            Self::Closed => "closed",
        }
    }

    const fn unit(self) -> &'static str {
        match self {
            Self::Rewritten => {
                "watches refused or moved by an offline write of the row they return, or not the deployment's answer after it"
            }
            Self::Typed => {
                "watches opened offline after a typed title and a reopen not answering the bytes the deployment sent, or not its answer after"
            }
            Self::Reopened => {
                "watches opened offline after an append to a returned row's tree and a reopen not answering the bytes the deployment sent, or not its answer after"
            }
            Self::Inclusion => {
                "lists a withheld row filters refused or moved by an offline write below it, or not the deployment's answer after it"
            }
            Self::Derived => {
                "counts beside their rows refused or moved by an offline delete, or not the deployment's answer after it"
            }
            Self::Moved => {
                "rows a withheld row admits refused or moved by an offline move, or not the deployment's answer after it"
            }
            Self::Named => {
                "watches of a withheld row read by id refused offline or after a reopen, their copy held"
            }
            Self::Closed => {
                "watches whose withheld row a held query returns not answering an offline write at once"
            }
        }
    }

    const fn query(self) -> &'static str {
        match self {
            Self::Rewritten | Self::Typed | Self::Closed => "titles:labeled",
            Self::Reopened => "kinds:labeled",
            Self::Inclusion => "titles:above",
            Self::Derived => "titles:counted",
            Self::Moved => "titles:admitted",
            Self::Named => "titles:named",
        }
    }

    /// Whether `shown` is what the deployment's handler returns over the device's write.
    fn answered(self, shown: &Value) -> bool {
        let row = shown.get("row");
        let label = shown.get("label").and_then(Value::as_str) == Some("m");
        let field = |name: &str| row.and_then(|row| row.get(name)).and_then(Value::as_str);
        match self {
            Self::Rewritten | Case::Closed => label && field("body") == Some("mine"),
            Self::Typed => label && field("title") == Some("mine t0"),
            Self::Reopened => {
                label
                    && row
                        .and_then(|row| row.get("nested")?.get("tree")?.as_array())
                        .is_some_and(|tree| tree.len() == 4)
            }
            Self::Named => label && field("title") == Some("t0"),
            Self::Inclusion => shown.as_array().is_some_and(|rows| {
                rows.len() == 2
                    && rows
                        .iter()
                        .all(|row| row.get("body").and_then(Value::as_str) == Some("n"))
            }),
            Self::Derived => {
                label
                    && shown.get("count") == Some(&Value::Float64(2.0))
                    && shown
                        .get("rows")
                        .and_then(Value::as_array)
                        .is_some_and(|rows| rows.len() == 2)
            }
            Self::Moved => matches!(shown, Value::Null),
        }
    }
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn text(text: &str) -> Value {
    Value::String(text.to_owned())
}

/// One run: its first title and its control row, by the deployment's ids, none where the case
/// names its rows by their run alone.
struct Stood {
    run: String,
    row: String,
    control: String,
}

impl Stood {
    fn args(&self, case: Case) -> Value {
        match case {
            Case::Moved => object(&[("id", text(&self.row))]),
            Case::Named => object(&[("id", text(&self.row)), ("control", text(&self.control))]),
            _ => object(&[("run", text(&self.run))]),
        }
    }

    /// The write the device makes offline, none where the case makes none.
    fn write(&self, case: Case, run: &str) -> Option<(&'static str, Value)> {
        let id = ("id", text(&self.row));
        Some(match case {
            Case::Rewritten | Case::Closed => {
                ("titles:annotate", object(&[id, ("body", text("mine"))]))
            }
            Case::Inclusion => ("titles:annotate", object(&[id, ("body", text("a"))])),
            Case::Reopened => ("kinds:branch", object(&[("run", text(&self.run))])),
            Case::Typed => (
                "titles:edit",
                object(&[
                    id,
                    ("pos", Value::Float64(0.0)),
                    ("remove", Value::Float64(0.0)),
                    ("text", text("mine ")),
                ]),
            ),
            Case::Derived => ("titles:remove", object(&[id])),
            Case::Moved => (
                "titles:move",
                object(&[id, ("run", text(&format!("{run}:shut")))]),
            ),
            Case::Named => return None,
        })
    }
}

fn watch(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX).saturating_add(1)
}

fn watching(case: Case, stood: &[Stood]) -> Vec<CoreInput<'static>> {
    let mut inputs: Vec<CoreInput<'static>> = stood
        .iter()
        .enumerate()
        .map(|(at, run)| CoreInput::Watch {
            watch: watch(at),
            provider: 0,
            request: request(CallKind::Query, case.query(), &run.args(case)),
            hosted: true,
        })
        .collect();
    if case == Case::Closed {
        inputs.extend(stood.iter().enumerate().map(|(at, run)| CoreInput::Watch {
            watch: watch(stood.len() + at),
            provider: 0,
            request: request(
                CallKind::Query,
                "titles:window",
                &object(&[
                    ("run", text(&format!("{}:ctl", run.run))),
                    ("lo", Value::Float64(0.0)),
                    ("hi", Value::Float64(1.0)),
                ]),
            ),
            hosted: true,
        }));
    }
    inputs
}

/// What watch `at` shows that is not `held`, the bytes it showed before the write; a refusal first.
fn moved(driven: &Driven, at: usize, held: &[u8]) -> Option<String> {
    if let Some(refused) = driven.refused(watch(at)) {
        return Some(format!("refused {refused}"));
    }
    match driven.shown(watch(at)) {
        None => Some("loading".to_owned()),
        Some(shown) if shown != held => Some("an answer the deployment never sent".to_owned()),
        Some(_) => None,
    }
}

fn offline(driven: &mut Driven) -> Result<(), String> {
    driven.drive(vec![CoreInput::Network { online: false }])?;
    driven.wire.clear();
    Ok(())
}

/// The `n` runs of `case` under `run`, seeded as another client of the deployment writes them.
fn stood(socket: &mut Socket, case: Case, run: &str, n: usize) -> Result<Vec<Stood>, String> {
    let mut stood = Vec::with_capacity(n);
    for from in (0..n).step_by(BATCH) {
        let runs = BATCH.min(n - from);
        let seeded = socket.write(
            if case == Case::Reopened {
                "kinds:stand"
            } else {
                "titles:stand"
            },
            &serde_json::json!({ "run": run, "from": from, "runs": runs }),
        )?;
        for at in 0..runs {
            let id = |name: &str| seeded[at][name].as_str().unwrap_or_default().to_owned();
            stood.push(Stood {
                run: format!("{run}:{}", from + at),
                row: id("row"),
                control: id("control"),
            });
        }
    }
    Ok(stood)
}

/// The watches of `n` that fail the case, and what the first showed.
fn withheld(
    pack: &str,
    program: &str,
    dir: &Path,
    case: Case,
    n: usize,
) -> Result<(u64, Option<String>), String> {
    let run = format!("w:{}:{n}", case.name());
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("withheld-{}-{n}", case.name())),
        true,
        &|_| Ok(()),
    )?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Vec<Option<String>>, String> {
        let stood = stood(&mut socket, case, &run, n)?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.drive(watching(case, &stood))?;
        socket.answer(&mut driven)?;
        let mut held = Vec::with_capacity(n);
        for at in 0..n {
            let Some(shown) = driven.shown(watch(at)) else {
                return Err(format!(
                    "watch {at} never answered the deployment's page online: {}",
                    driven.refused(watch(at)).unwrap_or("loading")
                ));
            };
            held.push(shown.to_vec());
        }
        let mut failed: Vec<Option<String>> = vec![None; n];
        let mut fail = |at: usize, stage: &str, what: Option<String>| {
            if let (None, Some(what)) = (&failed[at], what) {
                failed[at] = Some(format!("{stage}: {what}"));
            }
        };
        offline(&mut driven)?;
        for (at, held) in held.iter().enumerate() {
            fail(at, "offline", moved(&driven, at, held));
        }
        for stood in &stood {
            if let Some((name, args)) = stood.write(case, &run) {
                driven.call(CallKind::Mutation, name, &args)?;
            }
        }
        for (at, held) in held.iter().enumerate() {
            if case == Case::Closed {
                let shown = driven
                    .shown(watch(at))
                    .and_then(|bytes| Value::decode(bytes).ok());
                let wrote = shown.is_some_and(|shown| case.answered(&shown));
                let refused = driven
                    .refused(watch(at))
                    .map(|refused| format!("refused {refused}"));
                fail(
                    at,
                    "written",
                    refused.or_else(|| (!wrote).then(|| "an answer without the write".to_owned())),
                );
            } else {
                fail(at, "written", moved(&driven, at, held));
            }
        }
        if matches!(case, Case::Typed | Case::Reopened | Case::Named) {
            driven.reopen()?;
            offline(&mut driven)?;
            driven.drive(watching(case, &stood))?;
            for (at, held) in held.iter().enumerate() {
                fail(at, "reopened", moved(&driven, at, held));
            }
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        for at in 0..n {
            let shown = driven
                .shown(watch(at))
                .and_then(|bytes| Value::decode(bytes).ok());
            let refused = driven
                .refused(watch(at))
                .map(|refused| format!("refused {refused}"));
            let answered = shown.is_some_and(|shown| case.answered(&shown));
            fail(
                at,
                "answered",
                refused.or_else(|| (!answered).then(|| "not the deployment's answer".to_owned())),
            );
        }
        Ok(failed)
    })();
    socket.close();
    let failed = ran?;
    Ok((
        u64::try_from(failed.iter().flatten().count()).unwrap_or(u64::MAX),
        failed.into_iter().flatten().next(),
    ))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale withheld <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("withheld-scale"),
        std::path::PathBuf::from,
    );
    let n = 10;
    let mut pass = true;
    for case in [
        Case::Rewritten,
        Case::Typed,
        Case::Reopened,
        Case::Inclusion,
        Case::Derived,
        Case::Moved,
        Case::Named,
        Case::Closed,
    ] {
        let measured = (|| -> Result<bool, String> {
            let (small, first) = withheld(pack, program, &dir, case, n)?;
            let (large, _) = withheld(pack, program, &dir, case, 10 * n)?;
            if let Some(first) = first {
                println!("withheld {}: {first}", case.name());
            }
            Ok(super::none(
                "Unreturned",
                &format!("withheld {}", case.name()),
                case.unit(),
                u64::try_from(n).unwrap_or(u64::MAX),
                small,
                large,
            ))
        })();
        match measured {
            Ok(held) => pass &= held,
            Err(error) => {
                eprintln!("withheld {}: {error}", case.name());
                pass = false;
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
