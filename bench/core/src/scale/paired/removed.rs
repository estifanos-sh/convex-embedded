//! `removed <pack> <socket> [dir]`: optional fields a device removes, over the bench
//! application's deployment in process as `paired.rs` plays it. Alice's device holds one `borns`
//! row per optional field (a collaborative text, doc and count, and a plain string) and way of
//! removing it, each holding all four, landed online and each watched. Online, and in a second
//! world offline, she removes the field, by a patch naming it `undefined` or by a replace that
//! leaves it out (`borns:unset`), as Convex removes a field either way (docs/spec/fields/log.yaml,
//! Removed): it is absent from her store's read at once, from the deployment's row once she is
//! online and synced, and from her store's read then, while a patch leaves the row's other fields
//! standing. A field emptied and then removed ends without its key, and one removed and then
//! written empty ends with it, on her device and the deployment, whoever ran the last write. Then,
//! in a world of her device and Bob's per case, the text's follow outlives every way a page comes
//! to carry the row without it, removed by either device, hidden from its reader or with a write
//! of hers pending: each write reaches the deployment once or is kept `rejected`, and her reads go
//! on answering (docs/spec/sync/driver.yaml, Follow).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CoreInput};
use value::Value;

use super::{World, object, request};

const FIELDS: [&str; 4] = ["text", "doc", "count", "tag"];
const HOWS: [&str; 2] = ["patch", "replace"];

fn run_of(field: &str, how: &str) -> String {
    format!("removed-{field}-{how}")
}

/// The fields of `row` among [`FIELDS`] that are absent and present, where `field` is the removed
/// one: whether it is absent, and how many of the others stand.
fn judged(row: Option<&Value>, field: &str) -> (bool, u64) {
    let Some(row) = row else {
        return (false, 0);
    };
    let others = FIELDS
        .iter()
        .filter(|other| **other != field && row.get(other).is_some())
        .count() as u64;
    (row.get(field).is_none(), others)
}

/// The same of a deployment row.
fn hosted(row: Option<&serde_json::Value>, field: &str) -> (bool, u64) {
    let Some(row) = row else {
        return (false, 0);
    };
    let others = FIELDS
        .iter()
        .filter(|other| **other != field && row.get(other).is_some())
        .count() as u64;
    (row.get(field).is_none(), others)
}

type Counted = Vec<(String, &'static str, u64, u64)>;

/// Device 0's read of row `id`, none while it loads.
fn read(world: &mut World, id: &Value) -> Result<Option<Value>, String> {
    world.loaded(
        0,
        CallKind::Query,
        "borns:row",
        &object(&[("id", id.clone())]),
    )
}

/// One full `borns` row per field and way of removing it, landed and watched: each its field, its
/// way and its id.
fn seeded(world: &mut World) -> Result<Vec<(&'static str, &'static str, Value)>, String> {
    let mut ids = Vec::new();
    for field in FIELDS {
        for how in HOWS {
            let id = world.call(
                0,
                CallKind::Mutation,
                "borns:insert",
                &object(&[
                    ("run", Value::String(run_of(field, how))),
                    ("how", Value::String("replace".to_owned())),
                    ("field", Value::String("text".to_owned())),
                    ("last", Value::String("seed".to_owned())),
                ]),
            )?;
            world.call(
                0,
                CallKind::Mutation,
                "borns:put",
                &object(&[
                    ("id", id.clone()),
                    ("field", Value::String("tag".to_owned())),
                    ("value", Value::String("tagged".to_owned())),
                ]),
            )?;
            ids.push((field, how, id));
        }
    }
    // Each row held by a watch of it, as an app showing it holds it, so her store covers its read
    // offline (Principle 4).
    let peer = world.peers.first_mut().ok_or("no device")?;
    let provider = peer.provider;
    let watches = (100..)
        .zip(&ids)
        .map(|(watch, (_, _, id))| CoreInput::Watch {
            watch,
            provider,
            request: request(CallKind::Query, "borns:row", &object(&[("id", id.clone())])),
            hosted: true,
        });
    peer.driven.drive(watches.collect())?;
    world.settle()?;
    Ok(ids)
}

fn measured(pack: &str, program: &str, dir: &Path, offline: bool) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let ids = seeded(&mut world)?;
    if offline {
        world.network(0, false)?;
    }
    let mut shown = 0;
    for (field, how, id) in &ids {
        world.loaded(
            0,
            CallKind::Mutation,
            "borns:unset",
            &object(&[
                ("id", id.clone()),
                ("field", Value::String((*field).to_owned())),
                ("how", Value::String((*how).to_owned())),
            ]),
        )?;
        shown += u64::from(judged(read(&mut world, id)?.as_ref(), field).0);
    }
    if offline {
        world.network(0, true)?;
    }
    world.settle()?;
    let rows = world.socket.rows("borns")?;
    let (mut synced, mut deployed, mut kept, mut kept_deployed) = (0, 0, 0, 0);
    for (field, how, id) in &ids {
        let (absent, others) = judged(read(&mut world, id)?.as_ref(), field);
        synced += u64::from(absent);
        let run = run_of(field, how);
        let (gone, standing) = hosted(rows.iter().find(|row| row["run"] == run.as_str()), field);
        deployed += u64::from(gone);
        if *how == "patch" {
            kept += others;
            kept_deployed += standing;
        }
    }
    world.socket.close();
    let all = (FIELDS.len() * HOWS.len()) as u64;
    let others = (FIELDS.len() * (FIELDS.len() - 1)) as u64;
    let world = if offline { "offline" } else { "online" };
    let named = |what: &str| format!("{what}, removed {world}");
    Ok(vec![
        (
            named("removed fields absent from the device's read at once"),
            "fields",
            shown,
            all,
        ),
        (
            named("removed fields absent from the deployment's row"),
            "fields",
            deployed,
            all,
        ),
        (
            named("removed fields absent from the device's read once synced"),
            "fields",
            synced,
            all,
        ),
        (
            named("other fields a patch left on the device's row"),
            "fields",
            kept,
            others,
        ),
        (
            named("other fields a patch left on the deployment's row"),
            "fields",
            kept_deployed,
            others,
        ),
    ])
}

/// A value of `field` that is not its kind's empty one.
fn full(field: &str) -> Value {
    match field {
        "text" => Value::String("seed".to_owned()),
        "count" => Value::Float64(1.0),
        _ => object(&[(
            "items",
            Value::Array(vec![object(&[("n", Value::Float64(0.0))])]),
        )]),
    }
}

/// The collaborative fields [`keyed`] writes, each with its kind's empty value.
fn empties() -> [(&'static str, Value); 3] {
    [
        ("text", Value::String(String::new())),
        ("doc", object(&[])),
        ("count", Value::Float64(0.0)),
    ]
}

/// How a field comes to its kind's empty value and its key to move.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keyed {
    /// Emptied, then removed by a patch.
    Patched,
    /// Emptied, then removed by a replace.
    Replaced,
    /// Inserted empty, which starts no field, then removed.
    Unstarted,
    /// Emptied, then removed by a run no device made.
    Hosted,
    /// Removed, then written empty.
    Written,
    /// Inserted without it, then written empty.
    Stated,
}

impl Keyed {
    const ALL: [Self; 6] = [
        Self::Patched,
        Self::Replaced,
        Self::Unstarted,
        Self::Hosted,
        Self::Written,
        Self::Stated,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Patched => "emptied, then removed by a patch",
            Self::Replaced => "emptied, then removed by a replace",
            Self::Unstarted => "inserted empty, then removed",
            Self::Hosted => "emptied, then removed by the deployment's own run",
            Self::Written => "removed, then written empty",
            Self::Stated => "inserted without it, then written empty",
        }
    }

    /// Alice's writes of `field` over a row holding it.
    fn writes(self, field: &str, empty: &Value, id: &Value) -> Vec<(&'static str, Value)> {
        let args = |name: &str, value: Value| {
            object(&[
                ("id", id.clone()),
                ("field", Value::String(field.to_owned())),
                (name, value),
            ])
        };
        let empties = || ("borns:put", args("value", empty.clone()));
        let removes = |how: &str| ("borns:unset", args("how", Value::String(how.to_owned())));
        match self {
            Self::Patched => vec![empties(), removes("patch")],
            Self::Replaced => vec![empties(), removes("replace")],
            Self::Unstarted => vec![removes("patch")],
            Self::Hosted | Self::Stated => vec![empties()],
            Self::Written => vec![removes("patch"), empties()],
        }
    }
}

/// Each case's fields as the deployment's row and Alice's read hold them once synced, over her one
/// device: the last write decides whether the row holds the key, as plain Convex's does
/// (docs/spec/fields/log.yaml, Removed).
fn keyed(pack: &str, program: &str, dir: &Path, offline: bool) -> Result<Counted, String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut ids = Vec::new();
    for case in Keyed::ALL {
        for (field, empty) in empties() {
            let (inserted, last) = match case {
                Keyed::Unstarted => (field, empty.clone()),
                Keyed::Stated if field == "text" => ("count", full("count")),
                Keyed::Stated => ("text", full("text")),
                _ => (field, full(field)),
            };
            let run = format!("{field} {}", case.name());
            let args = object(&[
                ("run", Value::String(run)),
                ("how", Value::String("alone".to_owned())),
                ("field", Value::String(inserted.to_owned())),
                ("last", last),
            ]);
            let id = world.call(0, CallKind::Mutation, "borns:insert", &args)?;
            ids.push((case, field, empty, id));
        }
    }
    world.settle()?;
    if offline {
        world.network(0, false)?;
    }
    for (case, field, empty, id) in &ids {
        for (path, args) in case.writes(field, empty, id) {
            world.loaded(0, CallKind::Mutation, path, &args)?;
        }
    }
    if offline {
        world.network(0, true)?;
    }
    world.settle()?;
    let named = |row: &serde_json::Value, case: Keyed, field: &str| {
        row["run"] == format!("{field} {}", case.name()).as_str()
    };
    let rows = world.socket.rows("borns")?;
    for (field, _) in empties() {
        let row = rows.iter().find(|row| named(row, Keyed::Hosted, field));
        let id = &row.ok_or("no deployed row")?["_id"];
        let args = serde_json::json!({ "id": id, "field": field, "how": "patch" });
        world.socket.write("borns:unset", &args)?;
    }
    world.settle()?;
    let rows = world.socket.rows("borns")?;
    let online = if offline { "offline" } else { "online" };
    let mut counted: Counted = Vec::new();
    for case in Keyed::ALL {
        let absent = !matches!(case, Keyed::Written | Keyed::Stated);
        let (mut deployed, mut shown) = (0, 0);
        for (_, field, _, id) in ids.iter().filter(|(at, ..)| *at == case) {
            let row = rows.iter().find(|row| named(row, case, field));
            deployed += u64::from(hosted(row, field).0 == absent);
            shown += u64::from(judged(read(&mut world, id)?.as_ref(), field).0 == absent);
        }
        for (what, count) in [("deployment's row", deployed), ("device's read", shown)] {
            counted.push((
                format!(
                    "fields whose key the {what} holds as the last write left it, {} {online}",
                    case.name()
                ),
                "fields",
                count,
                3,
            ));
        }
    }
    world.socket.close();
    Ok(counted)
}

/// The way a page comes to carry a row without its text (docs/spec/fields/log.yaml, Removed).
#[derive(Clone, Copy)]
enum Case {
    /// Alice removes it, then sets it again.
    Again,
    /// Alice removes it, then sets it again offline.
    Offline,
    /// Alice removes it, then Bob sets it again.
    Theirs,
    /// Alice removes it offline while Bob writes another value, which stands beside the removal.
    Beside,
    /// Alice watches only `borns:shown`, which hides it once the tag says so, then Bob writes it.
    Hidden,
    /// Alice watches `borns:row` and `borns:shown`; the second hides it, then Bob writes it.
    Paged,
    /// Bob removes it while Alice's own write of it is pending offline.
    Queued,
    /// The same, Alice's write one whose run refuses a removed text.
    Refused,
}

impl Case {
    const ALL: [Self; 8] = [
        Self::Again,
        Self::Offline,
        Self::Theirs,
        Self::Beside,
        Self::Hidden,
        Self::Paged,
        Self::Queued,
        Self::Refused,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Again => "removed and set again by its device",
            Self::Theirs => "removed and set again by another device",
            Self::Beside => "removed offline by its device while another writes it",
            Self::Hidden => "a page its reader may not see the text on",
            Self::Paged => "one page hiding the text while another returns it",
            Self::Offline => "removed and set again offline by its device",
            Self::Queued => "removed by another device while its own write is pending",
            Self::Refused => "removed by another device while its own refused write is pending",
        }
    }

    /// The queries Alice watches the row through.
    const fn watched(self) -> &'static [&'static str] {
        match self {
            Self::Hidden => &["borns:shown"],
            Self::Paged => &["borns:row", "borns:shown"],
            Self::Again
            | Self::Offline
            | Self::Theirs
            | Self::Beside
            | Self::Queued
            | Self::Refused => &["borns:row"],
        }
    }

    /// The text the deployment's row ends with, none where it ends removed.
    const fn ends(self) -> Option<&'static str> {
        match self {
            Self::Again | Self::Offline | Self::Beside => Some("again"),
            Self::Theirs | Self::Hidden | Self::Paged => Some("his"),
            Self::Queued => Some("mine"),
            Self::Refused => None,
        }
    }

    /// The text Alice's read ends with, none where her reader may not see it.
    const fn shown(self) -> Option<&'static str> {
        match self {
            Self::Hidden => None,
            _ => self.ends(),
        }
    }

    /// The `rejected` revisions the devices end holding that the application's run decided, its
    /// `REMOVED` (docs/spec/mutations/revisions.yaml, Called).
    const fn rejected(self) -> u64 {
        match self {
            Self::Refused => 1,
            _ => 0,
        }
    }
}

/// Device `at`'s read of row `id` through `query`, none while it loads.
fn read_at(world: &mut World, at: usize, query: &str, id: &Value) -> Result<Option<Value>, String> {
    world.loaded(at, CallKind::Query, query, &object(&[("id", id.clone())]))
}

/// Device `at` patches row `id`'s `field` to `value`: whether the write settled.
fn put(world: &mut World, at: usize, id: &Value, field: &str, value: &str) -> Result<bool, String> {
    Ok(world
        .loaded(
            at,
            CallKind::Mutation,
            "borns:put",
            &object(&[
                ("id", id.clone()),
                ("field", Value::String(field.to_owned())),
                ("value", Value::String(value.to_owned())),
            ]),
        )?
        .is_some())
}

/// Device `at` removes row `id`'s text by a patch: whether the write settled.
fn unset(world: &mut World, at: usize, id: &Value) -> Result<bool, String> {
    Ok(world
        .loaded(
            at,
            CallKind::Mutation,
            "borns:unset",
            &object(&[
                ("id", id.clone()),
                ("field", Value::String("text".to_owned())),
                ("how", Value::String("patch".to_owned())),
            ]),
        )?
        .is_some())
}

/// The case's writes over row `id` after it landed and was watched: those that settled.
fn acted(world: &mut World, id: &Value, case: Case) -> Result<u64, String> {
    let mut settled = 0;
    match case {
        Case::Again => {
            settled += u64::from(unset(world, 0, id)?);
            settled += u64::from(put(world, 0, id, "text", "again")?);
        }
        Case::Offline => {
            settled += u64::from(unset(world, 0, id)?);
            world.network(0, false)?;
            settled += u64::from(put(world, 0, id, "text", "again")?);
            world.network(0, true)?;
        }
        Case::Theirs => {
            settled += u64::from(unset(world, 0, id)?);
            settled += u64::from(put(world, 1, id, "text", "his")?);
        }
        Case::Beside => {
            world.network(0, false)?;
            settled += u64::from(unset(world, 0, id)?);
            settled += u64::from(put(world, 1, id, "text", "again")?);
            world.network(0, true)?;
        }
        Case::Hidden | Case::Paged => {
            settled += u64::from(put(world, 0, id, "tag", "hidden")?);
            settled += u64::from(put(world, 1, id, "text", "his")?);
        }
        Case::Queued => {
            world.network(0, false)?;
            settled += u64::from(put(world, 0, id, "text", "mine")?);
            settled += u64::from(unset(world, 1, id)?);
            world.network(0, true)?;
        }
        Case::Refused => {
            world.network(0, false)?;
            settled += u64::from(
                world
                    .loaded(
                        0,
                        CallKind::Mutation,
                        "borns:typed",
                        &object(&[
                            ("id", id.clone()),
                            ("value", Value::String("mine".to_owned())),
                        ]),
                    )?
                    .is_some(),
            );
            settled += u64::from(unset(world, 1, id)?);
            world.network(0, true)?;
        }
    }
    Ok(settled)
}

/// One case over Alice's and Bob's devices: the writes that settled of its three, whether her last
/// read settled, whether her read and the deployment's row, as a device opened after it all reads
/// it, end with the case's text, both devices' revision reads that settled, and the `rejected`
/// revisions they hold that the application's run decided and that none did, and those her device shows.
fn followed(pack: &str, program: &str, dir: &Path, case: Case) -> Result<[u64; 8], String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut bob = super::Peer::new("bob", 2, super::Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let id = world.call(
        0,
        CallKind::Mutation,
        "borns:insert",
        &object(&[
            ("run", Value::String("followed".to_owned())),
            ("how", Value::String("replace".to_owned())),
            ("field", Value::String("text".to_owned())),
            ("last", Value::String("seed".to_owned())),
        ]),
    )?;
    let mut settled = u64::from(put(&mut world, 0, &id, "tag", "tagged")?);
    let alice = world.peers.first_mut().ok_or("no device")?;
    let provider = alice.provider;
    let watches = (100..)
        .zip(case.watched())
        .map(|(watch, query)| CoreInput::Watch {
            watch,
            provider,
            request: request(CallKind::Query, query, &object(&[("id", id.clone())])),
            hosted: true,
        });
    alice.driven.drive(watches.collect())?;
    let bob = world.peers.get_mut(1).ok_or("no second device")?;
    let provider = bob.provider;
    bob.driven.drive(vec![CoreInput::Watch {
        watch: 100,
        provider,
        request: request(CallKind::Query, "borns:row", &object(&[("id", id.clone())])),
        hosted: true,
    }])?;
    world.settle()?;
    settled += acted(&mut world, &id, case)?;
    world.settle()?;
    let query = case.watched().first().copied().unwrap_or("borns:row");
    let row = read_at(&mut world, 0, query, &id)?;
    let read = row.is_some();
    let shown = row
        .as_ref()
        .and_then(|row| row.get("text"))
        .and_then(|text| match text {
            Value::String(text) => Some(text.as_str()),
            _ => None,
        });
    let device = read && shown == case.shown();
    let mut histories = 0;
    let mut codes = Vec::new();
    let mut heard = 0;
    for at in 0..2 {
        let history = world.loaded(
            at,
            CallKind::Query,
            "borns:history",
            &object(&[("id", id.clone())]),
        )?;
        histories += u64::from(history.is_some());
        let page = history
            .as_ref()
            .and_then(|history| history.get("page"))
            .and_then(Value::as_array);
        codes.extend(
            page.into_iter()
                .flatten()
                .filter_map(super::oracle::rejected),
        );
        if at == 0 {
            heard = codes.len() as u64;
        }
    }
    let decided = codes.iter().filter(|code| *code == "REMOVED").count() as u64;
    let undecided = codes.len() as u64 - decided;
    let mut carol = super::Peer::new("carol", 3, super::Driven::apart(pack, &dir.join("carol"))?);
    carol.boot()?;
    world.peers.push(carol);
    world.settle()?;
    let fresh = read_at(&mut world, 2, "borns:row", &id)?;
    let hosted = fresh.as_ref().is_some_and(|row| {
        row.get("text")
            == case
                .ends()
                .map(|text| Value::String(text.to_owned()))
                .as_ref()
    });
    world.socket.close();
    Ok([
        settled,
        u64::from(read),
        u64::from(device),
        u64::from(hosted),
        histories,
        decided,
        undecided,
        heard,
    ])
}

/// A follow answered `renew` that no page Alice subscribes to hands another capability for, its row
/// standing with its field (docs/spec/fields/feeds.yaml, Renewed).
#[derive(Clone, Copy)]
enum Stuck {
    /// `borns:row` let go of, so it sleeps, beside `borns:shown` hiding the text; then Bob writes it.
    Dormant,
    /// `borns:masked` returning the text in capitals, never the value the row stores; then Bob
    /// writes it.
    Masked,
}

impl Stuck {
    const ALL: [Self; 2] = [Self::Dormant, Self::Masked];

    const fn name(self) -> &'static str {
        match self {
            Self::Dormant => "the page returning the text asleep beside one hiding it",
            Self::Masked => "a page returning another value at the text's path",
        }
    }

    /// The query Alice reads the row through last, and the text it ends showing.
    const fn read(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Dormant => ("borns:shown", None),
            Self::Masked => ("borns:masked", Some("HIS")),
        }
    }
}

/// Inserts a `borns` row with text `seed` on device `at`: its id.
fn inserted(world: &mut World, at: usize, run: &str) -> Result<Value, String> {
    world.call(
        at,
        CallKind::Mutation,
        "borns:insert",
        &object(&[
            ("run", Value::String(run.to_owned())),
            ("how", Value::String("replace".to_owned())),
            ("field", Value::String("text".to_owned())),
            ("last", Value::String("seed".to_owned())),
        ]),
    )
}

/// One case: whether Alice's write and read of another row settle after it, and whether her read
/// of the row through the case's query settles and shows what the case says.
fn stuck(pack: &str, program: &str, dir: &Path, case: Stuck) -> Result<[u64; 4], String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    let mut bob = super::Peer::new("bob", 2, super::Driven::apart(pack, &dir.join("bob"))?);
    bob.boot()?;
    world.peers.push(bob);
    world.settle()?;
    let id = inserted(&mut world, 0, "stuck")?;
    let other = inserted(&mut world, 0, "other")?;
    let watched = |query: &str, watch: u32, world: &mut World| -> Result<(), String> {
        let alice = world.peers.first_mut().ok_or("no device")?;
        let provider = alice.provider;
        alice.driven.drive(vec![CoreInput::Watch {
            watch,
            provider,
            request: request(CallKind::Query, query, &object(&[("id", id.clone())])),
            hosted: true,
        }])?;
        world.settle()
    };
    match case {
        Stuck::Dormant => {
            watched("borns:row", 100, &mut world)?;
            watched("borns:shown", 101, &mut world)?;
            put(&mut world, 0, &id, "tag", "hidden")?;
            let alice = world.peers.first_mut().ok_or("no device")?;
            alice
                .driven
                .drive(vec![CoreInput::Unwatch { watch: 100 }])?;
            world.settle()?;
        }
        Stuck::Masked => watched("borns:masked", 100, &mut world)?,
    }
    let bob = world.peers.get_mut(1).ok_or("no second device")?;
    let provider = bob.provider;
    bob.driven.drive(vec![CoreInput::Watch {
        watch: 100,
        provider,
        request: request(CallKind::Query, "borns:row", &object(&[("id", id.clone())])),
        hosted: true,
    }])?;
    world.settle()?;
    put(&mut world, 1, &id, "text", "his")?;
    world.settle()?;
    let wrote = put(&mut world, 0, &other, "tag", "after")?;
    let read = read_at(&mut world, 0, "borns:row", &other)?.is_some();
    let (query, returns) = case.read();
    let row = read_at(&mut world, 0, query, &id)?;
    let shown = row.as_ref().is_some_and(|row| {
        row.get("text") == returns.map(|text| Value::String(text.to_owned())).as_ref()
    });
    world.socket.close();
    Ok([
        u64::from(wrote),
        u64::from(read),
        u64::from(row.is_some()),
        u64::from(shown),
    ])
}

/// The runs the socket counted of every subscription but the follows.
fn page_runs(world: &mut World) -> Result<u64, String> {
    let kinds = world.socket.kinds()?;
    Ok(kinds.as_object().map_or(0, |kinds| {
        kinds
            .iter()
            .filter(|(kind, _)| *kind != "follow")
            .map(|(_, held)| held["runs"].as_u64().unwrap_or(0))
            .sum()
    }))
}

/// Who removes the text from every row of Alice's list, and in how many mutations.
#[derive(Clone, Copy)]
enum Remover {
    /// Alice, by her one `borns:unsetAll`.
    Alice,
    /// Alice, by ten `borns:unsetPage` of a tenth of the list each: every one after the first
    /// lands behind the follows the one before renewed.
    Paged,
    /// Bob, by `borns:unsetPage` a page of 100 rows at a time, so 1,000 rows stay inside Convex's
    /// read limit.
    Bob,
}

impl Remover {
    const fn name(self) -> &'static str {
        match self {
            Self::Alice => "her",
            Self::Paged => "her paged",
            Self::Bob => "Bob's",
        }
    }

    const fn counts(self) -> &'static [u32] {
        match self {
            Self::Alice => &[10, 100],
            Self::Paged | Self::Bob => &[10, 100, 1000],
        }
    }

    /// Removes the text from every row of the list: whether every call settled, and the rounds
    /// they took.
    fn remove(self, world: &mut World, count: u32) -> Result<(bool, usize), String> {
        let run = Value::String("listed".to_owned());
        let (at, size) = match self {
            Self::Paged => (0, count / 10),
            _ => (1, 100),
        };
        match self {
            Self::Alice => {
                let (unset, rounds) = world.loaded_within(
                    0,
                    CallKind::Mutation,
                    "borns:unsetAll",
                    &object(&[("run", run)]),
                    (super::ROUNDS, &mut |_| Ok(())),
                )?;
                Ok((unset.is_some(), rounds))
            }
            Self::Paged | Self::Bob => {
                let (mut cursor, mut took) = (Value::Null, 0);
                loop {
                    let (next, rounds) = world.loaded_within(
                        at,
                        CallKind::Mutation,
                        "borns:unsetPage",
                        &object(&[
                            ("run", run.clone()),
                            ("cursor", cursor),
                            ("size", Value::Float64(f64::from(size))),
                        ]),
                        (super::ROUNDS, &mut |_| Ok(())),
                    )?;
                    took += rounds;
                    match next {
                        Some(Value::Null) => return Ok((true, took)),
                        Some(next) => cursor = next,
                        None => return Ok((false, took)),
                    }
                }
            }
        }
    }
}

/// Alice's list of `count` rows, each's text then removed by `by`: whether the removal and her read
/// of another row settle, the page runs from the removal until that read settled, and the rounds
/// the world took to settle each.
fn listed(
    pack: &str,
    program: &str,
    dir: &Path,
    (count, by): (u32, Remover),
) -> Result<[u64; 4], String> {
    let mut world = World::open(program)?;
    world.alice(pack, dir)?;
    if let Remover::Bob = by {
        let mut bob = super::Peer::new("bob", 2, super::Driven::apart(pack, &dir.join("bob"))?);
        bob.boot()?;
        world.peers.push(bob);
        world.settle()?;
    }
    let run = || object(&[("run", Value::String("listed".to_owned()))]);
    for seeded in (0..count).step_by(100) {
        world.call(
            0,
            CallKind::Mutation,
            "borns:seedMany",
            &object(&[
                ("run", Value::String("listed".to_owned())),
                (
                    "count",
                    Value::Float64(f64::from((count - seeded).min(100))),
                ),
            ]),
        )?;
    }
    let other = inserted(&mut world, 0, "other")?;
    let alice = world.peers.first_mut().ok_or("no device")?;
    let provider = alice.provider;
    alice.driven.drive(vec![CoreInput::Watch {
        watch: 100,
        provider,
        request: request(CallKind::Query, "borns:rows", &run()),
        hosted: true,
    }])?;
    world.settle()?;
    let before = page_runs(&mut world)?;
    let (unset, removing) = by.remove(&mut world, count)?;
    let (read, reading) = world.loaded_within(
        0,
        CallKind::Query,
        "borns:row",
        &object(&[("id", other)]),
        (super::ROUNDS, &mut |_| Ok(())),
    )?;
    let runs = page_runs(&mut world)? - before;
    world.socket.close();
    Ok([
        u64::from(unset),
        u64::from(read.is_some()),
        runs,
        (removing + reading) as u64,
    ])
}

/// The `core removed follows` gates, each way a page carries the row without the text: whether
/// every one passed.
fn gate_follows(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for case in Case::ALL {
        let at = dir.join("followed");
        std::fs::remove_dir_all(&at).ok();
        let counted = followed(pack, program, &at, case);
        std::fs::remove_dir_all(&at).ok();
        let [
            settled,
            read,
            device,
            hosted,
            histories,
            decided,
            undecided,
            heard,
        ] = counted.map_err(|error| format!("{}: {error}", case.name()))?;
        let name = case.name();
        for (what, count, bound) in [
            ("writes that settled", settled, 3),
            ("her last read that settled", read, 1),
            ("her read ending as the case says", device, 1),
            ("deployment rows ending as the case says", hosted, 1),
            (
                "rejected revisions the application's run decided",
                decided,
                case.rejected(),
            ),
            ("revision reads of both devices that settled", histories, 2),
            ("rejected revisions no run decided", undecided, 0),
            (
                "rejected revisions her device shows without a relaunch",
                heard,
                case.rejected(),
            ),
        ] {
            pass &= bench_trace::exact(
                "core removed follows",
                &format!("{what}, {name}"),
                "calls",
                count,
                bound,
            );
        }
    }
    Ok(pass)
}

/// The `core stuck follows` gates, each follow no subscribed page hands another capability for:
/// whether every one passed.
fn gate_stuck(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for case in Stuck::ALL {
        let at = dir.join("stuck");
        std::fs::remove_dir_all(&at).ok();
        let counted = stuck(pack, program, &at, case);
        std::fs::remove_dir_all(&at).ok();
        let [wrote, read, row, shown] =
            counted.map_err(|error| format!("{}: {error}", case.name()))?;
        let name = case.name();
        for (what, count) in [
            ("her write of another row that settled", wrote),
            ("her read of another row that settled", read),
            ("her read of the row that settled", row),
            ("her read of the row showing what its query returns", shown),
        ] {
            pass &= bench_trace::exact(
                "core stuck follows",
                &format!("{what}, {name}"),
                "calls",
                count,
                1,
            );
        }
    }
    Ok(pass)
}

/// The `core removed list` gates, a field removed from every row of one list by either device:
/// whether every one passed.
fn gate_list(pack: &str, program: &str, dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for by in [Remover::Alice, Remover::Paged, Remover::Bob] {
        let mut base = None;
        for &count in by.counts() {
            let at = dir.join("listed");
            std::fs::remove_dir_all(&at).ok();
            let counted = listed(pack, program, &at, (count, by));
            std::fs::remove_dir_all(&at).ok();
            let [unset, read, runs, rounds] =
                counted.map_err(|error| format!("listed {count}: {error}"))?;
            let (runs_at, rounds_at) = *base.get_or_insert((runs, rounds));
            let who = by.name();
            for (what, unit, value, bound) in [
                (format!("{who} removal that settled"), "calls", unset, 1),
                (
                    format!("her read of another row that settled after {who} removal"),
                    "calls",
                    read,
                    1,
                ),
                (
                    format!("page runs from {who} removal until her read settled"),
                    "runs",
                    runs,
                    runs_at,
                ),
                (
                    format!("rounds until her read settled after {who} removal"),
                    "rounds",
                    rounds,
                    rounds_at,
                ),
            ] {
                pass &= bench_trace::exact(
                    "core removed list",
                    &format!("{what}, {count} rows"),
                    unit,
                    value,
                    bound,
                );
            }
        }
    }
    Ok(pass)
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale removed <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("removed"),
        PathBuf::from,
    );
    let mut pass = true;
    for offline in [false, true] {
        let at = dir.join(if offline { "offline" } else { "online" });
        let measured = measured(pack, program, &at, offline).and_then(|mut counted| {
            counted.extend(keyed(pack, program, &at.join("keyed"), offline)?);
            Ok(counted)
        });
        std::fs::remove_dir_all(&at).ok();
        let counted = match measured {
            Ok(counted) => counted,
            Err(error) => {
                eprintln!("removed: {error}");
                return ExitCode::FAILURE;
            }
        };
        for (name, unit, count, bound) in counted {
            pass &= bench_trace::exact("core removed fields", &name, unit, count, bound);
        }
    }
    for gated in [gate_follows, gate_stuck, gate_list] {
        match gated(pack, program, &dir) {
            Ok(passed) => pass &= passed,
            Err(error) => {
                eprintln!("removed: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
