//! Flights, foreign sessions, schedules, rotations, copies and rekeys, and the gates.

use super::super::device::{Driven, Host, request};
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Stand};
use std::collections::BTreeSet;
use std::path::Path;
use value::Value;

use super::{
    REFS, Titled, WINDOW, answered, bumped, clears, copied, crowded, listing, minted, mixes,
    object, paged, positions, refusal, refused, rejects, reloaded, rereads, shared, started, taken,
    unheld, upgrades, venue, withheld,
};

/// What a clear left of a held edit of row 0 whose push the deployment ran.
pub(super) struct Flown {
    /// The replicas the deployment ran the edit under, each a run.
    pub(in super::super) runs: usize,
    /// Row 0's title once the session after the clear settled the edit, then once the
    /// deployment's settle flipped it, the `rejected` revisions that kept it, and the times the
    /// open window loaded since the clear.
    pub(in super::super) shown: String,
    pub(in super::super) loads: usize,
    /// The window's opens the device sent since the clear, and the bytes each answer carried.
    pub(in super::super) opens: usize,
    pub(in super::super) bytes: Vec<usize>,
    pub(in super::super) flipped: String,
    pub(in super::super) archived: usize,
    /// Whether a later edit went under another replica than the first.
    pub(in super::super) rotated: bool,
}

/// docs/spec/sync/auth/partitions.yaml, Clear and Unpushed: a held edit of row 0 whose push the
/// deployment ran, then a clear: answered before it (`flying` false), or with its answer lost on
/// the wire when the clear came. The partition's pages are pulled again while a kept record stays
/// held, and the deployment's settle then flips it (docs/spec/sync/reclaim.yaml, Rotate: an
/// answered record waits on its retired writer's markers), and a later edit goes under the
/// partition's next replica.
#[expect(clippy::too_many_lines, reason = "one scenario, a step after another")]
pub(super) fn flight(
    pack: &str,
    dir: &Path,
    count: u32,
    flying: bool,
    clears: u32,
) -> Result<Flown, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    deployment.withholding = flying;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    if deployment.ran.is_empty() {
        return Err("stand: the edit was never pushed".to_owned());
    }
    driven.published = Some(Vec::new());
    let opened = deployment.opened;
    for _ in 0..clears {
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Reset { call }])?;
        if !matches!(driven.settled(call), Some(CoreAnswer::Done)) {
            return Err("stand: the clear was not answered".to_owned());
        }
    }
    deployment.answer(&mut driven)?;
    let first = |driven: &Driven| match answered(driven, WINDOW)
        .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let shown = first(&driven);
    let runs = deployment.ran.len();
    deployment.flip(&mut driven)?;
    let flipped = first(&driven);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(
            CallKind::Query,
            "titles:archive",
            &object(vec![("id", Value::String(Titled::id(0)))]),
        ),
        hosted: false,
    }])?;
    let archived = answered(&driven, REFS)
        .and_then(|listed| listed.as_array().map(<[Value]>::len))
        .unwrap_or_default();
    let loads = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| {
            publication.subscribers.contains(&WINDOW) && publication.answer.is_none()
        })
        .count();
    let opens = deployment.opened - opened;
    let bytes = deployment.opens[deployment.opens.len() - opens..].to_vec();
    edit(&mut driven, "f")?;
    deployment.answer(&mut driven)?;
    let replicas: BTreeSet<&str> = deployment
        .ran
        .iter()
        .map(|(replica, _)| replica.as_str())
        .collect();
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    Ok(Flown {
        runs,
        shown,
        loads,
        opens,
        bytes,
        flipped,
        archived,
        rotated: replicas.len() == 2 && deployment.ran.len() == runs + 1,
    })
}

pub(super) const OTHER_ISSUER: &str = "https://issuer.test";
pub(super) const OTHER_KEY: &str = "https://issuer.test|other";
pub(super) const OTHER_IDENTITY: &str = r#"{"tokenIdentifier":"https://issuer.test|other","issuer":"https://issuer.test","subject":"other"}"#;

/// The token of the other user the switch signs in, as a provider hands one over.
pub(super) fn other_token() -> String {
    let claims = format!(r#"{{"iss":"{OTHER_ISSUER}","sub":"other"}}"#);
    let payload = super::super::driver::base64(claims.as_bytes())
        .replace('+', "-")
        .replace('/', "_");
    format!("e30.{}.other", payload.trim_end_matches('='))
}

/// Plays the deployment to the other user's sessions until the core idles: each token read
/// answered with the other user's token, `moved` set once the store moved to its partition.
pub(super) fn signed(
    driven: &mut Driven,
    deployment: &mut Titled,
    moved: &mut bool,
) -> Result<(), String> {
    loop {
        let heard = driven.heard.replace(Vec::new()).unwrap_or_default();
        *moved |= heard
            .iter()
            .any(|effect| matches!(effect, CoreEffect::Moved { key } if key == OTHER_KEY));
        let tokens: Vec<CoreInput> = heard
            .iter()
            .filter_map(|effect| match effect {
                CoreEffect::Auth { op, .. } => Some(CoreInput::Token {
                    op: *op,
                    token: Some(other_token()),
                    failure: None,
                }),
                _ => None,
            })
            .collect();
        let quiet = tokens.is_empty() && driven.wire.is_empty();
        if quiet {
            return Ok(());
        }
        driven.drive(tokens)?;
        deployment.answer(driven)?;
    }
}

/// What another user saw after a clear kept the cleared user's held edit on the wire.
pub(super) struct Foreign {
    /// The window's answers to the other user, in order: row 0's title, `loading`, or `refused`.
    pub(in super::super) trail: Vec<String>,
    /// The other user's revisions of row 0, and row 0's title after an edit of its own.
    pub(in super::super) archived: usize,
    pub(in super::super) edited: String,
    /// Whether the store stood in the other user's partition, and whether the other user's edit
    /// went under the cleared user's replica or held writer.
    pub(in super::super) moved: bool,
    pub(in super::super) crossed: bool,
}

/// docs/spec/sync/auth/partitions.yaml, Clear and Reopen: a held edit of row 0 whose answer the
/// clear met on the wire, then the next session's identity read naming another user, who reads
/// the same rows. The kept queue, its field replica, held state and id mappings stay the cleared
/// partition's: the other user's views show the deployment's rows and its own edits alone.
#[expect(clippy::too_many_lines, reason = "one scenario, a step after another")]
pub(super) fn foreign(pack: &str, dir: &Path, count: u32) -> Result<Foreign, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    deployment.withholding = true;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    let (replicas, writers) = (
        deployment
            .ran
            .iter()
            .map(|(replica, _)| replica.clone())
            .collect::<BTreeSet<_>>(),
        deployment.writers.clone(),
    );
    if replicas.is_empty() {
        return Err("stand: the edit was never pushed".to_owned());
    }
    let arrive = driven.next_call();
    driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: true,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
        return Err("stand: arrive numbered no provider".to_owned());
    };
    let as_other = |kind: CallKind, name: &str, args: &Value| {
        let mut asked = request(kind, name, args);
        asked.stand = Stand::Provider { provider };
        asked
    };
    deployment.signed = Some((OTHER_KEY, OTHER_IDENTITY));
    driven.heard = Some(Vec::new());
    let call = driven.next_call();
    let auth = driven.next_call();
    driven.drive(vec![
        CoreInput::Reset { call },
        CoreInput::Auth {
            call: auth,
            provider,
            source: true,
            fresh: true,
        },
    ])?;
    if !matches!(driven.settled(call), Some(CoreAnswer::Done)) {
        return Err("stand: the clear was not answered".to_owned());
    }
    let mut moved = false;
    signed(&mut driven, &mut deployment, &mut moved)?;
    driven.published = Some(Vec::new());
    driven.drive(vec![
        CoreInput::Unwatch { watch: WINDOW },
        CoreInput::Watch {
            watch: WINDOW,
            provider,
            request: as_other(CallKind::Query, "titles:window", &window),
            hosted: true,
        },
        CoreInput::Watch {
            watch: REFS,
            provider,
            request: as_other(
                CallKind::Query,
                "titles:archive",
                &object(vec![("id", Value::String(Titled::id(0)))]),
            ),
            hosted: false,
        },
    ])?;
    signed(&mut driven, &mut deployment, &mut moved)?;
    let title = |value: &Value| {
        value
            .as_array()
            .and_then(|rows| rows.first().cloned())
            .and_then(|row| row.get("title").cloned())
            .map_or_else(
                || "no row".to_owned(),
                |title| match title {
                    Value::String(title) => title,
                    _ => "untitled".to_owned(),
                },
            )
    };
    let trail = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&WINDOW))
        .map(|publication| match &publication.answer {
            None => "loading".to_owned(),
            Some(CoreAnswer::Returned { value }) => Value::decode(value)
                .map_or_else(|_| "undecodable".to_owned(), |value| title(&value)),
            Some(_) => "refused".to_owned(),
        })
        .collect();
    let archived = answered(&driven, REFS)
        .and_then(|listed| listed.as_array().map(<[Value]>::len))
        .unwrap_or_default();
    let ran = deployment.ran.clone();
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: as_other(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String("g".to_owned())),
            ]),
        ),
    }])?;
    signed(&mut driven, &mut deployment, &mut moved)?;
    let edited =
        answered(&driven, WINDOW).map_or_else(|| "nothing".to_owned(), |value| title(&value));
    let own: Vec<&(String, String)> = deployment.ran.difference(&ran).collect();
    let crossed = own.is_empty()
        || own.iter().any(|(replica, _)| replicas.contains(replica))
        || deployment.writers.len() == writers.len();
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    Ok(Foreign {
        trail,
        archived,
        edited,
        moved,
        crossed,
    })
}

/// A device that does not replicate, answering calls under the provider its arrival numbered.
pub(super) struct Alone {
    pub(in super::super) driven: Driven,
    pub(in super::super) provider: u32,
    pub(in super::super) db: String,
    pub(in super::super) root: String,
    pub(in super::super) plays: bool,
}

impl Alone {
    /// A core over `pack` at `dir` that runs its jobs itself, and the options its session would
    /// start with.
    pub(super) fn open(
        pack: &str,
        dir: &Path,
        plays: bool,
    ) -> Result<(Self, binding::RemoteOptions), String> {
        let (driven, root) = Driven::prepared(pack, None, dir, plays, &|_| Ok(()))?;
        let options = super::super::device::remote_options(&root)?;
        let db = dir.join("device.db").to_string_lossy().into_owned();
        Ok((Self::arrived(driven, db, root, plays)?, options))
    }

    /// The same device closed and opened again over its store.
    pub(super) fn reopened(self) -> Result<Self, String> {
        let (db, root, plays) = (self.db.clone(), self.root.clone(), self.plays);
        let step = self.driven.step + 2;
        let host = self.close()?;
        Self::arrived(Driven::after(host, &db, plays, 7, step)?, db, root, plays)
    }

    pub(super) fn arrived(
        mut driven: Driven,
        db: String,
        root: String,
        plays: bool,
    ) -> Result<Self, String> {
        if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
            return Err(format!("install: {}", failure.message));
        }
        let arrive = driven.next_call();
        driven.drive(vec![
            CoreInput::Jobs { local: false },
            CoreInput::Arrive {
                call: arrive,
                hosted: false,
            },
        ])?;
        let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
            return Err("stand: arrive numbered no provider".to_owned());
        };
        Ok(Self {
            driven,
            provider,
            db,
            root,
            plays,
        })
    }

    pub(super) fn call(
        &mut self,
        kind: CallKind,
        name: &str,
        args: &Value,
    ) -> Result<Value, String> {
        let call = self.sent(kind, name, args)?;
        self.result(call, name)
    }

    /// The call of `name`, sent under the device's provider: its number.
    pub(super) fn sent(&mut self, kind: CallKind, name: &str, args: &Value) -> Result<u32, String> {
        let mut asked = request(kind, name, args);
        asked.stand = Stand::Provider {
            provider: self.provider,
        };
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: asked,
        }])?;
        Ok(call)
    }

    /// What the call `call` of `name` answered.
    pub(super) fn result(&mut self, call: u32, name: &str) -> Result<Value, String> {
        match self.driven.settled(call) {
            Some(CoreAnswer::Returned { value }) => Value::decode(&value)
                .map_err(|_| format!("stand: {name} returned bytes that are not a value")),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                Err(format!("stand: {name} failed: {}", failure.message))
            }
            _ => Err(format!("stand: {name} did not return")),
        }
    }

    /// Runs the jobs due, then answers the first job's failure that did not succeed, if one did not.
    pub(super) fn ran(&mut self) -> Result<Option<String>, String> {
        for _ in 0..4 {
            self.driven.drive(Vec::new())?;
        }
        Ok(
            match self.call(CallKind::Query, "later:jobs", &object(Vec::new()))? {
                Value::Array(jobs) => jobs.iter().find_map(|job| match job.get("state") {
                    Some(Value::Object(state)) => match state.get("kind") {
                        Some(Value::String(kind)) if kind != "success" => {
                            Some(match state.get("error") {
                                Some(Value::String(error)) => format!("{kind}: {error}"),
                                _ => kind.clone(),
                            })
                        }
                        _ => None,
                    },
                    _ => None,
                }),
                _ => None,
            },
        )
    }

    /// The device closed, and the host it ran on.
    pub(super) fn close(mut self) -> Result<Host, String> {
        let step = self.driven.step;
        self.driven
            .core
            .close(super::super::device::now(step + 1))
            .map_err(|error| error.to_string())?;
        Ok(self.driven.ended())
    }
}

/// What a device that does not replicate left of a scheduled append to row 0's title.
pub(super) struct Unreplicated {
    /// Row 0's title after the job ran, and the job's failure, if it failed.
    pub(in super::super) title: String,
    pub(in super::super) failure: Option<String>,
    /// Beside a held edit, once the device replicated: the `titles:edit` records the deployment
    /// ran with the edit's text and with the job's, the jobs the scheduling call's record
    /// scheduled there, and row 0's title once every push was answered.
    pub(in super::super) edits: usize,
    pub(in super::super) jobs: usize,
    pub(in super::super) scheduled: usize,
    pub(in super::super) answered: String,
}

/// docs/spec/mutations/scheduler.yaml, Unreplicated: a device that does not replicate runs a
/// scheduled replicated mutation itself, and one appending `e` to a collaborative text of row 0
/// of `count` writes it as a call would: no push holds its record. `beside`, an edit appending `g`
/// to the same title is called before the job, its pushed record held, and the device then
/// replicates: it starts its session against a deployment that answers every record applied.
pub(super) fn scheduled(
    pack: &str,
    dir: &Path,
    count: u32,
    beside: bool,
) -> Result<Unreplicated, String> {
    let (mut alone, options) = Alone::open(pack, dir, beside)?;
    for at in 0..count {
        alone.call(
            CallKind::Mutation,
            "titles:seed",
            &object(vec![
                ("run", Value::String("r".to_owned())),
                ("n", Value::Float64(f64::from(at))),
                ("title", Value::String(format!("t{at}"))),
            ]),
        )?;
    }
    let titled = |row: &Value| match row.get("title") {
        Some(Value::String(title)) => title.clone(),
        _ => "untitled".to_owned(),
    };
    let first = |listed: Value| {
        listed
            .as_array()
            .and_then(|rows| rows.first().cloned())
            .ok_or_else(|| "stand: the titles were not listed".to_owned())
    };
    let row = first(alone.call(CallKind::Query, "titles:list", &object(Vec::new()))?)?;
    let Some(id) = row.get("_id").cloned() else {
        return Err("stand: a title has no id".to_owned());
    };
    if beside {
        alone.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", id.clone()),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String("g".to_owned())),
            ]),
        )?;
    }
    alone.call(
        CallKind::Mutation,
        "later:edit",
        &object(vec![("id", id), ("text", Value::String("e".to_owned()))]),
    )?;
    let failure = alone.ran()?;
    let title = titled(&first(alone.call(
        CallKind::Query,
        "titles:list",
        &object(Vec::new()),
    )?)?);
    let mut played = super::super::scheduled::Played::default();
    let answered = if beside {
        let driven = &mut alone.driven;
        let start = driven.next_call();
        let hosted = driven.next_call();
        driven.drive(vec![
            CoreInput::Jobs { local: true },
            CoreInput::Start {
                call: start,
                options,
            },
            CoreInput::Arrive {
                call: hosted,
                hosted: true,
            },
        ])?;
        played.exchange(driven)?;
        let call = alone.sent(CallKind::Query, "titles:list", &object(Vec::new()))?;
        played.exchange(&mut alone.driven)?;
        alone
            .result(call, "titles:list")?
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .map(titled)
                    .find(|title| title.starts_with("t0"))
            })
            .unwrap_or_else(|| "nothing".to_owned())
    } else {
        String::new()
    };
    alone.close()?;
    Ok(Unreplicated {
        title,
        failure,
        edits: played.ran("titles:edit", "g"),
        jobs: played.ran("titles:edit", "e"),
        scheduled: played.scheduled("later:edit"),
        answered,
    })
}

/// docs/spec/mutations/scheduler.yaml, Unreplicated
pub(super) fn schedules(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        scheduled(pack, &dir.join("scheduled-n"), n, false)?,
        scheduled(pack, &dir.join("scheduled-10n"), 10 * n, false)?,
    );
    println!(
        "stand {n} and {} rows, a device that does not replicate running a scheduled append to row 0's title: {} and {}, the job failing {} and {}",
        10 * n,
        few.title,
        many.title,
        few.failure.as_deref().unwrap_or("never"),
        many.failure.as_deref().unwrap_or("never")
    );
    let lost = |ran: &Unreplicated| u64::from(ran.title != "t0e" || ran.failure.is_some());
    let mut pass = super::super::none(
        "Unreplicated",
        "scheduled collaborative writes a device that does not replicate lost",
        "writes",
        u64::from(n),
        lost(&few),
        lost(&many),
    );
    let (few, many) = (
        scheduled(pack, &dir.join("beside-n"), n, true)?,
        scheduled(pack, &dir.join("beside-10n"), 10 * n, true)?,
    );
    println!(
        "stand {n} and {} rows, a held edit appending g to row 0's title, then a scheduled append of e the device ran unreplicated: {} and {}, the job failing {} and {}; once it replicated, {} and {}, the deployment running the edit {} and {} times, the job's write {} and {}, and scheduling the job {} and {}",
        10 * n,
        few.title,
        many.title,
        few.failure.as_deref().unwrap_or("never"),
        many.failure.as_deref().unwrap_or("never"),
        few.answered,
        many.answered,
        few.edits,
        many.edits,
        few.jobs,
        many.jobs,
        few.scheduled,
        many.scheduled
    );
    let order = |ran: &Unreplicated| {
        u64::from(ran.title != "t0ge" || ran.failure.is_some() || ran.edits != 1)
    };
    pass &= super::super::none(
        "Unreplicated",
        "a held edit and a job's write of one title not both kept in order",
        "titles",
        u64::from(n),
        order(&few),
        order(&many),
    );
    let pushed = |ran: &Unreplicated| u64::try_from(ran.jobs).unwrap_or(u64::MAX);
    pass &= super::super::none(
        "Unreplicated",
        "job writes the deployment ran from the device's pushes once it replicated",
        "runs",
        u64::from(n),
        pushed(&few),
        pushed(&many),
    );
    Ok(pass)
}

/// A scheduled `kinds:put` of `value` to the field `field` of the first of `count` rows, run by a
/// device that does not replicate: the field as the row shows it after, and the job's failure, or
/// a reopen of the device showing the field otherwise.
pub(super) fn kinded(
    pack: &str,
    dir: &Path,
    count: u32,
    field: &str,
    value: &Value,
) -> Result<(Value, Option<String>), String> {
    let (mut alone, _) = Alone::open(pack, dir, false)?;
    let seed = |at: u32| object(vec![("run", Value::String(format!("r{at}")))]);
    let id = alone.call(CallKind::Mutation, "kinds:seed", &seed(0))?;
    for at in 1..count {
        alone.call(CallKind::Mutation, "kinds:seed", &seed(at))?;
    }
    alone.call(
        CallKind::Mutation,
        "later:put",
        &object(vec![
            ("id", id),
            ("field", Value::String(field.to_owned())),
            ("value", value.clone()),
        ]),
    )?;
    let failure = alone.ran()?;
    let row = alone.call(CallKind::Query, "kinds:get", &seed(0))?;
    let mut alone = alone.reopened()?;
    let reopened = alone.call(CallKind::Query, "kinds:get", &seed(0))?;
    alone.close()?;
    let shown = row.get(field).cloned().unwrap_or(Value::Null);
    let failure = failure.or_else(|| {
        (reopened.get(field) != Some(&shown)).then(|| "a reopen showed it otherwise".to_owned())
    });
    Ok((shown, failure))
}

/// Whether a field as the row shows it holds what a case wrote.
pub(super) type Probe = Box<dyn Fn(&Value) -> bool>;

/// docs/spec/mutations/scheduler.yaml, Unreplicated: a job's write of each kind the schema
/// offers but text, which `schedules` gates, a field of the `kinds` row.
pub(super) fn kinds_scheduled(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let number = |n: f64| Value::Float64(n);
    let item = |path: &str, at: &str| {
        let path = path.to_owned();
        let at = at.to_owned();
        move |shown: &Value| {
            shown
                .get(&path)
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(|item| item.get(&at))
                == Some(&Value::Float64(1.0))
        }
    };
    let rich = object(vec![
        ("text", Value::String("x".to_owned())),
        ("marks", Value::Array(Vec::new())),
    ]);
    let set = Value::Array(vec![number(1.0), number(2.0)]);
    let map = object(vec![("a", number(1.0))]);
    let listed = object(vec![(
        "list",
        Value::Array(vec![object(vec![("n", number(1.0)), ("v", number(1.0))])]),
    )]);
    let tree = object(vec![(
        "tree",
        Value::Array(vec![object(vec![("v", number(1.0))])]),
    )]);
    let cases: [(&str, &str, Value, Probe); 6] = [
        (
            "rich",
            "rich",
            rich.clone(),
            Box::new(move |shown| *shown == rich),
        ),
        (
            "count",
            "count",
            number(3.0),
            Box::new(|shown| *shown == Value::Float64(3.0)),
        ),
        (
            "set",
            "set",
            set.clone(),
            Box::new(move |shown| *shown == set),
        ),
        (
            "map",
            "map",
            map.clone(),
            Box::new(move |shown| *shown == map),
        ),
        ("list", "nested", listed, Box::new(item("list", "n"))),
        ("tree", "nested", tree, Box::new(item("tree", "v"))),
    ];
    let mut pass = true;
    for (kind, field, value, shown) in cases {
        let (few, many) = (
            kinded(pack, &dir.join(format!("kind-{kind}-n")), n, field, &value)?,
            kinded(
                pack,
                &dir.join(format!("kind-{kind}-10n")),
                10 * n,
                field,
                &value,
            )?,
        );
        let told = |(row, failure): &(Value, Option<String>)| {
            failure
                .clone()
                .unwrap_or_else(|| if shown(row) { "shown" } else { "not shown" }.to_owned())
        };
        println!(
            "stand {n} and {} rows, a device that does not replicate running a scheduled write of the {kind} field {field}: {} and {}",
            10 * n,
            told(&few),
            told(&many)
        );
        let lost =
            |(row, failure): &(Value, Option<String>)| u64::from(failure.is_some() || !shown(row));
        pass &= super::super::none(
            "Unreplicated",
            &format!("scheduled {kind} writes a device that does not replicate lost"),
            "writes",
            u64::from(n),
            lost(&few),
            lost(&many),
        );
    }
    Ok(pass)
}

/// Each open's answer bytes, in order.
pub(super) fn listed_bytes(bytes: &[usize]) -> String {
    bytes
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a reclaim's rotation did to an open window.
pub(super) struct Rotation {
    /// The window's opens from the reclaimed edit through a later edit under the fresh replica,
    /// the bytes each answer carried, and the subscriptions it held before and after.
    pub(in super::super) opens: usize,
    pub(in super::super) bytes: Vec<usize>,
    pub(in super::super) held: (usize, usize),
    /// The window's publications over the same span that put it back to loading.
    pub(in super::super) loads: usize,
    /// The replicas the deployment ran edits under, and the runs of the later edit.
    pub(in super::super) replicas: usize,
    pub(in super::super) later: usize,
}

/// docs/spec/sync/reclaim.yaml, Rotate, and docs/spec/sync/pages.yaml, Stateless: an edit of a
/// store whose window is open is answered `reclaimed`, the settle flips the edit before it, and
/// the store rotates to a fresh replica, which a later edit goes under.
/// The rotation keeps every page and no open names a replica, so the window opens nothing again
/// and never loads.
pub(super) fn rotation(pack: &str, dir: &Path, count: u32) -> Result<Rotation, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    let (opened, before) = (deployment.opened, deployment.windows.len());
    driven.published = Some(Vec::new());
    deployment.reclaiming = true;
    edit(&mut driven, "f")?;
    deployment.answer(&mut driven)?;
    deployment.flip(&mut driven)?;
    deployment.flipping = false;
    let runs = deployment.ran.len();
    edit(&mut driven, "g")?;
    deployment.answer(&mut driven)?;
    let opens = deployment.opened - opened;
    let bytes = deployment.opens[deployment.opens.len() - opens..].to_vec();
    let after = deployment.windows.len();
    let loads = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| {
            publication.subscribers.contains(&WINDOW) && publication.answer.is_none()
        })
        .count();
    let replicas: BTreeSet<&str> = deployment
        .ran
        .iter()
        .map(|(replica, _)| replica.as_str())
        .collect();
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    Ok(Rotation {
        opens,
        bytes,
        held: (before, after),
        loads,
        replicas: replicas.len(),
        later: deployment.ran.len() - runs,
    })
}

/// docs/spec/sync/pages.yaml, Stateless: a reclaim's rotation under an open window reopens
/// nothing, keeps the pages held and renders no stand-in.
pub(super) fn rotations(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        rotation(pack, &dir.join("rotation-n"), n)?,
        rotation(pack, &dir.join("rotation-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows, an open window, then an edit answered reclaimed and the store rotated: the window opened {} and {} times ([{}] and [{}] bytes), held {} then {} and {} then {} subscriptions, loaded {} and {} times; edits ran under {} and {} replicas, the later edit {} and {} times",
        10 * n,
        few.opens,
        many.opens,
        listed_bytes(&few.bytes),
        listed_bytes(&many.bytes),
        few.held.0,
        few.held.1,
        many.held.0,
        many.held.1,
        few.loads,
        many.loads,
        few.replicas,
        many.replicas,
        few.later,
        many.later
    );
    let mut pass = super::super::none(
        "Stateless",
        "opens of an open window a reclaim's rotation sent",
        "opens",
        u64::from(n),
        few.opens as u64,
        many.opens as u64,
    );
    pass &= super::super::none(
        "Deterministic",
        "loading stand-ins of an open window a reclaim's rotation rendered",
        "loads",
        u64::from(n),
        few.loads as u64,
        many.loads as u64,
    );
    Ok(pass
        && few.held.0 == few.held.1
        && many.held.0 == many.held.1
        && [few.replicas, many.replicas, few.later, many.later] == [2, 2, 1, 1])
}

/// docs/spec/sync/auth/partitions.yaml, Unpushed: a write lands once whatever a clear meets of its
/// push, its held record settles once the deployment's settle names it, and the partition then
/// stands on its next replica.
#[expect(clippy::too_many_lines, reason = "one venue's gates after another")]
pub(super) fn flights(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    for (flying, clears, venue) in [
        (false, 1, "answered"),
        (true, 1, "its answer lost on the wire"),
        (true, 2, "its answer lost on the wire, cleared twice"),
    ] {
        let (few, many) = (
            flight(
                pack,
                &dir.join(format!("flight-{flying}-{clears}-n")),
                n,
                flying,
                clears,
            )?,
            flight(
                pack,
                &dir.join(format!("flight-{flying}-{clears}-10n")),
                10 * n,
                flying,
                clears,
            )?,
        );
        println!(
            "stand {n} and {} rows, a held edit of row 0 pushed before a clear, {venue}: ran {} and {}, showed {} and {} after the clear, {} and {} once flipped, kept as {} and {} rejected revisions, the window loading {} and {} times and opened {} and {} times ([{}] and [{}] bytes); a later edit under the next replica {} and {}",
            10 * n,
            few.runs,
            many.runs,
            few.shown,
            many.shown,
            few.flipped,
            many.flipped,
            few.archived,
            many.archived,
            few.loads,
            many.loads,
            few.opens,
            many.opens,
            listed_bytes(&few.bytes),
            listed_bytes(&many.bytes),
            few.rotated,
            many.rotated
        );
        pass &= super::super::one(
            "Unpushed",
            &format!("deployment runs of a held edit pushed before a clear, {venue}"),
            "runs",
            u64::from(n),
            few.runs as u64,
            many.runs as u64,
        );
        // An edit answered before the clear left with the field copies it took; one whose answer
        // the clear met is kept for its replica to settle, and a flip of it is archived.
        let archive = if flying {
            super::super::one
        } else {
            super::super::none
        };
        pass &= archive(
            "Archive",
            &format!("rejected revisions a flipped held edit pushed before a clear keeps, {venue}"),
            "revisions",
            u64::from(n),
            few.archived as u64,
            many.archived as u64,
        );
        pass &= super::super::one(
            "Stateless",
            &format!("opens of the open window after a clear, {venue}"),
            "opens",
            u64::from(n),
            few.opens as u64,
            many.opens as u64,
        );
        pass &= few.flipped == "t0" && many.flipped == "t0" && few.rotated && many.rotated;
    }
    pass &= rotations(pack, dir, n)?;
    let (few, many) = (
        foreign(pack, &dir.join("foreign-n"), n)?,
        foreign(pack, &dir.join("foreign-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows, a held edit of row 0 on the wire at a clear, then another user: moved {} and {}, the window answered [{}] and [{}], {} and {} revisions, after its own edit {} and {}; its edit under the cleared replica or writer {} and {}",
        10 * n,
        few.moved,
        many.moved,
        few.trail.join(", "),
        many.trail.join(", "),
        few.archived,
        many.archived,
        few.edited,
        many.edited,
        few.crossed,
        many.crossed
    );
    let wrong = |foreign: &Foreign| {
        let shown = foreign
            .trail
            .iter()
            .filter(|title| !matches!(title.as_str(), "loading" | "t0"))
            .count();
        u64::try_from(shown).unwrap_or(u64::MAX)
            + u64::try_from(foreign.archived).unwrap_or(u64::MAX)
            + u64::from(foreign.edited != "t0g")
            + u64::from(foreign.crossed)
            + u64::from(!foreign.moved)
    };
    pass &= super::super::none(
        "Clear",
        "another user's views showing what a clear kept of a held edit on the wire",
        "views",
        u64::from(n),
        wrong(&few),
        wrong(&many),
    );
    Ok(pass)
}

/// docs/spec/queries/watches.yaml, Copied
pub(super) fn copies(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        copied(pack, &dir.join("copied-n"), n)?,
        copied(pack, &dir.join("copied-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows read by id and one absent, answered by the copy: {} and {} watch runs when a page rewrites a read row it does not show, {} and {} when the copy of the absent row is retitled (then showing {} and {}), {} and {} when this device edits the absent row; the window of the read rows took {} and {} runs for the first rewrite",
        10 * n,
        few.edit,
        many.edit,
        few.landed,
        many.landed,
        few.shown,
        many.shown,
        few.absent,
        many.absent,
        few.window,
        many.window
    );
    println!(
        "stand {n} and {} rows: {} and {} copied entries re-filed when one row of the window's copy joins, {} and {} when it leaves",
        10 * n,
        few.joined,
        many.joined,
        few.left,
        many.left
    );
    println!(
        "stand {n} and {} rows: {} and {} copied entries re-filed by one write of this device to a row of the window and the copy's answer after it",
        10 * n,
        few.own,
        many.own
    );
    let item = "Copied";
    let mut pass = few.joined > 0 && few.left > 0;
    for (name, few, many) in [
        (
            "copied entries re-filed when this device writes a row of a copy-answered window",
            few.own,
            many.own,
        ),
        (
            "copied entries re-filed when one row joins the copy of a watch",
            few.joined,
            many.joined,
        ),
        (
            "copied entries re-filed when one row leaves the copy of a watch",
            few.left,
            many.left,
        ),
    ] {
        pass &= super::super::flat(item, name, "entries", u64::from(n), few, many);
    }
    for (name, few, many) in [
        (
            "watch runs of a copy-answered watch reading rows by id when a page rewrites one it does not show",
            few.edit,
            many.edit,
        ),
        (
            "watch runs of a copy-answered watch when the copy of its absent row is retitled",
            few.landed,
            many.landed,
        ),
        (
            "watch runs of a copy-answered window when a page rewrites a row in it",
            few.window,
            many.window,
        ),
    ] {
        pass &= super::super::one(item, name, "runs", u64::from(n), few, many);
    }
    let edited = few.absent == 2 && many.absent == 2;
    println!(
        "{}",
        super::super::gate(
            item,
            "watch runs of a copy-answered watch when this device edits its absent row",
            "runs",
            (u64::from(n), 10 * u64::from(n)),
            (few.absent, many.absent),
            "= 2",
            edited,
        )
    );
    pass &= edited;
    let shown = "sx t0x";
    Ok(pass && few.shown == shown && many.shown == shown)
}

/// docs/spec/queries/watches.yaml, Copied
pub(super) fn rekeys(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        minted(pack, &dir.join("minted-n"), n)?,
        minted(pack, &dir.join("minted-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows: the absent row inserted here and answered under its hosted id took {} and {} watch runs, its later edit {} and {}, the edit's push answered {} and {}, the copy after it {} and {}, showing {} and {}",
        10 * n,
        few.rekeyed,
        many.rekeyed,
        few.edited,
        many.edited,
        few.settled,
        many.settled,
        few.landed,
        many.landed,
        few.shown,
        many.shown
    );
    let item = "Copied";
    let mut pass = true;
    for (name, at, at_m) in [
        (
            "watch runs of a copy-answered watch when the row it splices is inserted here and answered under its hosted id",
            few.rekeyed,
            many.rekeyed,
        ),
        (
            "watch runs of a copy-answered watch when this device then edits that row",
            few.edited,
            many.edited,
        ),
        (
            "watch runs of a copy-answered watch when the deployment answers that edit's push",
            few.settled,
            many.settled,
        ),
        (
            "watch runs of a copy-answered watch when the copy lands that row as this device edited it",
            few.landed,
            many.landed,
        ),
    ] {
        pass &= super::super::one(item, name, "runs", u64::from(n), at, at_m);
    }
    Ok(pass && few.shown == "se" && many.shown == "se")
}

pub(super) fn gates(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 40;
    for lists in [1, 3, 10] {
        let (runs, closed) = crowded(pack, &dir.join(format!("crowded-{lists}")), n, lists)?;
        println!(
            "stand {n} rows, {lists} lists sharing every end: going offline and one insert took {runs} watch runs, handed {closed} pinned ends"
        );
    }
    let small = paged(pack, &dir.join("n"), n)?;
    let large = paged(pack, &dir.join("10n"), 10 * n)?;
    println!(
        "stand {n} and {} rows: {} and {} pages ended past their stand, {} and {} with none",
        10 * n,
        small.behind,
        large.behind,
        small.unstood,
        large.unstood
    );
    let mut pass = small.behind > 0 && small.unstood > 0;
    pass &= super::super::none(
        "Stand",
        "pages the list ended before, online",
        "pages",
        u64::from(n),
        small.early,
        large.early,
    );
    for (at, venue) in ["online", "offline", "offline after inserts"]
        .iter()
        .enumerate()
    {
        pass &= listing("Stand", venue, n, small.venues[at], large.venues[at]);
    }
    pass &= venue(
        "Stand",
        "each page's last row withheld",
        n,
        &withheld(pack, &dir.join("withheld-n"), n)?,
        &withheld(pack, &dir.join("withheld-10n"), 10 * n)?,
    );
    pass &= upgrades(pack, dir, n)?;
    pass &= mixes(pack, dir, n)?;
    let (few, few_past) = unheld(pack, &dir.join("unheld-n"), n, 2)?;
    let (many, many_past) = unheld(pack, &dir.join("unheld-10n"), 10 * n, 2)?;
    let venue = "pages opened offline";
    pass &= listing("Complete", venue, n, few, many);
    pass &= super::super::none(
        "Complete",
        &format!("pages past the list's end, {venue}"),
        "pages",
        u64::from(n),
        few_past,
        many_past,
    );
    let (few, few_done) = reloaded(pack, &dir.join("reloaded-n"), n)?;
    let (many, many_done) = reloaded(pack, &dir.join("reloaded-10n"), 10 * n)?;
    let venue = "pages reloaded offline, a row deleted";
    pass &= listing("Complete", venue, n, few, many);
    pass &= super::super::none(
        "Complete",
        &format!("pages answered done, {venue}"),
        "pages",
        u64::from(n),
        few_done,
        many_done,
    );
    pass &= refusals(pack, dir, n)?;
    pass &= positions(pack, dir, n)?;
    pass &= bumped(pack, dir, n)?;
    pass &= shared(pack, dir, n)?;
    pass &= copies(pack, dir, 50)?;
    pass &= rekeys(pack, dir, 50)?;
    pass &= rejects(pack, dir, 50)?;
    pass &= clears(pack, dir, 50)?;
    pass &= flights(pack, dir, 50)?;
    pass &= schedules(pack, dir, 5)?;
    pass &= kinds_scheduled(pack, dir, 5)?;
    pass &= listing(
        "Taken",
        "pages reloaded offline over a split's half",
        n,
        taken(pack, &dir.join("taken-n"), n)?,
        taken(pack, &dir.join("taken-10n"), 10 * n)?,
    );
    pass &= rereads(pack, dir, n)?;
    Ok(pass)
}

/// docs/spec/queries/pagination.yaml, Refused
pub(super) fn refusals(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    for (held, withheld) in [(0, false), (2, false), (0, true), (2, true)] {
        let few = refused(
            pack,
            &dir.join(format!("refused-{held}-{withheld}-n")),
            n,
            held,
            withheld,
        )?;
        let many = refused(
            pack,
            &dir.join(format!("refused-{held}-{withheld}-10n")),
            10 * n,
            held,
            withheld,
        )?;
        let ends = if withheld {
            ", each page's last row withheld"
        } else {
            ""
        };
        let venue =
            format!("{held} pages held{ends}, then offline ending on a refused insert, online");
        pass &= refusal(("Refused", "refused rows listed"), &venue, n, &few, &many);
    }
    Ok(pass)
}
