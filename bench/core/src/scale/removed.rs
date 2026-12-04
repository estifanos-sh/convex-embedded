//! `removed <pack> <socket> [dir]`: the `removed` check's last stage
//! (`packages/embedded/bench/removed.ts`) over the real kernel and driver and the bench
//! application's deployment in process (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`).
//! Another client writes a row's optional held text (`nests.second`); the device holds the row on a
//! hosted watch (`nests:get`), writes the text again (`nests:second`), which lands and folds, and
//! the other client then removes it (docs/spec/fields/log.yaml, Removed), which the core's session
//! reads on its next connection: the device's watch shows the row with no key for the text, as the
//! deployment's row holds none, never its empty value. The page lands the row without the key before
//! the chunks that empty the field's head, which trails it (docs/spec/fields/base.yaml, Device).
//!
//! Then the negative case: the device writes the held text `borns.text` of a row holding no key
//! for it and of one holding it, by id alone, so each record waits on the settle that folds it
//! into its row (docs/spec/fields/sequencer.yaml, Lag), which the held scheduler keeps back past
//! the commit: the rows the pages land meanwhile, moved past the commit by another client's insert,
//! hold the deployment's row before that fold, and release it (docs/spec/sync/pages.yaml, Applied). The
//! device then inserts a row the watched page lists, its push answered only after the transitions
//! it moved, so the page write naming that row waits on the device's resolve
//! (docs/spec/sync/pages.yaml, Echo) while the settle's transition folds both records. Each write
//! stays visible through that wait and after it, as the deployment's rows hold it.
//!
//! Last, the live check's last stage: the device's later run of a row whose held text another
//! client removed after the device's write of it folded pushes no op on a presence register and
//! leaves the text absent on both sides, counted from the pushes the device sent.
//!
//! Then the live check's stages in its own order, each wait ended at the first frame after which
//! the watch shows the value and replication reads `idle`: the device's offline removal beside an
//! edit commits, for `idle` waits on the chunks a page moved a held field past
//! (docs/spec/sync/status.yaml, Idle).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const RUN: &str = "removed";

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn shown(driven: &Driven) -> Result<Option<Value>, String> {
    driven
        .shown(1)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()
}

/// What the device's watch showed of `second` after each step: written, then removed; and what
/// the deployment's row held then.
struct Shown {
    written: String,
    removed: String,
    deployed: String,
}

impl Shown {
    fn pass(&self) -> bool {
        self.written == "\"written and pushed\""
            && self.removed == "absent"
            && self.deployed == "absent"
    }
}

fn second(row: Option<&Value>) -> String {
    match row {
        Some(Value::Object(fields)) => match fields.get("second") {
            None => "absent".to_owned(),
            Some(Value::String(text)) => format!("{text:?}"),
            Some(other) => format!("{other:?}"),
        },
        other => format!("no row: {other:?}"),
    }
}

/// What the deployment's row holds of `second`, read over a connection of its own.
fn deployed(socket: &mut Socket) -> Result<String, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "nests:get", "args": [{ "run": RUN, "n": 0 }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let row = &transition["modifications"][0]["value"];
    Ok(match row.get("second") {
        None => "absent".to_owned(),
        Some(value) => value.to_string(),
    })
}

/// What the device's watch showed of each row's `text` while the page write waited on its resolve
/// and once everything was answered, and what the deployment's rows held.
struct Kept {
    resolving: bool,
    /// The jobs the held scheduler ran at its release: the settles that fold the two records.
    settles: u64,
    during: (String, String),
    after: (String, String),
    deployed: (String, String),
}

impl Kept {
    fn pass(&self) -> bool {
        let folded = || ("\"folded\"".to_owned(), "\"folded\"".to_owned());
        self.resolving
            && self.settles > 0
            && self.during == folded()
            && self.after == folded()
            && self.deployed == folded()
    }
}

fn text(rows: Option<&Value>, id: &str) -> String {
    let Some(Value::Array(rows)) = rows else {
        return format!("no rows: {rows:?}");
    };
    let row = rows.iter().find_map(|row| match row {
        Value::Object(fields) if fields.get("_id") == Some(&Value::String(id.to_owned())) => {
            Some(fields)
        }
        _ => None,
    });
    match row.map(|fields| fields.get("text")) {
        None => "no row".to_owned(),
        Some(None) => "absent".to_owned(),
        Some(Some(Value::String(text))) => format!("{text:?}"),
        Some(Some(other)) => format!("{other:?}"),
    }
}

fn texts(driven: &Driven, ids: (&str, &str)) -> Result<(String, String), String> {
    let rows = driven
        .shown(1)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()?;
    Ok((text(rows.as_ref(), ids.0), text(rows.as_ref(), ids.1)))
}

/// What the deployment's rows `ids` hold of `text`, read over a connection of its own.
fn deployed_texts(socket: &mut Socket, ids: (&str, &str)) -> Result<(String, String), String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "borns:rows", "args": [{ "run": KEPT }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let rows = transition["modifications"][0]["value"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let of = |id: &str| {
        rows.iter().find(|row| row["_id"] == id).map_or_else(
            || "no row".to_owned(),
            |row| match row.get("text") {
                None => "absent".to_owned(),
                Some(value) => value.to_string(),
            },
        )
    };
    Ok((of(ids.0), of(ids.1)))
}

const KEPT: &str = "removed-kept";

/// Hands the core the transitions its insert's push moved, that push's answer withheld, then the
/// held scheduler's settles: whether the core asked a resolve meanwhile, the settles run, and what
/// the watch showed of `ids` before the answer. The answer is handed last, and every frame the core
/// sent meanwhile is left for the deployment to answer.
fn withheld(
    driven: &mut Driven,
    socket: &mut Socket,
    ids: (&str, &str),
) -> Result<(bool, u64, (String, String)), String> {
    let mut stashed = Vec::new();
    let mut answers = Vec::new();
    let mut on = None;
    for effect in std::mem::take(&mut driven.wire) {
        match &effect {
            CoreEffect::Send {
                socket: at,
                message,
            } if message.contains(r#""type":"Mutation""#) => {
                on = Some(*at);
                for text in socket.sent(message)? {
                    let input = CoreInput::Frame {
                        socket: *at,
                        text: text.clone().into(),
                    };
                    if text.contains(r#""type":"MutationResponse""#) {
                        answers.push(input);
                    } else {
                        driven.drive(vec![input])?;
                    }
                }
            }
            _ => stashed.push(effect),
        }
    }
    let on = on.ok_or("the device sent no push of its insert")?;
    let (held, ..) = socket.jobs()?;
    let released = socket.released()?;
    let (ran, ..) = socket.jobs()?;
    driven.drive(
        released
            .into_iter()
            .map(|text| CoreInput::Frame {
                socket: on,
                text: text.into(),
            })
            .collect(),
    )?;
    let during = texts(driven, ids)?;
    stashed.append(&mut driven.wire);
    let resolving = stashed.iter().any(
        |effect| matches!(effect, CoreEffect::Send { message, .. } if message.contains("resolve")),
    );
    driven.wire = stashed;
    driven.drive(answers)?;
    Ok((resolving, ran - held, during))
}

fn kept(pack: &str, program: &str, dir: &Path) -> Result<Kept, String> {
    let mut driven = Driven::opened(pack, &dir.join("kept"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Kept, String> {
        socket.answer(&mut driven)?;
        let keyless = socket.write(
            "borns:insertUnset",
            &serde_json::json!({ "run": KEPT, "field": "text", "how": "patch", "last": "gone" }),
        )?;
        let keyed = socket.write(
            "borns:insert",
            &serde_json::json!({ "run": KEPT, "how": "alone", "field": "text", "last": "seed" }),
        )?;
        let (Some(keyless), Some(keyed)) = (keyless.as_str(), keyed.as_str()) else {
            return Err(format!("the inserts answered {keyless} and {keyed}"));
        };
        let ids = (keyless.to_owned(), keyed.to_owned());
        let ids = (ids.0.as_str(), ids.1.as_str());
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "borns:rows",
                &object(&[("run", Value::String(KEPT.to_owned()))]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        socket.hold()?;
        for id in [ids.0, ids.1] {
            driven.call(
                CallKind::Mutation,
                "borns:put",
                &object(&[
                    ("id", Value::String(id.to_owned())),
                    ("field", Value::String("text".to_owned())),
                    ("value", Value::String("folded".to_owned())),
                ]),
            )?;
        }
        socket.answer(&mut driven)?;
        // Another client's insert moves the page past the writes' commit, so on the next
        // connection its rows land, and release, the deployment's rows before the settles.
        socket.write(
            "borns:insert",
            &serde_json::json!({ "run": KEPT, "how": "alone", "field": "count", "last": 5 }),
        )?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "borns:insert",
            &object(&[
                ("run", Value::String(KEPT.to_owned())),
                ("how", Value::String("alone".to_owned())),
                ("field", Value::String("count".to_owned())),
                ("last", Value::Float64(2.0)),
            ]),
        )?;
        let (resolving, settles, during) = withheld(&mut driven, &mut socket, ids)?;
        socket.answer(&mut driven)?;
        let after = texts(&driven, ids)?;
        let deployed = deployed_texts(&mut socket, ids)?;
        Ok(Kept {
            resolving,
            settles,
            during,
            after,
            deployed,
        })
    })();
    socket.close();
    ran
}

fn removed(pack: &str, program: &str, dir: &Path) -> Result<Shown, String> {
    let mut driven = Driven::opened(pack, &dir.join("removed"), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Shown, String> {
        socket.answer(&mut driven)?;
        socket.write(
            "nests:seed",
            &serde_json::json!({ "run": RUN, "from": 0, "count": 1, "body": "body" }),
        )?;
        socket.write(
            "nests:second",
            &serde_json::json!({ "run": RUN, "n": 0, "second": "written" }),
        )?;
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(
                CallKind::Query,
                "nests:get",
                &object(&[
                    ("run", Value::String(RUN.to_owned())),
                    ("n", Value::Float64(0.0)),
                ]),
            ),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        // The first connection pulls no page for a watch added on it; the next one does.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.call(
            CallKind::Mutation,
            "nests:second",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(0.0)),
                ("second", Value::String("written and pushed".to_owned())),
            ]),
        )?;
        socket.answer(&mut driven)?;
        let written = second(shown(&driven)?.as_ref());
        socket.write("nests:second", &serde_json::json!({ "run": RUN, "n": 0 }))?;
        // The core's session reads another client's commit in the next transition it is handed.
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        let removed = second(shown(&driven)?.as_ref());
        let deployed = deployed(&mut socket)?;
        Ok(Shown {
            written,
            removed,
            deployed,
        })
    })();
    socket.close();
    ran
}

const UNSET: &str = "removed-unset";

/// `value` as Convex's JSON spells it, each item's `_id` left out, as the live check compares.
fn plain(value: &Value) -> serde_json::Value {
    match value {
        Value::Null | Value::CommitTs | Value::Bytes(_) => serde_json::Value::Null,
        Value::Int64(number) => serde_json::json!(number),
        Value::Float64(number) => {
            serde_json::from_str(&number.to_string()).unwrap_or(serde_json::Value::Null)
        }
        Value::Boolean(flag) => serde_json::json!(flag),
        Value::String(text) => serde_json::json!(text),
        Value::Array(items) => items.iter().map(plain).collect(),
        Value::Object(fields) => fields
            .iter()
            .filter(|(key, _)| *key != "_id")
            .map(|(key, item)| (key.to_owned(), plain(item)))
            .collect(),
    }
}

fn unnamed(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Array(items) => items.iter().map(unnamed).collect(),
        serde_json::Value::Object(fields) => fields
            .iter()
            .filter(|(key, _)| *key != "_id")
            .map(|(key, item)| (key.clone(), unnamed(item)))
            .collect(),
        other => other.clone(),
    }
}

/// What the device's watch `watch` shows of `field`: its value as JSON, `absent` with no key.
fn watched(driven: &Driven, watch: u32, field: &str) -> Result<String, String> {
    let row = shown_at(driven, watch)?;
    Ok(match row {
        Some(Value::Object(fields)) => fields
            .get(field)
            .map_or_else(|| "absent".to_owned(), |value| plain(value).to_string()),
        other => format!("no row: {other:?}"),
    })
}

fn shown_at(driven: &Driven, watch: u32) -> Result<Option<Value>, String> {
    driven
        .shown(watch)
        .map(|bytes| Value::decode(bytes).map_err(|_| "an undecodable answer".to_owned()))
        .transpose()
}

/// What the deployment's row `id` holds of `field`, read over a connection of its own.
fn deployed_row(socket: &mut Socket, id: &str, field: &str) -> Result<String, String> {
    let frame = serde_json::json!({
        "type": "ModifyQuerySet",
        "baseVersion": 0,
        "newVersion": 1,
        "modifications": [{ "type": "Add", "queryId": 0, "udfPath": "borns:row", "args": [{ "id": id }] }],
    });
    let answered = socket.read(&frame.to_string())?;
    let transition: serde_json::Value = answered
        .first()
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or("the deployment answered no transition")?;
    let row = &transition["modifications"][0]["value"];
    Ok(row
        .get(field)
        .map_or_else(|| "absent".to_owned(), |value| unnamed(value).to_string()))
}

/// One stage of a device's offline write of a held field the deployment then replays: what the
/// device's watch showed once its push was answered, what the deployment's row held then, and
/// what the stage wants of both.
struct Unset {
    stage: String,
    online: String,
    deployed: String,
    want: String,
}

impl Unset {
    fn pass(&self) -> bool {
        self.online == self.want && self.deployed == self.want
    }
}

/// The live check's stages a device's push replays (`packages/embedded/bench/removed.ts`;
/// docs/spec/fields/log.yaml, Removed), over a row another client inserted: the device removes a
/// held field offline (`borns:unset`, by patch and by replace) and its push removes it on the
/// deployment; it removes it again offline beside another client's write of it, which stands; and
/// its run of `borns:clear` empties or removes the text where the deployment's run does the other,
/// the deployment's run deciding.
fn unset(pack: &str, program: &str, dir: &Path) -> Result<Vec<Unset>, String> {
    let driven = Driven::opened(pack, &dir.join("unset"), true, &|_| Ok(()))?;
    let mut run = Unsets {
        driven,
        socket: Socket::open(program)?,
        watch: 0,
        stages: Vec::new(),
        idle: false,
    };
    let ran = run.all();
    run.socket.close();
    ran.map(|()| run.stages)
}

/// The device and the other client of [`unset`]'s stages, the watches it opened and what each
/// stage saw.
struct Unsets {
    driven: Driven,
    socket: Socket,
    watch: u32,
    stages: Vec<Unset>,
    /// Whether the last status the core reported read `idle`, where a stage reads them.
    idle: bool,
}

impl Unsets {
    fn all(&mut self) -> Result<(), String> {
        self.socket.answer(&mut self.driven)?;
        for (field, last, next, beside) in [
            (
                "text",
                serde_json::json!("written"),
                serde_json::json!("written and pushed"),
                serde_json::json!(" and pushed"),
            ),
            (
                "doc",
                serde_json::json!({ "items": [{ "n": 0 }, { "n": 1 }] }),
                serde_json::json!({ "items": [{ "n": 0 }, { "n": 1 }, { "n": 2 }] }),
                serde_json::json!({ "items": [{ "n": 0 }, { "n": 1 }, { "n": 2 }] }),
            ),
            (
                "count",
                serde_json::json!(5),
                serde_json::json!(6),
                serde_json::json!(1),
            ),
        ] {
            for how in ["patch", "replace"] {
                self.removal(field, how, (&last, &next, &beside))?;
            }
        }
        for (held, decided, want) in [("empty", "remove", "absent"), ("remove", "empty", "\"\"")] {
            self.clear(held, decided, want)?;
        }
        for held in ["remove", "empty"] {
            for decided in ["remove", "empty"] {
                self.beside(held, decided)?;
            }
        }
        self.reopened()?;
        self.presence()?;
        for (field, last, next, beside) in [
            (
                "text",
                serde_json::json!("written"),
                serde_json::json!("written and pushed"),
                serde_json::json!(" and pushed"),
            ),
            (
                "doc",
                serde_json::json!({ "items": [{ "n": 0 }, { "n": 1 }] }),
                serde_json::json!({ "items": [{ "n": 0 }, { "n": 1 }, { "n": 2 }] }),
                serde_json::json!({ "items": [{ "n": 0 }, { "n": 1 }, { "n": 2 }] }),
            ),
            (
                "count",
                serde_json::json!(5),
                serde_json::json!(6),
                serde_json::json!(1),
            ),
        ] {
            for how in ["patch", "replace"] {
                self.window(field, how, (&last, &next, &beside))?;
            }
        }
        Ok(())
    }

    /// The live check's stage in its own order (`packages/embedded/bench/removed.ts`), each wait
    /// ended as its `agreed` ends one: once the device's watch shows the value and its replication
    /// reads `idle`, judged after each frame handed. The device removes a held field offline and
    /// opens again offline, then online; another client writes it; the device writes it online and,
    /// once that reads `idle`, removes it offline beside another client's write. Every offline
    /// removal commits on the device: `idle` is not reported while a held field's chunks are owed
    /// (docs/spec/sync/status.yaml, Idle), so the head no longer trails the row it shows
    /// (docs/spec/fields/base.yaml, Trailing).
    fn window(
        &mut self,
        field: &str,
        how: &str,
        (last, next, beside): (&serde_json::Value, &serde_json::Value, &serde_json::Value),
    ) -> Result<(), String> {
        let (id, _) = self.watching(&serde_json::json!({
            "run": format!("{UNSET}-window-{how}-{field}"), "how": "alone", "field": field, "last": last,
        }))?;
        self.cycle()?;
        let unset = [
            ("id", string(&id)),
            ("field", string(field)),
            ("how", string(how)),
        ];
        self.offline()?;
        let mut refused = Vec::new();
        if let Err(error) = self.call("borns:unset", &unset) {
            refused.push(format!("offline: {error}"));
        }
        self.driven.relaunch(false)?;
        self.driven.relaunch(true)?;
        self.watch = 0;
        self.driven.heard = Some(Vec::new());
        self.idle = false;
        self.socket.answer(&mut self.driven)?;
        let watch = self.watch(&id)?;
        let place = (watch, field);
        self.agreed(place, "absent")?;
        self.put(&id, field, next)?;
        self.socket.moved(&mut self.driven)?;
        self.agreed(place, &next.to_string())?;
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "borns:put",
                &object(&[
                    ("id", string(&id)),
                    ("field", string(field)),
                    ("value", Value::parse(&last.to_string())?),
                ]),
            ),
        }])?;
        self.agreed(place, &last.to_string())?;
        if let Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) =
            self.driven.settled(call)
        {
            refused.push(format!("online: {}", failure.message));
        }
        self.offline()?;
        if let Err(error) = self.call("borns:unset", &unset) {
            refused.push(format!("beside an edit: {error}"));
        }
        self.put(&id, field, next)?;
        self.driven.heard = None;
        let failed = !refused.is_empty();
        refused.insert(
            0,
            format!("{how} {field} in the live order, each wait ended at idle"),
        );
        self.settled(refused.join("; "), (&id, watch, field), &beside.to_string())?;
        if failed && let Some(stage) = self.stages.last_mut() {
            stage.online = format!("refused, then {}", stage.online);
        }
        Ok(())
    }

    /// Hands the core the deployment's frames one at a time until the watch shows `want` of
    /// `field` and replication reads `idle`, as the live check's `agreed` waits, or until the core
    /// asks for nothing more.
    fn agreed(&mut self, (watch, field): (u32, &str), want: &str) -> Result<(), String> {
        loop {
            if self.idle() && watched(&self.driven, watch, field)? == want {
                return Ok(());
            }
            if !self.socket.framed(&mut self.driven)? {
                return Ok(());
            }
        }
    }

    /// Whether the last status the core reported reads `online` with nothing queued or in flight.
    fn idle(&mut self) -> bool {
        for effect in self.driven.heard.replace(Vec::new()).into_iter().flatten() {
            if let CoreEffect::Status { status } = effect {
                self.idle = matches!(status.phase, ReplicationPhase::Online)
                    && !status.queued
                    && status.inflight_mutations == 0;
            }
        }
        self.idle
    }

    /// The live check's last stage: another client inserts a row with a held text, the device
    /// writes it and the write folds, then the other client removes it, and the device's later run
    /// writes another field of that row. A held field's presence is its row's key, so no row the
    /// device pushes carries an op on a presence register and the text stays absent on both
    /// sides (docs/spec/fields/log.yaml, Removed).
    fn presence(&mut self) -> Result<(), String> {
        let (id, watch) = self.watching(&serde_json::json!({
            "run": format!("{UNSET}-presence"), "how": "alone", "field": "text", "last": "written",
        }))?;
        self.cycle()?;
        self.call(
            "borns:put",
            &[
                ("id", string(&id)),
                ("field", string("text")),
                ("value", string("written and pushed")),
            ],
        )?;
        self.socket.answer(&mut self.driven)?;
        self.cycle()?;
        self.cycle()?;
        self.socket.write(
            "borns:unset",
            &serde_json::json!({ "id": id, "field": "text", "how": "patch" }),
        )?;
        self.cycle()?;
        self.cycle()?;
        let place = (id.as_str(), watch, "text");
        self.seen("the deployment removed the text the device wrote", place)?;
        self.socket.heard = Some(Vec::new());
        self.call(
            "borns:put",
            &[
                ("id", string(&id)),
                ("field", string("tag")),
                ("value", string("ran")),
            ],
        )?;
        self.socket.answer(&mut self.driven)?;
        self.cycle()?;
        self.cycle()?;
        let heard = self.socket.heard.take().unwrap_or_default();
        let mut found = Presence::default();
        for text in &heard {
            if let Ok(frame) = serde_json::from_str::<serde_json::Value>(text)
                && frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
            {
                found.pushes += 1;
                found.walk(&frame)?;
            }
        }
        self.stages.push(Unset {
            stage: format!(
                "a device's run of a row whose held text the deployment removed: {} pushes, {} field rows, {} held entries, {} presence ops",
                found.pushes, found.rows, found.held, found.ops
            ),
            online: format!(
                "{}, {} presence ops",
                watched(&self.driven, watch, "text")?,
                found.ops
            ),
            deployed: format!(
                "{}, {} presence ops",
                deployed_row(&mut self.socket, &id, "text")?,
                found.ops
            ),
            want: "absent, 0 presence ops".to_owned(),
        });
        Ok(())
    }

    /// The device's run of `borns:clear` removes or empties the text (`held`) while another
    /// client types beside what the device read, and the deployment's run does `decided`: the
    /// deployment's run authors what the device's did, a removal what a write of the empty value
    /// authors (docs/spec/fields/log.yaml, Removed), so the typing stands for every pair.
    fn beside(&mut self, held: &str, decided: &str) -> Result<(), String> {
        let (id, watch) = self.watching(&serde_json::json!({
            "run": format!("{UNSET}-beside-{held}-{decided}"), "how": "alone", "field": "text", "last": "written",
        }))?;
        self.put(&id, "tag", &serde_json::json!(held))?;
        self.cycle()?;
        self.offline()?;
        self.call("borns:clear", &[("id", string(&id))])?;
        self.put(&id, "tag", &serde_json::json!(decided))?;
        self.put(&id, "text", &serde_json::json!("written and pushed"))?;
        self.settled(
            format!(
                "the device's run {held}s beside another client's typing, the deployment's {decided}s"
            ),
            (&id, watch, "text"),
            "\" and pushed\"",
        )
    }

    /// The device's run empties the text where the deployment's removes it, and the store reopens
    /// offline once the push is answered, before the settle folds it (the scheduler held): the
    /// view reads absent as the row does, answered, reopened and folded alike, never the empty
    /// value it swaps from (docs/spec/fields/log.yaml, Removed; docs/spec/principles.yaml, Deterministic).
    fn reopened(&mut self) -> Result<(), String> {
        let (id, watch) = self.watching(&serde_json::json!({
            "run": format!("{UNSET}-reopened"), "how": "alone", "field": "text", "last": "written",
        }))?;
        self.put(&id, "tag", &serde_json::json!("empty"))?;
        self.cycle()?;
        self.offline()?;
        self.call("borns:clear", &[("id", string(&id))])?;
        self.put(&id, "tag", &serde_json::json!("remove"))?;
        self.socket.hold()?;
        self.cycle()?;
        let place = (id.as_str(), watch, "text");
        self.seen(
            "the device's run empties, the deployment's removes: answered",
            place,
        )?;
        self.driven.reopen()?;
        self.watch = 0;
        self.offline()?;
        let watch = self.watch(&id)?;
        let place = (id.as_str(), watch, "text");
        self.seen(
            "the device's run empties, the deployment's removes: reopened offline before the fold",
            place,
        )?;
        self.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        self.socket.answer(&mut self.driven)?;
        self.socket.release(&mut self.driven)?;
        self.cycle()?;
        self.seen(
            "the device's run empties, the deployment's removes: reopened and folded",
            place,
        )
    }

    /// What the device's watch and the deployment's row hold of `field` now, wanted absent.
    fn seen(&mut self, stage: &str, (id, watch, field): (&str, u32, &str)) -> Result<(), String> {
        self.stages.push(Unset {
            stage: stage.to_owned(),
            online: watched(&self.driven, watch, field)?,
            deployed: deployed_row(&mut self.socket, id, field)?,
            want: "absent".to_owned(),
        });
        Ok(())
    }

    fn removal(
        &mut self,
        field: &str,
        how: &str,
        (last, next, beside): (&serde_json::Value, &serde_json::Value, &serde_json::Value),
    ) -> Result<(), String> {
        let (id, watch) = self.watching(&serde_json::json!({
            "run": format!("{UNSET}-{how}-{field}"), "how": "alone", "field": field, "last": last,
        }))?;
        self.cycle()?;
        let unset = [
            ("id", string(&id)),
            ("field", string(field)),
            ("how", string(how)),
        ];
        self.offline()?;
        self.call("borns:unset", &unset)?;
        self.settled(format!("{how} {field}"), (&id, watch, field), "absent")?;
        self.put(&id, field, last)?;
        self.cycle()?;
        self.offline()?;
        self.call("borns:unset", &unset)?;
        self.put(&id, field, next)?;
        self.settled(
            format!("{how} {field}, beside another client's write"),
            (&id, watch, field),
            &beside.to_string(),
        )
    }

    fn clear(&mut self, held: &str, decided: &str, want: &str) -> Result<(), String> {
        let (id, watch) = self.watching(&serde_json::json!({
            "run": format!("{UNSET}-{held}"), "how": "alone", "field": "text", "last": "written",
        }))?;
        self.put(&id, "tag", &serde_json::json!(held))?;
        self.cycle()?;
        self.offline()?;
        self.call("borns:clear", &[("id", string(&id))])?;
        self.put(&id, "tag", &serde_json::json!(decided))?;
        self.settled(
            format!("the device's run {held}s, the deployment's {decided}s"),
            (&id, watch, "text"),
            want,
        )
    }

    /// Two offline and online turns, the push answered in the first and its rows landed by the
    /// second, then what the device's watch and the deployment's row hold.
    fn settled(
        &mut self,
        stage: String,
        (id, watch, field): (&str, u32, &str),
        want: &str,
    ) -> Result<(), String> {
        self.cycle()?;
        self.cycle()?;
        self.stages.push(Unset {
            stage,
            online: watched(&self.driven, watch, field)?,
            deployed: deployed_row(&mut self.socket, id, field)?,
            want: want.to_owned(),
        });
        Ok(())
    }

    fn offline(&mut self) -> Result<(), String> {
        self.driven
            .drive(vec![CoreInput::Network { online: false }])?;
        self.socket.answer(&mut self.driven).map(drop)
    }

    fn cycle(&mut self) -> Result<(), String> {
        self.offline()?;
        self.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        self.socket.answer(&mut self.driven).map(drop)
    }

    fn put(&mut self, id: &str, field: &str, value: &serde_json::Value) -> Result<(), String> {
        self.socket
            .write(
                "borns:put",
                &serde_json::json!({ "id": id, "field": field, "value": value }),
            )
            .map(drop)
    }

    fn call(&mut self, name: &str, args: &[(&str, Value)]) -> Result<(), String> {
        self.driven
            .call(CallKind::Mutation, name, &object(args))
            .map(drop)
    }

    /// Another client inserts `row`, and the device watches it hosted.
    fn watching(&mut self, row: &serde_json::Value) -> Result<(String, u32), String> {
        let id = self.socket.write("borns:insert", row)?;
        let id = id
            .as_str()
            .ok_or_else(|| format!("the insert answered {id}"))?
            .to_owned();
        let watch = self.watch(&id)?;
        Ok((id, watch))
    }

    /// The device watches the row `id` hosted.
    fn watch(&mut self, id: &str) -> Result<u32, String> {
        self.watch += 1;
        self.driven.drive(vec![CoreInput::Watch {
            watch: self.watch,
            provider: 0,
            request: request(
                CallKind::Query,
                "borns:row",
                &object(&[("id", Value::String(id.to_owned()))]),
            ),
            hosted: true,
        }])?;
        self.socket.answer(&mut self.driven)?;
        Ok(self.watch)
    }
}

/// What the device's pushes carried: field log rows, held entries, and the ops among them on a
/// field's presence register (docs/spec/fields/log.yaml, Removed).
#[derive(Default)]
struct Presence {
    pushes: u64,
    rows: u64,
    held: u64,
    ops: u64,
}

impl Presence {
    fn walk(&mut self, value: &serde_json::Value) -> Result<(), String> {
        match value {
            serde_json::Value::Array(items) => {
                for item in items {
                    self.walk(item)?;
                }
            }
            serde_json::Value::Object(fields) => {
                if let (Some(serde_json::Value::String(_)), Some(bytes)) = (
                    fields.get("field"),
                    fields.get("row").and_then(|row| row["$bytes"].as_str()),
                ) {
                    self.rows += 1;
                    let row = sequence::fold::Row::decode(&super::driver::unbase64(bytes))
                        .map_err(|_| "an undecodable field row".to_owned())?;
                    self.ops += u64::try_from(
                        row.ops
                            .iter()
                            .filter(|op| sequence::Step::present(&op.path))
                            .count(),
                    )
                    .unwrap_or(u64::MAX);
                    return Ok(());
                }
                if fields.contains_key("counter") && fields.contains_key("rows") {
                    self.held += 1;
                }
                if let Some(serde_json::Value::Array(address)) = fields.get("address")
                    && address.iter().any(|key| key == "$presence")
                {
                    self.ops += 1;
                }
                for item in fields.values() {
                    self.walk(item)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn string(text: &str) -> Value {
    Value::String(text.to_owned())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale removed <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/removed"),
        std::path::PathBuf::from,
    );
    let ran = removed(pack, program, &dir);
    let held = kept(pack, program, &dir);
    let unsets = unset(pack, program, &dir);
    std::fs::remove_dir_all(&dir).ok();
    let (pass, line) = match &ran {
        Ok(shown) => (
            shown.pass(),
            serde_json::json!({
                "gate": "a held text another client removes after the device's write folded shows no key on the device",
                "written": shown.written,
                "removed": shown.removed,
                "deployed": shown.deployed,
                "pass": shown.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "removed", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    let (kept, line) = match &held {
        Ok(held) => (
            held.pass(),
            serde_json::json!({
                "gate": "a folded own write of a held text stays shown over a keyless row and a keyed one while a page write waits on its resolve",
                "resolving": held.resolving,
                "settles": held.settles,
                "during": [held.during.0, held.during.1],
                "after": [held.after.0, held.after.1],
                "deployed": [held.deployed.0, held.deployed.1],
                "pass": held.pass(),
            }),
        ),
        Err(error) => (
            false,
            serde_json::json!({ "gate": "removed kept", "error": error, "pass": false }),
        ),
    };
    println!("gate {line}");
    let unsetting = match &unsets {
        Ok(stages) => {
            for stage in stages {
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!("a device's offline removal of a held field, replayed: {}", stage.stage),
                        "online": stage.online,
                        "deployed": stage.deployed,
                        "want": stage.want,
                        "pass": stage.pass(),
                    })
                );
            }
            stages.iter().all(Unset::pass)
        }
        Err(error) => {
            println!(
                "gate {}",
                serde_json::json!({ "gate": "removed unset", "error": error, "pass": false })
            );
            false
        }
    };
    if pass && kept && unsetting {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
