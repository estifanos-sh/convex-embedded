//! The `sealer` row's unfiled re-keys: a `Key` no answer brought recipients of verifies with none
//! where the generation before, unchanged, is the list its members commit to, waits unread where a
//! member's recipient moved without a join until that row is read, and is forged where its rows are
//! read and disagree; the rebuild runs once a `Key`, however often it arrives
//! (docs/spec/sync/keys.yaml, Staged).

use std::collections::BTreeMap;

use seal::layout::{Entry, Kind, Member, Name, Op};
use seal::{Entropy, KEY_ID, Key, Log, Recipient, SealError};
use value::Digest;

use super::attacks::Alone;
use super::{Account, TABLE, fail};

/// Members of the audience at `n` and `10n`, and the unread `Key`s each counts.
const MEMBERS: (usize, usize) = (100, 1000);
const UNREAD: usize = 3;
/// How often each unread `Key` arrives again.
const ARRIVALS: usize = 4;

/// The account logs a device holds and the recipients its reads brought.
#[derive(Default)]
struct Logs {
    accounts: BTreeMap<Digest, Log>,
    tips: BTreeMap<Digest, Digest>,
    recipients: BTreeMap<[u8; KEY_ID], Vec<Recipient>>,
}

impl Logs {
    fn hold(&mut self, account: &Account) -> Result<(), String> {
        let first = account.log.first().ok_or("an account with no root")?;
        let mut log = Log::open(first).map_err(fail)?;
        log.extend(&account.log, &Alone).map_err(fail)?;
        let root = account.root().map_err(fail)?;
        for entry in &account.log {
            self.tips.insert(entry.digest().map_err(fail)?, root);
        }
        self.accounts.insert(root, log);
        Ok(())
    }
}

impl seal::Held for Logs {
    fn account(&self, root: &Digest) -> Option<&Log> {
        self.accounts.get(root)
    }

    fn recipients(&self, key: &[u8; KEY_ID]) -> Option<&[Recipient]> {
        self.recipients.get(key).map(Vec::as_slice)
    }

    fn holders(&self, _: &[u8; 32]) -> Vec<Digest> {
        Vec::new()
    }

    fn anchored(&self, tip: &Digest) -> Option<&Log> {
        self.accounts.get(self.tips.get(tip)?)
    }

    fn read(&self, _: &Digest) -> bool {
        true
    }
}

fn recipient(account: &Account) -> Result<Recipient, SealError> {
    Ok(Recipient {
        member: Member {
            kind: Kind::Account,
            key: account.root()?,
        },
        recipient: account.public,
    })
}

/// `account`'s key rotated without joining anything: a later `Key` of its log, linked from the
/// one before (docs/spec/sync/keys.yaml, Linked).
fn rotate(entropy: &mut Entropy, account: &mut Account) -> Result<(), SealError> {
    // its `Linked`, whose member the rotated `Key` would wrap to as well
    if account
        .log
        .last()
        .is_some_and(|last| matches!(last.body.op, Op::Linked { .. }))
    {
        account.log.pop();
    }
    let root = account.root()?;
    let key = Key::fresh(entropy)?;
    let published = key.holder()?.published().clone();
    let link = seal::link(entropy, &root, &key, &account.key)?;
    let tip = account.anchor()?.tip;
    account.log.push(Entry::signed(
        &account.device,
        tip,
        None,
        Op::Key {
            id: *key.id(),
            recipient: published.clone(),
            members: seal::committed(&[Account::recipient(&account.device)])?,
            prev: Some(link),
        },
    )?);
    account.public = seal::named(&published);
    account.published = published;
    account.key = key;
    Ok(())
}

/// One audience the owner rooted with `members`, then removed the first of them from and keyed
/// again, as signed entries: its log, the second `Key`'s id, and the recipients its two `Key`s
/// commit to. `rotated` members' keys rotate between the two `Key`s.
struct Audience {
    log: Vec<Entry>,
    rekey: [u8; KEY_ID],
    filed: Vec<Recipient>,
}

impl Audience {
    fn new(
        entropy: &mut Entropy,
        (row, owner): (&str, &Account),
        members: &mut [Account],
        rotated: usize,
        logs: &mut Logs,
    ) -> Result<Self, SealError> {
        let own = owner.root()?;
        let mut ops = vec![Op::Root {
            name: Name::Row {
                table: TABLE.to_owned(),
                row: row.to_owned(),
                keyed: true,
            },
            member: Member {
                kind: Kind::Account,
                key: own,
            },
            public: None,
        }];
        let mut first = vec![recipient(owner)?];
        for member in members.iter() {
            let each = recipient(member)?;
            ops.push(Op::Add {
                member: each.member.clone(),
                recipient: None,
                via: Vec::new(),
                public: None,
            });
            first.push(each);
        }
        first.sort_by_key(|each| each.member.key);
        let key = Key::fresh(entropy)?;
        ops.push(Op::Key {
            id: *key.id(),
            recipient: key.holder()?.published().clone(),
            members: seal::committed(&first)?,
            prev: None,
        });
        logs.recipients.insert(*key.id(), first.clone());
        let removed = members.first().map(Account::root).transpose()?;
        for member in members.iter_mut().skip(1).take(rotated) {
            rotate(entropy, member)?;
        }
        let mut second = vec![recipient(owner)?];
        for member in members.iter().skip(1) {
            second.push(recipient(member)?);
        }
        second.sort_by_key(|each| each.member.key);
        ops.extend(removed.map(|key| Op::Remove {
            member: Member {
                kind: Kind::Account,
                key,
            },
        }));
        let root = Entry::signed(&owner.device, [0; 32], Some(owner.anchor()?), ops.remove(0))?;
        let rekey = Key::fresh(entropy)?;
        let link = seal::link(entropy, &root.digest()?, &rekey, &key)?;
        ops.push(Op::Key {
            id: *rekey.id(),
            recipient: rekey.holder()?.published().clone(),
            members: seal::committed(&second)?,
            prev: Some(link),
        });
        let mut log = vec![root];
        for op in ops {
            let prev = log
                .last()
                .map(Entry::digest)
                .transpose()?
                .unwrap_or([0; 32]);
            log.push(Entry::signed(
                &owner.device,
                prev,
                Some(owner.anchor()?),
                op,
            )?);
        }
        let filed = second
            .into_iter()
            .filter(|each| {
                members
                    .iter()
                    .skip(1)
                    .take(rotated)
                    .any(|member| member.root().is_ok_and(|root| root == each.member.key))
            })
            .collect();
        Ok(Self {
            log,
            rekey: *rekey.id(),
            filed,
        })
    }

    /// The audience's log as this device verifies it, its first `Key`'s recipients read.
    fn opened(&self) -> Result<Log, String> {
        Log::open(self.log.first().ok_or("an audience with no root")?).map_err(fail)
    }
}

/// What extending `log` by `audience`'s entries came to.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Keyed,
    Unread,
    Forged,
    Other(String),
}

fn verdict(log: &mut Log, audience: &Audience, logs: &Logs) -> Verdict {
    match log.extend(&audience.log, logs) {
        Ok(()) if log.newest() == Some(1) => Verdict::Keyed,
        Ok(()) => Verdict::Other(format!("generation {:?}", log.newest())),
        Err(SealError::Unread(id)) if id == audience.rekey => Verdict::Unread,
        Err(SealError::Forged(_)) => Verdict::Forged,
        Err(error) => Verdict::Other(error.to_string()),
    }
}

/// A world of an owner and `n` member accounts, each log held.
struct World {
    entropy: Entropy,
    owner: Account,
    members: Vec<Account>,
    logs: Logs,
}

impl World {
    fn new(seed: u8, n: usize) -> Result<Self, String> {
        let mut entropy = Entropy::new([seed; 32]);
        let owner = Account::new(&mut entropy, "owner").map_err(fail)?;
        let members = (0..n)
            .map(|at| Account::new(&mut entropy, &format!("member{at}")))
            .collect::<Result<Vec<_>, _>>()
            .map_err(fail)?;
        Ok(Self {
            entropy,
            owner,
            members,
            logs: Logs::default(),
        })
    }

    fn audience(&mut self, row: &str, rotated: usize) -> Result<Audience, String> {
        let audience = Audience::new(
            &mut self.entropy,
            (row, &self.owner),
            &mut self.members,
            rotated,
            &mut self.logs,
        )
        .map_err(fail)?;
        self.logs.hold(&self.owner)?;
        for member in &self.members {
            self.logs.hold(member)?;
        }
        Ok(audience)
    }
}

/// The verdicts of the four cases at 8 members: an honest empty re-key; one whose member rotated,
/// before and after its row is read; one a link omits that row of, arriving again; and one whose
/// rows are read and disagree.
fn verdicts() -> Result<[Verdict; 5], String> {
    let mut world = World::new(71, 8)?;
    let empty = world.audience("empty", 0)?;
    let mut log = empty.opened()?;
    let honest = verdict(&mut log, &empty, &world.logs);

    let mut world = World::new(72, 8)?;
    let moved = world.audience("moved", 1)?;
    let mut log = moved.opened()?;
    let waiting = verdict(&mut log, &moved, &world.logs);
    let mut omitted = Verdict::Unread;
    for _ in 0..ARRIVALS {
        omitted = verdict(&mut log, &moved, &world.logs);
    }
    world
        .logs
        .recipients
        .insert(moved.rekey, moved.filed.clone());
    let read = verdict(&mut log, &moved, &world.logs);

    let mut world = World::new(73, 8)?;
    let moved = world.audience("disagreed", 1)?;
    let wrong: Vec<Recipient> = moved
        .filed
        .iter()
        .map(|each| Recipient {
            recipient: [9; 32],
            ..each.clone()
        })
        .collect();
    world.logs.recipients.insert(moved.rekey, wrong);
    let mut log = moved.opened()?;
    let disagreed = verdict(&mut log, &moved, &world.logs);
    Ok([honest, waiting, omitted, read, disagreed])
}

/// The members each of `UNREAD` unread `Key`s of `n` members rebuilt across `ARRIVALS` arrivals
/// each, and how many of them rebuilt other than its `n` members once.
fn rebuilt(seed: u8, n: usize) -> Result<(u64, u64), String> {
    let mut world = World::new(seed, n)?;
    let (mut most, mut off) = (0, 0);
    for at in 0..UNREAD {
        let audience = world.audience(&format!("unread{at}"), 1)?;
        let mut log = audience.opened()?;
        for _ in 0..ARRIVALS {
            let got = verdict(&mut log, &audience, &world.logs);
            if got != Verdict::Unread {
                return Err(format!(
                    "unread{at} did not wait for its recipients: {got:?}"
                ));
            }
        }
        most = most.max(log.rebuilt());
        off += u64::from(log.rebuilt() != n as u64);
    }
    Ok((most, off))
}

/// `KEYS` `Key`s each waiting on its recipients, verified one answer at a time: the entries
/// walked to end their waits, per `Key`, and the waits left.
const KEYS: (u64, u64) = (100, 1000);

fn waits(lines: &mut Vec<String>) -> Result<bool, String> {
    let [few, few_left] = kernel::Sealing::verified(KEYS.0)?;
    let [many, many_left] = kernel::Sealing::verified(KEYS.1)?;
    let (few, many) = (few.div_ceil(KEYS.0), many.div_ceil(KEYS.1));
    let held = few_left == 0 && many_left == 0 && many <= 2 * few.max(1);
    lines.push(super::super::gate(
        "sealer: unfiled re-key waits ended as each Key verifies",
        "growth",
        "entries walked a Key",
        KEYS,
        (few, many),
        &format!("<= 2x, waits left {few_left} and {many_left}"),
        held,
    ));
    Ok(held)
}

pub(super) fn run(lines: &mut Vec<String>) -> Result<bool, String> {
    let [honest, waiting, omitted, read, disagreed] = verdicts()?;
    let cases = [
        ("an honest empty re-key", &honest, Verdict::Keyed),
        (
            "a member's moved recipient unread",
            &waiting,
            Verdict::Unread,
        ),
        (
            "that row omitted, arriving again",
            &omitted,
            Verdict::Unread,
        ),
        ("that row read", &read, Verdict::Keyed),
        ("its rows read and disagreeing", &disagreed, Verdict::Forged),
    ];
    let mut held = true;
    for (case, got, wanted) in cases {
        let ok = *got == wanted;
        held &= ok;
        lines.push(super::super::gate(
            format!("sealer: unfiled re-key, {case}"),
            "verdict",
            "keys",
            (1, 1),
            (u64::from(!ok), u64::from(!ok)),
            &format!("= {wanted:?} (got {got:?})"),
            ok,
        ));
    }
    let (few, few_off) = rebuilt(74, MEMBERS.0)?;
    let (many, many_off) = rebuilt(75, MEMBERS.1)?;
    let once = few == MEMBERS.0 as u64 && many == MEMBERS.1 as u64 && few_off + many_off == 0;
    held &= once;
    lines.push(super::super::gate(
        "sealer: unfiled re-key rebuilt once a Key",
        "rebuilds",
        "members rebuilt by the most a Key",
        (MEMBERS.0 as u64, MEMBERS.1 as u64),
        (few, many),
        &format!("= n in each of {UNREAD} logs, {few_off} and {many_off} off"),
        once,
    ));
    Ok(held && waits(lines)?)
}
