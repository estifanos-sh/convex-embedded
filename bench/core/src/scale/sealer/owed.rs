//! The owed rows: a read the platform fails once under a keys' step ends nothing and loses nothing
//! (docs/spec/storage/end.md, Failed; docs/spec/runtime/kernel.yaml, Broken). `kept`: a device
//! that owes its store one owed record has its keep failed once; the keep after it writes that
//! record, where a keep that emptied what it owed before its store answered writes none.
//! `unsent`: a device whose keys did not load has the keep of an answered sender record failed
//! once; its next turn lets the record go and tells that its hold ended. `asked`: a room's device
//! whose keys hold the room's keyring is told a far end's shorter tip, and the read that answers
//! it fails once; the keyring step after it brings the far end the records it lacks, where a step
//! that took the ask from its stream before its store answered brings none
//! (docs/spec/sync/peers.yaml, Keyrings).

use remote::link::room::Resolve;
use std::sync::Arc;

use binding::CoreEffect;
use kernel::Sealing;
use remote::link::room::{Author, Device, Member, Out, Stream};
use remote::link::senders::Senders;
use remote::link::wire::Tip;
use seal::Entropy;
use storage::{EmbeddedStore, KeyringsHeld};
use value::{Digest, Value};

use super::{Account, FIELD, TABLE, audience, blank, copied, fail, keyed};

fn arm(armed: Option<(u64, u64)>) {
    *storage::UNREAD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = armed;
}

/// The owed records `store` holds, read as an open of the device reads them.
fn held(store: &storage::EmbeddedStore) -> Result<usize, String> {
    Ok(store
        .keyrings()
        .held("bench")
        .map_err(|error| error.to_string())?
        .owed
        .len())
}

/// Whether a keep its store failed once is written whole by the keep after it.
fn kept(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("sealer-owed");
    let vault = super::attacks::vault([121; 32], "owed", 1)?;
    let store = keyed(&dir, "owed-keep", &copied(&vault.held))?;
    let mut device = Sealing::reopen(&vault.owner.seed, "owner", &store, [122; 32])?;
    let before = held(&store)?;
    device.owe(("vault", "owed"), "user", ("members", "member0"), true);
    arm(Some((0, 1)));
    let failed = device.keep(&store).is_err();
    arm(None);
    device.keep(&store)?;
    let after = held(&store)?;
    let lost = u64::from(after != before + 1);
    let pass = failed && lost == 0;
    lines.push(super::super::gate(
        "sealer: a keep its store failed once",
        "lost",
        "records",
        (1, 1),
        (lost, lost),
        "= 0",
        pass,
    ));
    lines.push(format!(
        "sealer: a keep its store failed once: the keep failed {failed}; owed records held before {before}, after the next keep {after}"
    ));
    Ok(pass)
}

/// Whether an answered sender record whose keep failed once is let go, and its hold's end told,
/// by the turn after it.
fn unsent(lines: &mut Vec<String>) -> Result<bool, String> {
    let dir = std::env::temp_dir().join("sealer-owed");
    let mut entropy = Entropy::new([123; 32]);
    let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
    let mut held = KeyringsHeld::default();
    owner.held(&mut entropy, true, &mut held).map_err(fail)?;
    audience(&mut entropy, "owedunsent", &owner, &[], &mut held).map_err(fail)?;
    held.senders.clear();
    let mut writer = Sealing::load(&owner.seed, "owner", copied(&held))?;
    writer.seal((TABLE, "owedunsent"), FIELD, &Value::Null.encode())?;
    let kept = writer.kept();
    let store = blank(&dir, "owed-unsent").map_err(|error| error.to_string())?;
    store
        .keyrings()
        .keep(
            "owner",
            &KeyringsHeld {
                senders: kept.senders,
                unsent: kept.unsent,
                ..KeyringsHeld::default()
            },
        )
        .map_err(|error| error.to_string())?;
    let mut reopened = kernel::Resent::open(&store, "owner").map_err(|error| error.to_string())?;
    let answers: Vec<remote::KeyringAnswer> = reopened
        .appends()
        .iter()
        .map(|append| remote::KeyringAnswer::Appended {
            id: append.id,
            result: Ok(Value::Null),
        })
        .collect();
    arm(Some((0, 1)));
    let failed = reopened.answered(&store, &answers).is_err();
    arm(None);
    let told = reopened
        .answered(&store, &[])
        .map_err(|error| error.to_string())?;
    let let_go = !store
        .keyrings()
        .unsent("owner")
        .map_err(|error| error.to_string())?;
    let lost = u64::from(!(told && let_go));
    let pass = failed && answers.len() == 1 && lost == 0;
    lines.push(super::super::gate(
        "sealer: an answered sender record's keep failed once with no keys loaded",
        "lost",
        "records",
        (1, 1),
        (lost, lost),
        "= 0",
        pass,
    ));
    lines.push(format!(
        "sealer: an answered sender record's keep failed once with no keys loaded: the keep failed {failed}; the next turn told the hold's end {told}; the store let the record go {let_go}"
    ));
    Ok(pass)
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

/// The device key of `account`'s one device.
fn device(account: u8) -> Digest {
    seal::Seed::take(vec![account; 32]).map_or([0; 32], |seed| seed.key())
}

fn members() -> Vec<Member> {
    (1..=2)
        .map(|account| Member {
            root: [100 + account; 32],
            admitted: [200 + account; 32],
            devices: vec![Device {
                key: device(account),
                author: author(account),
            }],
        })
        .collect()
}

/// The schema as the device's core reads it: the sealed field, whose `vault` names its audience
/// row of [`TABLE`].
fn schema() -> binding::Schema {
    let table = |name: &str, sealed: Option<Vec<binding::SealedFieldDef>>| binding::TableDef {
        name: name.to_owned(),
        placement: binding::Placement::Replicated,
        columns: Vec::new(),
        merge_fields: None,
        audience: sealed.as_ref().map(|_| binding::AudienceDef {
            field: "vault".to_owned(),
            table: TABLE.to_owned(),
        }),
        sealed_fields: sealed,
        readers: None,
        keyed: None,
        document: None,
        indexes: Vec::new(),
        search_indexes: None,
    };
    binding::Schema {
        hash: "0".repeat(64),
        tables: vec![
            table(TABLE, None),
            table(
                FIELD.0,
                Some(vec![binding::SealedFieldDef {
                    field: FIELD.1.to_owned(),
                    audience: "vault".to_owned(),
                    table: TABLE.to_owned(),
                    validator: "{\"type\":\"string\"}".to_owned(),
                }]),
            ),
        ],
    }
}

/// The far end of the room `row` keyed by `ring`: account 2's stream over a store of its own.
#[expect(
    clippy::arc_with_non_send_sync,
    reason = "a harness end reaches its store on one thread; the store's held fields share their runs by `Rc`"
)]
fn far(dir: &std::path::Path, row: &str, ring: Digest) -> Result<Stream, String> {
    let store = Arc::new(blank(dir, "owed-asked-far").map_err(|error| error.to_string())?);
    Ok(Stream::new(
        (
            store,
            sequence::room::Scope::Audience {
                audience: row.to_owned(),
            },
        ),
        ring,
        device(2),
        author(2),
        &[2; 32],
        &members(),
        (
            [TABLE, FIELD.0]
                .into_iter()
                .map(|table| (table.to_owned(), std::collections::BTreeSet::new()))
                .collect(),
            std::rc::Rc::new(|_: &Resolve<'_>, _: &str, _: &str, _: Option<&Value>| Ok(false)),
        ),
    ))
}

/// Carries every message between the device, on link 7, and the far end, on link 9, until
/// neither sends more.
fn carry(
    store: &EmbeddedStore,
    near: &mut kernel::Rooms,
    far: &mut Stream,
    naming: &mut bool,
) -> Result<(), String> {
    loop {
        let effects = near
            .turn(store, kernel::Reach::Open(None))
            .map_err(|error| error.to_string())?;
        let mut moved = false;
        for effect in effects {
            if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                // The stream's first bytes name the room to the far end's core, not its stream.
                if std::mem::take(naming) {
                    continue;
                }
                drop(far.bytes(9, &bytes));
                moved = true;
            }
        }
        let sends: Vec<Vec<u8>> = far
            .effects()
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|out| match out {
                Out::Send { link: 9, message } => Some(message),
                _ => None,
            })
            .map(|message| far.encode(&message))
            .collect();
        for bytes in sends {
            near.received(7, 4, &bytes);
            moved = true;
        }
        if !moved {
            return Ok(());
        }
    }
}

/// Whether a far end's tip whose answering read failed once is answered by the keyring step
/// after it.
#[expect(
    clippy::arc_with_non_send_sync,
    reason = "a harness end reaches its store on one thread; the store's held fields share their runs by `Rc`"
)]
fn asked(lines: &mut Vec<String>) -> Result<bool, String> {
    const ROW: &str = "owedasked";
    let dir = std::env::temp_dir().join("sealer-owed");
    let vault = super::attacks::vault([125; 32], ROW, 1)?;
    let ring = vault.deployment.root;
    let store = Arc::new(keyed(&dir, "owed-asked", &copied(&vault.held))?);
    let mut near = kernel::Rooms::open(
        &store,
        &schema(),
        (
            (TABLE.to_owned(), ROW.to_owned()),
            ring,
            author(1),
            members(),
        ),
        &device(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    near.keyed(&store, &vault.owner.seed, "owner")?;
    let mut far = far(&dir, ROW, ring)?;
    near.linked(7, device(2), true);
    near.turn(&store, kernel::Reach::Open(None))
        .map_err(|error| error.to_string())?;
    near.streamed(7, Some(4), true);
    drop(far.linked(9, &device(1)));
    let mut naming = true;
    carry(&store, &mut near, &mut far, &mut naming)?;
    near.keyrings(&store, [126; 32])
        .map_err(|error| error.to_string())?;
    carry(&store, &mut near, &mut far, &mut naming)?;
    drop(far.asked());
    drop(far.keyrings(&[Tip {
        root: ring,
        length: 1,
        tip: [0; 32],
        senders: Senders::new(&[], &ring).whole(),
    }]));
    carry(&store, &mut near, &mut far, &mut naming)?;
    arm(Some((0, 1)));
    let failed = near.keyrings(&store, [127; 32]).is_err();
    arm(None);
    carry(&store, &mut near, &mut far, &mut naming)?;
    let early = far.asked().1.len();
    near.keyrings(&store, [128; 32])
        .map_err(|error| error.to_string())?;
    carry(&store, &mut near, &mut far, &mut naming)?;
    let brought = far.asked().1.len();
    let lost = u64::from(early + brought != 1);
    let pass = failed && lost == 0;
    lines.push(super::super::gate(
        "sealer: a far end's tip whose answering read failed once",
        "lost",
        "answers",
        (1, 1),
        (lost, lost),
        "= 0",
        pass,
    ));
    lines.push(format!(
        "sealer: a far end's tip whose answering read failed once: the keyring step failed {failed}; the far end was brought {early} record(s) by that step and {brought} by the step after it"
    ));
    Ok(pass)
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    Ok(kept(lines)? & unsent(lines)? & asked(lines)?)
}
