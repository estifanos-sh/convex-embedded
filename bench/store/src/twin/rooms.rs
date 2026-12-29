//! `bench-store twin rooms`: a room row's count beside an unset of its name, on two members' held
//! fields and a deployment folding what they push, in each commit order and read at every step
//! (docs/spec/fields/conflicts.yaml, Framed); and one record framed by two authors, in a room's
//! order, in each arrival order (docs/spec/sync/peers.yaml, Stands).

use std::collections::BTreeMap;
use std::sync::Arc;

use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Bound, Chunks, Content, Edited, FIRST, Fold};
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::{self, Directory, Edit, Slot, Slots};
use sequence::chunk::map::Maps;
use sequence::chunk::op::Op;
use sequence::chunk::rank::Rank;
use sequence::chunk::router::Router;
use sequence::room::{Author, Era, Header, Marks, Reference, Scope};
use sequence::{Kind, Writer};
use storage::held::{Dot, Field, Head, Mutation, Pair, ROOMED, Roomed};
use storage::room::{CellKey, Departed, Effect, Frame, Room, RowKey, Snapshots, UnitKey, Write};
use storage::{
    EmbeddedStore, Handed, RunEffects, RunFinish, RunPush, RunStart, RunWrite, StoreSchema,
    TableDef, TablePlacement, Writes,
};
use value::{Object, Value};

use super::deployment::held;
use super::{Out, at, opened};

const ROWS: &str = "rows";

fn said(error: &sequence::Error) -> String {
    error.to_string()
}

fn roomed(depth: u64, account: u32) -> Roomed {
    let rank = sequence::room::Rank {
        era: sequence::room::Era {
            successions: 0,
            removals: 0,
        },
        depth,
        author: sequence::room::Author { account, device: 1 },
        turn: 1,
        op: 0,
    };
    (Rank::roomed("twin room"), rank)
}

/// A record as its author framed it: the frame's rows and the ops its push carries.
struct Sent {
    writer: Writer,
    account: u32,
    counter: i64,
    depth: u64,
    rows: Vec<u8>,
    edits: Vec<Edited>,
}

struct Member {
    field: Field,
    writer: Writer,
    account: u32,
    placed: BTreeMap<(u32, i64), Dot>,
}

impl Member {
    fn open(kind: &Kind, seed: &Value, account: u32) -> Out<Self> {
        let writer = Writer::replica(&format!("twin room member {account}"));
        let mut field = Field::seed(kind, Some(seed)).map_err(held)?;
        field.write_as(writer).map_err(held)?;
        Ok(Self {
            field,
            writer,
            account,
            placed: BTreeMap::new(),
        })
    }

    fn write(&mut self, written: &Value) -> Out<i64> {
        let version = self.field.sequence();
        self.field
            .write(
                written,
                (version, false),
                (0, Mutation::default()),
                &mut || Ok(true),
            )
            .map_err(held)?
            .ok_or_else(|| "a write made no record".to_owned())
    }

    /// The record's room frame, ranked and then cut, as a commit's projection does.
    fn frame(&mut self, counter: i64, depth: u64) -> Out<Sent> {
        self.framing(&[counter], depth)?;
        self.cut(counter, depth)
    }

    /// Records one commit frames: ranked together, then cut.
    fn framing(&mut self, counters: &[i64], depth: u64) -> Out<()> {
        self.field
            .index(ROOMED, self.writer, self.account)
            .map_err(held)?;
        self.field
            .room_ranked(counters, roomed(depth, self.account))
            .map_err(held)
    }

    /// The record's frame and push as its field holds it now, which a re-key writes again.
    fn cut(&mut self, counter: i64, depth: u64) -> Out<Sent> {
        let rows = self
            .field
            .framed(counter)
            .map_err(held)?
            .ok_or("the record frames no rows")?;
        self.field.mint(counter, 1, self.writer, Pair::default());
        let edits = self.field.rows(counter).ok_or("the record has no ops")?;
        Ok(Sent {
            writer: self.writer,
            account: self.account,
            counter,
            depth,
            rows,
            edits,
        })
    }

    fn place(&mut self, sent: &Sent) -> Out<()> {
        let dot = self
            .field
            .place_room(
                sent.writer,
                sent.counter,
                roomed(sent.depth, sent.account),
                (&sent.rows, None),
            )
            .map_err(held)?
            .ok_or("the frame was not placed")?;
        self.placed.insert((sent.account, sent.counter), dot);
        Ok(())
    }

    /// The deployment's head lands, and the record it holds leaves pending.
    fn land(&mut self, deployment: &Deployment, sent: &Sent) -> Out<()> {
        self.head(deployment)?;
        let dot = self
            .placed
            .remove(&(sent.account, sent.counter))
            .unwrap_or_else(|| Dot::own(sent.counter));
        self.field.containers_mut().forget(dot);
        Ok(())
    }

    /// The deployment's head lands, holding no record pending here.
    fn head(&mut self, deployment: &Deployment) -> Out<()> {
        self.field
            .containers_mut()
            .jump(vec![(Vec::new(), deployment.head())], None, true)
            .map_err(held)
    }

    /// The head an outside write laid lands, and every unsent record is keyed again
    /// (docs/spec/fields/log.yaml, Reseeded).
    fn reseed(&mut self, deployment: &Deployment) -> Out<()> {
        let containers = self.field.containers_mut();
        containers.floored(deployment.floor).map_err(held)?;
        let unkeyed = containers
            .reseed(
                vec![(Vec::new(), deployment.head())],
                None,
                (true, None, true),
            )
            .map_err(held)?;
        unkeyed
            .is_empty()
            .then_some(())
            .ok_or_else(|| format!("unkeyed {unkeyed:?}"))
    }

    fn shows(&mut self) -> Out<Value> {
        self.field.read().map_err(held)
    }
}

/// A keyed container as the deployment holds it, one commit a pushed record.
struct Deployment {
    kind: Kind,
    directory: Directory,
    slots: BTreeMap<Inc, Slots>,
    next: Inc,
    version: u32,
    floor: Inc,
}

struct Stored<'a>(&'a BTreeMap<Inc, Slots>);

impl Chunks for Stored<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        Err(sequence::Error::missing(format!("chunk {inc}")))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        Ok(self
            .0
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Slots::new(number, Vec::new())))
    }
}

impl Deployment {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            directory: Directory::empty(FIRST),
            slots: BTreeMap::new(),
            next: FIRST,
            version: 0,
            floor: 0,
        }
    }

    fn head(&self) -> Head {
        Head {
            router: Router::default(),
            chunks: Vec::new(),
            ids: Vec::new(),
            slots: self.slots.values().cloned().collect(),
            index: sequence::chunk::items::Index::default(),
            directory: self.directory.clone(),
            maps: Vec::new(),
            valued: sequence::chunk::values::Valued::default(),
            values: Vec::new(),
        }
    }

    fn shows(&self) -> Out<Value> {
        let pages: Vec<&Slots> = self.slots.values().collect();
        keyed::render(&self.kind, &pages).map_err(|error| said(&error))
    }

    /// An unranked write of the whole container: a plain mutation's, or the deployment's own.
    fn wrote(&mut self, written: &Value) -> Out<()> {
        let pages: Vec<&Slots> = self.slots.values().collect();
        let ops = keyed::diff(&self.kind, &pages, written).map_err(|error| said(&error))?;
        let edited = Edited {
            address: Vec::new(),
            ops,
        };
        self.commit(None, &[edited])
    }

    /// A write outside the replicated functions: the row's value laid as a first state past the
    /// control, holding no floor (docs/spec/fields/log.yaml, Reseeded).
    fn outside(&mut self, written: &Value) -> Out<()> {
        self.floor = self.next;
        self.next += 1;
        self.directory = Directory::empty(self.next);
        self.slots.clear();
        self.wrote(written)
    }

    /// The push whose handler wrote `ran` of the state its ops admit unranked: the record's ops
    /// and the correction from that state, ranked as the record
    /// (docs/spec/fields/log.yaml, Prepared).
    fn corrected(&mut self, sent: &Sent, ran: &dyn Fn(&Object) -> Object) -> Out<()> {
        let mut admitted = Self {
            kind: self.kind.clone(),
            directory: self.directory.clone(),
            slots: self.slots.clone(),
            next: self.next,
            version: self.version,
            floor: self.floor,
        };
        admitted.commit(None, &sent.edits)?;
        let Value::Object(rendered) = admitted.shows()? else {
            return Err("the container renders no object".to_owned());
        };
        let written = ran(&rendered);
        let pages: Vec<&Slots> = admitted.slots.values().collect();
        let correction = keyed::diff(&admitted.kind, &pages, &Value::Object(written))
            .map_err(|error| said(&error))?;
        let mut edits = sent.edits.clone();
        match edits.first_mut() {
            Some(edited) => edited.ops.extend(correction),
            None => return Err("a record with no edits".to_owned()),
        }
        let (principal, rank) = roomed(sent.depth, sent.account);
        self.commit(Some(Rank::room(principal, rank)), &edits)
    }

    fn commit(&mut self, rank: Option<Rank>, edits: &[Edited]) -> Out<()> {
        let maps = Maps::default();
        let mut stored = Stored(&self.slots);
        let mut fold = Fold::new(Content::Keyed, Router::default(), &maps, &mut stored)
            .keyed(self.directory.clone(), &self.kind);
        fold.ranked(rank);
        for edited in edits {
            fold.record(&edited.ops, &[0])
                .map_err(|error| said(&error))?;
        }
        self.version += 1;
        let folded = fold
            .finish(&Bound::PAGE, &mut self.next, self.version)
            .map_err(|error| said(&error))?;
        self.directory = folded.directory;
        for page in folded.slots {
            self.slots.insert(page.number, page);
        }
        Ok(())
    }

    fn pushed(&mut self, sent: &Sent) -> Out<()> {
        let (principal, rank) = roomed(sent.depth, sent.account);
        self.commit(Some(Rank::room(principal, rank)), &sent.edits)
    }
}

fn object(n: Option<f64>) -> Value {
    Value::Object(
        n.map(|n| ("n".to_owned(), Value::Float64(n)))
            .into_iter()
            .collect::<Object>(),
    )
}

fn expect(at: &str, member: &mut Member, want: &Value) -> Out<()> {
    let shown = member.shows()?;
    (shown == *want)
        .then_some(())
        .ok_or_else(|| format!("{at}: member {} shows {shown:?}", member.account))
}

/// A unsets `n`, B writes 5 to it, having placed A's unset when `seen`: each member shows `want`
/// with both pending and after each commit, in both commit orders.
fn two_members(seen: bool, depths: (u64, u64), want: &Value) -> Out<()> {
    let kind = Kind::Map(vec![("n".to_owned(), Kind::Count)]);
    let zero = object(Some(0.0));
    for reversed in [false, true] {
        let mut a = Member::open(&kind, &zero, 1)?;
        let mut b = Member::open(&kind, &zero, 2)?;
        let mut deployment = Deployment::new(kind.clone());
        let unset = a.write(&object(None))?;
        let unset = a.frame(unset, depths.0)?;
        if seen {
            b.place(&unset)?;
        }
        let count = b.write(&object(Some(5.0)))?;
        let count = b.frame(count, depths.1)?;
        if !seen {
            b.place(&unset)?;
        }
        a.place(&count)?;
        let mut order = [&unset, &count];
        if reversed {
            order.reverse();
        }
        for member in [&mut a, &mut b] {
            expect("both pending", member, want)?;
        }
        for (at, sent) in order.into_iter().enumerate() {
            deployment.pushed(sent)?;
            for member in [&mut a, &mut b] {
                member.land(&deployment, sent)?;
                // The head alone, holding the first commit, is the other member's pending fold.
                expect(&format!("commit {at} reversed {reversed}"), member, want)?;
            }
        }
    }
    Ok(())
}

/// B's count over A's unset lands on A, which never placed it, before A's unset does: the head's
/// floor is A's own unset's, stated by the count.
fn landed_over() -> Out<()> {
    let kind = Kind::Map(vec![("n".to_owned(), Kind::Count)]);
    let zero = object(Some(0.0));
    let want = object(Some(5.0));
    let mut a = Member::open(&kind, &zero, 1)?;
    let mut b = Member::open(&kind, &zero, 2)?;
    let mut deployment = Deployment::new(kind);
    let unset = a.write(&object(None))?;
    let unset = a.frame(unset, 1)?;
    b.place(&unset)?;
    let count = b.write(&want)?;
    let count = b.frame(count, 2)?;
    deployment.pushed(&count)?;
    a.land(&deployment, &count)?;
    expect("the count landed", &mut a, &want)?;
    deployment.pushed(&unset)?;
    a.land(&deployment, &unset)?;
    expect("both landed", &mut a, &want)
}

/// One member unsets `n` and then writes `then`, both written before either is framed.
fn burst(then: f64) -> Out<()> {
    let kind = Kind::Map(vec![("n".to_owned(), Kind::Count)]);
    let zero = object(Some(0.0));
    let want = object(Some(then));
    for reversed in [false, true] {
        let mut a = Member::open(&kind, &zero, 1)?;
        let mut b = Member::open(&kind, &zero, 2)?;
        let mut deployment = Deployment::new(kind.clone());
        let unset = a.write(&object(None))?;
        let count = a.write(&want)?;
        let unset = a.frame(unset, 1)?;
        let count = a.frame(count, 2)?;
        expect("burst framed", &mut a, &want)?;
        b.place(&count)?;
        b.place(&unset)?;
        expect("burst placed", &mut b, &want)?;
        let mut order = [&unset, &count];
        if reversed {
            order.reverse();
        }
        for sent in order {
            deployment.pushed(sent)?;
            for member in [&mut a, &mut b] {
                member.land(&deployment, sent)?;
            }
        }
        for member in [&mut a, &mut b] {
            expect(&format!("burst landed reversed {reversed}"), member, &want)?;
        }
    }
    Ok(())
}

fn counted(member: &mut Member) -> Out<Option<Value>> {
    match member.shows()? {
        Value::Array(items) => match items.first() {
            Some(Value::Object(item)) => Ok(item.get("n").cloned()),
            _ => Err("the field reads no item".to_owned()),
        },
        read => Err(format!("the field reads {read:?}")),
    }
}

/// The burst over a count a list's item holds.
fn item() -> Out<()> {
    let kind = Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)])));
    let seed = Value::Array(vec![object(Some(1.0))]);
    let mut a = Member::open(&kind, &seed, 1)?;
    let mut b = Member::open(&kind, &seed, 2)?;
    let recounted = |member: &mut Member, n: Option<f64>| -> Out<i64> {
        let Value::Array(mut items) = member.shows()? else {
            return Err("the field reads no list".to_owned());
        };
        let Some(Value::Object(item)) = items.first_mut() else {
            return Err("the field reads no item".to_owned());
        };
        match n {
            Some(n) => drop(item.insert("n", Value::Float64(n))),
            None => drop(item.remove("n")),
        }
        member.write(&Value::Array(items))
    };
    let unset = recounted(&mut a, None)?;
    let count = recounted(&mut a, Some(5.0))?;
    let unset = a.frame(unset, 1)?;
    let count = a.frame(count, 2)?;
    b.place(&count)?;
    b.place(&unset)?;
    for member in [&mut a, &mut b] {
        let shown = counted(member)?;
        if shown != Some(Value::Float64(5.0)) {
            return Err(format!("member {} counts {shown:?}", member.account));
        }
    }
    Ok(())
}

fn counts() -> Kind {
    Kind::Map(vec![
        ("m".to_owned(), Kind::Count),
        ("n".to_owned(), Kind::Count),
    ])
}

fn both(n: f64, m: f64) -> Value {
    Value::Object(
        [("m", m), ("n", n)]
            .into_iter()
            .map(|(name, value)| (name.to_owned(), Value::Float64(value)))
            .collect::<Object>(),
    )
}

/// A room's two members of a count, holding `n` at 0, and the deployment they push to.
fn members() -> Out<(Member, Member, Deployment)> {
    let zero = object(Some(0.0));
    Ok((
        Member::open(&counts(), &zero, 1)?,
        Member::open(&counts(), &zero, 2)?,
        Deployment::new(counts()),
    ))
}

/// A unsets `n` and commits it, and B, holding it, counts 5 over it.
fn counted_over() -> Out<(Member, Member, Deployment, Sent)> {
    let (mut a, mut b, mut deployment) = members()?;
    let unset = a.write(&object(None))?;
    let unset = a.frame(unset, 1)?;
    b.place(&unset)?;
    deployment.pushed(&unset)?;
    a.land(&deployment, &unset)?;
    b.land(&deployment, &unset)?;
    let count = b.write(&object(Some(5.0)))?;
    let count = b.frame(count, 2)?;
    Ok((a, b, deployment, count))
}

/// The deployment corrects a count made over A's unset, or the unset itself, to 3.
fn correction(of_unset: bool) -> Out<()> {
    let want = object(Some(3.0));
    let ran = |_: &Object| match object(Some(3.0)) {
        Value::Object(object) => object,
        _ => Object::new(),
    };
    let (mut a, mut b, mut deployment) = members()?;
    let unset = a.write(&object(None))?;
    let unset = a.frame(unset, 1)?;
    b.place(&unset)?;
    if of_unset {
        deployment.corrected(&unset, &ran)?;
        a.land(&deployment, &unset)?;
    } else {
        let count = b.write(&object(Some(5.0)))?;
        let count = b.frame(count, 2)?;
        deployment.pushed(&unset)?;
        a.land(&deployment, &unset)?;
        deployment.corrected(&count, &ran)?;
        a.land(&deployment, &count)?;
    }
    expect("corrected", &mut a, &want)
}

/// An outside write of 7 while B's count over the landed unset is pending: it counts onto 7.
fn reseeded() -> Out<()> {
    let (_, mut b, mut deployment, count) = counted_over()?;
    deployment.outside(&object(Some(7.0)))?;
    b.reseed(&deployment)?;
    let want = object(Some(12.0));
    expect("keyed again", &mut b, &want)?;
    let count = b.cut(count.counter, count.depth)?;
    deployment.pushed(&count)?;
    b.land(&deployment, &count)?;
    expect("landed", &mut b, &want)
}

/// The same with B's unset pending under its count: the unset is applied again over 7.
fn reseeded_own_unset() -> Out<()> {
    let want = object(Some(5.0));
    for reversed in [false, true] {
        let (_, mut b, mut deployment) = members()?;
        let unset = b.write(&object(None))?;
        let unset = b.frame(unset, 1)?;
        let count = b.write(&want)?;
        let count = b.frame(count, 2)?;
        deployment.outside(&object(Some(7.0)))?;
        b.reseed(&deployment)?;
        expect("keyed again", &mut b, &want)?;
        let mut order = [
            b.cut(unset.counter, unset.depth)?,
            b.cut(count.counter, count.depth)?,
        ];
        if reversed {
            order.reverse();
        }
        for sent in &order {
            deployment.pushed(sent)?;
            b.land(&deployment, sent)?;
        }
        expect(&format!("landed reversed {reversed}"), &mut b, &want)?;
    }
    Ok(())
}

/// A co-member holding B's placed count across the outside write.
fn reseeded_placed() -> Out<()> {
    let (mut a, mut b, mut deployment, count) = counted_over()?;
    a.place(&count)?;
    expect("placed", &mut a, &object(Some(5.0)))?;
    deployment.outside(&object(Some(7.0)))?;
    a.reseed(&deployment)?;
    expect("the outside write landed", &mut a, &object(Some(7.0)))?;
    b.reseed(&deployment)?;
    let count = b.cut(count.counter, count.depth)?;
    deployment.pushed(&count)?;
    a.land(&deployment, &count)?;
    b.land(&deployment, &count)?;
    for member in [&mut a, &mut b] {
        expect("the count landed", member, &object(Some(12.0)))?;
    }
    Ok(())
}

/// A landing that re-seeds nothing, while a placed count's unset is still pending, keeps it.
fn placed_landing() -> Out<()> {
    let (mut a, mut b, mut deployment) = members()?;
    let unset = a.write(&object(None))?;
    let unset = a.frame(unset, 1)?;
    let count = a.write(&object(Some(5.0)))?;
    let count = a.frame(count, 2)?;
    b.place(&unset)?;
    b.place(&count)?;
    deployment.wrote(&both(0.0, 1.0))?;
    b.head(&deployment)?;
    expect("another write landed", &mut b, &both(5.0, 1.0))
}

/// A write that counts `m` and then unsets `n`, and the next write counting `n`, each framed
/// by its own commit.
fn unset_second() -> Out<()> {
    let seed = both(3.0, 1.0);
    let want = both(5.0, 2.0);
    for reversed in [false, true] {
        let mut a = Member::open(&counts(), &seed, 1)?;
        let mut b = Member::open(&counts(), &seed, 2)?;
        let mut deployment = Deployment::new(counts());
        deployment.wrote(&seed)?;
        let unset = a.write(&Value::Object(
            std::iter::once(("m".to_owned(), Value::Float64(2.0))).collect::<Object>(),
        ))?;
        let count = a.write(&want)?;
        let unset = a.frame(unset, 1)?;
        let count = a.frame(count, 2)?;
        let ops: Vec<&Op> = unset.edits.iter().flat_map(|edited| &edited.ops).collect();
        let [
            Op::Keyed {
                path: counted,
                edit: Edit::Over(1, _),
                ..
            },
            Op::Keyed {
                path: removed,
                edit: Edit::Unset,
                ..
            },
        ] = ops.as_slice()
        else {
            return Err(format!("the first record holds {ops:?}"));
        };
        if *counted != ["m"] || *removed != ["n"] {
            return Err(format!(
                "the first record counts {counted:?} and unsets {removed:?}"
            ));
        }
        b.place(&unset)?;
        b.place(&count)?;
        for member in [&mut a, &mut b] {
            expect("both pending", member, &want)?;
        }
        let mut order = [&unset, &count];
        if reversed {
            order.reverse();
        }
        for sent in order {
            deployment.pushed(sent)?;
            for member in [&mut a, &mut b] {
                member.land(&deployment, sent)?;
            }
        }
        for member in [&mut a, &mut b] {
            expect(&format!("landed reversed {reversed}"), member, &want)?;
        }
        let shown = deployment.shows()?;
        if shown != want {
            return Err(format!(
                "reversed {reversed}: the deployment shows {shown:?}"
            ));
        }
    }
    Ok(())
}

/// A count stating a floor above its own rank is no work.
fn above_own_rank() -> Out<()> {
    let rank = |depth| {
        let (principal, rank) = roomed(depth, 1);
        Rank::room(principal, rank)
    };
    let mut deployment = Deployment::new(counts());
    let edited = Edited {
        address: Vec::new(),
        ops: vec![Op::Keyed {
            item: None,
            path: vec!["n".to_owned()],
            edit: Edit::Over(5, Some(rank(9))),
        }],
    };
    deployment.commit(Some(rank(1)), &[edited])?;
    let shown = deployment.shows()?;
    (shown == object(None))
        .then_some(())
        .ok_or_else(|| format!("the deployment shows {shown:?}"))
}

/// The floor a count's start laid at the deployment, stated and added to by the next count.
fn landed_floor() -> Out<()> {
    let (mut a, mut b, mut deployment) = members()?;
    let mut c = Member::open(&counts(), &object(Some(0.0)), 3)?;
    let unset = a.write(&object(None))?;
    let unset = a.frame(unset, 1)?;
    b.place(&unset)?;
    let count = b.write(&object(Some(5.0)))?;
    let count = b.frame(count, 2)?;
    deployment.pushed(&count)?;
    c.head(&deployment)?;
    let more = c.write(&object(Some(6.0)))?;
    let more = c.frame(more, 3)?;
    let want = object(Some(6.0));
    expect("pending", &mut c, &want)?;
    deployment.pushed(&more)?;
    deployment.pushed(&unset)?;
    c.land(&deployment, &more)?;
    expect("landed", &mut c, &want)
}

/// B's count of 5, its author not shown A's unset, is replaced by a run that keeps it and writes
/// another name: the unset erases it in both commit orders.
fn replaced_beside() -> Out<()> {
    let beside = |rendered: &Object| {
        let mut ran = rendered.clone();
        ran.insert("m", Value::Float64(1.0));
        ran
    };
    for unset_first in [true, false] {
        let (mut a, mut b, mut deployment) = members()?;
        let unset = a.write(&object(None))?;
        let unset = a.frame(unset, 1)?;
        let count = b.write(&object(Some(5.0)))?;
        let count = b.frame(count, 9)?;
        if unset_first {
            deployment.pushed(&unset)?;
            deployment.corrected(&count, &beside)?;
        } else {
            deployment.corrected(&count, &beside)?;
            deployment.pushed(&unset)?;
        }
        let shown = deployment.shows()?;
        let want = Value::Object(
            std::iter::once(("m".to_owned(), Value::Float64(1.0))).collect::<Object>(),
        );
        if shown != want {
            return Err(format!("unset first {unset_first}: {shown:?}"));
        }
    }
    Ok(())
}

/// The authors whose frames name one record, the lesser first, and the reading member.
const LESSER: Author = Author {
    account: 1,
    device: 1,
};
const GREATER: Author = Author {
    account: 2,
    device: 1,
};
const READER: Author = Author {
    account: 3,
    device: 1,
};

const RECORD: (u8, u64) = (3, 7);

fn cell(field: u32) -> CellKey {
    CellKey {
        unit: UnitKey {
            table: 1,
            row: RowKey::new(b"row"),
            field: None,
        },
        field,
    }
}

/// A frame of `record` adding `amount` to one cell and resetting another, its digest `mark`.
fn framed(author: Author, turn: u32, (writer, counter): (u8, u64), amount: i64, mark: u8) -> Frame {
    Frame {
        header: Header {
            author,
            turn,
            anchor: 0,
            log: [0; 32],
            era: Era::default(),
            body: [0; 32],
            writer: [writer; 17],
            commit: [0; 32],
            counter,
            chain: [0; 32],
            whole: true,
            references: Vec::new(),
            digest: [mark; 32],
        },
        signature: [0; 64],
        writes: vec![
            Write {
                cell: cell(1),
                effect: Effect::Sum(amount),
            },
            Write {
                cell: cell(2),
                effect: Effect::Reset,
            },
        ],
        motions: Vec::new(),
        values: vec![None, None],
    }
}

struct Landed(Marks);

impl Snapshots for Landed {
    fn rowed(&mut self, _: &CellKey) -> bool {
        false
    }

    fn marks(&mut self, _: &UnitKey) -> Option<Marks> {
        Some(self.0.clone())
    }

    fn source(&mut self, _: &CellKey) -> Option<(Reference, u32)> {
        None
    }
}

enum Arrival<'a> {
    Frame(&'a Frame),
    Removed(Author),
}

fn scope() -> Scope {
    Scope::Audience("row".to_owned())
}

/// A frame taken, then what a room's event does after it.
fn arrive(room: &mut Room, landing: &mut Landed, frame: &Frame) {
    room.take(frame, landing, false);
    room.prune(landing, &mut |_, _| {});
}

/// Every order of `arrivals`, each followed by what a room's event does after it, ends showing
/// `sum` at the added cell and `standing` at the reset one; `seen` holds the sum after each step
/// of an order that placed a frame of the record.
fn every_order(
    arrivals: &[Arrival<'_>],
    marks: &Marks,
    (sum, standing): (i64, Option<Author>),
    seen: &[i64],
) -> Out<()> {
    let count = arrivals.len();
    for order in 0..(1..=count).product() {
        let mut left: Vec<usize> = (0..count).collect();
        let mut rest = order;
        let mut room = Room::new(READER, scope());
        let mut landing = Landed(marks.clone());
        let mut steps = Vec::new();
        let mut shown = Vec::new();
        while !left.is_empty() {
            let at = left.remove(rest % left.len());
            rest /= left.len() + 1;
            steps.push(at);
            match &arrivals[at] {
                Arrival::Frame(frame) => arrive(&mut room, &mut landing, frame),
                Arrival::Removed(author) => {
                    room.remove(Departed::Device(*author));
                    room.prune(&mut landing, &mut |_, _| {});
                }
            }
            shown.push(room.render(&cell(1)).sum);
        }
        let rendered = (room.render(&cell(1)).sum, room.render(&cell(2)).standing);
        let want = (sum, standing.map(|author| (author, 0, 1)));
        if rendered != want || shown.iter().any(|shown| !seen.contains(shown)) {
            return Err(format!(
                "order {steps:?}: (sum, standing) {rendered:?}, after each step {shown:?}, want {want:?}"
            ));
        }
    }
    Ok(())
}

fn record_twice() -> Out<()> {
    every_order(
        &[
            Arrival::Frame(&framed(LESSER, 0, RECORD, 5, 1)),
            Arrival::Frame(&framed(GREATER, 0, RECORD, 5, 2)),
        ],
        &Marks::default(),
        (5, Some(LESSER)),
        &[5],
    )
}

fn record_removed() -> Out<()> {
    every_order(
        &[
            Arrival::Frame(&framed(LESSER, 0, RECORD, 5, 1)),
            Arrival::Frame(&framed(GREATER, 0, RECORD, 5, 2)),
            Arrival::Removed(LESSER),
        ],
        &Marks::default(),
        (5, Some(GREATER)),
        &[0, 5],
    )
}

fn record_cut() -> Out<()> {
    every_order(
        &[
            Arrival::Frame(&framed(LESSER, 0, RECORD, 5, 1)),
            Arrival::Frame(&framed(GREATER, 0, RECORD, 5, 2)),
            Arrival::Frame(&framed(LESSER, 0, (3, 8), 0, 4)),
        ],
        &Marks::default(),
        (5, Some(GREATER)),
        &[0, 5],
    )
}

/// The landing that took the lesser frame's record keeps the greater one out, the lesser frame
/// held for it once it is no longer its author's last.
fn record_landed() -> Out<()> {
    let first = framed(LESSER, 0, RECORD, 5, 1);
    let mut next = framed(LESSER, 1, (3, 8), 1, 4);
    next.header.chain = first.header.chained();
    let mut marks = Marks::default();
    marks.take(&scope(), LESSER, 0);
    let mut room = Room::new(READER, scope());
    let mut landing = Landed(marks);
    arrive(&mut room, &mut landing, &first);
    arrive(&mut room, &mut landing, &framed(GREATER, 0, RECORD, 5, 2));
    arrive(&mut room, &mut landing, &next);
    let sum = room.render(&cell(1)).sum;
    (sum == 1)
        .then_some(())
        .ok_or_else(|| format!("sum {sum} over the landed record, want 1"))
}

fn named(fields: &[(&str, &str)]) -> Object {
    fields
        .iter()
        .map(|(name, text)| ((*name).to_owned(), Value::String((*text).to_owned())))
        .collect()
}

/// The write set one replicated run of `writes` projects to its session.
fn mutated(store: &EmbeddedStore, mutation: &str, writes: &[(RunWrite, Value)]) -> Out<Writes> {
    let run = store.writes().run();
    run.start(RunStart {
        device: false,
        args: Some(Value::Object(Object::new())),
        call: None,
        push: Some(RunPush {
            mutation_id: mutation.to_owned(),
            function: "rows:write".to_owned(),
            id_paths: Vec::new(),
            schema_hash: "0".repeat(64),
            module_graph_hash: "0".repeat(64),
            handed: Handed::Unnamed,
            declared: Vec::new(),
            parked: false,
        }),
    })
    .map_err(held)?;
    writes
        .iter()
        .try_for_each(|(write, value)| {
            run.write(write, Some("room"), &value.encode(), &mut |_| Ok(()))
        })
        .map_err(held)?;
    let mut stated = Writes::default();
    let finish = RunFinish::Returned {
        result: None,
        commit_ts: false,
        effects: RunEffects::default(),
        changes: false,
    };
    run.projected(
        finish,
        Some((
            &mut |_, _, written| {
                stated = written;
                Ok(())
            },
            &|_, _| true,
        )),
    )
    .map_err(held)?;
    Ok(stated)
}

fn patch(unset: &[&str], set: &[(&str, &str)]) -> (RunWrite, Value) {
    let write = RunWrite::Patch {
        table: ROWS.to_owned(),
        id: crate::fixture::minted(ROWS, 0),
        unset: unset.iter().map(|name| (*name).to_owned()).collect(),
        root: true,
    };
    (write, Value::Object(named(set)))
}

fn replace(fields: &[(&str, &str)]) -> (RunWrite, Value) {
    let write = RunWrite::Replace {
        table: ROWS.to_owned(),
        id: crate::fixture::minted(ROWS, 0),
        root: true,
    };
    (write, Value::Object(named(fields)))
}

/// A member holds a row `{x, y}` and applies what the frame of one replicated mutation of `writes`
/// states: it then holds `want` (docs/spec/sync/peers.yaml, Effects).
fn member_holds(label: &str, writes: &[(RunWrite, Value)], want: &[(&str, &str)]) -> Out<()> {
    let schema = StoreSchema {
        hash: "0".repeat(64),
        tables: vec![Arc::new(TableDef {
            name: ROWS.to_owned(),
            placement: TablePlacement::Replicated,
            merge_fields: Vec::new(),
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
            vector_indexes: Vec::new(),
            staged_vectors: Vec::new(),
            scope: None,
        })],
    };
    let parent = std::env::temp_dir().join("device-harness");
    let store = super::open_with(&parent, &format!("twin-rooms-{label}"), &schema).map_err(held)?;
    let insert = RunWrite::Insert {
        table: ROWS.to_owned(),
        id: crate::fixture::minted(ROWS, 0),
        root: true,
    };
    let seed = named(&[("x", "a"), ("y", "b")]);
    mutated(&store, "1", &[(insert, Value::Object(seed.clone()))])?;
    let stated = mutated(&store, "2", writes)?;
    store.close().map_err(held)?;
    let [row] = &stated.0[..] else {
        return Err(format!("the mutation states {:?}", stated.0));
    };
    let Value::Object(set) = &row.set else {
        return Err("a patched row sets no object".to_owned());
    };
    let shown: Object = seed
        .entries()
        .filter(|(name, _)| !row.unset.iter().any(|unset| *unset == ***name))
        .chain(set.entries().filter(|(name, _)| !name.starts_with('_')))
        .map(|(name, value)| (Arc::clone(name), value.clone()))
        .collect();
    let want = named(want);
    (shown == want)
        .then_some(())
        .ok_or_else(|| format!("the member holds {shown:?}, want {want:?}"))
}

pub(super) fn run() -> bool {
    let cases = [
        (
            "unseen, count above",
            two_members(false, (1, 9), &object(None)),
        ),
        ("seen", two_members(true, (1, 2), &object(Some(5.0)))),
        ("seen, landed over", landed_over()),
        ("burst", burst(5.0)),
        ("burst to 0", burst(0.0)),
        ("item burst", item()),
        ("count corrected", correction(false)),
        ("unset corrected", correction(true)),
        ("reseeded", reseeded()),
        ("reseeded, own unset", reseeded_own_unset()),
        ("reseeded, placed", reseeded_placed()),
        ("placed, another lands", placed_landing()),
        ("unset second, next frame", unset_second()),
        ("above own rank", above_own_rank()),
        ("landed floor", landed_floor()),
        ("replaced, authored beside", replaced_beside()),
        (
            "patched away, replaced",
            member_holds(
                "away",
                &[patch(&["x"], &[]), replace(&[("y", "c")])],
                &[("y", "c")],
            ),
        ),
        (
            "replaced, patched",
            member_holds(
                "after",
                &[replace(&[("y", "c")]), patch(&["y"], &[("x", "d")])],
                &[("x", "d")],
            ),
        ),
        (
            "patched away, written again by the replace",
            member_holds(
                "again",
                &[patch(&["x"], &[]), replace(&[("x", "e"), ("y", "c")])],
                &[("x", "e"), ("y", "c")],
            ),
        ),
        (
            "patched twice, replaced",
            member_holds(
                "twice",
                &[
                    patch(&["x"], &[]),
                    patch(&[], &[("z", "f")]),
                    replace(&[("y", "c")]),
                ],
                &[("y", "c")],
            ),
        ),
        ("record framed twice", record_twice()),
        ("record framed twice, standing removed", record_removed()),
        ("record framed twice, standing cut", record_cut()),
        ("record framed twice, standing landed", record_landed()),
    ];
    let mut green = true;
    for (case, ran) in cases.into_iter().chain(fields()) {
        match ran {
            Ok(()) => println!("rooms {case}: held"),
            Err(error) => {
                println!("rooms {case}: RED {error}");
                green = false;
            }
        }
    }
    green
}

// The held fields' rebuild: what it must keep. Every expected value is the spec's or the model's,
// `Embedded.Cells`, never what the engine answered.

fn entries_of(pairs: &[(&str, Value)]) -> Value {
    Value::Object(
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect::<Object>(),
    )
}

fn ranked_at(depth: u64) -> Rank {
    let (principal, rank) = roomed(depth, 1);
    Rank::room(principal, rank)
}

/// `edit` at `path` as one commit, framed at `depth` where one is given.
fn committed(
    deployment: &mut Deployment,
    depth: Option<u64>,
    path: &[&str],
    edit: Edit,
) -> Out<()> {
    let edited = Edited {
        address: Vec::new(),
        ops: vec![Op::Keyed {
            item: None,
            path: path.iter().map(|key| (*key).to_owned()).collect(),
            edit,
        }],
    };
    deployment.commit(depth.map(ranked_at), &[edited])
}

/// A model entry, `Under.Entry` at its path: its value (a map's head is `Null`), the depth of its
/// floor's rank, and `strip`.
type Modelled = (&'static [&'static str], Option<Value>, Option<u64>, bool);

/// The deployment holds exactly the model's entries.
fn holds(at: &str, deployment: &Deployment, model: &[Modelled]) -> Out<()> {
    let mut held: Vec<Slot> = deployment
        .slots
        .values()
        .flat_map(|page| page.entries.iter().cloned())
        .collect();
    held.sort_by(|a, b| a.name.cmp(&b.name));
    let mut want: Vec<Slot> = model
        .iter()
        .map(|(path, value, depth, strip)| {
            let path: Vec<String> = path.iter().map(|key| (*key).to_owned()).collect();
            Slot {
                name: keyed::name(&path).into(),
                value: value.clone(),
                floor: depth.map(ranked_at),
                strip: *strip,
            }
        })
        .collect();
    want.sort_by(|a, b| a.name.cmp(&b.name));
    (held == want)
        .then_some(())
        .ok_or_else(|| format!("{at}: the model holds {want:?}, the engine {held:?}"))
}

fn reads(at: &str, member: &mut Member, want: &Value) -> Out<()> {
    let shown = member.shows()?;
    (shown == *want)
        .then_some(())
        .ok_or_else(|| format!("{at}: want {want:?}, shows {shown:?}"))
}

fn nested_map() -> Kind {
    Kind::Map(vec![(
        "m".to_owned(),
        Kind::Map(vec![("k".to_owned(), Kind::Cell)]),
    )])
}

/// `Under.kept_head`: a pending unset of `m` at rank 3 over three heads that hold one entry at `m`
/// and differ under it. The model's entries of the three folds, and what a member whose pending
/// record that unset is shows as each head lands.
fn kept_head() -> Out<()> {
    let head: Modelled = (&["m"], Some(Value::Null), None, false);
    let one = Value::Float64(1.0);
    let heads: [Vec<Modelled>; 3] = [
        vec![head.clone()],
        vec![
            head.clone(),
            (&["m", "k"], Some(one.clone()), Some(5), false),
        ],
        vec![head, (&["m", "k"], None, Some(6), true)],
    ];
    let views: [Vec<Modelled>; 3] = [
        vec![(&["m"], None, Some(3), true)],
        vec![
            (&["m"], Some(Value::Null), Some(3), true),
            (&["m", "k"], Some(one.clone()), Some(5), false),
        ],
        vec![
            (&["m"], Some(Value::Null), Some(3), true),
            (&["m", "k"], None, Some(6), true),
        ],
    ];
    let empty = entries_of(&[]);
    let map = entries_of(&[("m", empty.clone())]);
    let shown = [
        empty.clone(),
        entries_of(&[("m", entries_of(&[("k", one.clone())]))]),
        map.clone(),
    ];
    let mut a = Member::open(&nested_map(), &map, 1)?;
    let unset = a.write(&empty)?;
    let unset = a.frame(unset, 3)?;
    let ops: Vec<&Op> = unset.edits.iter().flat_map(|edited| &edited.ops).collect();
    if !matches!(
        ops.as_slice(),
        [Op::Keyed { path, edit: Edit::Unset, .. }] if *path == ["m"]
    ) {
        return Err(format!("the pending record holds {ops:?}"));
    }
    let mut deployment = Deployment::new(nested_map());
    committed(&mut deployment, None, &["m"], Edit::Reach)?;
    for (at, ((head, view), shown)) in heads.iter().zip(&views).zip(&shown).enumerate() {
        match at {
            1 => committed(
                &mut deployment,
                Some(5),
                &["m", "k"],
                Edit::Assign(one.clone()),
            )?,
            2 => committed(&mut deployment, Some(6), &["m", "k"], Edit::Unset)?,
            _ => {}
        }
        holds(&format!("head {at}"), &deployment, head)?;
        a.head(&deployment)?;
        reads(&format!("member over head {at}"), &mut a, shown)?;
        let mut folded = Deployment {
            kind: deployment.kind.clone(),
            directory: deployment.directory.clone(),
            slots: deployment.slots.clone(),
            next: deployment.next,
            version: deployment.version,
            floor: deployment.floor,
        };
        committed(&mut folded, Some(3), &["m"], Edit::Unset)?;
        holds(&format!("view over head {at}"), &folded, view)?;
    }
    Ok(())
}

/// `Under.refused_put`: a pending put of `m.k` at rank 3, then a head that floors the key at rank 5
/// and unsets the map, so the put is refused and reaches nothing.
fn refused_put() -> Out<()> {
    let one = Value::Float64(1.0);
    let empty = entries_of(&[]);
    let put = entries_of(&[("m", entries_of(&[("k", one.clone())]))]);
    let landed: Vec<Modelled> = vec![(&["m", "k"], None, Some(5), false)];

    let mut a = Member::open(&nested_map(), &empty, 1)?;
    let record = a.write(&put)?;
    a.frame(record, 3)?;
    reads("pending", &mut a, &put)?;

    let mut blank = Deployment::new(nested_map());
    committed(&mut blank, Some(3), &["m", "k"], Edit::Assign(one.clone()))?;
    holds(
        "view over a blank head",
        &blank,
        &[
            (&["m"], Some(Value::Null), None, false),
            (&["m", "k"], Some(one.clone()), Some(3), false),
        ],
    )?;

    let mut deployment = Deployment::new(nested_map());
    committed(
        &mut deployment,
        Some(5),
        &["m", "k"],
        Edit::Assign(one.clone()),
    )?;
    committed(&mut deployment, None, &["m"], Edit::Unset)?;
    holds("the landed head", &deployment, &landed)?;
    a.head(&deployment)?;
    reads("member over the landed head", &mut a, &empty)?;
    committed(&mut deployment, Some(3), &["m", "k"], Edit::Assign(one))?;
    holds("view over the landed head", &deployment, &landed)
}

/// A rich text of `text`, `marked` characters from its start under one mark.
fn rich(text: &str, marked: u32) -> Value {
    let mark = entries_of(&[
        ("from", Value::Float64(0.0)),
        ("key", Value::String("b".to_owned())),
        ("to", Value::Float64(f64::from(marked))),
        ("value", Value::Float64(1.0)),
    ]);
    entries_of(&[
        (
            "marks",
            Value::Array(if marked == 0 { Vec::new() } else { vec![mark] }),
        ),
        ("text", Value::String(text.to_owned())),
    ])
}

/// `Chars.departed_delete`: two characters in the head, a pending mark of both and then a pending
/// delete of the first. The delete departs, and both characters show the mark.
fn departed_delete() -> Out<()> {
    let mut a = Member::open(&Kind::Rich, &rich("ab", 0), 1)?;
    let mark = a.write(&rich("ab", 2))?;
    let delete = a.write(&rich("b", 1))?;
    a.field.mint(mark, 2, a.writer, Pair::default());
    for (counter, marks) in [(mark, true), (delete, false)] {
        let edits = a.field.rows(counter).ok_or("the record has no ops")?;
        let ops: Vec<&Op> = edits.iter().flat_map(|edited| &edited.ops).collect();
        let is_that = match ops.as_slice() {
            [Op::Mark { .. }] => marks,
            [Op::Delete { .. }] => !marks,
            _ => false,
        };
        if !is_that {
            return Err(format!("record {counter} holds {ops:?}"));
        }
    }
    reads("delete pending", &mut a, &rich("b", 1))?;
    a.field.refuse(&[delete]);
    reads("delete departed", &mut a, &rich("ab", 2))
}

/// The three ops of `Under.nested_head_order`: an unset of `a` at rank 3, a put of `a.m.k` at rank
/// 5 and its unset at rank 6, committed in `order`.
fn nested_ops(order: [usize; 3]) -> Out<Deployment> {
    let kind = Kind::Map(vec![("a".to_owned(), nested_map())]);
    let mut deployment = Deployment::new(kind);
    for at in order {
        match at {
            0 => committed(&mut deployment, Some(3), &["a"], Edit::Unset)?,
            1 => committed(
                &mut deployment,
                Some(5),
                &["a", "m", "k"],
                Edit::Assign(Value::Float64(1.0)),
            )?,
            _ => committed(&mut deployment, Some(6), &["a", "m", "k"], Edit::Unset)?,
        }
    }
    Ok(deployment)
}

/// The ops of `Under.nested_head_order`: `Under.mended`'s entries, alike in rank order and with the
/// unset of `a` last.
fn nested_head_order() -> Out<()> {
    let a: Modelled = (&["a"], Some(Value::Null), Some(3), true);
    let map: Modelled = (&["a", "m"], Some(Value::Null), None, false);
    let key: Modelled = (&["a", "m", "k"], None, Some(6), true);
    let want = [a, map, key];
    holds("in rank order", &nested_ops([0, 1, 2])?, &want)?;
    holds("the unset of a last", &nested_ops([1, 2, 0])?, &want)
}

/// What the member's field reads once flushed, and opened again from its closed store.
fn reopened(member: &mut Member, kind: &Kind, label: &str) -> Out<Value> {
    let parent = std::env::temp_dir().join("device-harness");
    std::fs::create_dir_all(&parent).map_err(|error| error.to_string())?;
    let dir = parent.join(format!("twin-rooms-{}-{label}", std::process::id()));
    std::fs::create_dir(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let db = dir.join("store").to_string_lossy().into_owned();
    let store = opened(&db, 1, 0)?;
    let flush = member.field.flush().map_err(held)?;
    store.held().write(at(), &flush).map_err(held)?;
    store.close().map_err(held)?;
    let store = opened(&db, 1, 1)?;
    let stored = store
        .held()
        .read(at())
        .map_err(held)?
        .ok_or("no held field stored")?;
    let read = Field::open(kind, &stored)
        .and_then(|mut field| field.read())
        .map_err(held)?;
    store.close().map_err(held)?;
    std::fs::remove_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(read)
}

/// docs/spec/fields/conflicts.yaml, Framed: a placed record that touches a name an own record no
/// session stamped yet touches unframed folds again with it in rank order, as a reopen folds them.
/// A member writes `k` 2, and types into `t` where `typed`, in one write; this device writes `k` 1
/// and then places the member's record.
fn placed_under_own_write(typed: bool) -> Out<()> {
    let kind = Kind::Map(vec![
        ("k".to_owned(), Kind::Cell),
        ("t".to_owned(), Kind::Text),
    ]);
    let written = |k: f64, t: &str| {
        entries_of(&[("k", Value::Float64(k)), ("t", Value::String(t.to_owned()))])
    };
    let theirs = if typed { "abX" } else { "ab" };
    let mut a = Member::open(&kind, &written(0.0, "ab"), 1)?;
    let mut b = Member::open(&kind, &written(0.0, "ab"), 2)?;
    let sent = b.write(&written(2.0, theirs))?;
    let sent = b.frame(sent, 1)?;
    a.write(&written(1.0, "ab"))?;
    a.place(&sent)?;
    let want = written(1.0, theirs);
    let live = a.shows()?;
    let label = if typed { "typed" } else { "plain" };
    let again = reopened(&mut a, &kind, label)?;
    (live == want && again == want)
        .then_some(())
        .ok_or_else(|| format!("want {want:?}, shows {live:?}, reopened {again:?}"))
}

/// docs/spec/fields/conflicts.yaml, Framed: a room row's resets stand whatever order they commit
/// in, and an unset keeps the head of a map one later write of the room left a key under.
fn two_unsets() -> Out<()> {
    let want = entries_of(&[("a", entries_of(&[("m", entries_of(&[]))]))]);
    let ranked = nested_ops([0, 1, 2])?.shows()?;
    let unset_last = nested_ops([1, 2, 0])?.shows()?;
    (ranked == want && unset_last == want)
        .then_some(())
        .ok_or_else(|| {
            format!("want {want:?}, in rank order {ranked:?}, the unset of a last {unset_last:?}")
        })
}

/// The held view's work as `records` more pending records are folded or stood: the records its
/// folds took and the allocations.
fn counted_work(
    member: &mut Member,
    work: &mut dyn FnMut(&mut Member) -> Out<()>,
) -> Out<[u64; 2]> {
    member.shows()?;
    let folded = member.field.containers().folds.records;
    let heap = bench_trace::HEAP.thread().blocks;
    work(member)?;
    member.shows()?;
    Ok([
        member.field.containers().folds.records - folded,
        bench_trace::HEAP.thread().blocks - heap,
    ])
}

/// Two members of a list or a rich text who worked apart, `pending` records each, and one merging:
/// each of the other's frames is placed below every pending record of the first.
#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
pub(super) fn merged(kind: &Kind, pending: usize) -> Out<[u64; 2]> {
    let listed = matches!(kind, Kind::List(_));
    let item = |n: usize| entries_of(&[("n", Value::Float64(n as f64))]);
    let seed = if listed {
        Value::Array(vec![item(0)])
    } else {
        rich("ab", 0)
    };
    // The next write of a member: an item or a character appended, or for `marking` the first
    // character's mark set to the write's number.
    let write = |member: &mut Member, at: usize, marking: bool| -> Out<i64> {
        let next = match member.shows()? {
            Value::Array(mut items) => {
                items.push(item(at));
                Value::Array(items)
            }
            Value::Object(mut read) => {
                if marking {
                    let mark = entries_of(&[
                        ("from", Value::Float64(0.0)),
                        ("key", Value::String("b".to_owned())),
                        ("to", Value::Float64(1.0)),
                        ("value", Value::Float64(at as f64)),
                    ]);
                    read.insert("marks", Value::Array(vec![mark]));
                } else {
                    let Some(Value::String(text)) = read.get("text") else {
                        return Err("the field reads no text".to_owned());
                    };
                    let text = format!("{text}c");
                    read.insert("text", Value::String(text));
                }
                Value::Object(read)
            }
            read => return Err(format!("the field reads {read:?}")),
        };
        member.write(&next)
    };
    let mut a = Member::open(kind, &seed, 1)?;
    let mut b = Member::open(kind, &seed, 2)?;
    let mut theirs = Vec::with_capacity(pending);
    for at in 1..=pending {
        let counter = write(&mut b, at, !listed)?;
        theirs.push(b.frame(counter, at as u64)?);
    }
    for at in 1..=pending {
        let counter = write(&mut a, at, false)?;
        a.framing(&[counter], (pending + at) as u64)?;
    }
    let work = counted_work(&mut a, &mut |a| {
        theirs.iter().try_for_each(|sent| a.place(sent))
    })?;
    let merged = match a.shows()? {
        Value::Array(items) => items.len() == 1 + 2 * pending,
        read => matches!(read.get("text"), Some(Value::String(text)) if text.len() == 2 + pending),
    };
    merged
        .then_some(work)
        .ok_or_else(|| "the merge lost a write".to_owned())
}

/// `k` pending counts of one name and a landing under them. The view is the landed count and their
/// sum (docs/spec/fields/conflicts.yaml, Keyed, Exact; `Embedded.Cells.sums`).
#[expect(clippy::cast_precision_loss, reason = "counts far below 2^52")]
pub(super) fn counted_under(k: usize) -> Out<[u64; 2]> {
    let mut a = Member::open(&counts(), &object(Some(0.0)), 1)?;
    for at in 1..=k {
        a.write(&object(Some(at as f64)))?;
    }
    let mut deployment = Deployment::new(counts());
    deployment.wrote(&object(Some(10.0)))?;
    let work = counted_work(&mut a, &mut |a| a.head(&deployment))?;
    expect("landed under", &mut a, &object(Some((10 + k) as f64)))?;
    Ok(work)
}

/// docs/spec/sync/reclaim.yaml, Rotate: an unsent delete of chars an answered record typed
/// still deletes them after the store rotates.
fn rotated_over_a_delete() -> Out<()> {
    let text = |text: &str| Value::String(text.to_owned());
    let mut a = Member::open(&Kind::Text, &text(""), 1)?;
    a.field.named_as(a.writer, 1).map_err(held)?;
    let typed = a.write(&text("abc"))?;
    a.field.mint(i64::MIN, 1, a.writer, Pair::default());
    a.field.sent(typed);
    a.field.answered(typed);
    a.write(&text("c"))?;
    a.shows()?;
    let sealed = [a.writer];
    a.field
        .retaken(Writer::replica("twin room rotated"), &sealed, &|counter| {
            counter != typed
        })
        .map_err(held)?;
    let live = a.shows()?;
    let again = reopened(&mut a, &Kind::Text, "deleted")?;
    (live == text("c") && again == text("c"))
        .then_some(())
        .ok_or_else(|| format!("shows {live:?}, reopened {again:?}"))
}

/// docs/spec/fields/log.yaml, Reseeded: an unsent delete of chars a sent record typed still
/// deletes them when a head without that record reseeds.
fn reseeded_under_a_delete() -> Out<()> {
    let text = |text: &str| Value::String(text.to_owned());
    let mut a = Member::open(&Kind::Text, &text(""), 1)?;
    let docs = &a
        .field
        .containers()
        .containers
        .get(&0)
        .ok_or("no root container")?
        .head;
    let seed = Head {
        router: docs.router.clone(),
        chunks: docs.chunks.values().cloned().collect(),
        ..Head::default()
    };
    let typed = a.write(&text("abc"))?;
    a.field.mint(i64::MIN, 1, a.writer, Pair::default());
    a.field.sent(typed);
    a.write(&text("c"))?;
    a.shows()?;
    let unkeyed = a
        .field
        .containers_mut()
        .reseed(vec![(Vec::new(), seed)], None, (false, None, true))
        .map_err(held)?;
    let live = a.shows()?;
    let again = reopened(&mut a, &Kind::Text, "reseeded")?;
    (unkeyed.is_empty() && live == text("c") && again == text("c"))
        .then_some(())
        .ok_or_else(|| {
            format!(
                "unkeyed {}, shows {live:?}, reopened {again:?}",
                unkeyed.len()
            )
        })
}

/// What became of the record that put an item before its store rotated.
#[derive(Clone, Copy, PartialEq)]
enum Put {
    Unsent,
    Answered,
    Folded,
}

/// docs/spec/sync/reclaim.yaml, Rotate; docs/spec/principles.yaml, `NoLoss`: an unsent edit of an
/// item's text, or where `text` is `None` its removal, stays on the item after the store rotates,
/// live and reopened.
fn rotated_over_an_item(
    label: &str,
    (indexed, became): (bool, Put),
    text: Option<&str>,
) -> Out<()> {
    let kind = Kind::List(Box::new(Kind::Map(vec![("t".to_owned(), Kind::Text)])));
    let row = |text: &str| entries_of(&[("t", Value::String(text.to_owned()))]);
    let mut a = Member::open(&kind, &Value::Array(Vec::new()), 1)?;
    if indexed {
        a.field.named_as(a.writer, 1).map_err(held)?;
    }
    let put = a.write(&Value::Array(vec![row("")]))?;
    match became {
        Put::Unsent => {}
        Put::Answered => {
            a.field.mint(i64::MIN, 1, a.writer, Pair::default());
            a.field.sent(put);
            a.field.answered(put);
        }
        Put::Folded => a.field.containers_mut().fold(put).map_err(held)?,
    }
    let Value::Array(mut items) = a.shows()? else {
        return Err("the field reads no list".to_owned());
    };
    match (text, items.first_mut()) {
        (Some(text), Some(Value::Object(item))) => {
            item.insert("t", Value::String(text.to_owned()));
        }
        _ => items.clear(),
    }
    a.write(&Value::Array(items))?;
    a.shows()?;
    let sealed = [a.writer];
    let fresh = Writer::replica("twin room rotated");
    a.field
        .retaken(fresh, &sealed, &|counter| {
            became == Put::Unsent || counter != put
        })
        .map_err(held)?;
    let live = a.shows()?;
    let again = reopened(&mut a, &kind, label)?;
    let want = Value::Array(text.map(row).into_iter().collect());
    let stands = |value: &Value| match (value, &want) {
        (Value::Array(items), Value::Array(wanted)) => {
            items.len() == wanted.len()
                && items
                    .iter()
                    .zip(wanted)
                    .all(|(item, wanted)| item.get("t") == wanted.get("t"))
        }
        _ => false,
    };
    (stands(&live) && stands(&again))
        .then_some(())
        .ok_or_else(|| format!("shows {live:?}, reopened {again:?}"))
}

/// docs/spec/sync/peers.yaml, Indexed: an item folded under no index keeps its writer across a
/// writer change, so the index an answer gives that writer renames it, live and reopened.
fn named_after_a_change() -> Out<()> {
    let kind = Kind::List(Box::new(Kind::Map(vec![("t".to_owned(), Kind::Text)])));
    let row = entries_of(&[("t", Value::String("x".to_owned()))]);
    let mut a = Member::open(&kind, &Value::Array(Vec::new()), 1)?;
    let put = a.write(&Value::Array(vec![row]))?;
    a.field.containers_mut().fold(put).map_err(held)?;
    let fresh = Writer::replica("twin room changed");
    a.field.write_as(fresh).map_err(held)?;
    a.field.named_as(a.writer, 7).map_err(held)?;
    let live = a.shows()?;
    let again = reopened(&mut a, &kind, "named")?;
    let named = |value: &Value| {
        let id = value.as_array().and_then(|items| items.first()?.get("_id"));
        matches!(id, Some(Value::String(id)) if id.starts_with("d7."))
    };
    (named(&live) && named(&again))
        .then_some(())
        .ok_or_else(|| format!("shows {live:?}, reopened {again:?}"))
}

fn fields() -> [(&'static str, Out<()>); 13] {
    [
        ("placed under own write", placed_under_own_write(false)),
        ("two unsets, both orders", two_unsets()),
        ("model kept_head", kept_head()),
        ("model refused_put", refused_put()),
        ("model departed_delete", departed_delete()),
        ("model nested_head_order", nested_head_order()),
        ("rotated over an answered delete", rotated_over_a_delete()),
        ("reseeded under an unsent delete", reseeded_under_a_delete()),
        (
            "rotated over an edited item",
            rotated_over_an_item("edited", (true, Put::Unsent), Some("gd")),
        ),
        (
            "rotated over an answered item",
            rotated_over_an_item("answered", (false, Put::Answered), Some("gd")),
        ),
        (
            "rotated over an answered drop",
            rotated_over_an_item("dropped", (false, Put::Answered), None),
        ),
        (
            "rotated over a folded item",
            rotated_over_an_item("folded", (false, Put::Folded), Some("gd")),
        ),
        ("named after a writer change", named_after_a_change()),
    ]
}
