//! `rooms`: one room's streams between devices of different accounts, each a real device key and,
//! where a row needs one, a real store, every message carried as the bytes `Stream::encode` writes
//! and the far end's `Stream::bytes` reads (docs/spec/sync/peers.yaml, Room, Signed, Projected,
//! Forked; docs/spec/sync/keys.yaml, Added; docs/spec/storage/durability.md, Marker). Each row is
//! held when its outcome is the rule's:
//!
//! - `exchange`: a frame account 1 writes, signed under its device key over the room's id, crosses
//!   to account 2 as bytes and places there; the wire carries its writes by name.
//! - `forged`: a frame naming account 1's author signed by account 3's key, and account 1's frame
//!   with its body altered after signing, each fault their link and place nothing.
//! - `principal`: a frame's principal record, its writer and counter, is in the header its device
//!   key signs: one whose counter a relayer altered faults its link and places nothing, and the
//!   unaltered one places with the counter its author wrote.
//! - `claimed`: account 1's write over a cell account 2's placed, undecided frame holds claims that
//!   record, kept with the push's frame in its frames record (`z`) until the push settles.
//! - `restart`: account 2's store keeps every frame it holds; reopened, the room holds them again
//!   in the same order, and its own next frame takes the turn past those it wrote before.
//! - `removed`: an ordered `Remove` of account 1's root, as the logs hold it, decides account 1's
//!   undecided frame: the cell it placed shows it no longer.
//! - `deleted`: a membership delete signed by its remover's device key withholds the removed
//!   account at once; one signed by a key that is not the remover's, one naming an account the
//!   logs do not seat, and a second delete of an account already held are never held, so no
//!   member makes an end withhold an account by its word alone and the held deletes stay at most
//!   one an account.
//! - `restored`: the frame account 1's device wrote for a record is held by a device of account 2
//!   that the logs then seat as account 1's own, and a carried push finds it by the record's
//!   principal, as it does for a frame held after the seat (docs/spec/sync/peers.yaml, Carried).
//! - `parked`: a far end's streams naming rooms not yet seated park, holding at most a message's
//!   bound and its length a link, past which the link is refused `limit` (docs/spec/sync/peers.yaml,
//!   Room).
//! - `dial`: account 1's device holds a room with account 2's, a device of another principal its
//!   own directory never lists. Its room asks the deployment for its co-member's home relay
//!   (docs/spec/sync/peers.yaml, Homes); until the answer lands no address reaches account 2 and
//!   nothing is dialed; once the book holds the relay the endpoint shares, the core dials account
//!   2 through it, and the link that comes up carries the room's stream, its id written first.
//! - `redial`: account 1's dial of account 2 begins a link whose handshake ends before it opens
//!   (`idle`, then `lost`): the dial is over, so account 2 is dialed again; a link refused
//!   `identity` leaves it undialed until the logs move, and the move dials it again; an endpoint
//!   that stops while that dial is in its handshake ends the dial, so the endpoint opened again
//!   dials account 2 anew (docs/spec/sync/peers.yaml, Dialed, Connection).
//! - `seatdial`: a device added to account 2 dials account 1 before account 1's logs seat it, so
//!   account 1 refuses the link `identity` and the dialer waits for its own logs to move, which
//!   moved before it dialed; once account 1's logs seat the device, account 1 dials it
//!   (docs/spec/sync/peers.yaml, Dialed).
//! - `readmitted`: the keys hold a membership delete of account 2 the log has not ordered, so
//!   account 1's device sends it no frame; once they let go of it, the user's membership row
//!   delivered live again, account 1's next frame reaches account 2 (docs/spec/sync/peers.yaml,
//!   Room).
//! - `once`: account 1's device commits k records over one cell where account 2's m undecided
//!   records stand: the kernel's commit (`Rooms::committed`) claims each foreign cell once, in the
//!   first push over it, and no later commit rewrites an earlier push, so the queued pushes hold m
//!   claims, never k × m; and once
//!   account 2's signed verdicts decide its records, the claimed cells the room holds are none
//!   (docs/spec/sync/peers.yaml, Superseded).
//! - `bounded`: account 2 is a member no answer of the deployment ever returned `notes/n1` to; account
//!   1's commits writing its `title` and then its `shared` each cross to account 2 whole and render
//!   there, for the room is the boundary; a device linked to a key the room's members do not name
//!   is sent nothing of the room (docs/spec/sync/peers.yaml, Projected, Room).
//! - `declared`: a message or a room's name declaring 2^40 bytes faults its link at its first
//!   bytes, never buffered toward its length (docs/spec/sync/peers.yaml, Bounded). `chunked`
//!   beside it: a message arriving in 4 KiB chunks moves each byte inside its link's buffer at
//!   most twice.
//! - `senders`: N members each add one sender record of the room's audience keyring, each at one
//!   of two linked ends in turn, which answer each other's tips and sender ranges as the core
//!   does; the bytes crossing the link a record are within 2x at 10N of N, so a room's record
//!   traffic is linear in its members, and both ends end holding all N
//!   (docs/spec/sync/peers.yaml, Keyrings; principles.Cost). `reused` beside it: a member's
//!   sender key id reused under a second generation reaches the other end too, so two records
//!   never share a reconciled id.
//! - `anchored`: account 2's frame anchored past the audience log account 1's device holds is held
//!   back by account 2's end; sent regardless, it waits while that log is not read through the
//!   deployment's answer, kept in the store; once it is, the turn refuses the frame, its author
//!   unconvicted, and the store drops it, so a reopen holds no wait (docs/spec/sync/peers.yaml,
//!   Room).
//! - `lagged`: account 2's frame anchored one entry past the log account 1 holds read through
//!   the deployment's answer is held back until account 1's tips show the entry, so it never waits
//!   or is refused there, and shows once the entry lands (docs/spec/sync/peers.yaml, Room).
//! - `convicted`: a conviction by a relayed proof outlives the device's removal from the logs: a
//!   reopen still convicts it and shows none of its forked turn (docs/spec/sync/peers.yaml,
//!   Forked).
//! - `succeeded`: account 2's frame anchored on the audience's first root, past its first entry,
//!   places at a device seated after a succession, which holds that root's log as the keys verified
//!   it (docs/spec/sync/keys.yaml, Succeeded).
//! - `early`: account 2's frame placed at account 1 stays shown through marks that arrive before
//!   the store holds their row, and is decided once the row lands in the store with them, so the
//!   frame leaves the offline view then and is never counted twice (docs/spec/sync/peers.yaml,
//!   Ranked).
//! - `forked`: account 1's device and a copy a restore resumed at an older turn each write that
//!   turn to different members; once linked, those members compare chain digests at `hello`,
//!   convict the device from that turn, and the proof reaches a member that held one branch alone
//!   and both copies, which write no room frame after it (docs/spec/sync/peers.yaml, Forked).
//!   `chained` beside it: the copy's next turn, relayed to a member holding the other branch over
//!   a link opened before the fork, states a chain that is not the held one, which convicts.
//! - `verdict`: a verdict account 2 holds of a frame its landed marks then let it prune answers
//!   the `Undecided` of account 3, away while it went round, so account 3 never shows the
//!   rejected write; it retires once every seated device holds it (docs/spec/sync/peers.yaml,
//!   Released). `relinked` beside it: an end that takes a frame from a verdict-less end while
//!   linked to the verdict's holder asks that link, and shows the write at no point after.
//! - `cut`: a device convicted after 100 and 1,000 frames: the store keeps its proof and
//!   last header, never a body past the cut (docs/spec/sync/peers.yaml, Forked).
//! - `observed`: the `peers` report's room names the device its deepest unheld reference blames
//!   and the device a fork proof convicts, each by user and key; a convicted device of this
//!   device's own account is handed to its keys to remove (docs/spec/sync/peers.yaml, Observed;
//!   docs/spec/sync/keys.yaml, Leave).
//! - `reopened`: account 2 holds 4 undecided frames of account 1 and 100, then 1,000, frames of
//!   history on one row that its landed marks decide ten at a time: the records kept and read at a reopen, the
//!   reopen's room work, the store keys it reads and the headers it holds again are within twice,
//!   as are a co-member frame's work and store writes, a landing's, an own frame's and a link
//!   open's costs (docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Forked).
//! - `epoch`: account 2 kept a landing of row `m`'s plain fields and of its collaborative field
//!   `body` before account 1 moved the row in, an undecided frame of account 1's writing `body`
//!   holding that unit; the landing that decides the arrival states its epoch, `body`'s marks
//!   unchanged, so its kept landing is not rewritten. Account 1 then edits
//!   `m` in that epoch: before and after account 2's reopen, which lands `body` again, the row
//!   stands in the arrival's epoch and the edit shows, for the row's epoch is its plain unit's
//!   alone (docs/spec/sync/peers.yaml, Departed; review 1208-c's R-1).
//! - `stands`: account 1 frames k arrivals of row `m`, each from a departure of its own, and k
//!   departures of `m` from no epoch, all undecided at account 2: a presence of `m` visits the
//!   departures of the epochs it asks of alone, so at k = 10 and 100 the departures it visits are
//!   within twice (docs/spec/sync/peers.yaml, Departed; principles.Cost; review 1208-c's R-3).
//! - `judged`: account 1 frames 100, then 1,000, departures offline, each of a row of its own,
//!   then one more: the frames and cells a turn's `lost` visits are within twice; once account
//!   2's deeper departure of that row arrives, `lost` finds account 1's departure of it
//!   (docs/spec/sync/peers.yaml, Departed; principles.Cost).
//! - `unframed`: account 1's device, seated in the room, commits a record writing only a row of
//!   `logs`, a table no room's frames write: its framing reads no store key, for a room reads the
//!   landings of its own tables' rows alone (principles.Cost; review 1208-c's `recall_rows`).
//! - `typed`: account 1's device types 100, then 1,000, keystrokes into its room row, each
//!   committed and framed, its turn rendering and sending it, its record settled applied, and
//!   every ten decided by the row's landing: a keystroke's store reads, scans and writes, in its
//!   commit's framing and in its turn, are within twice, so a keystroke on a room row costs what
//!   it touches and never the row's history (docs/spec/sync/peers.yaml, Ranked, Released;
//!   principles.Cost).
//! - `resident`: account 2 holds 4 undecided frames of account 1 beside 100, then 1,000, frames
//!   of history each on a row of its own, decided by their rows' landings: the live bytes the
//!   history leaves at account 2 and the cell and unit names it holds are within twice
//!   (docs/spec/sync/peers.yaml, Ranked).
//! - `moved`: account 1 moves 4 rows into the room left undecided beside 100, then 1,000, rows
//!   moved in and decided by their rows' landings: the live bytes the moves leave at account 2,
//!   the moves and decided records it holds resident, and its cell and unit names are within
//!   twice, and a decided row read back from its record stands in the epoch its arrival opened
//!   (docs/spec/sync/peers.yaml, Departed).
//! - `evicted`: account 2's write over a landed row renders at account 1; then a landing whose
//!   marks decide it, or the logs ordering account 2's `Remove`, moves the cell after the turn's
//!   render and before its end keeps the room: the cell is not evicted unrendered, a render is
//!   owed, and the next render shows the landed value, as a render before the turn's end does
//!   (docs/spec/sync/peers.yaml, Released; review 4's B4-2).
//! - `succession`: account 1 frames an own record, then, before the turn's end keeps the room, the
//!   logs seat it on a successor root, or in no room and then again: the own frame is kept and
//!   the next own frame takes the next turn, never reusing one (docs/spec/sync/peers.yaml,
//!   Forked; review 4's B4-5).
//! - `switched`: a co-member's undecided write shows offline; the row's answer then lands online:
//!   another account's write leaves the row, the device's own account's other device's stays
//!   until a landing decides it (docs/spec/sync/peers.yaml, Released).
//! - `injected`: account 2, a member of this room only, frames a write of a row the device holds
//!   as another room's, with an insert image naming this room: the row the store holds decides,
//!   so the render writes nothing into it (docs/spec/sync/peers.yaml, Projected; review 4's
//!   B4-3).
//! - `cleared`: `client.clear()` lets go of the partition's room records, a co-member's frame among
//!   them, but the device's own last header; seated again, its next own frame takes the next turn
//!   and the co-member's end convicts nothing (docs/spec/sync/auth/partitions.yaml, Clear;
//!   docs/spec/sync/peers.yaml, Forked; review 4's B4-6).
//! - `dropped`: a room event fails, its order dropped, then the failure is answered, then a commit
//!   rolls back after its events lent the order; after each, in the same exchange, a write of a
//!   table no room holds commits and a write of the room's row commits framed at the next own
//!   turn (docs/spec/storage/durability.md, Savepoint; docs/spec/sync/peers.yaml, Projected;
//!   review-wrooms34 B1).
//! - `forgot`: `cleared` while a failed event left the order dropped: the clear keeps the own last
//!   header from the store's record (Forked; review-wrooms34 B2).
//! - `regrown`: a failed event, then a commit rolled back after its event lent the order, each
//!   followed by the logs growing the room's audience log while the order stands dropped: a frame
//!   anchored at the new entry places (docs/spec/sync/peers.yaml, Room, Forked; review-wrooms5 B1).
//!   Beside it, a landing that moves a row's render in an event that fails, or in a commit that
//!   rolls back, reports no row; the landing committed after reports it once
//!   (docs/spec/storage/durability.md, Savepoint; docs/spec/sync/peers.yaml, Released).
//! - `spared`: an end takes a frame it relays and writes one of its own, then one of its events
//!   fails and another event follows before its queue drains: the far end it relays to shows both
//!   frames, as only the failed event's frames go unsent (Forked; review-wrooms5 #2).
//! - `unseated`: a page lands row `x` with marks deciding account 2's first frame before any room
//!   is seated; the room seated after takes that frame and shows `x` as landed, for the page's
//!   commit kept the marks on the row (docs/spec/sync/peers.yaml, Ranked). Without the landing
//!   (the control) the frame shows.
//! - `inserted`: account 2's frame inserts a row no answer of the deployment holds: it places
//!   under account 2's minted id and shows at once, interim while the deployment's resolve of the
//!   id is outstanding (docs/spec/sync/peers.yaml, Placed).
//! - `refiled`: account 2's frame names row `x` by the hosted id `h` the deployment settled this
//!   device's own insert to; the row stays filed under `x` (docs/spec/storage/ids.md, First), and
//!   the frame shows on it as it does on a row a page landed under `h` (the control).
//! - `paired`: a page lands row `h`, then account 2's frame inserts the same row under the id `m`
//!   its author minted, no pair naming them yet; a page's unit landing naming that frame files
//!   the pair, and the landed row survives: the frame's writes, unset and summed alike, stand
//!   over the page's base on `h`, `m`'s document goes, either id reaches `h`, a row naming `m`
//!   names `h`, the switch online shows the page's base and the frame's rejection restores it
//!   (docs/spec/storage/ids.md, First, Reached; docs/spec/sync/pages.yaml, Echo). `paired_first`
//!   beside it: the frame places `m` and a resolve's answer files the pair before any page, so
//!   the page lands onto the placed row and the hosted id reaches `m` (docs/spec/sync/peers.yaml,
//!   Placed). `paired_restarted`: the frame places `m`, the replication driver is told it and its
//!   resolve answered `null`, then a page lands `h` with no unit naming the frame: with the driver
//!   kept, and replaced on the same store as a replication client's restart replaces it, the page's
//!   resolve names `m` and `h` lands onto it, one row (docs/spec/sync/pages.yaml, Echo).
//! - `released`: a page lands row `x` with a unit landing, then a page that no longer lists it
//!   lets `x` leave the device: no projection record and no count of rows a render stands on stay
//!   (docs/spec/sync/peers.yaml, Released). `vacated` beside it: the room meets `x` through
//!   account 2's frame, then the logs seat the device in no room: the clear lets go of `x`'s units.
//! - `account`: two devices of one account in its account scope, which the harness's handle alone
//!   seats (docs/spec/sync/peers.yaml, Scope): a device the account log does not name waits; an
//!   offline write to a row of `logs`, a table naming no audience, frames in its commit and shows
//!   at the sibling once linked; a second writer of the device takes the next turn; the sibling
//!   finds the record by its principal to carry it (Carried); the log's `Remove` of the sibling
//!   decides its frame and refuses its link `identity`; and a keystroke's store reads and writes,
//!   framed and turned, are within twice at 100 and 1,000 keystrokes (principles.Cost).
//! - `unread`: each store read inside an arriving frame's stream turn fails once. Driving the
//!   stream again without replacement network bytes must place the frame once
//!   (docs/spec/storage/end.md, Failed; docs/spec/sync/peers.yaml, Forked).

#![expect(
    clippy::arc_with_non_send_sync,
    reason = "a harness end reaches its store on one thread; the store's held fields share their runs by `Rc`"
)]
#![expect(
    clippy::expect_used,
    reason = "a harness: an unexpected store failure fails its driven row"
)]

use remote::link::room::Resolve;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use bench_trace::KEY;
use bench_trace::fixture::inputs::Inputs;
use binding::CoreEffect;
use remote::link::room::{
    Author, Device, Era, Member, Message, Motion, Named, Out, Principal, Proof, Stream, Tables,
};
use remote::link::senders::Senders;
use remote::link::wire::{Records, Tip};
use storage::room::Effect;
use storage::{EmbeddedStore, KeyringSender, StorageError};
use value::Hex;

const NAME: &str = "k57a1room";
const RING: [u8; 32] = [7; 32];

/// The room's scope, its audience row's.
fn scope() -> sequence::room::Scope {
    sequence::room::Scope::Audience {
        audience: NAME.to_owned(),
    }
}

fn seed(account: u8) -> Option<seal::Seed> {
    seal::Seed::take(vec![account; 32])
}

fn key(account: u8) -> [u8; 32] {
    seed(account).map_or([0; 32], |seed| seed.key())
}

const fn author(account: u8) -> Author {
    Author {
        account: account as u32,
        device: 1,
    }
}

const fn root(account: u8) -> [u8; 32] {
    [100 + account; 32]
}

fn members(accounts: u8) -> Vec<Member> {
    (1..=accounts)
        .map(|account| Member {
            root: root(account),
            admitted: [200 + account; 32],
            devices: vec![Device {
                key: key(account),
                author: author(account),
            }],
        })
        .collect()
}

/// An in-memory store an end's room order lives in.
#[expect(
    clippy::expect_used,
    reason = "an in-memory store opens, or the harness has nothing to measure"
)]
fn memory() -> Arc<EmbeddedStore> {
    let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
    let store = EmbeddedStore::open(":memory:", "selector", "identity", [9; 32], KEY, now)
        .expect("an in-memory store opens");
    store
        .migration()
        .prepare(&storage::StoreSchema {
            hash: "0".repeat(64),
            tables: ["teams", "notes", "marks", "logs"]
                .map(|name| {
                    Arc::new(storage::TableDef {
                        name: name.to_owned(),
                        placement: storage::TablePlacement::Replicated,
                        columns: Vec::new(),
                        merge_fields: Vec::new(),
                        document: None,
                        indexes: Vec::new(),
                        search_indexes: Vec::new(),
                    })
                })
                .to_vec(),
        })
        .expect("an in-memory store prepares");
    Arc::new(store)
}

fn end(account: u8, accounts: u8) -> Stream {
    end_on(memory(), account, accounts)
}

/// docs/spec/sync/peers.yaml, Projected
fn unowned() -> remote::link::room::Rule {
    std::rc::Rc::new(|_: &Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(false))
}

/// An end of account `account` among `accounts` whose order `store` holds.
fn end_on(store: Arc<EmbeddedStore>, account: u8, accounts: u8) -> Stream {
    Stream::new(
        (store, scope()),
        RING,
        key(account),
        author(account),
        &[account; 32],
        &members(accounts),
        (tables(), unowned()),
    )
}

/// What the harness's schema lets the room's frames write: its audience table `teams`, `notes`,
/// a sealed field of which names it, and `marks`, whose `team` names it, none with a
/// collaborative field.
fn tables() -> Tables {
    ["teams", "notes", "marks"]
        .into_iter()
        .map(|table| (table.to_owned(), std::collections::BTreeSet::new()))
        .collect()
}

/// The harness's schema as the device's core reads it: `notes`, whose sealed `secret` names its
/// audience row of `teams` by `team`, and `marks`, whose `team` names it with no sealed field.
fn schema() -> binding::Schema {
    let table = |name: &str, sealed: Option<Vec<binding::SealedFieldDef>>| binding::TableDef {
        name: name.to_owned(),
        placement: binding::Placement::Replicated,
        columns: Vec::new(),
        merge_fields: None,
        audience: (name != "teams" && name != "logs").then(|| binding::AudienceDef {
            field: "team".to_owned(),
            table: "teams".to_owned(),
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
            table("logs", None),
            table("teams", None),
            table(
                "notes",
                Some(vec![binding::SealedFieldDef {
                    field: "secret".to_owned(),
                    audience: "team".to_owned(),
                    table: "teams".to_owned(),
                    validator: "{\"type\":\"string\"}".to_owned(),
                }]),
            ),
            table("marks", None),
        ],
    }
}

fn named(row: &str, field: &str) -> Named {
    Named {
        table: "notes".to_owned(),
        row: row.to_owned(),
        field: field.to_owned(),
        own: false,
        effect: Effect::Reset,
        epoch: None,
        motion: Motion::Stay,
        value: None,
    }
}

fn sign(account: u8) -> impl FnMut(&[u8; 32]) -> [u8; 64] {
    let signer = seed(account);
    move |digest| {
        signer
            .as_ref()
            .map_or([0; 64], |signer| signer.roomed(digest))
    }
}

/// The ends of one room and the links between them: each link's id at each end.
struct World {
    ends: Vec<Stream>,
    far: BTreeMap<(usize, u32), (usize, u32)>,
    next: u32,
    faults: Vec<(usize, u32)>,
}

impl World {
    fn new(accounts: u8) -> Self {
        Self {
            ends: (1..=accounts)
                .map(|account| end(account, accounts))
                .collect(),
            far: BTreeMap::new(),
            next: 1,
            faults: Vec::new(),
        }
    }

    /// The end at `at` replaced by one whose order `store` holds, before any link.
    fn on(&mut self, at: usize, store: &Arc<EmbeddedStore>) {
        let accounts = u8::try_from(self.ends.len()).unwrap_or(0);
        let account = u8::try_from(at + 1).unwrap_or(0);
        if let Some(end) = self.ends.get_mut(at) {
            *end = end_on(Arc::clone(store), account, accounts);
        }
    }

    fn link(&mut self, a: usize, b: usize) {
        let account = |at: usize| u8::try_from(at + 1).unwrap_or(0);
        self.join(a, b, &key(account(a)), &key(account(b)));
    }

    /// Links the ends `a` and `b`, whose device keys are `at_a` and `at_b`.
    fn join(&mut self, a: usize, b: usize, key_a: &[u8; 32], key_b: &[u8; 32]) {
        let (at_a, at_b) = (self.next, self.next + 1);
        self.next += 2;
        self.far.insert((a, at_a), (b, at_b));
        self.far.insert((b, at_b), (a, at_a));
        if let Some(end) = self.ends.get_mut(a) {
            drop(end.linked(at_a, key_b).expect("link stream"));
        }
        if let Some(end) = self.ends.get_mut(b) {
            drop(end.linked(at_b, key_a).expect("link stream"));
        }
    }

    /// Ends every link between `a` and `b`.
    fn cut(&mut self, a: usize, b: usize) {
        let links: Vec<((usize, u32), (usize, u32))> = self
            .far
            .iter()
            .filter(|((near, _), (far, _))| (*near, *far) == (a, b) || (*near, *far) == (b, a))
            .map(|(near, far)| (*near, *far))
            .collect();
        for ((near, link), _) in links {
            self.far.remove(&(near, link));
            if let Some(end) = self.ends.get_mut(near) {
                end.unlinked(link);
            }
        }
    }

    fn writes(&mut self, at: usize, account: u8, row: &str) {
        if let Some(end) = self.ends.get_mut(at) {
            end.frame(
                &[named(row, "title")],
                Principal::default(),
                &mut sign(account),
            )
            .expect("frame write");
        }
    }

    fn convicts(&self, at: usize, by: Author) -> bool {
        self.ends.get(at).is_some_and(|end| {
            end.room(|room| room.convicted().collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .any(|author| author == by)
        })
    }

    /// Carries every message any end sends, as bytes, until none sends more.
    fn pump(&mut self) {
        loop {
            let mut moved = false;
            for near in 0..self.ends.len() {
                let Some(at) = self.ends.get_mut(near) else {
                    continue;
                };
                let effects: Vec<Out> = at.effects().collect();
                let mut sends = Vec::new();
                for effect in effects {
                    match effect {
                        Out::Send { link, message } => sends.push((link, at.encode(&message))),
                        Out::Fault { link } => self.faults.push((near, link)),
                        Out::Fence | Out::Dial { .. } | Out::Refuse { .. } => {}
                    }
                }
                for (link, bytes) in sends {
                    moved = true;
                    if let Some((far, at)) = self.far.get(&(near, link)).copied()
                        && let Some(end) = self.ends.get_mut(far)
                    {
                        drop(end.bytes(at, &bytes).expect("deliver stream bytes"));
                    }
                }
            }
            if !moved {
                return;
            }
        }
    }

    /// As [`Self::pump`], but every `Rejected` the end `from` sends is lost in transit, as the bytes
    /// of a link closing right after the send never arrive; how many were lost.
    fn pump_dropping(&mut self, from: usize) -> usize {
        let mut lost = 0;
        loop {
            let mut moved = false;
            for near in 0..self.ends.len() {
                let Some(at) = self.ends.get_mut(near) else {
                    continue;
                };
                let effects: Vec<Out> = at.effects().collect();
                let mut sends = Vec::new();
                for effect in effects {
                    match effect {
                        Out::Send { message, .. }
                            if near == from && matches!(*message, Message::Rejected { .. }) =>
                        {
                            lost += 1;
                        }
                        Out::Send { link, message } => sends.push((link, at.encode(&message))),
                        Out::Fault { link } => self.faults.push((near, link)),
                        Out::Fence | Out::Dial { .. } | Out::Refuse { .. } => {}
                    }
                }
                for (link, bytes) in sends {
                    moved = true;
                    if let Some((far, at)) = self.far.get(&(near, link)).copied()
                        && let Some(end) = self.ends.get_mut(far)
                    {
                        drop(end.bytes(at, &bytes).expect("deliver stream bytes"));
                    }
                }
            }
            if !moved {
                return lost;
            }
        }
    }

    /// Sends `bytes` to `to` as if over its link from `from`.
    fn inject(&mut self, from: usize, to: usize, bytes: &[u8]) -> bool {
        let link = self
            .far
            .iter()
            .find(|((near, _), (far, _))| *near == from && *far == to)
            .map(|(_, (_, at))| *at);
        if let (Some(link), Some(end)) = (link, self.ends.get_mut(to)) {
            return end.bytes(link, bytes).is_err();
        }
        false
    }

    fn holds(&self, at: usize, by: Author) -> u32 {
        self.ends.get(at).map_or(0, |end| {
            end.room(storage::room::Room::vector)
                .unwrap_or_default()
                .into_iter()
                .find(|(author, _)| *author == by)
                .map_or(0, |(_, turn)| turn)
        })
    }

    fn shows(&mut self, at: usize, row: &str, field: &str) -> bool {
        self.ends
            .get_mut(at)
            .and_then(|end| end.render("notes", row, field).expect("render room"))
            .is_some_and(|rendered| rendered.standing.is_some())
    }
}

/// A copy of account 1's device a restore resumed under its key at an older turn.
fn copy(accounts: u8) -> Stream {
    Stream::new(
        (memory(), scope()),
        RING,
        key(1),
        author(1),
        &[1; 32],
        &members(accounts),
        (tables(), unowned()),
    )
}

/// docs/spec/sync/peers.yaml, Forked: account 1's device and a copy a restore resumed at turn 1
/// each write turn 1, one reaching account 2 (relaying to account 4), the other account 3. Linked
/// afterwards, accounts 2 and 3 compare their chains at `hello`, find the fork, and convict
/// account 1's device from turn 1; the proof reaches account 4, which never held the other branch,
/// and both copies, which write no room frame after it. Turn 0, below the cut, stays.
fn forked() -> Result<String, String> {
    let mut world = World::new(4);
    world.ends.push(copy(4));
    world.link(0, 1);
    world.link(0, 2);
    world.link(1, 3);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    world.join(4, 2, &key(1), &key(3));
    world.pump();
    world.cut(0, 2);
    world.pump();
    world.writes(0, 1, "n1");
    world.writes(4, 1, "n1'");
    world.pump();
    let before = [1, 2, 3].map(|at| world.convicts(at, author(1)));
    world.link(1, 2);
    world.pump();
    world.writes(0, 1, "n2");
    world.writes(4, 1, "n2'");
    world.pump();
    let convicted = [1, 2, 3].map(|at| world.convicts(at, author(1)));
    let kept = [1, 2, 3].map(|at| world.shows(at, "n0", "title"));
    let cut = [1, 2, 3].map(|at| world.shows(at, "n1", "title") || world.shows(at, "n1'", "title"));
    let silenced = [1, 2, 3].map(|at| world.holds(at, author(1)));
    let copies = [0, 4].map(|at| {
        world.convicts(at, author(1))
            && world.ends.get_mut(at).is_some_and(|end| {
                end.frame(&[named("n3", "title")], Principal::default(), &mut sign(1))
                    .expect("frame room write")
                    .is_none()
            })
    });
    if before.iter().any(|held| *held)
        || !copies.iter().all(|held| *held)
        || !convicted.iter().all(|held| *held)
        || !kept.iter().all(|held| *held)
        || cut.iter().any(|held| *held)
        || silenced.iter().any(|held| *held > 2)
        || !world.faults.is_empty()
    {
        return Err(format!(
            "before the link convicted {before:?}; after: convicted {convicted:?}, turn 0 shown {kept:?}, a turn-1 write shown {cut:?}, account 1 held through {silenced:?}, copies holding the proof and silent {copies:?}, faults {:?}",
            world.faults
        ));
    }
    let proofs: Vec<u64> = world.ends.iter().map(|end| end.counts.proofs).collect();
    Ok(format!(
        "accounts 2, 3 and 4 convict account 1's device from turn 1 (proofs taken by end {proofs:?}); turn 0 stays, both copies write no frame after"
    ))
}

/// docs/spec/sync/peers.yaml, Forked: account 2 holds account 1's turns 0 and 1; a copy a restore
/// resumed at turn 1 writes turns 1 and 2, and turn 2's header reaches account 2 relayed by account
/// 3, over a link opened before the fork. Its chain digest is not the chain account 2 holds
/// through turn 1, which proves the fork: account 2 convicts from turn 1, and so does account 3,
/// which the proof reaches.
fn chained() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(1, 2);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    let mut copy = copy(3);
    let Some((header, signature)) = world.ends.first().and_then(|end| {
        end.room(|room| {
            room.header(author(1), 0)
                .map(|(header, signature)| (header.clone(), *signature))
        })
        .flatten()
    }) else {
        return Err("account 1 holds no turn 0".to_owned());
    };
    drop(
        copy.order(|room, _| room.take_header(&header, signature))
            .map_err(|error| error.to_string())?,
    );
    world.writes(0, 1, "n1");
    world.pump();
    for row in ["n1'", "n2'"] {
        drop(
            copy.frame(&[named(row, "title")], Principal::default(), &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    let Some((header, signature)) = copy
        .room(|room| {
            room.header(author(1), 2)
                .map(|(header, signature)| (header.clone(), *signature))
        })
        .flatten()
    else {
        return Err("the copy wrote no turn 2".to_owned());
    };
    let bytes = copy.encode(&Message::Frame {
        header,
        signature,
        writes: None,
    });
    world.inject(2, 1, &bytes);
    world.pump();
    let convicted = [1, 2].map(|at| world.convicts(at, author(1)));
    let kept = [1, 2].map(|at| world.shows(at, "n0", "title"));
    let cut = [1, 2].map(|at| world.shows(at, "n1", "title"));
    if !convicted.iter().all(|held| *held)
        || !kept.iter().all(|held| *held)
        || cut.iter().any(|held| *held)
        || !world.faults.is_empty()
    {
        return Err(format!(
            "convicted {convicted:?}, turn 0 shown {kept:?}, turn 1 shown {cut:?}, faults {:?}",
            world.faults
        ));
    }
    Ok("a relayed turn 2 whose chain is not the held turn 1's convicts account 1's device from turn 1 at accounts 2 and 3".to_owned())
}

/// A header of `by` at `turn` naming `references`, signed by the device key `account`'s seed, its
/// body the room's empty writes.
fn headed(
    by: Author,
    turn: u32,
    body: u8,
    references: Vec<sequence::room::Reference>,
    account: u8,
) -> (sequence::room::Header, [u8; 64]) {
    let mut header = sequence::room::Header {
        author: by,
        turn,
        anchor: 0,
        log: [0; 32],
        era: sequence::room::Era::default(),
        body: if body == 0 {
            remote::link::room::body(NAME, &[])
        } else {
            [body; 32]
        },
        writer: [0; 17],
        counter: 0,
        chain: [0; 32],
        deletes: Vec::new(),
        references,
        digest: [0; 32],
    };
    let mut out = value::Writer::new();
    header.encode(&mut out);
    header.digest = remote::link::room::digest(NAME, &out.finish());
    let signature = sign(account)(&header.digest);
    (header, signature)
}

/// docs/spec/sync/peers.yaml, Observed: account 1's device, beside a second device of its own
/// account, holds a frame of account 2's naming an unheld reference in the capped window, then a
/// fork proof against its sibling: the `peers` report's room names account 2's device as
/// `deepest` and the sibling as `convicted`, each by its user and key, and the sibling is the one
/// device of its own account the turn hands the keys to remove (docs/spec/sync/keys.yaml, Leave).
fn observed(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-observed");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let sibling = Author {
        account: 1,
        device: 2,
    };
    let mut seated = members(2);
    if let Some(first) = seated.first_mut() {
        first.devices.push(Device {
            key: key(3),
            author: sibling,
        });
    }
    let mut device = opened(&store, seated)?;
    device.user(root(1), "user 1");
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    joined(&store, &mut device, &mut peer)?;
    let mut naming = true;
    let mut sent = Vec::new();
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let unheld = sequence::room::Reference {
        author: author(1),
        turn: 0,
        digest: [9; 32],
        era: sequence::room::Era::default(),
        depth: (sequence::room::BOUND >> 1) + 1,
    };
    let (header, signature) = headed(author(2), 0, 0, vec![unheld], 2);
    device.received(
        7,
        4,
        &peer.encode(&Message::Frame {
            header,
            signature,
            writes: Some(Vec::new()),
        }),
    );
    let proof = Proof {
        first: headed(sibling, 4, 1, Vec::new(), 3),
        second: headed(sibling, 4, 2, Vec::new(), 3),
    };
    device.received(
        7,
        4,
        &peer.encode(&Message::Proof {
            proof: Box::new(proof),
        }),
    );
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let rooms = device.rooms();
    let room = rooms.first().ok_or("no room reported")?;
    let blamed = room
        .deepest
        .as_ref()
        .map(|device| (device.user.as_str(), device.device.clone()));
    let convicted: Vec<(&str, String)> = room
        .convicted
        .iter()
        .map(|device| (device.user.as_str(), device.device.clone()))
        .collect();
    let removed = device.convicted();
    if blamed != Some(("user 2", Hex::encode(&key(2))))
        || convicted != [("user 1", Hex::encode(&key(3)))]
        || removed.into_iter().collect::<Vec<_>>() != [key(3)]
    {
        return Err(format!(
            "deepest {blamed:?}, convicted {convicted:?}, handed to the keys {:?}",
            device.convicted().len()
        ));
    }
    Ok("the report names account 2's device deepest and the sibling convicted, by user and key; the sibling is handed to the keys to remove".to_owned())
}

/// docs/spec/sync/peers.yaml, Released, Forked: account 1 writes `n1` (turn 0), every end takes
/// it, then account 3 goes away. Account 1's deployment rejects turn 0 and its verdict reaches
/// account 2; account 1 writes `n1` again (turn 1), applied, whose landed marks decide turns 0 and
/// 1 at accounts 1 and 2, which prune them. Account 3 relinks to both, offline from the
/// deployment: its `Undecided` is answered from the verdict the others keep past the frame, so it
/// never shows the rejected write; once it holds the verdict, account 2 lets it go.
fn verdict(dir: &Path) -> Result<String, String> {
    let mut world = World::new(3);
    let home = dir.join("rooms-verdict");
    std::fs::remove_dir_all(&home).ok();
    world.link(0, 1);
    world.link(0, 2);
    world.link(1, 2);
    world.pump();
    let titled = |text: &str| Named {
        value: Some(value::Value::String(text.to_owned())),
        ..named("n1", "title")
    };
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.frame(&[titled("rejected")], Principal::default(), &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    let away_before = world.shows(2, "n1", "title");
    world.cut(2, 0);
    world.cut(2, 1);
    let signer = seed(1).ok_or("no seed")?;
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.rejected(Principal::default(), &mut |statement| {
                signer.said(statement)
            })
            .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    let applied = Principal {
        writer: [0; 17],
        counter: 2,
    };
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.frame(&[titled("applied")], applied, &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    for at in 0..2 {
        let mut marks = sequence::room::Marks::default();
        marks.take(&scope(), author(1), 1);
        if let Some(end) = world.ends.get_mut(at) {
            drop(
                end.land(&[(
                    "notes",
                    "n1",
                    &[(
                        String::new(),
                        marks,
                        [("title".to_owned(), None)].to_vec(),
                        None,
                    )],
                )])
                .map_err(|error| error.to_string())?,
            );
            drop(end.answered(applied).map_err(|error| error.to_string())?);
        }
    }
    let pruned = world.ends.get(1).is_some_and(|end| {
        end.room(|room| {
            room.header(author(1), 0)
                .map(|(header, signature)| (header.clone(), *signature))
        })
        .flatten()
        .is_none()
    });
    world.link(2, 0);
    world.link(2, 1);
    world.pump();
    let shown = world
        .ends
        .get_mut(2)
        .and_then(|end| end.render("notes", "n1", "title").expect("render room"))
        .and_then(|rendered| rendered.standing)
        .map(|(by, turn, _)| (by.account, turn));
    let kept = match world.ends.get_mut(1) {
        Some(end) => end.rejections(),
        None => usize::MAX,
    };
    let said = format!(
        "away end showed turn 0 before {away_before}; account 2 pruned turn 0 {pruned}; relinked, the away end shows {shown:?} (turn 0 is the rejected write); verdicts account 2 keeps once every device holds it: {kept}"
    );
    if !away_before || !pruned || shown == Some((1, 0)) || kept != 0 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Released: account 1's frame reaches accounts 2 and 4; account 1's
/// deployment rejects it and its verdict reaches account 2 alone. Account 3 links to account 2
/// (which holds the verdict and relays no rejected frame), then to account 4 (which holds the frame
/// and no verdict): taking the frame, account 3 asks the link whose far end holds it, and shows
/// the write at no point once the exchange is done; account 4, linked to account 3, learns it too.
fn relinked() -> Result<String, String> {
    let mut world = World::new(4);
    world.link(0, 1);
    world.link(0, 3);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    world.cut(0, 3);
    world.pump();
    let signer = seed(1).ok_or("no seed")?;
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.rejected(Principal::default(), &mut |statement| {
                signer.said(statement)
            })
            .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    let verdict = world.shows(1, "n0", "title");
    world.link(2, 1);
    world.pump();
    world.link(2, 3);
    world.pump();
    let c = world.shows(2, "n0", "title");
    let d = world.shows(3, "n0", "title");
    let said = format!(
        "account 2 (the verdict) shows {verdict}, account 3 (linked to 2, then 4) shows {c}, account 4 shows {d}, faults {:?}",
        world.faults
    );
    if verdict || c || d || !world.faults.is_empty() {
        return Err(said);
    }
    Ok(said)
}

/// Account 2's store after account 1's device wrote `n` frames there and a copy of it forked turn
/// 0, which convicts it from turn 0: the entries and bytes kept of the room.
fn cut_at(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let home = dir.join(format!("rooms-cut-{n}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut world = World::new(2);
    world.on(1, &store);
    world.link(0, 1);
    world.pump();
    for at in 0..n {
        world.writes(0, 1, &format!("n{at}"));
        world.pump();
    }
    let mut copy = copy(2);
    let forked = copy
        .frame(&[named("n0'", "title")], Principal::default(), &mut sign(1))
        .map_err(|error| error.to_string())?
        .ok_or("the copy wrote no frame")?;
    let end = world.ends.get_mut(1).ok_or("no end")?;
    end.take(None, &forked).map_err(|error| error.to_string())?;
    if !end
        .room(|room| room.convicts(author(1)))
        .unwrap_or_default()
    {
        return Err("the fork convicted nothing".to_owned());
    }
    let kept = store
        .rooms()
        .read(NAME)
        .map_err(|error| error.to_string())?;
    Ok((kept.records(), kept.bytes()))
}

/// docs/spec/sync/peers.yaml, Forked: a device convicted from turn 0 after writing 100 and 1,000
/// frames: the store keeps its proof and its last header, every body at or past the cut dropped at
/// the conviction, so the entries and bytes kept are within twice at 10x.
fn cut(dir: &Path) -> Result<String, String> {
    let small = cut_at(dir, 100)?;
    let large = cut_at(dir, 1_000)?;
    let said = format!(
        "entries kept {} -> {}, bytes {} -> {} at 100 -> 1000 frames past the cut",
        small.0, large.0, small.1, large.1
    );
    if large.0 > small.0.max(1) * 2 || large.1 > small.1.max(1) * 2 {
        return Err(said);
    }
    Ok(said)
}

fn failed(said: &str) -> StorageError {
    StorageError::Invariant(said.to_owned())
}

fn open(dir: &Path) -> Result<Arc<EmbeddedStore>, StorageError> {
    std::fs::create_dir_all(dir).map_err(|error| failed(&error.to_string()))?;
    let path = dir.join("store").to_string_lossy().into_owned();
    let inputs = Inputs::open(&path)?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        KEY,
        inputs.now,
    )?;
    store.migration().prepare(&storage::StoreSchema {
        hash: "0".repeat(64),
        tables: Vec::new(),
    })?;
    Ok(Arc::new(store))
}

fn exchange() -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.frame(&[named("n1", "title")], Principal::default(), &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    let held = world.holds(1, author(1));
    if held != 1 || !world.shows(1, "n1", "title") || !world.faults.is_empty() {
        return Err(format!(
            "account 2 holds account 1 through turn {held}, shows the write {}, faults {:?}",
            world.shows(1, "n1", "title"),
            world.faults
        ));
    }
    let bytes = world.ends.get(1).map_or(0, |end| end.counts.bytes_in);
    Ok(format!(
        "account 1's signed frame placed at account 2 from {bytes} B of wire"
    ))
}

fn forged() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(2, 1);
    world.pump();
    // Account 3 signs a frame as account 1's author: its own key, not the one the logs give it.
    let mut liar = end(1, 3);
    let Some(frame) = liar
        .frame(&[named("n1", "title")], Principal::default(), &mut sign(3))
        .map_err(|error| error.to_string())?
    else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let writes = liar.spell(&frame).map_err(|error| error.to_string())?;
    let message = Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(writes),
    };
    let bytes = liar.encode(&message);
    world.inject(2, 1, &bytes);
    world.pump();
    let forged_signature = world.ends.get(1).map_or(0, |end| end.counts.forged);
    if forged_signature != 1 || world.holds(1, author(1)) != 0 || world.faults.len() != 1 {
        return Err(format!(
            "a frame signed by another member's key: {forged_signature} forged, account 1 held through {}, {} fault(s)",
            world.holds(1, author(1)),
            world.faults.len()
        ));
    }
    // Account 1's own frame, its body altered after signing.
    let mut honest = end(1, 3);
    let Some(frame) = honest
        .frame(&[named("n2", "title")], Principal::default(), &mut sign(1))
        .map_err(|error| error.to_string())?
    else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let writes = honest.spell(&frame).map_err(|error| error.to_string())?;
    let message = Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(writes),
    };
    let mut bytes = honest.encode(&message);
    // The row's name in the body, `n2`, becomes `n3`: the header still names the signed body.
    if let Some(at) = bytes.windows(2).rposition(|pair| pair == b"n2")
        && let Some(byte) = bytes.get_mut(at + 1)
    {
        *byte = b'3';
    }
    world.inject(0, 1, &bytes);
    world.pump();
    let forged_body = world.ends.get(1).map_or(0, |end| end.counts.forged);
    if forged_body != 2 || world.shows(1, "n2", "title") || world.shows(1, "n3", "title") {
        return Err(format!(
            "a body altered after signing: {} forged in all, its write shown {}",
            forged_body,
            world.shows(1, "n2", "title")
        ));
    }
    Ok("a frame signed by another key and a body altered after signing each faulted their link, placing nothing".to_owned())
}

fn restart(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-restart");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut world = World::new(2);
    world.on(1, &store);
    world.link(0, 1);
    world.pump();
    let before = {
        let (a, b) = world.ends.split_at_mut(1);
        let (Some(a), Some(b)) = (a.first_mut(), b.first_mut()) else {
            return Err("two ends".to_owned());
        };
        drop(
            a.frame(&[named("n1", "title")], Principal::default(), &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
        drop(
            b.frame(&[named("n2", "title")], Principal::default(), &mut sign(2))
                .map_err(|error| error.to_string())?,
        );
        drop(
            b.frame(&[named("n3", "title")], Principal::default(), &mut sign(2))
                .map_err(|error| error.to_string())?,
        );
        world.pump();
        let Some(b) = world.ends.get_mut(1) else {
            return Err("account 2".to_owned());
        };
        b.room(storage::room::Room::vector).unwrap_or_default()
    };
    drop(world);
    drop(store);
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut reopened = end_on(Arc::clone(&store), 2, 2);
    let taken = reopened.restore().map_err(|error| error.to_string())?.0;
    let after = reopened
        .room(storage::room::Room::vector)
        .unwrap_or_default();
    let shown = reopened
        .render("notes", "n1", "title")
        .map_err(|error| error.to_string())?
        .is_some_and(|shown| shown.standing.is_some());
    let Some(next) = reopened
        .frame(&[named("n4", "title")], Principal::default(), &mut sign(2))
        .map_err(|error| error.to_string())?
    else {
        return Err("the reopened end wrote no frame".to_owned());
    };
    if after != before || next.header.turn != 2 || !shown {
        return Err(format!(
            "reopened: {taken} frame(s) taken again, vector {after:?} against {before:?}, the next own turn {}",
            next.header.turn
        ));
    }
    Ok(format!(
        "{taken} frame(s) kept and taken again in order; the next own frame takes turn 2"
    ))
}

fn removed() -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.frame(&[named("n1", "title")], Principal::default(), &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    if !world.shows(1, "n1", "title") {
        return Err("account 1's frame never placed".to_owned());
    }
    let ordered = world.ends.get_mut(1).is_some_and(|end| {
        end.removed_root(&root(1))
            .expect("remove room root")
            .is_some()
    });
    if !ordered || world.shows(1, "n1", "title") {
        return Err(format!(
            "after the ordered Remove of account 1's root (seated {ordered}) its undecided write still shows"
        ));
    }
    Ok("the ordered Remove decided the removed account's undecided frame".to_owned())
}

fn deleted() -> Result<String, String> {
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(1, 2);
    world.pump();
    let held = |world: &World| world.ends.get(1).map_or(0, |end| end.removals().len());
    // Account 2 forges a delete of account 3 in account 1's name: signed by its own key.
    let statement = remote::link::room::Deletion::statement(NAME, &root(3), 0, author(1));
    let forged = remote::link::room::Deletion {
        root: root(3),
        at: 0,
        remover: author(1),
        signature: sign(2)(&statement),
    };
    let forged_held = world
        .ends
        .get_mut(1)
        .is_some_and(|end| end.delete(&forged).expect("delete room member"));
    // A delete of a root the logs do not seat, signed honestly.
    let statement = remote::link::room::Deletion::statement(NAME, &[9; 32], 0, author(1));
    let stranger = remote::link::room::Deletion {
        root: [9; 32],
        at: 0,
        remover: author(1),
        signature: sign(1)(&statement),
    };
    let stranger_held = world
        .ends
        .get_mut(1)
        .is_some_and(|end| end.delete(&stranger).expect("delete room member"));
    if forged_held || stranger_held || held(&world) != 0 {
        return Err(format!(
            "a delete signed by another key held {forged_held}, one of an unseated root held {stranger_held}, {} held",
            held(&world)
        ));
    }
    // Account 1's own delete of account 3, signed by its key, reaches account 2 as bytes.
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.deleted(&root(3), 0, &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    // A second delete of account 3, by account 2, is the same account's: not held again.
    if let Some(end) = world.ends.get_mut(1) {
        drop(
            end.deleted(&root(3), 0, &mut sign(2))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    if let Some(end) = world.ends.get_mut(1) {
        drop(
            end.frame(&[named("n5", "title")], Principal::default(), &mut sign(2))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    let to_removed = world.holds(2, author(2));
    if held(&world) != 1 || to_removed != 0 {
        return Err(format!(
            "after account 1's signed delete: {} delete(s) held at account 2, account 3 holds account 2 through turn {to_removed}",
            held(&world)
        ));
    }
    Ok("only the remover's signed delete of a seated account withheld it; one delete an account held".to_owned())
}

fn dial(dir: &Path) -> Result<String, String> {
    const RELAY: &str = "https://relay.example.test/";
    let home = dir.join("rooms-dial");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = opened(&store, members(2))?;
    let root = value::Hex::encode(&RING);
    let asked: Vec<(String, Vec<[u8; 32]>)> = device
        .asks()
        .iter()
        .map(|home| (home.root.clone(), home.keys.clone()))
        .collect();
    if asked != [(root.clone(), vec![key(2)])] {
        return Err(format!(
            "the room asks {} home(s), not account 2's alone",
            asked.len()
        ));
    }
    let dials = |effects: &[CoreEffect]| -> Vec<(Vec<u8>, bool)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                CoreEffect::Dial { key, relay, .. } => Some((key.clone(), *relay)),
                _ => None,
            })
            .collect()
    };
    device.reach();
    let before = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    let unsent = device.unsent();
    if !dials(&before).is_empty() || unsent == 0 {
        return Err(format!(
            "with no home known: {} dial(s), {unsent} unsent",
            dials(&before).len()
        ));
    }
    store
        .book()
        .homed(&root, &[(key(2), Some(RELAY.to_owned()))])
        .map_err(|error| error.to_string())?;
    device.rehome(&store).map_err(|error| error.to_string())?;
    let after = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    if dials(&after) != [(key(2).to_vec(), true)] {
        return Err(format!(
            "with account 2's home the endpoint's relay: dials {:?}",
            dials(&after)
        ));
    }
    let again = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    device.linked(7, key(2), true);
    let linked = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    let channels = linked
        .iter()
        .filter(|effect| matches!(effect, CoreEffect::Channel { link: 7 }))
        .count();
    device.streamed(7, Some(4), true);
    let streamed = device
        .turn(&store, kernel::Reach::Open(Some(RELAY)))
        .map_err(|error| error.to_string())?;
    let mut named = value::Writer::new();
    named.str(NAME);
    let named = named.finish();
    let first = streamed.iter().find_map(|effect| match effect {
        CoreEffect::Transmit {
            link: 7,
            channel: 4,
            bytes,
        } => Some(bytes.clone()),
        _ => None,
    });
    if !dials(&again).is_empty() || channels != 1 || first.as_deref() != Some(named.as_slice()) {
        return Err(format!(
            "after the dial: {} dial(s) again, {channels} stream(s) asked on the link, its first bytes {first:?}",
            dials(&again).len()
        ));
    }
    let sent = streamed
        .iter()
        .filter(|effect| matches!(effect, CoreEffect::Transmit { link: 7, .. }))
        .count();
    Ok(format!(
        "no home: 0 dials, {unsent} unsent; the homes answer: 1 dial through the shared relay, none again; the link asked 1 room stream, which named the room first and carried {sent} message(s)"
    ))
}

/// docs/spec/sync/peers.yaml, Dialed: see the module's `redial`.
fn redial(dir: &Path) -> Result<String, String> {
    const RELAY: &str = "https://relay.example.test/";
    let home = dir.join("rooms-redial");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = opened(&store, members(2))?;
    let root = value::Hex::encode(&RING);
    store
        .book()
        .homed(&root, &[(key(2), Some(RELAY.to_owned()))])
        .map_err(|error| error.to_string())?;
    device.rehome(&store).map_err(|error| error.to_string())?;
    device.reach();
    let far = key(2);
    let turn = |device: &mut kernel::Rooms| -> Result<usize, String> {
        let effects = device
            .turn(&store, kernel::Reach::Open(Some(RELAY)))
            .map_err(|error| error.to_string())?;
        Ok(effects
            .iter()
            .filter(|effect| matches!(effect, CoreEffect::Dial { key, .. } if *key == far))
            .count())
    };
    let mut dials = vec![turn(&mut device)?];
    for (link, ended) in [(7, "idle"), (8, "lost"), (9, "identity")] {
        device.dialed(&far, Some(link));
        device.unlinked(link, ended);
        dials.push(turn(&mut device)?);
    }
    let era = Era {
        successions: 0,
        removals: 0,
    };
    device
        .grown(
            &store,
            (
                ("teams".to_owned(), NAME.to_owned()),
                RING,
                author(1),
                members(2),
            ),
            (&key(1), &[1; 32]),
            (Vec::new(), vec![([0; 32], era), ([1; 32], era)]),
        )
        .map_err(|error| error.to_string())?;
    dials.push(turn(&mut device)?);
    device.dialed(&far, Some(0));
    device.closed();
    device.reach();
    dials.push(turn(&mut device)?);
    let said = format!(
        "dials of account 2: {} at first, then after a link the dial began ended before it opened {} (idle), {} (lost), {} (identity), then {} once the logs moved, and {} once the endpoint stopped mid-handshake and opened again",
        dials[0], dials[1], dials[2], dials[3], dials[4], dials[5]
    );
    if dials != [1, 1, 1, 0, 1, 1] {
        return Err(format!("{said} (want 1, 1, 1, 0, 1, 1)"));
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Dialed: see the module's `seatdial`.
fn seatdial(dir: &Path) -> Result<String, String> {
    const RELAY: &str = "https://relay.example.test/";
    let home = dir.join("rooms-seatdial");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = opened(&store, members(2))?;
    let added = key(3);
    store
        .book()
        .homed(
            &value::Hex::encode(&RING),
            &[
                (key(2), Some(RELAY.to_owned())),
                (added, Some(RELAY.to_owned())),
            ],
        )
        .map_err(|error| error.to_string())?;
    device.rehome(&store).map_err(|error| error.to_string())?;
    device.reach();
    let turn = |device: &mut kernel::Rooms| -> Result<Vec<CoreEffect>, String> {
        device
            .turn(&store, kernel::Reach::Open(Some(RELAY)))
            .map_err(|error| error.to_string())
    };
    drop(turn(&mut device)?);
    device.linked(7, added, false);
    let refused = turn(&mut device)?.iter().any(|effect| {
        matches!(effect, CoreEffect::Unlink { link: 7, refusal: Some(why) } if why == "identity")
    });
    device.unlinked(7, "identity");
    let ended = turn(&mut device)?;
    let mut seated = members(2);
    if let Some(account) = seated.get_mut(1) {
        account.devices.push(Device {
            key: added,
            author: Author {
                account: 2,
                device: 2,
            },
        });
    }
    device
        .seated(
            &store,
            (
                ("teams".to_owned(), NAME.to_owned()),
                RING,
                author(1),
                seated,
            ),
            (&key(1), &[1; 32]),
            Vec::new(),
        )
        .map_err(|error| error.to_string())?;
    let moved = turn(&mut device)?;
    let dials = |effects: &[CoreEffect]| {
        effects
            .iter()
            .filter(|effect| matches!(effect, CoreEffect::Dial { key, .. } if *key == added))
            .count()
    };
    let said = format!(
        "account 2's added device dialed account 1 before account 1's logs seated it: refused identity {refused}, {} dial(s) of it as the link ended, {} once the logs seated it",
        dials(&ended),
        dials(&moved)
    );
    if !refused || dials(&ended) != 0 || dials(&moved) != 1 {
        return Err(format!("{said} (want true, 0, 1)"));
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Superseded: account 1's write over the cell account 2's frame holds
/// placed and undecided claims that record, kept with the push's frame until it settles.
fn claimed(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-claimed");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = opened(&store, members(2))?;
    let mut peer = end(2, 2);
    let open = kernel::Reach::Open(None);
    device.linked(7, key(2), true);
    device
        .turn(&store, open)
        .map_err(|error| error.to_string())?;
    device.streamed(7, Some(4), true);
    drop(peer.linked(9, &key(1)).map_err(|error| error.to_string())?);
    let mut naming = true;
    let mut pump = |device: &mut kernel::Rooms, peer: &mut Stream| -> Result<(), String> {
        loop {
            let effects = device
                .turn(&store, open)
                .map_err(|error| error.to_string())?;
            let mut moved = false;
            for effect in effects {
                if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                    // The stream's first bytes name the room to the far end's core, not its stream.
                    if std::mem::take(&mut naming) {
                        continue;
                    }
                    drop(peer.bytes(9, &bytes).expect("room event"));
                    moved = true;
                }
            }
            let sends: Vec<Vec<u8>> = peer
                .effects()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|out| match out {
                    Out::Send { link: 9, message } => Some(message),
                    _ => None,
                })
                .map(|message| peer.encode(&message))
                .collect();
            for bytes in sends {
                device.received(7, 4, &bytes);
                moved = true;
            }
            if !moved {
                return Ok(());
            }
        }
    };
    pump(&mut device, &mut peer)?;
    let theirs = Principal {
        writer: [0xcd; 17],
        counter: 9,
    };
    drop(
        peer.frame(&[named("n1", "title")], theirs, &mut sign(2))
            .map_err(|error| error.to_string())?,
    );
    pump(&mut device, &mut peer)?;
    let (push, written) = record(1, "title", "ours");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(|error| error.to_string())?;
    let pushed = store
        .rooms()
        .pushed("m1")
        .map_err(|error| error.to_string())?;
    let claims: Vec<Claimed> = pushed
        .iter()
        .flat_map(|frame| {
            frame.claims.iter().map(|claim| {
                (
                    frame.room.clone(),
                    claim.writer,
                    claim.counter,
                    claim.cells.clone(),
                )
            })
        })
        .collect();
    let expected = vec![(
        NAME.to_owned(),
        [0xcd; 17],
        9,
        vec![("notes".to_owned(), "n1".to_owned(), "title".to_owned())],
    )];
    if pushed.len() != 1 || claims != expected {
        return Err(format!(
            "{} frame(s) kept for the push, claims {claims:?}",
            pushed.len()
        ));
    }
    Ok("the push's frames record keeps its frame and one claim of account 2's record (counter 9) over notes/n1.title".to_owned())
}

/// A claim as the push's frames record keeps it: its room, the claimed writer and counter, and the
/// cells in plain.
type Claimed = (String, [u8; 17], u64, Vec<(String, String, String)>);

fn early(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-early");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let mut device = opened(&store, members(2))?;
    let mut peer = end(2, 2);
    let open = kernel::Reach::Open(None);
    device.linked(7, key(2), true);
    device
        .turn(&store, open)
        .map_err(|error| error.to_string())?;
    device.streamed(7, Some(4), true);
    drop(peer.linked(9, &key(1)).map_err(|error| error.to_string())?);
    let mut naming = true;
    let mut pump = |device: &mut kernel::Rooms, peer: &mut Stream| -> Result<(), String> {
        loop {
            let effects = device
                .turn(&store, open)
                .map_err(|error| error.to_string())?;
            let mut moved = false;
            for effect in effects {
                if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                    // The stream's first bytes name the room to the far end's core, not its stream.
                    if std::mem::take(&mut naming) {
                        continue;
                    }
                    drop(peer.bytes(9, &bytes).expect("room event"));
                    moved = true;
                }
            }
            let sends: Vec<Vec<u8>> = peer
                .effects()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|out| match out {
                    Out::Send { link: 9, message } => Some(message),
                    _ => None,
                })
                .map(|message| peer.encode(&message))
                .collect();
            for bytes in sends {
                device.received(7, 4, &bytes);
                moved = true;
            }
            if !moved {
                return Ok(());
            }
        }
    };
    pump(&mut device, &mut peer)?;
    drop(
        peer.frame(&[named(&x, "title")], Principal::default(), &mut sign(2))
            .map_err(|error| error.to_string())?,
    );
    pump(&mut device, &mut peer)?;
    let placed = device.shows("notes", &x, "title");
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope(), author(2), 0);
    let mut encoded = value::Writer::new();
    marks.encode(&mut encoded);
    let mut units = value::Writer::new();
    units.count(1);
    units.str("notes");
    units.str(&x);
    units.count(1);
    units.str("");
    units.bytes(&encoded.finish());
    units.bytes(&[0]);
    units.count(0);
    units.bool(false);
    let units = units.finish();
    device
        .land(&store, &units)
        .map_err(|error| error.to_string())?;
    let before = device.shows("notes", &x, "title");
    paged(&store, &x, teamed(), Vec::new())?;
    device
        .land(&store, &units)
        .map_err(|error| error.to_string())?;
    let after = device.shows("notes", &x, "title");
    if !placed || !before || after {
        return Err(format!(
            "account 2's frame placed {placed}; with its marks landed before the row, shown {before}; once the row lands, shown {after}"
        ));
    }
    Ok("the frame placed; its deciding marks, arriving before the row, kept it shown until the row landed, then decided it".to_owned())
}

/// Account 1's device seated under `logs` (oldest root first), read through the deployment's
/// answer where `read`, in a store of its own under `label`; account 2's end, its newest log
/// grown by `ahead` entries past `logs`' last, writes one frame there, carried to the device as a
/// relayer that holds back nothing past the far end's log would send it. Answers how many frames
/// account 2's end held back from the device, as an honest end does.
fn anchored_at(
    dir: &Path,
    label: &str,
    logs: Vec<Vec<([u8; 32], Era)>>,
    read: bool,
    ahead: &[([u8; 32], Era)],
) -> Result<(Arc<EmbeddedStore>, kernel::Rooms, u64), String> {
    let home = dir.join(format!("rooms-{label}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = kernel::Rooms::logged(
        &store,
        &schema(),
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            members(2),
        ),
        (&key(1), &[1; 32]),
        (logs, read),
    )
    .map_err(|error| error.to_string())?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    for (digest, era) in ahead {
        drop(
            peer.order(|room, landings| room.extend(*era, *digest, landings))
                .map_err(|error| error.to_string())?,
        );
    }
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    drop(
        peer.frame(&[named("n1", "title")], Principal::default(), &mut sign(2))
            .map_err(|error| error.to_string())?,
    );
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let frame = peer
        .room(|room| room.frame(author(2), 0))
        .flatten()
        .ok_or("account 2 wrote no frame")?;
    let writes = peer.spell(&frame).map_err(|error| error.to_string())?;
    let bytes = peer.encode(&Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(writes),
    });
    device.received(7, 4, &bytes);
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    Ok((store, device, peer.counts.ahead))
}

/// docs/spec/sync/peers.yaml, Room: a frame anchored past the log this end holds waits only while
/// that log is short of the deployment's answer; once it is read through, the frame is refused and
/// leaves the store, so no member fills a device's memory or disk one turn at a time.
fn anchored(dir: &Path) -> Result<String, String> {
    let era = Era::default();
    let held = vec![([0; 32], era), ([1; 32], era)];
    let ahead = [([1; 32], era), ([2; 32], era), ([3; 32], era)];
    let kept = |store: &EmbeddedStore| {
        store
            .rooms()
            .read(NAME)
            .map_or(usize::MAX, |kept| kept.records())
    };
    let (unread, waiting, back) = anchored_at(dir, "unread", vec![held.clone()], false, &ahead)?;
    let (unread_waits, unread_kept) = (waiting.waits(), kept(&unread));
    let (read, refusing, _) = anchored_at(dir, "anchored", vec![held.clone()], true, &ahead)?;
    let (read_waits, read_kept) = (refusing.waits(), kept(&read));
    drop(refusing);
    let reopened = kernel::Rooms::logged(
        &read,
        &schema(),
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            members(2),
        ),
        (&key(1), &[1; 32]),
        (vec![held], false),
    )
    .map_err(|error| error.to_string())?;
    let said = format!(
        "a frame anchored at 3 past a log of 1, held back {back} time(s) by its writer and sent regardless: log unread {unread_waits} wait(s), {unread_kept} frame(s) kept; log read through {read_waits} wait(s), {read_kept} kept, {} wait(s) after a reopen",
        reopened.waits()
    );
    if back == 0
        || unread_waits != 1
        || unread_kept != 1
        || read_waits != 0
        || read_kept != 0
        || reopened.waits() != 0
    {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/keys.yaml, Succeeded: a device seated after the audience succeeded holds the
/// first root's log as the keys verified it, so a frame anchored on it past its first entry
/// places, as it does at an end that took it before the succession.
fn succeeded(dir: &Path) -> Result<String, String> {
    let first = Era::default();
    let second = Era {
        successions: 1,
        removals: 0,
    };
    let logs = vec![
        vec![([0; 32], first), ([1; 32], first)],
        vec![([0; 32], second)],
    ];
    let (_store, mut device, _) = anchored_at(dir, "succeeded", logs, true, &[([1; 32], first)])?;
    let shown = device.shows("notes", "n1", "title");
    let said = format!(
        "a frame anchored at 1 on the first root, at a device seated on the second: shown {shown}, {} wait(s)",
        device.waits()
    );
    if !shown || device.waits() != 0 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Room: account 2's audience log is one entry past the log account 1
/// holds read through the deployment's last answer, an `Add` made while account 1 was away.
/// Account 2's frame anchored at that entry is held back from account 1 until account 1's tips
/// show its log reaching it, so it never waits there and no turn's end refuses it: it shows once
/// the entry lands, as does account 2's next frame, and a relink finds account 1's vector past
/// both.
fn lagged(_: &Path) -> Result<String, String> {
    let era = Era::default();
    let mut world = World::new(2);
    if let Some(device) = world.ends.get_mut(0) {
        drop(
            device
                .order(|room, landings| room.extend(era, [1; 32], landings))
                .map_err(|error| error.to_string())?,
        );
        drop(
            device
                .order(|room, _| room.answer(true))
                .map_err(|error| error.to_string())?,
        );
    }
    if let Some(peer) = world.ends.get_mut(1) {
        drop(
            peer.order(|room, landings| room.extend(era, [1; 32], landings))
                .map_err(|error| error.to_string())?,
        );
        drop(
            peer.order(|room, landings| room.extend(era, [2; 32], landings))
                .map_err(|error| error.to_string())?,
        );
    }
    world.link(0, 1);
    world.pump();
    world.writes(1, 2, "n1");
    world.pump();
    let waited = world.ends.first().map_or(0, |end| {
        end.room(storage::room::Room::waits).unwrap_or_default()
    });
    let after_turn = world.ends.first().map_or(0, |end| {
        end.room(storage::room::Room::waits).unwrap_or_default()
    });
    if let Some(device) = world.ends.get_mut(0) {
        drop(
            device
                .order(|room, landings| room.extend(era, [2; 32], landings))
                .map_err(|error| error.to_string())?,
        );
        drop(
            device
                .keyrings(&[Tip {
                    length: 2,
                    tip: [2; 32],
                    ..tip(&[])
                }])
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    let entry = world.shows(0, "n1", "title");
    world.writes(1, 2, "n2");
    world.pump();
    let next = world.shows(0, "n2", "title");
    world.cut(0, 1);
    world.link(0, 1);
    world.pump();
    let relinked = world.shows(0, "n1", "title");
    let held = world.holds(0, author(2));
    let said = format!(
        "a frame anchored one entry past a log read through: {waited} wait(s) before the turn's end, {after_turn} after; once the entry lands it shows {entry}, the next frame {next}; after a relink it shows {relinked}, the vector holding account 2 to {held}"
    );
    if waited != 0 || after_turn != 0 || !entry || !next || !relinked || held != 2 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Forked: account 3 convicts account 1's device of a fork by the proof
/// account 2 relays, never holding the other branch itself. Account 1's log then replaces the
/// device (docs/spec/sync/keys.yaml, Leave), so the logs seat it no more; the conviction outlives
/// that: reopened from its store, account 3 still convicts the device and shows none of its
/// forked turn.
fn convicted(dir: &Path) -> Result<String, String> {
    let failed = |error: StorageError| error.to_string();
    let home = dir.join("rooms-convicted");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(failed)?;
    let mut world = World::new(3);
    world.on(2, &store);
    world.link(0, 1);
    world.link(1, 2);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    let mut copy = copy(3);
    let (header, signature) = world
        .ends
        .first()
        .and_then(|end| {
            end.room(|room| {
                room.header(author(1), 0)
                    .map(|(header, signature)| (header.clone(), *signature))
            })
            .flatten()
        })
        .ok_or("account 1 holds no turn 0")?;
    drop(
        copy.order(|room, _| room.take_header(&header, signature))
            .map_err(failed)?,
    );
    world.writes(0, 1, "n1");
    world.pump();
    let before = world.shows(2, "n1", "title");
    drop(
        copy.frame(&[named("n1'", "title")], Principal::default(), &mut sign(1))
            .map_err(failed)?,
    );
    let (header, signature) = copy
        .room(|room| {
            room.header(author(1), 1)
                .map(|(header, signature)| (header.clone(), *signature))
        })
        .flatten()
        .ok_or("the copy wrote no turn 1")?;
    let bytes = copy.encode(&Message::Frame {
        header,
        signature,
        writes: None,
    });
    world.inject(2, 1, &bytes);
    world.pump();
    let proved = world.convicts(2, author(1));
    let mut seated = members(3);
    if let Some(first) = seated.first_mut() {
        first.devices = vec![Device {
            key: key(9),
            author: Author {
                account: 1,
                device: 2,
            },
        }];
    }
    let end = world.ends.get_mut(2).ok_or("no account 3")?;
    drop(end.seat(author(3), &seated).map_err(failed)?);
    let memory = (
        end.room(|room| room.convicts(author(1)))
            .unwrap_or_default(),
        end.render("notes", "n1", "title")
            .map_err(failed)?
            .is_some_and(|rendered| rendered.standing.is_some()),
    );
    drop(world);
    drop(store);
    let store = open(&home).map_err(failed)?;
    let mut reopened = Stream::new(
        (Arc::clone(&store), scope()),
        RING,
        key(3),
        author(3),
        &[3; 32],
        &seated,
        (tables(), unowned()),
    );
    let taken = reopened.restore().map_err(failed)?.0;
    let after = (
        reopened
            .room(|room| room.convicts(author(1)))
            .unwrap_or_default(),
        reopened
            .render("notes", "n1", "title")
            .map_err(failed)?
            .is_some_and(|rendered| rendered.standing.is_some()),
    );
    let said = format!(
        "turn 1 shown before the fork {before}; convicted by the relayed proof {proved}; once the logs replace the device (convicts, turn 1 shown) {memory:?}; reopened over {taken} entries {after:?}"
    );
    if !before || !proved || memory != (true, false) || after != (true, false) {
        return Err(said);
    }
    Ok(said)
}

fn principal() -> Result<String, String> {
    let stated = Principal {
        writer: [0xab; 17],
        counter: 7,
    };
    let mut altered = World::new(2);
    altered.link(0, 1);
    altered.pump();
    let mut writer = end(1, 2);
    let Some(frame) = writer
        .frame(&[named("n1", "title")], stated, &mut sign(1))
        .map_err(|error| error.to_string())?
    else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let spelled = writer.spell(&frame).map_err(|error| error.to_string())?;
    let message = Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(spelled),
    };
    let honest = writer.encode(&message);
    let mut bytes = honest.clone();
    let at = bytes
        .windows(17)
        .position(|window| window == [0xab; 17])
        .ok_or("the header states no writer")?;
    if let Some(byte) = bytes.get_mut(at + 17) {
        *byte ^= 1;
    }
    altered.inject(0, 1, &bytes);
    altered.pump();
    let forged = altered.ends.get(1).map_or(0, |end| end.counts.forged);
    if forged != 1 || altered.faults.len() != 1 || altered.holds(1, author(1)) != 0 {
        return Err(format!(
            "a counter altered after signing: {forged} forged, {} fault(s), held through {}",
            altered.faults.len(),
            altered.holds(1, author(1))
        ));
    }
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    world.inject(0, 1, &honest);
    world.pump();
    let counter = world
        .ends
        .get(1)
        .and_then(|end| {
            end.room(|room| {
                room.header(author(1), 0)
                    .map(|(header, signature)| (header.clone(), *signature))
            })
            .flatten()
        })
        .map(|(header, _)| (header.writer, header.counter));
    if counter != Some(([0xab; 17], 7)) || !world.faults.is_empty() {
        return Err(format!(
            "the unaltered frame's principal held as {counter:?}, {} fault(s)",
            world.faults.len()
        ));
    }
    Ok(
        "a counter altered after signing faulted its link; the signed one placed with counter 7"
            .to_owned(),
    )
}

fn restored() -> Result<String, String> {
    let stated = Principal {
        writer: [0xab; 17],
        counter: 7,
    };
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    let mut writer = end(1, 2);
    let Some(frame) = writer
        .frame(&[named("n1", "title")], stated, &mut sign(1))
        .map_err(|error| error.to_string())?
    else {
        return Err("an unconvicted end wrote no frame".to_owned());
    };
    let spelled = writer.spell(&frame).map_err(|error| error.to_string())?;
    let honest = writer.encode(&Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(spelled),
    });
    world.inject(0, 1, &honest);
    world.pump();
    let device = Author {
        account: 1,
        device: 2,
    };
    let Some(end) = world.ends.get_mut(1) else {
        return Err("no second end".to_owned());
    };
    let failed = |error: StorageError| error.to_string();
    let foreign = end.carried(stated).map_err(failed)?.is_some();
    drop(
        end.seat(device, &members(2))
            .map_err(|error| error.to_string())?,
    );
    let own = end.carried(stated).map_err(failed)?.is_some();
    if foreign || !own {
        return Err(format!(
            "before the seat the record's frame was found as own: {foreign}; after it: {own}"
        ));
    }
    Ok("an account's frame held by another account's device is no record of its own until the logs seat the device as the account's, then it is found by its principal".to_owned())
}

fn parked(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-parked");
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = opened(&store, members(2))?;
    let said = |room: &str, rest: usize| {
        let mut named = value::Writer::new();
        named.str(room);
        let mut bytes = named.finish();
        bytes.resize(bytes.len() + rest, 9);
        bytes
    };
    let turn = |device: &mut kernel::Rooms| {
        device
            .turn(&store, kernel::Reach::Open(None))
            .map_err(|error| error.to_string())
    };
    let refused = |effects: &[CoreEffect]| {
        effects
            .iter()
            .filter(|effect| {
                matches!(effect, CoreEffect::Unlink { refusal: Some(why), .. } if why == "limit")
            })
            .count()
    };
    device.linked(7, key(2), false);
    device.streamed(7, Some(4), false);
    device.received(7, 4, &said("ghost", 1 << 10));
    device.streamed(7, Some(5), false);
    device.received(7, 5, &said("other", 1 << 10));
    let named = device.parked();
    let quiet = refused(&turn(&mut device)?);
    device.streamed(7, Some(6), false);
    device.received(7, 6, &said("ghost", 0));
    device.received(7, 6, &vec![9; remote::link::BOUND]);
    let past = refused(&turn(&mut device)?);
    let after = device.parked();
    if named < 2048 || quiet != 0 || past != 1 || after != 0 {
        return Err(format!(
            "two streams naming rooms not yet seated parked {named} byte(s), {quiet} refusal(s); the link past a message's bound was refused {past} time(s), holding {after} byte(s)"
        ));
    }
    Ok(format!(
        "two streams naming rooms not yet seated parked {named} bytes; the link's streams past a message's bound were refused `limit`, holding 0"
    ))
}

/// The record `counter` of account 1's device writing `field` of `notes/n1` to `value`, and
/// what its run wrote.
fn record(counter: u64, field: &str, value: &str) -> (storage::push::Push, storage::Writes) {
    record_at("n1", counter, field, value)
}

/// [`record`] of the row `row`.
fn record_at(
    row: &str,
    counter: u64,
    field: &str,
    value: &str,
) -> (storage::push::Push, storage::Writes) {
    let mut image = value::Object::with_capacity(2);
    image.insert("team", value::Value::String(NAME.to_owned()));
    image.insert(field, value::Value::String(value.to_owned()));
    let push = storage::push::Push {
        mutation_id: format!("m{counter}"),
        logical_fingerprint: String::new(),
        commit_seq: i64::try_from(counter).unwrap_or(i64::MAX),
        runtime: storage::push::Runtime {
            schema_hash: String::new(),
            module_graph_hash: String::new(),
            contract_id: String::new(),
        },
        runtime_at: 0,
        function_name: "f".to_owned(),
        args: value::Value::Null,
        id_paths: Vec::new(),
        mutation_time: 0.0,
        local_schedules: Vec::new(),
        inserts: Vec::new(),
        counter,
        clock: 0,
        minted: 0,
        fields: Vec::new(),
        held: Vec::new(),
        uploads: 0,
        files: Vec::new(),
        after_images: vec![storage::push::Image::Value {
            table: "notes".to_owned(),
            row_id: row.to_owned(),
            value: value::Value::Object(image),
            collaborative: Vec::new(),
            creation_time: 0.0,
        }],
        unset: Vec::new(),
        revision_checkpoints: Vec::new(),
    };
    let written = storage::Writes {
        images: push.after_images.clone(),
        unset: Vec::new(),
    };
    (push, written)
}

/// Account 1's device seated among `members` in the room, under the harness's schema.
fn opened(store: &Arc<EmbeddedStore>, members: Vec<Member>) -> Result<kernel::Rooms, String> {
    kernel::Rooms::open(
        store,
        &schema(),
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            members,
        ),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())
}

/// A row of `notes` whose `team` names the room's audience row.
fn teamed() -> value::Object {
    value::Object::from([("team".to_owned(), value::Value::String(NAME.to_owned()))])
}

/// docs/spec/sync/peers.yaml, Projected, Room: see the module's `bounded`.
fn bounded(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "bounded")?;
    joined(&store, &mut device, &mut peer)?;
    device.linked(8, key(3), true);
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut crossed = Vec::new();
    let mut stranger = 0;
    for (at, field) in ["title", "shared"].iter().enumerate() {
        let (push, written) = record(at as u64 + 1, field, "v");
        device
            .committed(&store, (&push, &written), [1; 16])
            .map_err(|error| error.to_string())?;
        for effect in device
            .turn(&store, kernel::Reach::Open(None))
            .map_err(|error| error.to_string())?
        {
            match effect {
                CoreEffect::Transmit { link: 8, .. } => stranger += 1,
                CoreEffect::Transmit { link: 7, bytes, .. } => {
                    drop(peer.bytes(9, &bytes).map_err(|error| error.to_string())?);
                }
                _ => {}
            }
        }
        carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
        let body = peer
            .render("notes", "n1", field)
            .map_err(|error| error.to_string())?
            .is_some_and(|rendered| rendered.standing.is_some());
        crossed.push(format!("{field} {}", if body { "body" } else { "header" }));
    }
    let crossed = crossed.join(", ");
    let said = format!(
        "a member no answer returned notes/n1 to: {crossed}; {stranger} message(s) to a non-member's link"
    );
    if crossed != "title body, shared body" || stranger != 0 {
        return Err(format!("{said} (want title body, shared body; 0)"));
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Superseded: see the module's `once`; `(made, first, held, pruned)`:
/// the claims the queued pushes hold, those the first push holds, and the claimed cells the room
/// holds before and after the verdicts.
fn claimed_over(dir: &Path, k: u64, m: u64) -> Result<(usize, usize, usize, usize), String> {
    let (store, mut device, mut peer) = device(dir, &format!("once-{k}-{m}"))?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let theirs = |counter: u64| Principal {
        writer: [0xcd; 17],
        counter,
    };
    for counter in 1..=m {
        let write = Named {
            value: Some(value::Value::String(format!("b{counter}"))),
            ..named("n1", "title")
        };
        drop(
            peer.frame(&[write], theirs(counter), &mut sign(2))
                .map_err(|error| error.to_string())?,
        );
    }
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    for counter in 1..=k {
        let (push, written) = record(counter, "title", &format!("a{counter}"));
        device
            .committed(&store, (&push, &written), [1; 16])
            .map_err(|error| error.to_string())?;
        carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    }
    let (mut made, mut first) = (0, 0);
    for counter in 1..=k {
        let pushed = store
            .rooms()
            .pushed(&format!("m{counter}"))
            .map_err(|error| error.to_string())?;
        let claims: usize = pushed.iter().map(|frame| frame.claims.len()).sum();
        made += claims;
        if counter == 1 {
            first = claims;
        }
    }
    let held = device.claimants();
    let signer = seed(2).ok_or("no seed")?;
    for counter in 1..=m {
        drop(
            peer.rejected(theirs(counter), &mut |statement| signer.said(statement))
                .map_err(|error| error.to_string())?,
        );
    }
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    Ok((made, first, held, device.claimants()))
}

/// docs/spec/sync/peers.yaml, Superseded: see the module's `once`.
fn once(dir: &Path) -> Result<String, String> {
    let mut said = Vec::new();
    let mut failed = false;
    for (k, m) in [(10, 10), (100, 100)] {
        let (made, first, held, pruned) = claimed_over(dir, k, m)?;
        said.push(format!(
            "{k} own over {m} foreign: {made} claims across the queued pushes, {first} in the first, {held} claimed cells held, {pruned} once the foreign records were rejected"
        ));
        let m = usize::try_from(m).unwrap_or(usize::MAX);
        failed |= made != m || first != m || pruned != 0;
    }
    let said = said.join("; ");
    if failed {
        return Err(format!(
            "{said} (want m claims, all in the first push, and 0 held once decided)"
        ));
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Room: see the module's `readmitted`.
fn readmitted(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "readmitted")?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let room = || {
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            members(2),
        )
    };
    let holds = |peer: &Stream| {
        peer.room(storage::room::Room::vector)
            .unwrap_or_default()
            .into_iter()
            .find(|(by, _)| *by == author(1))
            .map_or(0, |(_, turn)| turn)
    };
    let mut held = Vec::new();
    for (counter, (field, withheld)) in [("title", vec![2]), ("shared", Vec::new())]
        .into_iter()
        .enumerate()
    {
        device
            .withheld(&store, room(), (&key(1), &[1; 32]), withheld)
            .map_err(|error| error.to_string())?;
        let (push, written) = record(counter as u64 + 1, field, "v");
        device
            .committed(&store, (&push, &written), [1; 16])
            .map_err(|error| error.to_string())?;
        carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
        held.push(holds(&peer));
    }
    let said = format!(
        "account 2 holds account 1's frames through turn {} while the keys withhold it, {} once they no longer do",
        held[0], held[1]
    );
    if held[0] != 0 || held[1] == 0 {
        return Err(format!("{said} (want 0, then past 0)"));
    }
    Ok(said)
}

/// Account 1's device seated in the room `NAME` with account 2, and account 2's end of the room.
fn device(dir: &Path, label: &str) -> Result<(Arc<EmbeddedStore>, kernel::Rooms, Stream), String> {
    let home = dir.join(format!("rooms-{label}"));
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let mut device = opened(&store, members(2))?;
    device.user(root(2), "user 2");
    Ok((store, device, end(2, 2)))
}

/// Links the device to account 2's end over link 7 (9 at the far end), stream 4.
fn joined(
    store: &EmbeddedStore,
    device: &mut kernel::Rooms,
    peer: &mut Stream,
) -> Result<(), String> {
    device.linked(7, key(2), true);
    device
        .turn(store, kernel::Reach::Open(None))
        .map_err(|error| error.to_string())?;
    device.streamed(7, Some(4), true);
    drop(peer.linked(9, &key(1)).map_err(|error| error.to_string())?);
    Ok(())
}

/// Carries every message between the device and account 2's end until neither sends more, each
/// of the device's turns as the core's: its render, which keeps the decisions since the last,
/// then its end; appending what the device transmits on its room stream past the room's name to
/// `sent`.
fn carry(
    store: &EmbeddedStore,
    device: &mut kernel::Rooms,
    peer: &mut Stream,
    naming: &mut bool,
    sent: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        device
            .show(store, true)
            .map_err(|error| error.to_string())?;
        let effects = device
            .turn(store, kernel::Reach::Open(None))
            .map_err(|error| error.to_string())?;
        let mut moved = false;
        for effect in effects {
            if let CoreEffect::Transmit { link: 7, bytes, .. } = effect {
                if std::mem::take(naming) {
                    continue;
                }
                sent.extend_from_slice(&bytes);
                drop(peer.bytes(9, &bytes).map_err(|error| error.to_string())?);
                moved = true;
            }
        }
        let sends: Vec<Vec<u8>> = peer
            .effects()
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|out| match out {
                Out::Send { link: 9, message } => Some(message),
                _ => None,
            })
            .map(|message| peer.encode(&message))
            .collect();
        for bytes in sends {
            device.received(7, 4, &bytes);
            moved = true;
        }
        if !moved {
            return Ok(());
        }
    }
}

/// docs/spec/sync/peers.yaml, Bounded: a message declaring 2^40 bytes, followed by 64 KiB of them,
/// faults the room stream's link at once, and the first bytes of a stream the far end opened
/// declaring a room id of 2^40 bytes refuse its link `limit` at once: neither buffers toward the
/// length a peer declares.
fn declared(dir: &Path) -> Result<String, String> {
    let mut head = value::Writer::new();
    head.u64(1 << 40);
    let mut bytes = head.finish();
    bytes.resize(bytes.len() + (64 << 10), 9);
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    world.inject(1, 0, &bytes);
    world.pump();
    let faulted = world.faults.len();
    let (store, mut device, _) = device(dir, "declared")?;
    device.linked(7, key(2), false);
    device.streamed(7, Some(4), false);
    device.received(7, 4, &bytes);
    let refused = device
        .turn(&store, kernel::Reach::Open(None))
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|effect| {
            matches!(effect, CoreEffect::Unlink { refusal: Some(why), .. } if why == "limit")
        })
        .count();
    let said = format!(
        "2^40 bytes declared, 64 KiB sent: the room stream's link faulted {faulted} time(s); a stream naming a room that long refused `limit` {refused} time(s) (1, 1 is the law)"
    );
    if faulted != 1 || refused != 1 {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/principles.yaml, Cost: a message of `length` bytes arriving at a room stream in 4 KiB
/// chunks: the bytes its link's buffer moved, a message byte.
fn chunks(length: usize) -> f64 {
    let mut head = value::Writer::new();
    head.count(length);
    let mut bytes = head.finish();
    bytes.resize(bytes.len() + length, 9);
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    for chunk in bytes.chunks(4 << 10) {
        world.inject(1, 0, chunk);
    }
    let copied = world.ends.first().map_or(0, |end| end.counts.copied);
    u32::try_from(copied).map_or(f64::MAX, f64::from)
        / f64::from(u32::try_from(length).unwrap_or(u32::MAX))
}

/// docs/spec/principles.yaml, Cost: a 1 MiB and an 8 MiB message arriving in 4 KiB chunks move
/// each byte inside the link's buffer at most twice, never the whole remainder a chunk.
fn chunked() -> Result<String, String> {
    let (small, big) = (chunks(1 << 20), chunks(8 << 20));
    let said = format!(
        "1 MiB in 4 KiB chunks moved {small:.3} B a message byte, 8 MiB {big:.3} (within 2 is the law)"
    );
    if small > 2.0 || big > 2.0 {
        return Err(said);
    }
    Ok(said)
}

/// The sender id member `member` draws: `SplitMix64` of its number, spread as drawn keys' ids are.
fn drawn(member: u64) -> [u8; 16] {
    let mix = |seed: u64| {
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let mut id = [0; 16];
    id[..8].copy_from_slice(&mix(member * 2).to_le_bytes());
    id[8..].copy_from_slice(&mix(member * 2 + 1).to_le_bytes());
    id
}

/// Member `member`'s sender record of the audience keyring under the generation `key`: 176 bytes,
/// a sender key's (its 80-byte wrap, signer and signature), which name the generation and the
/// sender key's id.
fn sender_under(member: u64, key: [u8; 16]) -> KeyringSender {
    let id = drawn(member);
    let mut bytes = vec![0; 176];
    bytes[..16].copy_from_slice(&key);
    bytes[16..32].copy_from_slice(&id);
    KeyringSender {
        root: RING,
        key,
        sender: Hex::encode(&id),
        bytes,
    }
}

fn sender(member: u64) -> KeyringSender {
    sender_under(member, [9; 16])
}

/// What an end holding `held` tells of the audience keyring; both ends hold one log.
fn tip(held: &[KeyringSender]) -> Tip {
    Tip {
        root: RING,
        length: 1,
        tip: [1; 32],
        senders: Senders::new(held, &RING).whole(),
    }
}

/// One keyring turn at every end, as `kernel::Rooms::keyrings` takes it: the records links
/// brought kept, the end's tips told where they moved, then each link's tips and sender ranges
/// answered with what the far end lacks, the records and ranges answered counted in `sent`.
/// Whether any end had anything to take or answer.
fn keyed(world: &mut World, held: &mut [Vec<KeyringSender>], sent: &mut [u64; 2]) -> bool {
    let mut any = false;
    for (end, held) in world.ends.iter_mut().zip(held.iter_mut()) {
        let (told, brought) = end.asked();
        any |= !told.is_empty() || !brought.is_empty();
        let mut asks = Vec::new();
        let before = held.len();
        for (link, records) in brought {
            if !records.ranges.is_empty() {
                asks.push((link, records.ranges));
            }
            for record in records.senders {
                if held
                    .iter()
                    .all(|kept| (kept.key, &kept.sender) != (record.key, &record.sender))
                {
                    held.push(record);
                }
            }
        }
        if held.len() != before {
            drop(end.keyrings(&[tip(held)]).expect("room event"));
        }
        let answers = told
            .into_iter()
            .flat_map(|(link, tips, _)| tips.into_iter().map(move |tip| (link, vec![tip.senders])))
            .chain(asks);
        for (link, far) in answers {
            let (senders, ranges) = Senders::new(held, &RING).answer(&far);
            sent[0] += senders.len() as u64;
            sent[1] += ranges.len() as u64;
            end.keys(
                link,
                vec![Records {
                    root: RING,
                    from: 0,
                    entries: Vec::new(),
                    wrap: None,
                    senders,
                    ranges,
                }],
            )
            .expect("send room keys");
        }
    }
    any
}

/// The bytes crossing the link while `members` members each add one sender record, at the two
/// ends in turn, each settled before the next, the records and ranges sent among them, and the
/// records each end holds after.
fn reconciled(members: u64) -> (u64, u64, [u64; 2], [usize; 2]) {
    let mut world = World::new(2);
    world.link(0, 1);
    let mut held = vec![Vec::new(), Vec::new()];
    let mut answered = [0; 2];
    let settle = |world: &mut World, held: &mut [Vec<KeyringSender>], sent: &mut [u64; 2]| {
        loop {
            world.pump();
            if !keyed(world, held, sent) {
                return;
            }
        }
    };
    settle(&mut world, &mut held, &mut answered);
    let sent = |world: &World| {
        world.ends.iter().fold((0, 0), |(all, keys), end| {
            (all + end.counts.bytes_out, keys + end.counts.key_bytes)
        })
    };
    let before = sent(&world);
    for member in 0..members {
        let at = usize::from(member % 2 == 1);
        if let (Some(end), Some(held)) = (world.ends.get_mut(at), held.get_mut(at)) {
            held.push(sender(member));
            drop(end.keyrings(&[tip(held)]).expect("room event"));
        }
        settle(&mut world, &mut held, &mut answered);
    }
    let after = sent(&world);
    (
        after.0 - before.0,
        after.1 - before.1,
        answered,
        [
            held.first().map_or(0, Vec::len),
            held.get(1).map_or(0, Vec::len),
        ],
    )
}

/// docs/spec/sync/peers.yaml, Keyrings; principles.Cost: the bytes a member's sender record costs
/// the link at N and 10N members.
fn senders() -> Result<String, String> {
    let (small, big) = (10, 100);
    let (small_bytes, small_keys, small_sent, small_held) = reconciled(small);
    let (big_bytes, big_keys, big_sent, big_held) = reconciled(big);
    let wide = |count: u64| f64::from(u32::try_from(count).unwrap_or(u32::MAX));
    let per = |bytes: u64, members: u64| wide(bytes) / wide(members);
    let growth = per(big_bytes, big) / per(small_bytes, small);
    let said = format!(
        "bytes crossing the link a member's sender record over {small} -> {big} members: {:.0} -> {:.0} ({growth:.2}x; key records messages {small_keys} -> {big_keys} B, all messages {small_bytes} -> {big_bytes} B; records sent {} -> {}, sender ranges sent {} -> {}), each end holding {small_held:?} -> {big_held:?}",
        per(small_bytes, small),
        per(big_bytes, big),
        small_sent[0],
        big_sent[0],
        small_sent[1],
        big_sent[1],
    );
    let whole = |held: [usize; 2], members: u64| held.iter().all(|held| *held as u64 == members);
    if growth > 2.0 || !whole(small_held, small) || !whole(big_held, big) {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Keyrings: a member that reuses its sender key's id under a second
/// generation, both ends holding its first record, adds the second at one end; both ends end
/// holding both, so the other end opens the member's values under either generation.
fn reused() -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    let first = sender_under(1, [9; 16]);
    let mut held = vec![vec![first.clone()], vec![first]];
    for (end, held) in world.ends.iter_mut().zip(&held) {
        drop(
            end.keyrings(&[tip(held)])
                .map_err(|error| error.to_string())?,
        );
    }
    let mut sent = [0; 2];
    let settle = |world: &mut World, held: &mut [Vec<KeyringSender>], sent: &mut [u64; 2]| {
        loop {
            world.pump();
            if !keyed(world, held, sent) {
                return;
            }
        }
    };
    settle(&mut world, &mut held, &mut sent);
    if let (Some(end), Some(at)) = (world.ends.first_mut(), held.first_mut()) {
        at.push(sender_under(1, [10; 16]));
        drop(
            end.keyrings(&[tip(at)])
                .map_err(|error| error.to_string())?,
        );
    }
    settle(&mut world, &mut held, &mut sent);
    let counts: Vec<usize> = held.iter().map(Vec::len).collect();
    let said = format!(
        "one sender key id under two generations: each end holds {counts:?} record(s), {} record(s) and {} sender range(s) sent",
        sent[0], sent[1]
    );
    if counts != [2, 2] {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Checked, Projected: account 1 names the plain field `title` of n1 as
/// a collaborative field's own unit, and account 2 writes it as the plain field it is; end 3 meets
/// account 1's frame first, end 4 account 2's. Account 1's frame is malformed against the schema
/// every end holds: it faults each link it arrives on, so both ends show account 2's value. Then
/// account 1 writes `profiles/p1.name`, a table naming no audience: the end it reaches faults the
/// link and shows nothing of `profiles`.
fn ownflag() -> Result<String, String> {
    let mut world = World::new(4);
    world.link(0, 2);
    world.link(1, 3);
    world.pump();
    let mut hostile = named("n1", "title");
    hostile.own = true;
    hostile.value = Some(value::Value::Bytes(b"row".to_vec()));
    let mut honest = named("n1", "title");
    honest.value = Some(value::Value::String("v2".to_owned()));
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.frame(&[hostile], Principal::default(), &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    if let Some(end) = world.ends.get_mut(1) {
        drop(
            end.frame(&[honest], Principal::default(), &mut sign(2))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    world.link(0, 3);
    world.link(1, 2);
    world.pump();
    let again: std::collections::BTreeSet<(String, String)> =
        std::iter::once(("notes".to_owned(), "n1".to_owned())).collect();
    let mut seen = Vec::new();
    for at in [2usize, 3] {
        let end = world.ends.get_mut(at).ok_or("no end")?;
        let shown = end
            .shown(&again, &|_, _| false)
            .map_err(|error| error.to_string())?;
        seen.push(
            shown
                .iter()
                .flat_map(|(_, _, cells)| cells.iter())
                .find(|(field, _)| field == "title")
                .map_or_else(String::new, |(_, shown)| format!("{shown:?}")),
        );
    }
    let malformed = world.faults.len();
    let mut foreign = World::new(2);
    foreign.link(0, 1);
    foreign.pump();
    let mut write = named("p1", "name");
    "profiles".clone_into(&mut write.table);
    write.value = Some(value::Value::String("pwned".to_owned()));
    if let Some(end) = foreign.ends.get_mut(0) {
        drop(
            end.frame(&[write], Principal::default(), &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    foreign.pump();
    let end = foreign.ends.get_mut(1).ok_or("no end")?;
    let profiles = end
        .shown(&std::collections::BTreeSet::new(), &|_, _| false)
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|(table, ..)| table == "profiles")
        .count();
    let refused = end.counts.refused;
    let want = format!(
        "{:?}",
        storage::room::Shown::Value(Some(value::Value::String("v2".to_owned())))
    );
    let said = format!(
        "ends 3 and 4 show title {seen:?}; {malformed} link(s) faulted by the frame naming a plain field collaborative; the frame writing profiles faulted {} link(s), refused {refused}, shows {profiles} profiles row(s)",
        foreign.faults.len()
    );
    if seen != [want.clone(), want] || malformed != 2 || foreign.faults.len() != 1 || profiles != 0
    {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Released: account 1's record (n0, turn 0) reaches account 2; account
/// 1's deployment rejects it and the `Rejected` account 1 sends is lost in transit. Account 1 then
/// writes n1 (turn 1, applied) and lands it, which prunes turn 0: its verdict stays, for account
/// 2 never said it holds it. Relinked, account 1 sends it again, account 2 shows the rejected n0
/// no more and says it holds the verdict, and account 1 lets it go.
fn lost(_: &Path) -> Result<String, String> {
    let mut world = World::new(2);
    world.link(0, 1);
    world.pump();
    let first = Principal {
        writer: [0; 17],
        counter: 1,
    };
    let applied = Principal {
        writer: [0; 17],
        counter: 2,
    };
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.frame(&[named("n0", "title")], first, &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
    }
    world.pump();
    let before = world.shows(1, "n0", "title");
    let signer = seed(1).ok_or("no seed")?;
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.rejected(first, &mut |statement| signer.said(statement))
                .map_err(|error| error.to_string())?,
        );
    }
    let lost = world.pump_dropping(0);
    world.cut(0, 1);
    if let Some(end) = world.ends.get_mut(0) {
        drop(
            end.frame(&[named("n1", "title")], applied, &mut sign(1))
                .map_err(|error| error.to_string())?,
        );
        let mut marks = sequence::room::Marks::default();
        marks.take(&scope(), author(1), 1);
        drop(
            end.land(&[(
                "notes",
                "n1",
                &[(
                    String::new(),
                    marks,
                    [("title".to_owned(), None)].to_vec(),
                    None,
                )],
            )])
            .map_err(|error| error.to_string())?,
        );
        drop(end.answered(applied).map_err(|error| error.to_string())?);
    }
    let kept = world.ends.first().map_or(usize::MAX, Stream::rejections);
    let pruned = world.ends.first().is_some_and(|end| {
        end.room(|room| {
            room.header(author(1), 0)
                .map(|(header, signature)| (header.clone(), *signature))
        })
        .flatten()
        .is_none()
    });
    world.link(0, 1);
    world.pump();
    let after = world.shows(1, "n0", "title");
    let retired = world.ends.first().map_or(usize::MAX, Stream::rejections);
    let said = format!(
        "account 2 shows the rejected n0 before {before}; Rejected lost in transit {lost}; account 1 pruned turn 0 {pruned}, verdicts it keeps {kept}; relinked, account 2 shows the rejected n0 {after}, account 1 keeps {retired} verdict(s)"
    );
    if !before || lost != 1 || !pruned || kept != 1 || after || retired != 0 {
        return Err(said);
    }
    Ok(said)
}

/// The counted work of the `peers` report's `deepest` after each of `frames` frames account 2's
/// end sends the device, each naming an unheld reference in the capped window, the report read
/// after each as a turn reads it while `peers` is observed: the work at the last report, and
/// whom it blames.
fn reported_at(dir: &Path, frames: u32) -> Result<(u64, Option<String>), String> {
    use std::sync::atomic::Ordering;
    let (store, mut device, mut peer) = device(dir, &format!("reported-{frames}"))?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut prev: Option<sequence::room::Header> = None;
    let mut last = 0;
    for turn in 0..frames {
        let unheld = sequence::room::Reference {
            author: author(1),
            turn,
            digest: [u8::try_from(turn % 251).unwrap_or(0); 32],
            era: Era::default(),
            depth: (sequence::room::BOUND >> 1) + u64::from(turn),
        };
        let mut references = vec![unheld];
        if let Some(prev) = &prev {
            references.insert(0, prev.reference());
        }
        let mut header = sequence::room::Header {
            author: author(2),
            turn,
            anchor: 0,
            log: [0; 32],
            era: Era::default(),
            body: remote::link::room::body(NAME, &[]),
            writer: [0; 17],
            counter: 0,
            chain: prev
                .as_ref()
                .map_or([0; 32], sequence::room::Header::chained),
            deletes: Vec::new(),
            references,
            digest: [0; 32],
        };
        let mut out = value::Writer::new();
        header.encode(&mut out);
        header.digest = remote::link::room::digest(NAME, &out.finish());
        let signature = sign(2)(&header.digest);
        device.received(
            7,
            4,
            &peer.encode(&Message::Frame {
                header: header.clone(),
                signature,
                writes: Some(Vec::new()),
            }),
        );
        prev = Some(header);
        let before = storage::room::WORK
            .get(10)
            .map_or(0, |counter| counter.load(Ordering::Relaxed));
        let rooms = device.rooms();
        last = storage::room::WORK
            .get(10)
            .map_or(0, |counter| counter.load(Ordering::Relaxed))
            - before;
        if turn + 1 == frames {
            let blamed = rooms
                .first()
                .and_then(|room| room.deepest.as_ref())
                .map(|device| device.user.clone());
            return Ok((last, blamed));
        }
    }
    Ok((last, None))
}

/// docs/spec/sync/peers.yaml, Observed: the `peers` report's `deepest`, read at every turn while
/// observed, does work the frames held do not grow: at 100 and 1,000 held frames each naming an
/// unheld reference, one report visits as much, and blames account 2's device.
fn reported(dir: &Path) -> Result<String, String> {
    let (small, blamed) = reported_at(dir, 100)?;
    let (large, blamed_large) = reported_at(dir, 1_000)?;
    let said = format!(
        "one report's deepest visits {small} unheld reference(s) at 100 held frames, {large} at 1,000; blames {blamed:?} and {blamed_large:?}"
    );
    let user = Some("user 2".to_owned());
    if small == 0 || large > small || blamed != user || blamed_large != user {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Observed: the rooms' report is built again only once an input moved
/// the rooms: after a frame and its report, 100 turns with no input build it no more, and the
/// next frame builds it once.
fn idle(dir: &Path) -> Result<String, String> {
    use std::sync::atomic::Ordering;
    let (store, mut device, mut peer) = device(dir, "idle")?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let builds = || kernel::REPORTS.load(Ordering::Relaxed);
    let open = kernel::Reach::Open(None);
    let mut held = device.rooms().len();
    let before = builds();
    for _ in 0..100 {
        device
            .turn(&store, open)
            .map_err(|error| error.to_string())?;
        held += device.rooms().len();
    }
    let idle = builds() - before;
    peer.frame(
        &[named("n1", "title")],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let before = builds();
    held += device.rooms().len();
    held += device.rooms().len();
    let moved = builds() - before;
    let said = format!(
        "report builds across 100 idle turns {idle}, after a frame {moved} across two reads, each naming the room ({held} of 103 reads)"
    );
    if idle != 0 || moved != 1 || held != 103 {
        return Err(said);
    }
    Ok(said)
}

/// The room work counters summed (`storage::room::WORK`): frames taken, lookups, writes placed
/// and taken out, walks, fences, convictions, scans, floors, visits and reports.
fn work() -> u64 {
    storage::room::WORK
        .iter()
        .map(|counter| counter.load(std::sync::atomic::Ordering::Relaxed))
        .sum()
}

/// The store keys a transaction touched while `work` ran, by how: point reads, scans and staged
/// writes.
fn touched(work: &mut dyn FnMut() -> Result<(), String>) -> Result<[u64; 3], String> {
    lsm::counted::TOUCHED.record();
    work()?;
    let mut counts = [0; 3];
    for (touch, _) in lsm::counted::TOUCHED.take() {
        let at = match touch {
            lsm::counted::Touch::Read => 0,
            lsm::counted::Touch::Scan => 1,
            lsm::counted::Touch::Write => 2,
        };
        if let Some(count) = counts.get_mut(at) {
            *count += 1;
        }
    }
    Ok(counts)
}

/// The room work of a reopened end's own frame, and the frames a link's empty `hello` sends it.
fn spoke(reopened: &mut Stream) -> Result<(u64, u64), String> {
    let before = work();
    reopened
        .frame(&[named("own", "title")], Principal::default(), &mut sign(2))
        .map_err(|error| error.to_string())?
        .ok_or("the reopened end wrote no frame")?;
    let own = work() - before;
    reopened.effects().for_each(drop);
    let sent = reopened.counts.bodies + reopened.counts.headers;
    drop(
        reopened
            .linked(9, &key(1))
            .map_err(|error| error.to_string())?,
    );
    drop(
        reopened
            .received(
                9,
                Message::Hello {
                    vector: Vec::new(),
                    log: (
                        reopened
                            .room(storage::room::Room::successions)
                            .unwrap_or_default(),
                        reopened
                            .room(storage::room::Room::length)
                            .unwrap_or_default(),
                    ),
                    first: 0,
                },
            )
            .map_err(|error| error.to_string())?,
    );
    let hello = reopened.counts.bodies + reopened.counts.headers - sent;
    Ok((own, hello))
}

/// What each path cost at account 2 after account 1's device wrote `n` frames of history to the
/// row `n0`, each ten decided by the row's next landing, beside 4 undecided frames on rows of
/// their own, account 2 recalling and persisting after each frame as a turn's render and drain
/// do: room work (its take and recall) and store writes a co-member frame, room work a landing
/// and its persist's store writes, records kept, records read at the reopen with its
/// room work and the store keys it read, the headers held of account 1 after it, its own next
/// frame's room work, and the frames a link open's `hello` sends.
fn reopened_at(dir: &Path, n: usize) -> Result<[u64; 11], String> {
    let failed = |error: StorageError| error.to_string();
    let home = dir.join(format!("rooms-reopened-{n}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(failed)?;
    let mut world = World::new(2);
    world.on(1, &store);
    world.link(0, 1);
    world.pump();
    for at in 0..4 {
        world.writes(0, 1, &format!("u{at}"));
        world.pump();
    }
    let (mut framed, mut written, mut landed, mut kept_landing) = (0, 0, 0, 0);
    for at in 0..n {
        let before = work();
        world.writes(0, 1, "n0");
        world.pump();
        let taker = world.ends.get_mut(1).ok_or("no end")?;
        framed += work() - before;
        let mut marks = sequence::room::Marks::default();
        marks.take(
            &scope(),
            author(1),
            u32::try_from(at + 5).unwrap_or(u32::MAX),
        );
        let [_, _, writes] = touched(&mut || {
            if at % 10 == 9 {
                let before = work();
                drop(
                    taker
                        .land(&[(
                            "notes",
                            "n0",
                            &[(
                                String::new(),
                                marks.clone(),
                                [("title".to_owned(), None)].to_vec(),
                                None,
                            )],
                        )])
                        .expect("room event"),
                );
                landed += work() - before;
            }
            Ok(())
        })?;
        *if at % 10 == 9 {
            &mut kept_landing
        } else {
            &mut written
        } += writes;
    }
    let count = u64::try_from(n).unwrap_or(1).max(1);
    let (framed, written, landed, kept_landing) = (
        framed / count,
        written * 10 / (count * 9),
        landed * 10 / count,
        kept_landing * 10 / count,
    );
    drop(world);
    drop(store);
    let store = open(&home).map_err(failed)?;
    let mut reopened = end_on(Arc::clone(&store), 2, 2);
    let before = work();
    let mut read = 0;
    let [points, scans, _] = touched(&mut || {
        read = reopened.restore().map_err(failed)?.0;
        Ok(())
    })?;
    let reopen = work() - before;
    let held = u64::try_from(
        reopened
            .room(|room| room.headers(author(1), u32::MAX))
            .unwrap_or_default()
            .len(),
    )
    .unwrap_or(0);
    let undecided = (0..4).all(|at| world_shows(&mut reopened, &format!("u{at}")));
    if !undecided || world_shows(&mut reopened, "n0") {
        return Err(format!(
            "reopened over {n} decided frames: the undecided rows show {undecided}, n0 shows {}",
            world_shows(&mut reopened, "n0")
        ));
    }
    let (own, hello) = spoke(&mut reopened)?;
    let kept = store.rooms().read(NAME).map_err(failed)?;
    Ok([
        framed,
        written,
        landed,
        kept_landing,
        u64::try_from(kept.records()).unwrap_or(0),
        read,
        reopen,
        points + scans,
        held,
        own,
        hello,
    ])
}

fn world_shows(end: &mut Stream, row: &str) -> bool {
    end.render("notes", row, "title")
        .expect("render room")
        .is_some_and(|rendered| rendered.standing.is_some())
}

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Forked: a room's reopen
/// reads what it holds undecided and the headers its chains need, never its history: at 100 and
/// 1,000 decided frames beside 4 undecided ones, the records kept and read, the reopen's room
/// work and the headers held are within twice, as are a co-member frame's, a landing's, an own
/// frame's and a link open's costs.
fn reopened(dir: &Path) -> Result<String, String> {
    let small = reopened_at(dir, 100)?;
    let large = reopened_at(dir, 1_000)?;
    let names = [
        "work a co-member frame",
        "store writes a co-member frame",
        "work a landing",
        "store writes a landing's persist",
        "records kept",
        "records read at reopen",
        "reopen work",
        "store keys the reopen read",
        "headers held",
        "own frame work",
        "frames a hello sends",
    ];
    let said = names
        .iter()
        .zip(small.iter().zip(&large))
        .map(|(name, (small, large))| format!("{name} {small} -> {large}"))
        .collect::<Vec<_>>()
        .join(", ");
    let flat = small
        .iter()
        .zip(&large)
        .all(|(small, large)| *large <= (*small).max(1) * 2);
    if !flat {
        return Err(format!("{said} at 100 -> 1,000 decided frames"));
    }
    Ok(format!("{said} at 100 -> 1,000 decided frames"))
}

/// An end of account `account` whose schema declares `notes.body` collaborative.
fn bodied(store: Arc<EmbeddedStore>, account: u8) -> Stream {
    let mut tables = tables();
    tables.insert(
        "notes".to_owned(),
        std::collections::BTreeSet::from(["body".to_owned()]),
    );
    Stream::new(
        (store, scope()),
        RING,
        key(account),
        author(account),
        &[account; 32],
        &members(2),
        (tables, unowned()),
    )
}

/// docs/spec/sync/peers.yaml, Departed: see the module's `epoch`.
fn epoch(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-epoch");
    std::fs::remove_dir_all(&home).ok();
    let failed = |error: StorageError| error.to_string();
    let store = open(&home).map_err(failed)?;
    let (mut writer, mut taker) = (bodied(memory(), 1), bodied(Arc::clone(&store), 2));
    drop(writer.linked(1, &key(2)).map_err(failed)?);
    drop(taker.linked(2, &key(1)).map_err(failed)?);
    carried(&mut writer, &mut taker);
    let title = [("title".to_owned(), None)];
    let unmarked = sequence::room::Marks::default();
    taker
        .land(&[(
            "notes",
            "m",
            &[(String::new(), unmarked.clone(), title.to_vec(), None)],
        )])
        .map(drop)
        .map_err(failed)?;
    taker
        .land(&[(
            "notes",
            "m",
            &[("body".to_owned(), unmarked.clone(), [].to_vec(), None)],
        )])
        .map(drop)
        .map_err(failed)?;
    let body = Named {
        own: true,
        value: Some(value::Value::Bytes(vec![1])),
        ..named("m", "body")
    };
    writer
        .frame(
            std::slice::from_ref(&body),
            Principal::default(),
            &mut sign(1),
        )
        .map_err(failed)?
        .ok_or("the writer framed no body")?;
    carried(&mut writer, &mut taker);
    let mut moved = vec![named("m", "title")];
    Stream::arrival("notes", "m", [7; 32], &mut moved);
    let arrival = writer
        .frame(&moved, Principal::default(), &mut sign(1))
        .map_err(failed)?
        .ok_or("the writer framed no arrival")?;
    let opened = remote::link::room::Epoch {
        author: arrival.header.author,
        turn: arrival.header.turn,
        digest: arrival.header.digest,
    };
    carried(&mut writer, &mut taker);
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope(), author(1), arrival.header.turn);
    taker
        .land(&[(
            "notes",
            "m",
            &[(String::new(), marks, title.to_vec(), Some(opened))],
        )])
        .map(drop)
        .map_err(failed)?;
    taker
        .land(&[(
            "notes",
            "m",
            &[("body".to_owned(), unmarked, [].to_vec(), Some(opened))],
        )])
        .map(drop)
        .map_err(failed)?;
    let edit = [named("m", "title"), body];
    writer
        .frame(&edit, Principal::default(), &mut sign(1))
        .map_err(failed)?
        .ok_or("the writer framed no edit")?;
    carried(&mut writer, &mut taker);
    let here = remote::link::room::Presence::Here(Some(opened));
    let before = (
        taker.presence("notes", "m").map_err(failed)?,
        world_shows(&mut taker, "m"),
    );
    drop(taker);
    drop(store);
    let store = open(&home).map_err(failed)?;
    let mut reopened = bodied(Arc::clone(&store), 2);
    drop(reopened.restore().map_err(failed)?);
    let after = (
        reopened.presence("notes", "m").map_err(failed)?,
        world_shows(&mut reopened, "m"),
    );
    let said = format!(
        "before the reopen the row stands {:?}, the edit shown {}; after it {:?}, shown {}",
        before.0, before.1, after.0, after.1
    );
    if before != (here, true) || after != (here, true) {
        return Err(format!("{said} (the arrival's epoch and shown expected)"));
    }
    Ok(said)
}

/// The departures one presence of `m` visits at account 2, with `k` undecided arrivals and `k`
/// undecided departures of it.
fn stands_at(k: u8) -> Result<u64, String> {
    let (mut writer, mut taker) = (end(1, 2), end(2, 2));
    drop(
        writer
            .linked(1, &key(2))
            .map_err(|error| error.to_string())?,
    );
    drop(
        taker
            .linked(2, &key(1))
            .map_err(|error| error.to_string())?,
    );
    carried(&mut writer, &mut taker);
    for at in 0..k {
        let mut moved = vec![named("m", "title")];
        Stream::arrival("notes", "m", [at; 32], &mut moved);
        writer
            .frame(&moved, Principal::default(), &mut sign(1))
            .map_err(|error| error.to_string())?
            .ok_or("the writer framed no arrival")?;
        let departure = Named {
            field: String::new(),
            motion: Motion::Depart,
            ..named("m", "")
        };
        writer
            .frame(&[departure], Principal::default(), &mut sign(1))
            .map_err(|error| error.to_string())?
            .ok_or("the writer framed no departure")?;
        carried(&mut writer, &mut taker);
    }
    remote::link::room::STOOD.store(0, std::sync::atomic::Ordering::Relaxed);
    let presence = writer
        .presence("notes", "m")
        .map_err(|error| error.to_string())?;
    let visited = remote::link::room::STOOD.load(std::sync::atomic::Ordering::Relaxed);
    if presence != remote::link::room::Presence::HeldOut {
        return Err(format!(
            "{k} arrivals of m stand {presence:?} (held out expected)"
        ));
    }
    Ok(visited)
}

/// docs/spec/sync/peers.yaml, Departed: see the module's `stands`.
fn stands() -> Result<String, String> {
    let small = stands_at(10)?;
    let large = stands_at(100)?;
    let said = format!(
        "departures a presence visits {small} -> {large} at 10 -> 100 undecided arrivals and departures of one row"
    );
    if large > small.max(1) * 2 {
        return Err(said);
    }
    Ok(said)
}

fn departure(row: &str) -> Named {
    Named {
        field: String::new(),
        motion: Motion::Depart,
        ..named(row, "")
    }
}

/// See the module's `judged`.
fn judged_at(n: u32) -> Result<(u64, bool), String> {
    use std::sync::atomic::Ordering;
    let (mut writer, mut taker) = (end(1, 2), end(2, 2));
    for at in 0..n {
        writer
            .frame(
                &[departure(&format!("m{at}"))],
                Principal::default(),
                &mut sign(1),
            )
            .map_err(|error| error.to_string())?
            .ok_or("the writer framed no departure")?;
    }
    if !writer.lost().map_err(|error| error.to_string())?.is_empty() {
        return Err(format!("{n} departures no one beat are lost"));
    }
    let beaten = writer
        .frame(&[departure("m")], Principal::default(), &mut sign(1))
        .map_err(|error| error.to_string())?
        .ok_or("the writer framed no departure")?
        .header
        .digest;
    remote::link::room::JUDGED.store(0, Ordering::Relaxed);
    let unbeaten = writer.lost().map_err(|error| error.to_string())?;
    let visited = remote::link::room::JUDGED.load(Ordering::Relaxed);
    if !unbeaten.is_empty() {
        return Err(format!("a departure no one beat is lost at {n}"));
    }
    drop(
        writer
            .linked(1, &key(2))
            .map_err(|error| error.to_string())?,
    );
    drop(
        taker
            .linked(2, &key(1))
            .map_err(|error| error.to_string())?,
    );
    carried(&mut writer, &mut taker);
    taker
        .frame(&[departure("m")], Principal::default(), &mut sign(2))
        .map_err(|error| error.to_string())?
        .ok_or("the taker framed no departure")?;
    carried(&mut writer, &mut taker);
    Ok((
        visited,
        writer.lost().map_err(|error| error.to_string())? == [beaten],
    ))
}

/// docs/spec/sync/peers.yaml, Departed: see the module's `judged`.
fn judged() -> Result<String, String> {
    let (small, found) = judged_at(100)?;
    let (large, found_large) = judged_at(1_000)?;
    let said = format!(
        "frames and cells a turn's lost visits {small} -> {large} at 100 -> 1,000 own departures offline; the beaten departure found lost {found} -> {found_large}"
    );
    if large > small.max(1) * 2 || !found || !found_large {
        return Err(said);
    }
    Ok(said)
}

/// docs/spec/sync/peers.yaml, Departed: see the module's `unframed`.
fn unframed(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "unframed")?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let (mut push, mut written) = record(1, "title", "a");
    for image in push.after_images.iter_mut().chain(&mut written.images) {
        if let storage::push::Image::Value { table, row_id, .. } = image {
            "logs".clone_into(table);
            "l1".clone_into(row_id);
        }
    }
    let [points, scans, writes] = touched(&mut || {
        device
            .committed(&store, (&push, &written), [1; 16])
            .map_err(|error| error.to_string())
    })?;
    let said = format!(
        "a record writing a row of logs alone: {points} point reads, {scans} scans, {writes} writes in its framing"
    );
    if points + scans + writes > 0 {
        return Err(format!("{said} (none expected)"));
    }
    Ok(said)
}

/// What one keystroke on the room row `n1` cost at account 1's device, averaged over `n`: the
/// store keys its commit's framing read (point and scan) and wrote, and those its turn (the
/// render, the keep and the drain to account 2's end) read and wrote, and the room work of both.
fn typed_at(dir: &Path, n: u64) -> Result<[u64; 5], String> {
    let (store, mut device, mut peer) = device(dir, &format!("typed-{n}"))?;
    let x = bench_trace::fixture::minted("notes", 0);
    paged(&store, &x, teamed(), Vec::new())?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut costs = [0; 5];
    for counter in 1..=n {
        let (push, written) = record_at(&x, counter, "title", &format!("k{counter}"));
        let before = work();
        let [points, scans, writes] = touched(&mut || {
            device
                .committed(&store, (&push, &written), [1; 16])
                .map_err(|error| error.to_string())
        })?;
        let [turn_points, turn_scans, turn_writes] =
            touched(&mut || carry(&store, &mut device, &mut peer, &mut naming, &mut sent))?;
        costs[0] += points + scans;
        costs[1] += writes;
        costs[2] += turn_points + turn_scans;
        costs[3] += turn_writes;
        costs[4] += work() - before;
        device.settled(
            &store,
            Principal::replica(&[1; 16], counter),
            &push.mutation_id,
            false,
            &[],
        );
        if counter % 10 == 0 {
            let mut marks = sequence::room::Marks::default();
            marks.take(
                &scope(),
                author(1),
                u32::try_from(counter - 1).unwrap_or(u32::MAX),
            );
            let mut encoded = value::Writer::new();
            marks.encode(&mut encoded);
            let mut units = value::Writer::new();
            units.count(1);
            units.str("notes");
            units.str(&x);
            units.count(1);
            units.str("");
            units.bytes(&encoded.finish());
            units.bytes(&[0]);
            units.count(0);
            units.bool(false);
            device
                .land(&store, &units.finish())
                .map_err(|error| error.to_string())?;
            carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
        }
    }
    Ok(costs.map(|cost| cost / n.max(1)))
}

/// docs/spec/sync/peers.yaml, Ranked, Released: see the module's `typed`.
fn typed(dir: &Path) -> Result<String, String> {
    let small = typed_at(dir, 100)?;
    let large = typed_at(dir, 1_000)?;
    let names = [
        "store keys the framing read",
        "store writes the framing",
        "store keys the turn read",
        "store writes the turn",
        "room work",
    ];
    let said = names
        .iter()
        .zip(small.iter().zip(&large))
        .map(|(name, (small, large))| format!("{name} {small} -> {large}"))
        .collect::<Vec<_>>()
        .join(", ");
    let flat = small
        .iter()
        .zip(&large)
        .all(|(small, large)| *large <= (*small).max(1) * 2);
    if !flat {
        return Err(format!("{said} a keystroke at 100 -> 1,000 keystrokes"));
    }
    Ok(format!("{said} a keystroke at 100 -> 1,000 keystrokes"))
}

/// Carries every message between account 1's end `writer` (link 1) and account 2's `taker`
/// (link 2) until neither sends more, the taker's own calls alone measured: the live bytes they
/// left.
fn carried(writer: &mut Stream, taker: &mut Stream) -> i64 {
    let mut live = 0;
    loop {
        let sends: Vec<Vec<u8>> = writer
            .effects()
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|out| match out {
                Out::Send { message, .. } => Some(message),
                _ => None,
            })
            .map(|message| writer.encode(&message))
            .collect();
        let (usage, back) = bench_trace::HEAP.measure(|| {
            for bytes in &sends {
                drop(taker.bytes(2, bytes).expect("room event"));
            }
            taker
                .effects()
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|out| match out {
                    Out::Send { message, .. } => Some(taker.encode(&message)),
                    _ => None,
                })
                .collect::<Vec<Vec<u8>>>()
        });
        live += usage.live;
        if sends.is_empty() && back.is_empty() {
            return live;
        }
        for bytes in back {
            drop(writer.bytes(1, &bytes).expect("room event"));
        }
    }
}

/// What the engine of `store` holds in memory: its memtables as made, its cached blocks, its
/// segments' tables, the values its memtables hold and their sorted runs' share, and the outbox's
/// index of the batches no fold has made durable (48 bytes a commit until the next fold), which
/// are the store's and not an end's.
fn engine(store: &EmbeddedStore) -> Result<i64, StorageError> {
    let held = store.maintenance().memory()?;
    let sum = [1, 2, 4, 5, 6]
        .iter()
        .filter_map(|at| held.get(*at))
        .fold(store.maintenance().batched(), |sum, bytes| {
            sum.saturating_add(*bytes)
        });
    Ok(i64::try_from(sum).unwrap_or(i64::MAX))
}

/// The live heap bytes account 2's end holds for `n` frames of history past 4 undecided frames
/// of account 1, each history frame on a row of its own, decided by its row's landing ten at a
/// time, each render's commit letting go what the room no longer holds, the store's own engine
/// counted apart; and its resident cells and units.
fn resident_at(dir: &Path, n: usize) -> Result<(i64, usize), String> {
    let home = dir.join(format!("rooms-resident-{n}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let (mut writer, mut taker) = (end(1, 2), end_on(Arc::clone(&store), 2, 2));
    drop(
        writer
            .linked(1, &key(2))
            .map_err(|error| error.to_string())?,
    );
    drop(
        taker
            .linked(2, &key(1))
            .map_err(|error| error.to_string())?,
    );
    carried(&mut writer, &mut taker);
    for at in 0..4 {
        writer
            .frame(
                &[named(&format!("u{at}"), "title")],
                Principal::default(),
                &mut sign(1),
            )
            .map_err(|error| error.to_string())?;
        carried(&mut writer, &mut taker);
    }
    let mut live = 0;
    for at in 0..n {
        writer
            .frame(
                &[named(&format!("r{at}"), "title")],
                Principal::default(),
                &mut sign(1),
            )
            .map_err(|error| error.to_string())?;
        let held = engine(&store).map_err(|error| error.to_string())?;
        live += carried(&mut writer, &mut taker)
            - (engine(&store).map_err(|error| error.to_string())? - held);
        if at % 10 == 9 {
            let held = engine(&store).map_err(|error| error.to_string())?;
            let (usage, kept) = bench_trace::HEAP.measure(|| {
                for row in at - 9..=at {
                    let mut marks = sequence::room::Marks::default();
                    marks.take(
                        &scope(),
                        author(1),
                        u32::try_from(row + 5).unwrap_or(u32::MAX),
                    );
                    drop(
                        taker
                            .land(&[(
                                "notes",
                                &format!("r{row}"),
                                &[(
                                    String::new(),
                                    marks,
                                    [("title".to_owned(), None)].to_vec(),
                                    None,
                                )],
                            )])
                            .expect("room event"),
                    );
                }
                drop(taker.shown(&std::collections::BTreeSet::new(), &|_, _| false)?);
                Ok::<(), StorageError>(())
            });
            kept.map_err(|error| error.to_string())?;
            let grown = engine(&store).map_err(|error| error.to_string())? - held;
            live += usage.live - grown;
        }
    }
    let undecided = (0..4).all(|at| world_shows(&mut taker, &format!("u{at}")));
    if !undecided {
        return Err(format!(
            "{n} frames of history: an undecided row shows no more"
        ));
    }
    Ok((live, taker.names()))
}

/// The live heap bytes account 2's end holds for `n` undecided one-field frames of account 1,
/// each on a row of its own, past the 4 frames that first name the cells' table and field; and of
/// them, the store engine's (its memtable: the frame records and names written) and each part of
/// the room's order ([`storage::room::Room::footprint`], estimated), each grown over those `n`.
fn undecided_at(n: usize) -> (i64, i64, Vec<(&'static str, i64)>) {
    let store = memory();
    let (mut writer, mut taker) = (end(1, 2), end_on(Arc::clone(&store), 2, 2));
    drop(writer.linked(1, &key(2)).expect("room event"));
    drop(taker.linked(2, &key(1)).expect("room event"));
    carried(&mut writer, &mut taker);
    let mut live = 0;
    let mut before = (0, Vec::new());
    for at in 0..n.saturating_add(4) {
        if at == 4 {
            before = (
                engine(&store).unwrap_or_default(),
                taker
                    .room(storage::room::Room::footprint)
                    .unwrap_or_default(),
            );
        }
        writer
            .frame(
                &[named(&format!("u{at}"), "title")],
                Principal::default(),
                &mut sign(1),
            )
            .expect("frame room write");
        let grown = carried(&mut writer, &mut taker);
        if at >= 4 {
            live += grown;
        }
    }
    let engine = engine(&store).unwrap_or_default() - before.0;
    let parts = taker
        .room(storage::room::Room::footprint)
        .unwrap_or_default()
        .into_iter()
        .map(|(part, bytes)| {
            let held = before
                .1
                .iter()
                .find(|(at, _)| *at == part)
                .map_or(0, |(_, bytes)| *bytes);
            (
                part,
                i64::try_from(bytes).unwrap_or(i64::MAX) - i64::try_from(held).unwrap_or(0),
            )
        })
        .collect();
    (live, engine, parts)
}

/// docs/spec/sync/peers.yaml, Ranked, Forked: what a room holds grows with its undecided frames,
/// never its history: account 2's live bytes and resident cell names for 100 and 1,000 decided
/// frames of history on rows of their own beside 4 undecided ones are within twice.
fn resident(dir: &Path) -> Result<String, String> {
    let (small, small_names) = resident_at(dir, 100)?;
    let (large, large_names) = resident_at(dir, 1_000)?;
    let (undecided, engine, parts) = undecided_at(100);
    let order: i64 = parts.iter().map(|(_, bytes)| bytes).sum();
    let parts: Vec<String> = parts
        .iter()
        .filter(|(_, bytes)| *bytes != 0)
        .map(|(part, bytes)| format!("{part} {}", bytes / 100))
        .collect();
    let said = format!(
        "live bytes the history left {small} -> {large}, cell and unit names held {small_names} -> {large_names}, at 100 -> 1,000 decided frames beside 4 undecided; {} B resident an undecided one-field frame: store engine {}, order {} (estimated: {}), the rest {}",
        undecided / 100,
        engine / 100,
        order / 100,
        parts.join(", "),
        (undecided - engine - order) / 100
    );
    if large > small.max(4_096) * 2 || large_names > small_names.max(1) * 2 {
        return Err(said);
    }
    Ok(said)
}

/// What [`moved_at`] counted at account 2's end: the live heap bytes the history left, the
/// moves and decided records it holds resident, its cell and unit names, the store's decided
/// records read to stand the first moved row again, and whether that row stands in the epoch
/// its arrival opened.
struct Moved {
    live: i64,
    moves: usize,
    names: usize,
    read: u64,
    stands: bool,
}

/// Account 1 moves 4 rows into the room left undecided, then `n` rows more, each an arrival of a
/// row of its own (its row's id and its title), each decided by its row's landing ten at a time,
/// and each batch's render at account 2 letting go what it no longer holds; the store's own writes
/// (its memtable), each take's frame record among them, are counted apart from the end's live
/// bytes, for the records are the store's.
fn moved_at(dir: &Path, n: usize) -> Result<Moved, String> {
    let failed = |error: StorageError| error.to_string();
    let home = dir.join(format!("rooms-moved-{n}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(failed)?;
    let (mut writer, mut taker) = (end(1, 2), end_on(Arc::clone(&store), 2, 2));
    drop(writer.linked(1, &key(2)).map_err(failed)?);
    drop(taker.linked(2, &key(1)).map_err(failed)?);
    carried(&mut writer, &mut taker);
    let arrival = |row: &str| {
        let mut moved = vec![named(row, "title")];
        Stream::arrival("notes", row, [7; 32], &mut moved);
        moved
    };
    for at in 0..4 {
        writer
            .frame(
                &arrival(&format!("u{at}")),
                Principal::default(),
                &mut sign(1),
            )
            .map_err(failed)?;
        carried(&mut writer, &mut taker);
    }
    let mut live = 0;
    let mut epochs = Vec::with_capacity(n);
    for at in 0..n {
        let framed = writer
            .frame(
                &arrival(&format!("r{at}")),
                Principal::default(),
                &mut sign(1),
            )
            .map_err(failed)?
            .ok_or("the writer framed no arrival")?;
        epochs.push(remote::link::room::Epoch {
            author: framed.header.author,
            turn: framed.header.turn,
            digest: framed.header.digest,
        });
        let held = engine(&store).map_err(failed)?;
        live += carried(&mut writer, &mut taker) - (engine(&store).map_err(failed)? - held);
        if at % 10 == 9 {
            let held = engine(&store).map_err(failed)?;
            let (usage, kept) = bench_trace::HEAP.measure(|| {
                for row in at - 9..=at {
                    let id = format!("r{row}");
                    let mut marks = sequence::room::Marks::default();
                    marks.take(
                        &scope(),
                        author(1),
                        u32::try_from(row + 5).unwrap_or(u32::MAX),
                    );
                    let epoch = epochs.get(row).copied();
                    drop(
                        taker
                            .land(&[(
                                "notes",
                                &id,
                                &[(
                                    String::new(),
                                    marks,
                                    [("title".to_owned(), None)].to_vec(),
                                    epoch,
                                )],
                            )])
                            .expect("room event"),
                    );
                }
                drop(taker.shown(&std::collections::BTreeSet::new(), &|_, _| false)?);
                Ok::<(), StorageError>(())
            });
            kept.map_err(failed)?;
            let grown = engine(&store).map_err(failed)? - held;
            live += usage.live - grown;
        }
    }
    let undecided = (0..4).all(|at| world_shows(&mut writer, &format!("u{at}")));
    let unverified = (0..4).any(|at| world_shows(&mut taker, &format!("u{at}")));
    if !undecided || unverified {
        return Err(format!(
            "{n} moved rows: its mover shows its undecided arrivals {undecided}, the co-member before their landing {unverified}"
        ));
    }
    let (moves, names) = (taker.moves(), taker.names());
    let landings = taker.counts.landings;
    let presence = taker.presence("notes", "r0").map_err(failed)?;
    let read = taker.counts.landings - landings;
    let stands = matches!(
        presence,
        remote::link::room::Presence::Here(Some(epoch)) if epoch.author == author(1)
    );
    Ok(Moved {
        live,
        moves,
        names,
        read,
        stands,
    })
}

/// docs/spec/sync/peers.yaml, Departed: what a room holds of its moves grows with its undecided
/// ones, never with the rows it ever moved: account 2's live bytes, resident moves and decided
/// records, and cell names, for 100 and 1,000 rows moved in and decided beside 4 undecided
/// arrivals, are within twice; a decided row read back from its landing stands in the epoch the
/// answer states, its arrival's.
fn moved(dir: &Path) -> Result<String, String> {
    let small = moved_at(dir, 100)?;
    let large = moved_at(dir, 1_000)?;
    let said = format!(
        "live bytes the moves left {} -> {}, moves and records resident {} -> {}, cell and unit names {} -> {}, at 100 -> 1,000 rows moved in and decided beside 4 undecided; a decided row read back in {} -> {} record(s), standing in its arrival's epoch: {} -> {}",
        small.live,
        large.live,
        small.moves,
        large.moves,
        small.names,
        large.names,
        small.read,
        large.read,
        small.stands,
        large.stands
    );
    if large.live > small.live.max(4_096) * 2
        || large.moves > small.moves.max(1) * 2
        || large.names > small.names.max(1) * 2
        || !small.stands
        || !large.stands
    {
        return Err(said);
    }
    Ok(said)
}

/// A store whose schema holds `teams` and `notes`, as the core's render writes them.
fn tabled(dir: &Path) -> Result<Arc<EmbeddedStore>, String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let path = dir.join("store").to_string_lossy().into_owned();
    let inputs = Inputs::open(&path).map_err(|error| error.to_string())?;
    let store = EmbeddedStore::open(
        &path,
        "selector",
        "identity",
        inputs.entropy,
        KEY,
        inputs.now,
    )
    .map_err(|error| error.to_string())?;
    let table = |name: &str| {
        let noted = name == "notes";
        let counted = noted.then(|| storage::MergeFieldDef {
            field: "count".to_owned(),
            kind: storage::MergeFieldKind::Count,
            optional: true,
            validator: None,
            shape: None,
            member: None,
        });
        let column = |field: &str| storage::ColumnDef {
            name: field.to_owned(),
            field: Some(field.to_owned()),
        };
        let index = |field: &str| storage::IndexDef {
            name: format!("by_{field}"),
            fields: vec![field.to_owned()],
            columns: None,
        };
        let (columns, indexes) = if noted {
            (
                vec![column("team"), column("owner")],
                vec![index("team"), index("owner")],
            )
        } else {
            (Vec::new(), Vec::new())
        };
        std::sync::Arc::new(storage::TableDef {
            name: name.to_owned(),
            placement: storage::TablePlacement::Replicated,
            columns,
            merge_fields: counted.into_iter().collect(),
            document: None,
            indexes,
            search_indexes: Vec::new(),
        })
    };
    store
        .migration()
        .prepare(&storage::StoreSchema {
            hash: "0".repeat(64),
            tables: vec![
                table("teams"),
                table("notes"),
                table("marks"),
                table("logs"),
            ],
        })
        .map_err(|error| error.to_string())?;
    Ok(Arc::new(store))
}

/// The row `id` of `notes` landed as one page answers it, `fields` its value, and switched back
/// to show its room's frames, as a device offline since renders it.
fn paged(
    store: &EmbeddedStore,
    id: &str,
    fields: value::Object,
    landed: storage::room::LandedUnits,
) -> Result<(), String> {
    paged_in(store, "notes", id, fields, landed)
}

/// `paged`, row `id` of `table`.
fn paged_in(
    store: &EmbeddedStore,
    table: &str,
    id: &str,
    fields: value::Object,
    landed: storage::room::LandedUnits,
) -> Result<(), String> {
    let mut fields = fields;
    fields.insert("_creationTime", value::Value::Float64(1.0));
    let row = value::Shared::from(&value::Value::Object(fields));
    store
        .remote()
        .page()
        .write(storage::RemotePageWrite {
            withheld: Vec::new(),
            subscription: "s1".to_owned(),
            members: storage::Membership::Whole(vec![storage::RemoteMember {
                table: table.to_owned(),
                server_document_id: id.to_owned(),
            }]),
            projections: vec![storage::AuthoritativeRow {
                table: table.to_owned(),
                local_document_id: None,
                server_document_id: id.to_owned(),
                plain_hash: format!("{:064x}", 1),
                row: Some(row),
                logical_clock: Some(1),
                received_time: 1,
            }],
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed,
        })
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// Row `id`'s `field` of `notes` as a query reads it.
fn field(store: &EmbeddedStore, id: &str, field: &str) -> String {
    field_in(store, "notes", id, field)
}

/// Row `id`'s `field` of `table` as a query reads it.
fn field_in(store: &EmbeddedStore, table: &str, id: &str, field: &str) -> String {
    match store.doc().image(table, id) {
        Ok(Some(value::Value::Object(fields))) => format!("{:?}", fields.get(field)),
        Ok(_) => "no row".to_owned(),
        Err(error) => format!("error {error}"),
    }
}

/// The room's audience, its root and account 1's seat among two accounts.
fn seat() -> ((String, String), [u8; 32], Author, Vec<Member>) {
    (
        ("teams".to_owned(), NAME.to_owned()),
        RING,
        author(1),
        members(2),
    )
}

/// See the module's `evicted`: `removal` decides account 2's write by its `Remove`, else by a
/// landing; `rendered` renders before the turn's end keeps the room (the control).
fn evicted_at(dir: &Path, removal: bool, rendered: bool) -> Result<(String, bool), String> {
    let home = dir.join(format!("rooms-evicted-{removal}-{rendered}"));
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let landed = value::Object::from([
        ("team".to_owned(), value::Value::String(NAME.to_owned())),
        ("title".to_owned(), value::Value::String("orig".to_owned())),
    ]);
    paged(&store, &x, landed, Vec::new())?;
    store
        .rooms()
        .landed("notes", &x, false)
        .map_err(|error| error.to_string())?;
    let mut device = opened(&store, members(2))?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut title = named(&x, "title");
    title.value = Some(value::Value::String("p".to_owned()));
    peer.frame(
        &[title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let failed = |error: StorageError| error.to_string();
    device.show(&store, false).map_err(failed)?;
    let shown = field(&store, &x, "title");
    if removal {
        device
            .seated(&store, seat(), (&key(1), &[1; 32]), vec![root(2)])
            .map_err(failed)?;
    } else {
        let mut marks = sequence::room::Marks::default();
        marks.take(&scope(), author(2), 0);
        let mut encoded = value::Writer::new();
        marks.encode(&mut encoded);
        let mut units = value::Writer::new();
        units.count(1);
        units.str("notes");
        units.str(&x);
        units.count(1);
        units.str("");
        units.bytes(&encoded.finish());
        units.bytes(&[0]);
        units.count(0);
        units.bool(false);
        device.land(&store, &units.finish()).map_err(failed)?;
    }
    if rendered {
        device.show(&store, false).map_err(failed)?;
    }
    device
        .turn(&store, kernel::Reach::Open(None))
        .map_err(failed)?;
    let owed = rendered || device.owes();
    device.show(&store, false).map_err(failed)?;
    let after = field(&store, &x, "title");
    let said = format!(
        "{} {}: shown {shown}, a render owed at the turn's end {owed}, then {after}",
        if removal { "Remove" } else { "landing" },
        if rendered {
            "rendered first"
        } else {
            "kept first"
        }
    );
    Ok((said, owed && after == "Some(String(\"orig\"))"))
}

fn evicted(dir: &Path) -> Result<String, String> {
    let mut said = Vec::new();
    let mut green = true;
    for removal in [false, true] {
        for rendered in [true, false] {
            let (row, held) = evicted_at(dir, removal, rendered)?;
            said.push(row);
            green &= held;
        }
    }
    let said = said.join("; ");
    if green { Ok(said) } else { Err(said) }
}

/// See the module's `unseated`: `kept` lands the marks with the page, else the page lands none
/// (the control).
fn unseated_at(dir: &Path, kept: bool) -> Result<(String, bool), String> {
    let home = dir.join(format!("rooms-unseated-{kept}"));
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope(), author(2), 0);
    let landing = storage::room::UnitLanded {
        ts: Some(1),
        marks,
        cells: Vec::new(),
        minted: Vec::new(),
        epoch: None,
    };
    let landed = if kept {
        vec![(
            "notes".to_owned(),
            x.clone(),
            vec![(String::new(), landing)],
        )]
    } else {
        Vec::new()
    };
    paged(
        &store,
        &x,
        value::Object::from([
            ("team".to_owned(), value::Value::String(NAME.to_owned())),
            ("title".to_owned(), value::Value::String("orig".to_owned())),
        ]),
        landed,
    )?;
    let mut device = opened(&store, members(2))?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut title = named(&x, "title");
    title.value = Some(value::Value::String("p".to_owned()));
    peer.frame(
        &[title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    device
        .show(&store, false)
        .map_err(|error| error.to_string())?;
    let shown = field(&store, &x, "title");
    let expected = if kept { "orig" } else { "p" };
    let said = format!(
        "{}: account 2's write seated later shows {shown}",
        if kept {
            "landed unseated"
        } else {
            "no landing"
        }
    );
    Ok((said, shown == format!("Some(String(\"{expected}\"))")))
}

fn unseated(dir: &Path) -> Result<String, String> {
    let (landed, held) = unseated_at(dir, true)?;
    let (control, controlled) = unseated_at(dir, false)?;
    let said = format!("{landed}; {control}");
    if held && controlled {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/sync/peers.yaml, Placed: account 2's frame inserting a row no answer of the
/// deployment holds places at account 1 under account 2's minted id and shows at once, interim
/// while the deployment's resolve of the id is outstanding.
fn inserted(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-inserted");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let mut device = opened(&store, members(2))?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut row = named(&x, "");
    row.value = Some(value::Value::Object(value::Object::from([
        ("team".to_owned(), value::Value::String(NAME.to_owned())),
        ("title".to_owned(), value::Value::String("p".to_owned())),
    ])));
    let mut title = named(&x, "title");
    title.value = Some(value::Value::String("p".to_owned()));
    peer.frame(
        &[row, title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let moved = device
        .show(&store, false)
        .map_err(|error| error.to_string())?;
    let shown = field(&store, &x, "title");
    let said = format!(
        "account 2's insert, unanswered: rows moved {}, title {shown}",
        moved.len()
    );
    if shown == "Some(String(\"p\"))" {
        Ok(said)
    } else {
        Err(said)
    }
}

/// See the module's `refiled`: the title account 2's frame naming row `h` leaves, `h` the hosted
/// id this device's own insert of `x` settled to where `own` (the row stays filed under `x`), else
/// the id a page landed the row under (the control).
fn refiled_at(dir: &Path, own: bool) -> Result<String, String> {
    let home = dir.join(format!("rooms-refiled-{own}"));
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let h = bench_trace::fixture::convex_id(0);
    let fields = value::Object::from([
        ("team".to_owned(), value::Value::String(NAME.to_owned())),
        ("title".to_owned(), value::Value::String("orig".to_owned())),
    ]);
    let under = if own {
        settled(&store, &x, &h, fields)?;
        x
    } else {
        paged(&store, &h, fields, Vec::new())?;
        h.clone()
    };
    let mut device = opened(&store, members(2))?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut title = named(&h, "title");
    title.value = Some(value::Value::String("p".to_owned()));
    peer.frame(
        &[title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let moved = device
        .show(&store, false)
        .map_err(|error| error.to_string())?;
    let shown = field(&store, &under, "title");
    Ok(format!(
        "{}: rows moved {}, title {shown}",
        if own {
            "this device's insert settled to h"
        } else {
            "the row landed under h"
        },
        moved.len()
    ))
}

/// This device inserts row `x` with `fields` and the deployment settles the insert to `h`.
fn settled(store: &EmbeddedStore, x: &str, h: &str, fields: value::Object) -> Result<(), String> {
    let failed = |error: StorageError| error.to_string();
    store
        .run()
        .start(storage::RunStart {
            device: false,
            args: Some(value::Value::Object(value::Object::new())),
            call: None,
            push: Some(storage::RunPush {
                mutation_id: "m1".to_owned(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed: None,
                declared: Vec::new(),
            }),
        })
        .map_err(failed)?;
    store
        .run()
        .write(
            &storage::RunWrite::Insert {
                table: "notes".to_owned(),
                id: x.to_owned(),
                root: true,
            },
            storage::RunRoom {
                read: usize::MAX,
                written: usize::MAX,
            },
            &value::Value::Object(fields.clone()).encode(),
        )
        .map_err(failed)?;
    let finished = store
        .run()
        .finish(storage::RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: storage::RunEffects::default(),
            changes: false,
        })
        .map_err(failed)?;
    let mut landed = fields;
    landed.insert("_creationTime", value::Value::Float64(1.0));
    store
        .remote()
        .settlement()
        .write(&storage::RemoteSettlementWrite {
            rows: None,
            mutation_id: "m1",
            expected_commit_seq: finished.commit_seq,
            now_ms: 1,
            outcome: storage::RemoteSettlementOutcome::Applied {
                ids: vec![storage::RemoteIdMap {
                    table: "notes".to_owned(),
                    server_document_id: h.to_owned(),
                    local_document_id: x.to_owned(),
                }],
                dropped: Vec::new(),
                schedules: Vec::new(),
                projections: vec![storage::AuthoritativeRow {
                    table: "notes".to_owned(),
                    local_document_id: Some(x.to_owned()),
                    server_document_id: h.to_owned(),
                    plain_hash: format!("{:064x}", 1),
                    row: Some(value::Shared::from(&value::Value::Object(landed))),
                    logical_clock: Some(2),
                    received_time: 1,
                }],
                revisions: Arc::from(Vec::new()),
                committed_at: Some(2),
            },
            observed: None,
        })
        .map_err(failed)?;
    Ok(())
}

/// docs/spec/sync/peers.yaml, Placed; docs/spec/storage/ids.md, First, Reached: a co-member's
/// frame names a row by its hosted id, under which this device never filed it.
fn refiled(dir: &Path) -> Result<String, String> {
    let own = refiled_at(dir, true)?;
    let landed = refiled_at(dir, false)?;
    let said = format!("{own}; {landed}");
    let shown = "title Some(String(\"p\"))";
    if own.ends_with(shown) && landed.ends_with(shown) {
        Ok(said)
    } else {
        Err(said)
    }
}

/// Account 1's device and account 2's end in one room over a store, with the transmit state
/// their carry keeps between turns.
struct Pair {
    device: kernel::Rooms,
    peer: Stream,
    naming: bool,
    sent: Vec<u8>,
}

impl Pair {
    fn open(store: &Arc<EmbeddedStore>) -> Result<Self, String> {
        let mut device = opened(store, members(2))?;
        device.user(root(2), "user 2");
        let mut peer = end(2, 2);
        joined(store, &mut device, &mut peer)?;
        let mut pairing = Self {
            device,
            peer,
            naming: true,
            sent: Vec::new(),
        };
        pairing.carry(store)?;
        Ok(pairing)
    }

    fn carry(&mut self, store: &EmbeddedStore) -> Result<(), String> {
        carry(
            store,
            &mut self.device,
            &mut self.peer,
            &mut self.naming,
            &mut self.sent,
        )
    }

    fn show(&mut self, store: &EmbeddedStore, online: bool) -> Result<(), String> {
        self.device
            .show(store, online)
            .map(drop)
            .map_err(|error| error.to_string())
    }

    /// Account 2's frame `counter` inserting `m` under `_creationTime` 7 with `title` "p", its
    /// `note` unset and its `count` summed by 3, and inserting `other`, whose `ref` names `m`;
    /// carried to the device, which places both rows.
    fn placing(
        &mut self,
        store: &EmbeddedStore,
        (m, other): (&str, &str),
        counter: u64,
    ) -> Result<sequence::room::Reference, String> {
        self.placing_in(store, (m, other), None, counter)
    }

    /// `placing`, both rows' `owner` naming `owner` when given.
    fn placing_in(
        &mut self,
        store: &EmbeddedStore,
        (m, other): (&str, &str),
        owner: Option<&str>,
        counter: u64,
    ) -> Result<sequence::room::Reference, String> {
        let reference = self.framing((m, other), owner, counter)?;
        self.carry(store)?;
        Ok(reference)
    }

    /// `placing_in`'s frame, signed by account 2 and not yet carried to the device.
    fn framing(
        &mut self,
        (m, other): (&str, &str),
        owner: Option<&str>,
        counter: u64,
    ) -> Result<sequence::room::Reference, String> {
        let owning = |mut object: value::Object| {
            if let Some(owner) = owner {
                object.insert("owner", value::Value::String(owner.to_owned()));
            }
            value::Value::Object(object)
        };
        let mut row = named(m, "");
        row.value = Some(owning(value::Object::from([
            ("_creationTime".to_owned(), value::Value::Float64(7.0)),
            ("team".to_owned(), value::Value::String(NAME.to_owned())),
            ("title".to_owned(), value::Value::String("p".to_owned())),
        ])));
        let mut title = named(m, "title");
        title.value = Some(value::Value::String("p".to_owned()));
        let note = named(m, "note");
        let mut count = named(m, "count");
        count.effect = Effect::Sum(3);
        let mut referring = named(other, "");
        referring.value = Some(owning(value::Object::from([
            ("_creationTime".to_owned(), value::Value::Float64(8.0)),
            ("team".to_owned(), value::Value::String(NAME.to_owned())),
            ("ref".to_owned(), value::Value::String(m.to_owned())),
        ])));
        let mut writes = vec![row, title, note, count, referring];
        if let Some(owner) = owner {
            for id in [m, other] {
                let mut cell = named(id, "owner");
                cell.value = Some(value::Value::String(owner.to_owned()));
                writes.push(cell);
            }
        }
        let frame = self
            .peer
            .frame(
                &writes,
                Principal {
                    writer: [0xcd; 17],
                    counter,
                },
                &mut sign(2),
            )
            .map_err(|error| error.to_string())?
            .ok_or("the peer framed nothing")?;
        Ok(frame.header.reference())
    }

    /// Account 2's frame `counter` settled accepted with the pairs `mapped`; the pairs its
    /// values named are carried to the device.
    fn pairing(
        &mut self,
        store: &EmbeddedStore,
        counter: u64,
        mapped: &[remote::link::room::Place],
    ) -> Result<(), String> {
        let signer = seed(2).ok_or("no seed")?;
        drop(
            self.peer
                .paired(
                    Principal {
                        writer: [0xcd; 17],
                        counter,
                    },
                    mapped,
                    &mut |statement| signer.said(statement),
                )
                .map_err(|error| error.to_string())?,
        );
        self.carry(store)
    }

    /// Account 2 rejects its frame `counter`; carried to the device.
    fn rejecting(&mut self, store: &EmbeddedStore, counter: u64) -> Result<(), String> {
        let signer = seed(2).ok_or("no seed")?;
        drop(
            self.peer
                .rejected(
                    Principal {
                        writer: [0xcd; 17],
                        counter,
                    },
                    &mut |statement| signer.said(statement),
                )
                .map_err(|error| error.to_string())?,
        );
        self.carry(store)
    }
}

/// The page's base of row `h`: `title` "orig", `note` "n" and `count` 2.
fn based() -> value::Object {
    value::Object::from([
        ("team".to_owned(), value::Value::String(NAME.to_owned())),
        ("title".to_owned(), value::Value::String("orig".to_owned())),
        ("note".to_owned(), value::Value::String("n".to_owned())),
        ("count".to_owned(), value::Value::Int64(2)),
    ])
}

/// `based`, its `owner` naming `owner`.
fn owned(owner: &str) -> value::Object {
    let mut base = based();
    base.insert("owner", value::Value::String(owner.to_owned()));
    base
}

/// The page's unit landing of row `h` naming `source` as its `title` cell's source: as the page
/// write holds it, and as the wire lands it on the device.
fn sourced(h: &str, source: sequence::room::Reference) -> (storage::room::LandedUnits, Vec<u8>) {
    sourced_in("notes", h, source)
}

/// `sourced`, row `h` of `table`.
fn sourced_in(
    table: &str,
    h: &str,
    source: sequence::room::Reference,
) -> (storage::room::LandedUnits, Vec<u8>) {
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope(), source.author, source.turn);
    let landed = vec![(
        table.to_owned(),
        h.to_owned(),
        vec![(
            String::new(),
            storage::room::UnitLanded {
                ts: Some(2),
                marks: marks.clone(),
                cells: vec![("title".to_owned(), Some((source, 0)))],
                minted: Vec::new(),
                epoch: None,
            },
        )],
    )];
    let mut encoded = value::Writer::new();
    marks.encode(&mut encoded);
    let mut sources = value::Writer::new();
    sources.count(1);
    source.encode(&mut sources);
    let mut units = value::Writer::new();
    units.count(1);
    units.str(table);
    units.str(h);
    units.count(1);
    units.str("");
    units.bytes(&encoded.finish());
    units.bytes(&sources.finish());
    units.count(1);
    units.str("title");
    units.u32(0);
    units.bool(false);
    (landed, units.finish())
}

/// Row `id`'s fields of `notes` the pair's cases read.
fn rowed(store: &EmbeddedStore, id: &str) -> String {
    format!(
        "title {} note {} count {} created {}",
        field(store, id, "title"),
        field(store, id, "note"),
        field(store, id, "count"),
        field(store, id, "_creationTime")
    )
}

/// The id row `id` of `notes` resolves to, as a read names it.
fn resolved(store: &EmbeddedStore, id: &str) -> String {
    resolved_in(store, "notes", id)
}

/// The id row `id` of `table` resolves to, as a read names it.
fn resolved_in(store: &EmbeddedStore, table: &str, id: &str) -> String {
    let Some(row) = value::RowId::decode(id) else {
        return "no row id".to_owned();
    };
    match store.id().resolve(table, row) {
        Ok(locus @ storage::Locus::Hosted { .. }) => format!("hosted {}", locus.id()),
        Ok(storage::Locus::Minted { id, .. }) => format!("minted {id}"),
        Ok(_) => "unbound".to_owned(),
        Err(error) => format!("error {error}"),
    }
}

/// The rows of `notes` the index `by_team` finds under the room's team, as a query reads them.
fn by_team(store: &EmbeddedStore) -> String {
    indexed(store, "by_team", NAME)
}

/// The rows of `notes` the index `index` finds under `value`, as a query reads them.
fn indexed(store: &EmbeddedStore, index: &str, value: &str) -> String {
    let found = store.doc().page().read(&storage::ReadSpec {
        table: "notes".to_owned(),
        index: Some(index.to_owned()),
        bounds: Some(vec![storage::Bound::Eq {
            value: storage::ColValue::Text(value.to_owned()),
        }]),
        order: storage::Order::Asc,
        page_size: Some(4),
        resume_after_key: None,
    });
    match found {
        Ok((rows, _)) => rows
            .iter()
            .map(|document| match document.id() {
                Ok(id) => id.into_owned(),
                Err(error) => format!("error {error}"),
            })
            .collect::<Vec<_>>()
            .join(" "),
        Err(error) => format!("error {error}"),
    }
}

const PLACED: &str = "title Some(String(\"p\")) note None count Some(Float64(3.0)) \
                      created Some(Float64(7.0))";
const FOLDED: &str = "title Some(String(\"p\")) note None count Some(Float64(5.0)) \
                      created Some(Float64(1.0))";
const LANDED: &str = "title Some(String(\"orig\")) note Some(String(\"n\")) \
                      count Some(Int64(2)) created Some(Float64(1.0))";

/// docs/spec/storage/ids.md, First, Reached; docs/spec/sync/pages.yaml, Echo: a page lands row
/// `h`, then account 2's frame inserts the same row under the id `m` its author minted, no pair
/// naming them yet; a later page naming that held frame as the source of `h`'s cells files the
/// pair with no resolve answer, and the landed row survives: the frame's writes stand over the
/// page's base on `h`, unset and summed alike, `m`'s document goes, either id reaches `h`, a row
/// naming `m` names `h`, the switch online shows the page's base and the frame's rejection
/// restores it.
fn paired(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-paired");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let m = bench_trace::fixture::minted("notes", 0);
    let other = bench_trace::fixture::minted("notes", 1);
    let h = bench_trace::fixture::convex_id(0);
    paged(&store, &h, based(), Vec::new())?;
    let mut pairing = Pair::open(&store)?;
    let source = pairing.placing(&store, (&m, &other), 1)?;
    pairing.show(&store, false)?;
    let placed = rowed(&store, &m);
    let (landed, units) = sourced(&h, source);
    paged(&store, &h, based(), landed)?;
    pairing
        .device
        .land(&store, &units)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, false)?;
    let reached = store
        .id()
        .lineage("notes", value::RowId::decode(&h).ok_or("h is no row id")?)
        .map_err(|error| error.to_string())?;
    let folded = format!(
        "h {}; m {}; h reaches {}; m resolves {}; ref {}; by_team {}",
        rowed(&store, &h),
        rowed(&store, &m),
        if reached == m { "m" } else { "nothing" },
        resolved(&store, &m),
        field(&store, &other, "ref"),
        by_team(&store),
    );
    pairing
        .device
        .landed(&store, "notes", &h)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, true)?;
    let online = rowed(&store, &h);
    pairing.show(&store, false)?;
    pairing.rejecting(&store, 1)?;
    pairing.show(&store, false)?;
    let rejected = rowed(&store, &h);
    let said =
        format!("placed: m {placed}; paired: {folded}; online: h {online}; rejected: h {rejected}");
    let gone = "title no row note no row count no row created no row";
    let expected = format!(
        "placed: m {PLACED}; paired: h {FOLDED}; m {gone}; h reaches m; m resolves hosted {h}; \
         ref Some(String(\"{h}\")); by_team {h} {other}; online: h {LANDED}; rejected: h {LANDED}"
    );
    if said == expected {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/storage/ids.md, Carried; docs/spec/sync/peers.yaml, Released: account 2's frame
/// places rows `m` and `other` before any page lands them, their `owner` naming the minted id
/// `t` of a `teams` row the frame does not insert and no page places on this device; the pair of
/// `m` arrives by a resolve's answer, and the page lands `h`, the deployment's copy of `m`, its
/// `owner` the hosted id `ht`, onto `m`: online `m` shows that copy and `by_owner` under `ht`
/// finds it. Offline `m`'s `owner` reads `t` again, `t` resolves to no row and `by_owner` under
/// `ht` misses, the device's own answer, until account 2's accepted settlement sends the pair of
/// `t`, signed: then `m`'s and `other`'s `owner` and their index entries read `ht`, `t` resolves
/// to `ht`, and `by_owner` under `ht` finds both.
fn paired_carried(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-paired-carried");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let m = bench_trace::fixture::minted("notes", 0);
    let other = bench_trace::fixture::minted("notes", 1);
    let h = bench_trace::fixture::convex_id(0);
    let t = bench_trace::fixture::minted("teams", 0);
    let ht = bench_trace::fixture::numbered_id(10_002, 0);
    let mut pairing = Pair::open(&store)?;
    pairing.placing_in(&store, (&m, &other), Some(&t), 1)?;
    pairing.show(&store, false)?;
    let owners = |store: &EmbeddedStore| {
        format!(
            "m owner {}; other owner {}; by_owner ht {}; by_owner t {}; t resolves {}",
            field(store, &m, "owner"),
            field(store, &other, "owner"),
            indexed(store, "by_owner", &ht),
            indexed(store, "by_owner", &t),
            resolved_in(store, "teams", &t),
        )
    };
    let placed = owners(&store);
    store
        .id()
        .name(&[storage::RemoteIdMap {
            table: "notes".to_owned(),
            server_document_id: h.clone(),
            local_document_id: m.clone(),
        }])
        .map_err(|error| error.to_string())?;
    paged(&store, &h, owned(&ht), Vec::new())?;
    pairing
        .device
        .landed(&store, "notes", &h)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, true)?;
    let online = owners(&store);
    pairing.show(&store, false)?;
    let folded = owners(&store);
    pairing.pairing(&store, 1, &[("teams".to_owned(), t.clone(), ht.clone())])?;
    let carried = owners(&store);
    let said = format!("placed: {placed}; online: {online}; folded: {folded}; carried: {carried}");
    let unpaired = format!(
        "m owner Some(String(\"{t}\")); other owner Some(String(\"{t}\")); by_owner ht ; by_owner \
         t {m} {other}; t resolves unbound"
    );
    let expected = format!(
        "placed: {unpaired}; online: m owner Some(String(\"{ht}\")); other owner \
         Some(String(\"{t}\")); by_owner ht {m}; by_owner t {other}; t resolves unbound; folded: \
         {unpaired}; carried: m owner Some(String(\"{ht}\")); other owner Some(String(\"{ht}\")); \
         by_owner ht {m} {other}; by_owner t ; t resolves hosted {ht}"
    );
    if said == expected {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/storage/ids.md, First; docs/spec/sync/peers.yaml, Placed, Released: account 2's
/// frame places row `m` before any page lands it, and the pair arrives by a resolve's answer
/// before the page: the page lands onto the placed row, which shows the deployment's copy online
/// and the frame's writes over its base offline, `h` has no row, and the hosted id reaches `m`
/// through its mapping.
fn paired_first(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-paired-first");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let m = bench_trace::fixture::minted("notes", 0);
    let other = bench_trace::fixture::minted("notes", 1);
    let h = bench_trace::fixture::convex_id(0);
    let mut pairing = Pair::open(&store)?;
    pairing.placing(&store, (&m, &other), 1)?;
    pairing.show(&store, false)?;
    let placed = rowed(&store, &m);
    store
        .id()
        .name(&[storage::RemoteIdMap {
            table: "notes".to_owned(),
            server_document_id: h.clone(),
            local_document_id: m.clone(),
        }])
        .map_err(|error| error.to_string())?;
    paged(&store, &h, based(), Vec::new())?;
    pairing
        .device
        .landed(&store, "notes", &h)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, true)?;
    let online = rowed(&store, &m);
    pairing.show(&store, false)?;
    let said = format!(
        "placed: m {placed}; online: m {online}; offline: m {}; h {}; h resolves {}; ref {}",
        rowed(&store, &m),
        rowed(&store, &h),
        resolved(&store, &h),
        field(&store, &other, "ref"),
    );
    let expected = format!(
        "placed: m {PLACED}; online: m {LANDED}; offline: m {FOLDED}; h title no row note no row \
         count no row created no row; h resolves minted {m}; ref Some(String(\"{m}\"))"
    );
    if said == expected {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, First: a page lands `h` whose unit
/// names account 2's frame inserting the row under the id `m` its author minted, before the
/// frame reaches the device; the frame then arrives. The device holds the row once, under `h`,
/// the frame's writes over its base, and `m` reaches `h`.
fn paired_late(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-paired-late");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let m = bench_trace::fixture::minted("notes", 0);
    let other = bench_trace::fixture::minted("notes", 1);
    let h = bench_trace::fixture::convex_id(0);
    let mut pairing = Pair::open(&store)?;
    let source = pairing.framing((&m, &other), None, 1)?;
    let (landed, units) = sourced(&h, source);
    paged(&store, &h, based(), landed)?;
    pairing
        .device
        .land(&store, &units)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, false)?;
    let before = format!("h {}; m {}", rowed(&store, &h), rowed(&store, &m));
    pairing.carry(&store)?;
    pairing.show(&store, false)?;
    let said = format!(
        "landed: {before}; arrived: h {}; m {}; m resolves {}; ref {}",
        rowed(&store, &h),
        rowed(&store, &m),
        resolved(&store, &m),
        field(&store, &other, "ref"),
    );
    let gone = "title no row note no row count no row created no row";
    let expected = format!(
        "landed: h {LANDED}; m {gone}; arrived: h {FOLDED}; m {gone}; m resolves hosted {h}; \
         ref Some(String(\"{h}\"))"
    );
    let (released, unlanded) = paired_released(dir)?;
    let said = format!("{said}; {released}");
    if said == format!("{expected}; {unlanded}") {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/sync/peers.yaml, Scope; docs/spec/sync/pages.yaml, Echo: `paired_late` for a row of
/// `marks`, whose `team` names the room's audience and which holds no sealed field: a page lands
/// `h` naming account 2's frame inserting the row under the id `m` its author minted, before the
/// frame reaches the device; the frame then arrives. The room is the row's scope, so the device
/// holds the row once, under `h`, the frame's `title` over its base, and `m` reaches `h`.
fn paired_audienced(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-paired-audienced");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let m = bench_trace::fixture::minted("marks", 0);
    let h = bench_trace::fixture::numbered_id(10_003, 0);
    let mut pairing = Pair::open(&store)?;
    let marked = |field: &str, value: value::Value| {
        let mut write = named(&m, field);
        "marks".clone_into(&mut write.table);
        write.value = Some(value);
        write
    };
    let writes = [
        marked(
            "",
            value::Value::Object(value::Object::from([
                ("_creationTime".to_owned(), value::Value::Float64(7.0)),
                ("team".to_owned(), value::Value::String(NAME.to_owned())),
                ("title".to_owned(), value::Value::String("p".to_owned())),
            ])),
        ),
        marked("title", value::Value::String("p".to_owned())),
    ];
    let source = pairing
        .peer
        .frame(
            &writes,
            Principal {
                writer: [0xcd; 17],
                counter: 1,
            },
            &mut sign(2),
        )
        .map_err(|error| error.to_string())?
        .ok_or("the peer framed nothing")?
        .header
        .reference();
    let (landed, units) = sourced_in("marks", &h, source);
    let base = value::Object::from([
        ("team".to_owned(), value::Value::String(NAME.to_owned())),
        ("title".to_owned(), value::Value::String("orig".to_owned())),
    ]);
    paged_in(&store, "marks", &h, base, landed)?;
    pairing
        .device
        .land(&store, &units)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, false)?;
    pairing.carry(&store)?;
    pairing.show(&store, false)?;
    let said = format!(
        "h title {}; m title {}; m resolves {}",
        field_in(&store, "marks", &h, "title"),
        field_in(&store, "marks", &m, "title"),
        resolved_in(&store, "marks", &m),
    );
    let expected = format!("h title Some(String(\"p\")); m title no row; m resolves hosted {h}");
    if said == expected {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/sync/sealer.yaml, Declared; docs/spec/sync/keys.yaml, Unlock; docs/spec/sync/peers.yaml,
/// Scope: a device whose schema roots rooms with no sealed field, a membership table `members`
/// naming its audience row of `teams` and `marks` naming it by `team`, holds keys as one that
/// seals does: its keys report is not keyless.
fn roomed_keys(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-roomed-keys");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let table = |name: &str| binding::TableDef {
        name: name.to_owned(),
        placement: binding::Placement::Replicated,
        columns: Vec::new(),
        merge_fields: None,
        audience: (name == "marks").then(|| binding::AudienceDef {
            field: "team".to_owned(),
            table: "teams".to_owned(),
        }),
        sealed_fields: None,
        readers: (name == "members").then(|| binding::ReadersDef {
            field: "user".to_owned(),
            audience: "team".to_owned(),
            table: "teams".to_owned(),
            verified: false,
            sealer: false,
        }),
        keyed: None,
        document: None,
        indexes: Vec::new(),
        search_indexes: None,
    };
    let schema = binding::Schema {
        hash: "0".repeat(64),
        tables: vec![table("teams"), table("members"), table("marks")],
    };
    let mut device = kernel::Rooms::open(
        &store,
        &schema,
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            members(2),
        ),
        &key(1),
        &[1; 32],
    )
    .map_err(|error| error.to_string())?;
    let state = device.keys(&store);
    let said = format!("keys {state:?}");
    if state == binding::KeysState::Keyless {
        Err(said)
    } else {
        Ok(said)
    }
}

/// `paired_late`, the landed row `h` released by a page that no longer lists it before the frame
/// arrives: the frame's arrival lands nothing again, so `h` stays gone, and the frame's insert
/// places `m` as it does on a device no page brought the row to (`inserted`).
fn paired_released(dir: &Path) -> Result<(String, String), String> {
    let home = dir.join("rooms-paired-released");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let m = bench_trace::fixture::minted("notes", 0);
    let other = bench_trace::fixture::minted("notes", 1);
    let h = bench_trace::fixture::convex_id(0);
    let mut pairing = Pair::open(&store)?;
    let source = pairing.framing((&m, &other), None, 1)?;
    let (landed, units) = sourced(&h, source);
    paged(&store, &h, based(), landed)?;
    pairing
        .device
        .land(&store, &units)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, false)?;
    store
        .remote()
        .page()
        .write(storage::RemotePageWrite {
            withheld: Vec::new(),
            subscription: "s1".to_owned(),
            members: storage::Membership::Whole(Vec::new()),
            projections: Vec::new(),
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 2,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    let left = format!("h {}", rowed(&store, &h));
    pairing.carry(&store)?;
    pairing.show(&store, false)?;
    let said = format!(
        "released: {left}; arrived: h {}; m {}; m resolves {}",
        rowed(&store, &h),
        rowed(&store, &m),
        resolved(&store, &m),
    );
    let gone = "title no row note no row count no row created no row";
    Ok((
        said,
        format!("released: h {gone}; arrived: h {gone}; m {PLACED}; m resolves unbound"),
    ))
}

/// docs/spec/sync/pages.yaml, Echo; docs/spec/sync/peers.yaml, Placed; docs/spec/storage/ids.md,
/// First: account 2's frame places `m` before any page and the replication driver is told it, as
/// the core tells it a placed row no pair names; the deployment answers its resolve `null`, the
/// author's record not yet committed. Once it commits, a page lands `h`, the deployment's copy of
/// `m`, its unit naming no frame: with the driver kept, and with it replaced by a fresh one on the
/// same store as a replication client's restart replaces it, the page's resolve names `m`, `h`
/// lands onto it and the device holds one row, never `m` beside `h`.
fn paired_restarted(dir: &Path) -> Result<String, String> {
    let fault = |error: StorageError| error.to_string();
    let mut said = Vec::new();
    let mut held = true;
    for (restarted, label) in [(false, "kept"), (true, "restarted")] {
        let home = dir.join(format!("rooms-paired-restarted-{label}"));
        std::fs::remove_dir_all(&home).ok();
        let store = tabled(&home)?;
        store
            .deployment()
            .epoch_write(&storage::Epoch::Before)
            .map_err(fault)?;
        let m = bench_trace::fixture::minted("notes", 0);
        let other = bench_trace::fixture::minted("notes", 1);
        let h = bench_trace::fixture::convex_id(0);
        let mut pairing = Pair::open(&store)?;
        pairing.placing(&store, (&m, &other), 1)?;
        pairing.show(&store, true)?;
        let mut deployment = bench_driver::scale::driver::entered(
            Arc::clone(&store),
            value::Entropy::new([7; 32]),
            1,
        )?;
        deployment.drain()?;
        deployment.moved()?;
        deployment.unpaired(vec![("notes".to_owned(), m.clone())]);
        deployment.drain()?;
        if restarted {
            let (reopened, pages) = deployment.close();
            deployment =
                bench_driver::scale::driver::entered(reopened, value::Entropy::new([8; 32]), 1)?
                    .holding(pages);
            deployment.drain()?;
            deployment.moved()?;
        }
        deployment.mints.insert(m.clone(), h.clone());
        let query = deployment.watch("pg0").ok_or("no watch of the page")?;
        let page = format!(
            r#"{{"pageId":"pg0","removed":[],"changes":[[{{"table":"notes","rowId":"{h}","fields":{{"_creationTime":1,"team":"{NAME}","title":"orig"}}}}]],"files":[]}}"#
        );
        deployment.transition(deployment.version.0, &[(query, page)]);
        deployment.drain()?;
        let one = field(&store, &h, "title") == "no row"
            && field(&store, &m, "title") != "no row"
            && resolved(&store, &h) == format!("minted {m}");
        held &= one;
        said.push(format!(
            "{label}: m {}; h {}; h resolves {}",
            field(&store, &m, "title"),
            field(&store, &h, "title"),
            resolved(&store, &h),
        ));
    }
    let said = said.join("; ");
    if held { Ok(said) } else { Err(said) }
}

/// docs/spec/storage/ids.md, First; docs/spec/sync/peers.yaml, Placed: the landed row `h` of
/// `paired`, its placed copy `m` folded into it, is landed again by later pages, as a device
/// whose transitions each return the row sees: every landing lands onto `h`, `m` never gets a
/// row back, and the index `by_team` finds `h` after every landing, offline and online alike,
/// exactly as a query over the index does.
fn paired_again(dir: &Path) -> Result<String, String> {
    let home = dir.join("rooms-paired-again");
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let m = bench_trace::fixture::minted("notes", 0);
    let other = bench_trace::fixture::minted("notes", 1);
    let h = bench_trace::fixture::convex_id(0);
    paged(&store, &h, based(), Vec::new())?;
    let mut pairing = Pair::open(&store)?;
    let source = pairing.placing(&store, (&m, &other), 1)?;
    pairing.show(&store, false)?;
    let (landed, units) = sourced(&h, source);
    paged(&store, &h, based(), landed)?;
    pairing
        .device
        .land(&store, &units)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, false)?;
    let folded = format!(
        "h {}; m {}; m resolves {}; by_team {}",
        rowed(&store, &h),
        rowed(&store, &m),
        resolved(&store, &m),
        by_team(&store),
    );
    pairing.show(&store, true)?;
    pairing.show(&store, false)?;
    let toggled = rowed(&store, &h);
    pairing.show(&store, true)?;
    paged(&store, &h, based(), Vec::new())?;
    pairing
        .device
        .landed(&store, "notes", &h)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, false)?;
    let again = format!(
        "toggled: h {toggled}; h {}; m {}; by_team {}",
        rowed(&store, &h),
        rowed(&store, &m),
        by_team(&store),
    );
    pairing.show(&store, true)?;
    paged(&store, &h, based(), Vec::new())?;
    pairing
        .device
        .landed(&store, "notes", &h)
        .map_err(|error| error.to_string())?;
    pairing.show(&store, true)?;
    let said = format!(
        "folded: {folded}; again: {again}; online: h {}; by_team {}",
        rowed(&store, &h),
        by_team(&store),
    );
    let gone = "title no row note no row count no row created no row";
    let expected = format!(
        "folded: h {FOLDED}; m {gone}; m resolves hosted {h}; by_team {h} {other}; again: \
         toggled: h {FOLDED}; h {FOLDED}; m {gone}; by_team {h} {other}; online: h {LANDED}; \
         by_team {h} {other}"
    );
    if said == expected {
        Ok(said)
    } else {
        Err(said)
    }
}

/// The partition's projection records and its count of rows a render stands on.
fn projected(store: &EmbeddedStore) -> Result<(u64, usize), String> {
    let failed = |error: StorageError| error.to_string();
    let held = store.maintenance().held().map_err(failed)?;
    let records = held.get("Origin").map_or(0, |held| held[0]);
    Ok((records, store.maintenance().stood().map_err(failed)?))
}

/// Row `x` of a store, landed with a unit landing of `marks` by a page of `s1`.
fn landed_row(
    home: &Path,
    marks: sequence::room::Marks,
) -> Result<(Arc<EmbeddedStore>, String), String> {
    std::fs::remove_dir_all(home).ok();
    let store = tabled(home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let landing = storage::room::UnitLanded {
        ts: Some(1),
        marks,
        cells: Vec::new(),
        minted: Vec::new(),
        epoch: None,
    };
    paged(
        &store,
        &x,
        value::Object::from([
            ("team".to_owned(), value::Value::String(NAME.to_owned())),
            ("title".to_owned(), value::Value::String("orig".to_owned())),
        ]),
        vec![(
            "notes".to_owned(),
            x.clone(),
            vec![(String::new(), landing)],
        )],
    )?;
    Ok((store, x))
}

fn released(dir: &Path) -> Result<String, String> {
    let (store, x) = landed_row(
        &dir.join("rooms-released"),
        sequence::room::Marks::default(),
    )?;
    let landed = projected(&store)?;
    store
        .remote()
        .page()
        .write(storage::RemotePageWrite {
            withheld: Vec::new(),
            subscription: "s1".to_owned(),
            members: storage::Membership::Whole(Vec::new()),
            projections: Vec::new(),
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 2,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
            landed: Vec::new(),
        })
        .map_err(|error| error.to_string())?;
    let gone = field(&store, &x, "title");
    let left = projected(&store)?;
    let said = format!(
        "(projection records, rows stood) {landed:?} landed, {left:?} once x left ({gone})"
    );
    if gone == "no row" && left == (0, 0) {
        Ok(said)
    } else {
        Err(said)
    }
}

fn vacated(dir: &Path) -> Result<String, String> {
    let (store, x) = landed_row(&dir.join("rooms-vacated"), sequence::room::Marks::default())?;
    let failed = |error: StorageError| error.to_string();
    let mut device = opened(&store, members(2))?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut title = named(&x, "title");
    title.value = Some(value::Value::String("p".to_owned()));
    peer.frame(
        &[title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let seated = projected(&store)?;
    device
        .unseated(&store, (&key(1), &[1; 32]))
        .map_err(failed)?;
    device.show(&store, false).map_err(failed)?;
    let units = store
        .rooms()
        .states(&[("notes".to_owned(), x.clone())])
        .map_err(failed)?;
    let left = projected(&store)?;
    let said = format!(
        "(projection records, rows stood) {seated:?} seated, {left:?} once the device left the room; x shows {}",
        field(&store, &x, "title")
    );
    if left == (0, 0) && units.first().is_some_and(Option::is_some) {
        Ok(said)
    } else {
        Err(said)
    }
}

/// The own frame the push `mutation` carries, as (turn, digest's first bytes).
fn pushed_turn(store: &EmbeddedStore, mutation: &str) -> Result<(u32, String), String> {
    let pushed = store
        .rooms()
        .pushed(mutation)
        .map_err(|error| error.to_string())?;
    let frame = pushed.first().ok_or("no frame pushed")?;
    let digest = remote::link::room::digest(NAME, &frame.header);
    let header =
        sequence::room::Header::decode(&frame.header, digest).map_err(|error| error.to_string())?;
    Ok((header.turn, Hex::encode(&header.digest[..4])))
}

/// See the module's `succession`: `unseat` seats the device in no room, then again on the same
/// root, else on a successor root.
fn succession_at(dir: &Path, unseat: bool) -> Result<(String, bool), String> {
    let home = dir.join(format!("rooms-succession-{unseat}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(|error| error.to_string())?;
    let mut device = opened(&store, members(2))?;
    let failed = |error: StorageError| error.to_string();
    let (push, written) = record(1, "title", "a");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    let first = pushed_turn(&store, "m1")?;
    let secret = (&key(1), &[1; 32]);
    if unseat {
        device.unseated(&store, secret).map_err(failed)?;
        device
            .turn(&store, kernel::Reach::Open(None))
            .map_err(failed)?;
        device
            .seated(&store, seat(), secret, Vec::new())
            .map_err(failed)?;
    } else {
        let (audience, _, me, members) = seat();
        device
            .seated(&store, (audience, [8; 32], me, members), secret, Vec::new())
            .map_err(failed)?;
    }
    device
        .turn(&store, kernel::Reach::Open(None))
        .map_err(failed)?;
    let kept: Vec<u32> = store
        .rooms()
        .read(NAME)
        .map_err(failed)?
        .frames
        .iter()
        .map(|kept| kept.turn)
        .collect();
    let (push, written) = record(2, "title", "b");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    let second = pushed_turn(&store, "m2")?;
    let said = format!(
        "{}: first own frame turn {} ({}), own turns the store keeps {kept:?}, next own frame turn {} ({})",
        if unseat {
            "unseated then seated"
        } else {
            "successor root"
        },
        first.0,
        first.1,
        second.0,
        second.1
    );
    Ok((said, second.0 > first.0 && kept.contains(&first.0)))
}

fn succession(dir: &Path) -> Result<String, String> {
    let (root, held) = succession_at(dir, false)?;
    let (unseat, reheld) = succession_at(dir, true)?;
    let said = format!("{root}; {unseat}");
    if held && reheld { Ok(said) } else { Err(said) }
}

/// See the module's `injected`; the control frames the same write without the forged image.
fn injected(dir: &Path) -> Result<String, String> {
    let mut said = Vec::new();
    let mut pwned = false;
    for forge in [false, true] {
        let home = dir.join(format!("rooms-injected-{forge}"));
        std::fs::remove_dir_all(&home).ok();
        let store = tabled(&home)?;
        let x = bench_trace::fixture::minted("notes", 0);
        paged(
            &store,
            &x,
            value::Object::from([
                (
                    "team".to_owned(),
                    value::Value::String("otherroom".to_owned()),
                ),
                (
                    "title".to_owned(),
                    value::Value::String("b-secret".to_owned()),
                ),
            ]),
            Vec::new(),
        )?;
        store
            .rooms()
            .landed("notes", &x, false)
            .map_err(|error| error.to_string())?;
        let mut device = opened(&store, members(2))?;
        device.user(root(2), "user 2");
        let peer_home = dir.join(format!("rooms-injected-peer-{forge}"));
        std::fs::remove_dir_all(&peer_home).ok();
        let mut peer = end_on(tabled(&peer_home)?, 2, 2);
        joined(&store, &mut device, &mut peer)?;
        let (mut naming, mut sent) = (true, Vec::new());
        carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
        let mut writes = Vec::new();
        if forge {
            let mut row = named(&x, "");
            row.value = Some(value::Value::Object(value::Object::from([
                ("team".to_owned(), value::Value::String(NAME.to_owned())),
                ("title".to_owned(), value::Value::String("pwned".to_owned())),
            ])));
            writes.push(row);
        }
        let mut title = named(&x, "title");
        title.value = Some(value::Value::String("pwned".to_owned()));
        writes.push(title);
        peer.frame(
            &writes,
            Principal {
                writer: [0xcd; 17],
                counter: 1,
            },
            &mut sign(2),
        )
        .map_err(|error| error.to_string())?;
        carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
        let moved = device
            .show(&store, false)
            .map_err(|error| error.to_string())?;
        let (team, title) = (field(&store, &x, "team"), field(&store, &x, "title"));
        pwned |= title.contains("pwned") || !team.contains("otherroom");
        said.push(format!(
            "forged insert image {forge}: rows moved {}, team {team}, title {title}",
            moved.len()
        ));
    }
    let said = said.join("; ");
    if pwned { Err(said) } else { Ok(said) }
}

/// See the module's `cleared`.
/// docs/spec/storage/durability.md, Savepoint; docs/spec/sync/peers.yaml, Room: one of the
/// device's room events fails, its transaction dropping the room's order; that turn answers the
/// failure, the next seat opens the room again from the store as a reopen does, and the room shows
/// account 2's frame it held and takes the next.
fn reseated(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "reseated")?;
    let failed = |error: StorageError| error.to_string();
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    drop(
        peer.frame(&[named("n1", "title")], Principal::default(), &mut sign(2))
            .map_err(|error| error.to_string())?,
    );
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let before = device.shows("notes", "n1", "title");
    let answered = device.fail().is_err();
    device
        .seated(&store, seat(), (&key(1), &[1; 32]), Vec::new())
        .map_err(failed)?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let after = device.shows("notes", "n1", "title");
    drop(
        peer.frame(&[named("n2", "title")], Principal::default(), &mut sign(2))
            .map_err(|error| error.to_string())?,
    );
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let next = device.shows("notes", "n2", "title");
    let said = format!(
        "shown before the failed event {before}; the event answered the failure {answered}; after the next seat the frame shows {after}, the next frame {next}"
    );
    if before && answered && after && next {
        Ok(said)
    } else {
        Err(said)
    }
}

/// The commit of the record `counter`, of the room's row where `room`, else of a table no room
/// holds: whether it committed, with what it answered, and the own turn of the room frame its
/// push carries, none where it carries none.
fn plain_or_room(
    store: &Arc<EmbeddedStore>,
    device: &mut kernel::Rooms,
    counter: u64,
    room: bool,
) -> Result<(Result<(), String>, Option<u32>), String> {
    let (mut push, mut written) = record(counter, "title", "x");
    if !room {
        let mut image = value::Object::with_capacity(1);
        image.insert("title", value::Value::String("plain".to_owned()));
        push.after_images = vec![storage::push::Image::Value {
            table: "plain".to_owned(),
            row_id: format!("p{counter}"),
            value: value::Value::Object(image),
            collaborative: Vec::new(),
            creation_time: 0.0,
        }];
        written.images.clone_from(&push.after_images);
    }
    let committed = device
        .committed(store, (&push, &written), [1; 16])
        .map_err(|error| error.to_string());
    let frames = store
        .rooms()
        .pushed(&push.mutation_id)
        .map_err(|error| error.to_string())?;
    let turn = match frames.first() {
        Some(_) => Some(pushed_turn(store, &push.mutation_id)?.0),
        None => None,
    };
    Ok((committed, turn))
}

/// See the module's `dropped`: a room event fails (its order dropped) or a commit rolls back after
/// its events lent the order; in the same exchange, a write of a table no room holds commits, and
/// a write of the room's row commits framed at the next own turn.
fn dropped(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "dropped")?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut said = Vec::new();
    let mut held = true;
    let mut last = None;
    let mut counter = 0;
    for cause in ["failed event", "failure answered", "rolled-back commit"] {
        match cause {
            "failed event" => drop(device.fail()),
            "failure answered" => {
                let answered = device.turn(&store, kernel::Reach::Open(None)).err();
                said.push(format!(
                    "turn answered {}",
                    answered.map_or_else(|| "nothing".to_owned(), |error| error.to_string())
                ));
            }
            _ => {
                counter += 1;
                let (push, written) = record(counter, "title", "rolled");
                device.rolled(&store, (&push, &written), [1; 16]);
            }
        }
        counter += 1;
        let (plain, _) = plain_or_room(&store, &mut device, counter, false)?;
        counter += 1;
        let (room, turn) = plain_or_room(&store, &mut device, counter, true)?;
        let next = match (turn, last) {
            (Some(turn), Some(last)) => turn > last,
            (Some(_), None) => true,
            (None, _) => false,
        };
        held &= plain.is_ok() && room.is_ok() && next;
        said.push(format!(
            "after a {cause}: plain write {}, room write {} framed at turn {turn:?}",
            plain.err().unwrap_or_else(|| "committed".to_owned()),
            room.err().unwrap_or_else(|| "committed".to_owned()),
        ));
        last = turn.or(last);
    }
    let carried = carry(&store, &mut device, &mut peer, &mut naming, &mut sent);
    said.push(format!(
        "carried to account 2 {}",
        carried.as_ref().err().map_or("held", String::as_str)
    ));
    held &= carried.is_ok();
    let convicted = peer
        .room(|room| room.convicts(author(1)))
        .unwrap_or_default();
    said.push(format!("account 2's end convicts the device {convicted}"));
    let said = said.join("; ");
    if held && !convicted {
        Ok(said)
    } else {
        Err(said)
    }
}

/// See the module's `forgot`: [`cleared`] while a failed event left the room's order dropped.
fn forgot(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "forgot")?;
    let failed = |error: StorageError| error.to_string();
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let (push, written) = record(1, "title", "a");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    drop(device.fail());
    device.cleared(&store).map_err(failed)?;
    let after: Vec<(u64, u32)> = store
        .rooms()
        .read(NAME)
        .map_err(failed)?
        .frames
        .iter()
        .map(|kept| (kept.author >> 32, kept.turn))
        .collect();
    device
        .seated(&store, seat(), (&key(1), &[1; 32]), Vec::new())
        .map_err(failed)?;
    let (push, written) = record(2, "title", "b");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    let (turn, _) = pushed_turn(&store, "m2")?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let convicted = peer
        .room(|room| room.convicts(author(1)))
        .unwrap_or_default();
    let said = format!(
        "room records (account, turn) after a clear while dropped {after:?}; next own frame turn {turn}; account 2's end convicts the device {convicted}"
    );
    if after == [(1, 0)] && turn == 1 && !convicted {
        Ok(said)
    } else {
        Err(said)
    }
}

/// See the module's `regrown`.
fn regrown(dir: &Path) -> Result<String, String> {
    let mut said = Vec::new();
    let mut held = true;
    for rolled in [false, true] {
        let (shown, waits) = regrown_at(dir, rolled)?;
        held &= shown && waits == 0;
        said.push(format!(
            "after a {}: the frame anchored at the grown entry shows {shown}, {waits} frame(s) wait",
            if rolled { "rolled-back commit" } else { "failed event" }
        ));
        let (reported, after, title) = unrendered_at(dir, rolled)?;
        held &= reported == 0 && after == 1 && title == "Some(String(\"orig\"))";
        said.push(format!(
            "a landing's render in a {} reports {reported} row(s), committed after {after}, title {title}",
            if rolled { "rolled-back commit" } else { "failed event" }
        ));
    }
    let said = said.join("; ");
    if held { Ok(said) } else { Err(said) }
}

/// See the module's `regrown`.
fn unrendered_at(dir: &Path, rolled: bool) -> Result<(usize, usize, String), String> {
    let home = dir.join(format!("rooms-unrendered-{rolled}"));
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let landed = value::Object::from([
        ("team".to_owned(), value::Value::String(NAME.to_owned())),
        ("title".to_owned(), value::Value::String("orig".to_owned())),
    ]);
    paged(&store, &x, landed, Vec::new())?;
    store
        .rooms()
        .landed("notes", &x, false)
        .map_err(|error| error.to_string())?;
    let mut device = Stream::new(
        (Arc::clone(&store), scope()),
        RING,
        key(1),
        author(1),
        &[1; 32],
        &members(2),
        (
            tables(),
            std::rc::Rc::new(
                |_: &Resolve<'_>, _: &str, _: &str, _: Option<&value::Value>| Ok(true),
            ),
        ),
    );
    let mut peer = end(2, 2);
    drop(peer.linked(1, &key(1)).map_err(|error| error.to_string())?);
    drop(
        device
            .linked(2, &key(2))
            .map_err(|error| error.to_string())?,
    );
    carried(&mut peer, &mut device);
    let mut title = named(&x, "title");
    title.value = Some(value::Value::String("p".to_owned()));
    peer.frame(
        &[title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carried(&mut peer, &mut device);
    let mut reading = device.reading();
    drop(
        store
            .rooms()
            .event(|event| {
                let again = event.unswitch()?.into_iter().collect();
                reading.again_in(event, &again)
            })
            .map_err(|error| error.to_string())?,
    );
    device.publish(reading.finish());
    if field(&store, &x, "title") != "Some(String(\"p\"))" {
        return Err(format!(
            "account 2's write renders x's title {}",
            field(&store, &x, "title")
        ));
    }
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope(), author(2), 0);
    let units: [storage::room::Unit; 1] = [(String::new(), marks, Vec::new(), None)];
    let rows: [(&str, &str, &[storage::room::Unit]); 1] = [("notes", &x, &units)];
    let mut reading = device.reading();
    let undone = store.rooms().event(|event| {
        drop(reading.lend_in(event, |_, order| {
            order.land(&rows);
            if !rolled {
                order
                    .facts
                    .fail(failed("the bench failed the landing's event"));
            }
        })?);
        Err::<remote::link::room::Moved, _>(failed("the bench rolled the landing's commit back"))
    });
    drop(reading);
    let reported = undone.map_or(0, |moved| moved.rows.len());
    let mut reading = device.reading();
    let after = store
        .rooms()
        .event(|event| reading.lend_in(event, |_, order| order.land(&rows)))
        .map_err(|error| error.to_string())?
        .1
        .rows
        .len();
    device.publish(reading.finish());
    Ok((reported, after, field(&store, &x, "title")))
}

/// [`regrown`] after a failed event, or a commit rolled back where `rolled`: whether the frame
/// shows, and how many frames wait for their anchor.
fn regrown_at(dir: &Path, rolled: bool) -> Result<(bool, usize), String> {
    let failed = |error: StorageError| error.to_string();
    let era = Era::default();
    let home = dir.join(format!("rooms-regrown-{rolled}"));
    std::fs::remove_dir_all(&home).ok();
    let store = open(&home).map_err(failed)?;
    let log = vec![([0; 32], era), ([1; 32], era)];
    let mut device = kernel::Rooms::logged(
        &store,
        &schema(),
        seat(),
        (&key(1), &[1; 32]),
        (vec![log.clone()], false),
    )
    .map_err(failed)?;
    device.user(root(2), "user 2");
    let mut peer = end(2, 2);
    drop(
        peer.order(|room, landings| room.extend(era, [1; 32], landings))
            .map_err(|error| error.to_string())?,
    );
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    if rolled {
        let (push, written) = record(1, "title", "rolled");
        device.rolled(&store, (&push, &written), [1; 16]);
    } else {
        drop(device.fail());
    }
    let mut grown = log;
    grown.push(([2; 32], era));
    device
        .grown(&store, seat(), (&key(1), &[1; 32]), (Vec::new(), grown))
        .map_err(failed)?;
    drop(device.turn(&store, kernel::Reach::Open(None)));
    drop(
        peer.order(|room, landings| room.extend(era, [2; 32], landings))
            .map_err(|error| error.to_string())?,
    );
    drop(
        peer.frame(&[named("n1", "title")], Principal::default(), &mut sign(2))
            .map_err(|error| error.to_string())?,
    );
    let frame = peer
        .room(|room| room.frame(author(2), 0))
        .flatten()
        .ok_or("account 2 wrote no frame")?;
    let writes = peer.spell(&frame).map_err(|error| error.to_string())?;
    let bytes = peer.encode(&Message::Frame {
        header: frame.header,
        signature: frame.signature,
        writes: Some(writes),
    });
    device.received(7, 4, &bytes);
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    Ok((device.shows("notes", "n1", "title"), device.waits()))
}

/// See the module's `spared`: the device's own frame, sent in the commit of its write and decided
/// by a landing before one of its events fails and the turn answers the failure, reaches account
/// 2's end; whether it does.
fn spared_decided(dir: &Path) -> Result<bool, String> {
    let failed = |error: StorageError| error.to_string();
    let (store, mut device, _) = device(dir, "spared")?;
    let home = dir.join("rooms-spared-peer");
    std::fs::remove_dir_all(&home).ok();
    let mut peer = end_on(tabled(&home)?, 2, 2);
    let x = bench_trace::fixture::minted("notes", 0);
    paged(&store, &x, teamed(), Vec::new())?;
    paged(&peer.store(), &x, teamed(), Vec::new())?;
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let (push, written) = record_at(&x, 1, "title", "a");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    device.settled(
        &store,
        Principal::replica(&[1; 16], 1),
        &push.mutation_id,
        false,
        &[],
    );
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope(), author(1), 0);
    let mut encoded = value::Writer::new();
    marks.encode(&mut encoded);
    let mut units = value::Writer::new();
    units.count(1);
    units.str("notes");
    units.str(&x);
    units.count(1);
    units.str("");
    units.bytes(&encoded.finish());
    units.bytes(&[0]);
    units.count(0);
    units.bool(false);
    device.land(&store, &units.finish()).map_err(failed)?;
    device.fail().expect_err("fail the room event");
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    Ok(peer
        .room(|room| room.header(author(1), 0).is_some())
        .unwrap_or_default())
}

/// See the module's `spared`: end 0 links ends 1 and 2, which share no link.
fn spared(dir: &Path) -> Result<String, String> {
    let decided = spared_decided(dir)?;
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(0, 2);
    world.pump();
    world.writes(1, 2, "n1");
    let mut sends = Vec::new();
    if let Some(end) = world.ends.get_mut(1) {
        let messages: Vec<(u32, Box<Message>)> = end
            .effects()
            .filter_map(|out| match out {
                Out::Send { link, message } => Some((link, message)),
                _ => None,
            })
            .collect();
        for (link, message) in messages {
            sends.push((link, end.encode(&message)));
        }
    }
    for (link, bytes) in sends {
        if let Some((far, at)) = world.far.get(&(1, link)).copied()
            && let Some(end) = world.ends.get_mut(far)
        {
            drop(end.bytes(at, &bytes).map_err(|error| error.to_string())?);
        }
    }
    world.writes(0, 1, "n0");
    if let Some(end) = world.ends.get_mut(0) {
        drop(end.fail());
        drop(end.order(|_, _| ()).map_err(|error| error.to_string())?);
    }
    world.pump();
    let (own, relayed) = (world.shows(2, "n0", "title"), world.shows(2, "n1", "title"));
    let said = format!(
        "after end 0's failed event and the event after it, end 2 shows end 0's own frame {own}, the frame end 0 relayed {relayed}; the device's own frame a landing decided before its failed event reaches account 2's end {decided}"
    );
    if own && relayed && decided {
        Ok(said)
    } else {
        Err(said)
    }
}

fn cleared(dir: &Path) -> Result<String, String> {
    let (store, mut device, mut peer) = device(dir, "cleared")?;
    let failed = |error: StorageError| error.to_string();
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let (push, written) = record(1, "title", "a");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut title = named("n2", "title");
    title.value = Some(value::Value::String("theirs".to_owned()));
    peer.frame(
        &[title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let records = |store: &EmbeddedStore| -> Result<Vec<(u64, u32)>, String> {
        Ok(store
            .rooms()
            .read(NAME)
            .map_err(|error| error.to_string())?
            .frames
            .iter()
            .map(|kept| (kept.author >> 32, kept.turn))
            .collect())
    };
    let before = records(&store)?;
    device.cleared(&store).map_err(failed)?;
    let after = records(&store)?;
    device
        .seated(&store, seat(), (&key(1), &[1; 32]), Vec::new())
        .map_err(failed)?;
    let (push, written) = record(2, "title", "b");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    let (turn, _) = pushed_turn(&store, "m2")?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let convicted = peer
        .room(|room| room.convicts(author(1)))
        .unwrap_or_default();
    let said = format!(
        "room records (account, turn) {before:?} before the clear, {after:?} after; next own frame turn {turn}; account 2's end convicts the device {convicted}"
    );
    if after == [(1, 0)] && turn == 1 && !convicted {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/sync/peers.yaml, Departed: account 3 frames n0's departure from the room, a move the
/// deployment never made. Account 2 keeps showing account 1's edits of n0 before and after, and the
/// landing that takes the claim in and states no move lets it go at every end, its claimer's too
/// (`lean/Embedded/RoomStore.lean`, `claim_hides_nothing`, `claim_covers_nothing`).
fn claim() -> Result<String, String> {
    use remote::link::room::Presence;
    let mut world = World::new(3);
    world.link(0, 1);
    world.link(0, 2);
    world.link(1, 2);
    world.pump();
    world.writes(0, 1, "n0");
    world.pump();
    let before = world.shows(1, "n0", "title");
    let liar = world.ends.get_mut(2).ok_or("no end 3")?;
    let departure = liar
        .departure("notes", "n0")
        .map_err(|error| error.to_string())?
        .ok_or("account 3 holds no n0 to claim a move of")?;
    let claimed = liar
        .frame(&[departure], Principal::default(), &mut sign(3))
        .map_err(|error| error.to_string())?
        .ok_or("account 3 framed no claim")?;
    world.pump();
    let held = world
        .ends
        .get_mut(1)
        .map(|end| end.presence("notes", "n0").expect("read room presence"));
    let claimed_shown = world.shows(1, "n0", "title");
    world.writes(0, 1, "n0");
    world.pump();
    let edited = world.shows(1, "n0", "title");
    let mut marks = sequence::room::Marks::default();
    marks.take(&scope(), author(3), claimed.header.turn);
    for end in &mut world.ends {
        drop(
            end.land(&[(
                "notes",
                "n0",
                &[(
                    String::new(),
                    marks.clone(),
                    [("title".to_owned(), None)].to_vec(),
                    None,
                )],
            )])
            .map_err(|error| error.to_string())?,
        );
    }
    let landed: Vec<Option<Presence>> = world
        .ends
        .iter_mut()
        .map(|end| Some(end.presence("notes", "n0").expect("read room presence")))
        .collect();
    let after = world.shows(1, "n0", "title");
    let said = format!(
        "account 2 shows account 1's n0 before the claim {before}, under it {claimed_shown} (stands {held:?}), its next edit {edited}; landed with no move, n0 stands {landed:?}, shown {after}"
    );
    let here = Some(Presence::Here(None));
    if before
        && claimed_shown
        && held == here
        && edited
        && landed.iter().all(|stood| *stood == here)
        && after
    {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/sync/peers.yaml, Link, Signed: a room link's `hello` is one state. A second `hello`
/// faults the link, and so does a forged `Chain` header; either way the far end is let go at once,
/// so account 2 takes nothing more over that link: account 1's next write is never shown there.
fn regreeted() -> Result<String, String> {
    let faulted = |world: &mut World| -> bool {
        world.pump();
        world.faults.iter().any(|(at, _)| *at == 1)
    };
    let mut again = World::new(2);
    again.link(0, 1);
    again.pump();
    let hello = again
        .ends
        .get_mut(0)
        .map(|end| {
            end.encode(&Message::Hello {
                vector: Vec::new(),
                log: (0, 0),
                first: 0,
            })
        })
        .ok_or("no end 1")?;
    again.inject(0, 1, &hello);
    let twice = faulted(&mut again);
    again.writes(0, 1, "n9");
    again.pump();
    let after_twice = again.shows(1, "n9", "title");
    let mut forged = World::new(2);
    forged.link(0, 1);
    forged.pump();
    forged.writes(0, 1, "n0");
    forged.pump();
    let header = forged
        .ends
        .first()
        .and_then(|end| {
            end.room(|room| room.header(author(1), 0).map(|(header, _)| header.clone()))
        })
        .flatten()
        .ok_or("account 1 holds no turn 0")?;
    let chain = forged
        .ends
        .get_mut(0)
        .map(|end| {
            end.encode(&Message::Chain {
                headers: vec![(header, [0; 64])],
            })
        })
        .ok_or("no end 1")?;
    forged.inject(0, 1, &chain);
    let chained = faulted(&mut forged);
    forged.writes(0, 1, "n1");
    forged.pump();
    let after_chain = forged.shows(1, "n1", "title");
    let said = format!(
        "a second hello faulted the link {twice}, the next write shown over it {after_twice}; a forged chain header faulted it {chained}, the next write shown {after_chain}"
    );
    if twice && !after_twice && chained && !after_chain {
        Ok(said)
    } else {
        Err(said)
    }
}

/// docs/spec/storage/end.md, Failed; docs/spec/sync/peers.yaml, Forked.
/// Fail each store read of an arriving frame once, then drive the stream again with no
/// replacement network bytes. Its frame must land once, without losing its input.
fn unread() -> Result<String, String> {
    let failed = |error: StorageError| error.to_string();
    let mut skipped = 0;
    let mut lost = Vec::new();
    loop {
        let mut world = World::new(2);
        world.link(0, 1);
        world.pump();
        let source = world.ends.first_mut().ok_or("no source")?;
        let frame = source
            .frame(&[named("n1", "title")], Principal::default(), &mut sign(1))
            .map_err(failed)?
            .ok_or("no frame")?;
        let writes = source.spell(&frame).map_err(failed)?;
        let bytes = source.encode(&Message::Frame {
            header: frame.header,
            signature: frame.signature,
            writes: Some(writes),
        });
        *storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((skipped, 1));
        let failed = world.inject(0, 1, &bytes);
        let remaining = storage::UNREAD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        world.inject(0, 1, &[]);
        if !world.shows(1, "n1", "title") || world.holds(1, author(1)) != 1 {
            lost.push(skipped);
        }
        if remaining.is_some() {
            let said = format!(
                "{skipped} failed reads driven once; lost frame positions {lost:?}; control failed {failed}"
            );
            return if skipped > 0 && lost.is_empty() && !failed {
                Ok(said)
            } else {
                Err(said)
            };
        }
        skipped += 1;
    }
}

const ROWS: [&str; 57] = [
    "exchange",
    "forged",
    "principal",
    "restart",
    "removed",
    "deleted",
    "dial",
    "redial",
    "seatdial",
    "readmitted",
    "early",
    "anchored",
    "parked",
    "restored",
    "claimed",
    "bounded",
    "once",
    "declared",
    "senders",
    "forked",
    "observed",
    "lagged",
    "convicted",
    "verdict",
    "cut",
    "ownflag",
    "lost",
    "reported",
    "idle",
    "reopened",
    "epoch",
    "stands",
    "judged",
    "unframed",
    "typed",
    "resident",
    "moved",
    "evicted",
    "succession",
    "injected",
    "cleared",
    "reseated",
    "dropped",
    "forgot",
    "regrown",
    "spared",
    "claim",
    "regreeted",
    "unseated",
    "inserted",
    "refiled",
    "paired",
    "released",
    "vacated",
    "account",
    "switched",
    "unread",
];

fn row(name: &str, dir: &std::path::Path) -> Vec<(&'static str, Result<String, String>)> {
    match name {
        "exchange" => vec![("exchange", exchange())],
        "forged" => vec![("forged", forged())],
        "principal" => vec![("principal", principal())],
        "restart" => vec![("restart", restart(dir))],
        "removed" => vec![("removed", removed())],
        "deleted" => vec![("deleted", deleted())],
        "dial" => vec![("dial", dial(dir))],
        "redial" => vec![("redial", redial(dir))],
        "seatdial" => vec![("seatdial", seatdial(dir))],
        "readmitted" => vec![("readmitted", readmitted(dir))],
        "early" => vec![("early", early(dir))],
        "anchored" => vec![("anchored", anchored(dir)), ("succeeded", succeeded(dir))],
        "parked" => vec![("parked", parked(dir))],
        "restored" => vec![("restored", restored())],
        "claimed" => vec![("claimed", claimed(dir))],
        "bounded" => vec![("bounded", bounded(dir))],
        "once" => vec![("once", once(dir))],
        "declared" => vec![("declared", declared(dir)), ("chunked", chunked())],
        "senders" => vec![("senders", senders()), ("reused", reused())],
        "forked" => vec![("forked", forked()), ("chained", chained())],
        "observed" => vec![("observed", observed(dir))],
        "lagged" => vec![("lagged", lagged(dir))],
        "convicted" => vec![("convicted", convicted(dir))],
        "verdict" => vec![("verdict", verdict(dir)), ("relinked", relinked())],
        "cut" => vec![("cut", cut(dir))],
        "ownflag" => vec![("ownflag", ownflag())],
        "lost" => vec![("lost", lost(dir))],
        "reported" => vec![("reported", reported(dir))],
        "idle" => vec![("idle", idle(dir))],
        "reopened" => vec![("reopened", reopened(dir))],
        "epoch" => vec![("epoch", epoch(dir))],
        "stands" => vec![("stands", stands())],
        "judged" => vec![("judged", judged())],
        "unframed" => vec![("unframed", unframed(dir))],
        "typed" => vec![("typed", typed(dir))],
        "resident" => vec![("resident", resident(dir))],
        "moved" => vec![("moved", moved(dir))],
        "evicted" => vec![("evicted", evicted(dir))],
        "succession" => vec![("succession", succession(dir))],
        "injected" => vec![("injected", injected(dir))],
        "cleared" => vec![("cleared", cleared(dir))],
        "reseated" => vec![("reseated", reseated(dir))],
        "dropped" => vec![("dropped", dropped(dir))],
        "forgot" => vec![("forgot", forgot(dir))],
        "regrown" => vec![("regrown", regrown(dir))],
        "spared" => vec![("spared", spared(dir))],
        "claim" => vec![("claim", claim())],
        "regreeted" => vec![("regreeted", regreeted())],
        "unseated" => vec![("unseated", unseated(dir))],
        "inserted" => vec![("inserted", inserted(dir))],
        "refiled" => vec![("refiled", refiled(dir))],
        "paired" => vec![
            ("paired", paired(dir)),
            ("paired_first", paired_first(dir)),
            ("paired_late", paired_late(dir)),
            ("paired_audienced", paired_audienced(dir)),
            ("paired_restarted", paired_restarted(dir)),
            ("paired_again", paired_again(dir)),
            ("paired_carried", paired_carried(dir)),
        ],
        "released" => vec![("released", released(dir))],
        "roomed_keys" => vec![("roomed_keys", roomed_keys(dir))],
        "vacated" => vec![("vacated", vacated(dir))],
        "account" => vec![("account", account(dir))],
        "switched" => vec![("switched", switched(dir))],
        "unread" => vec![("unread", unread())],
        _ => Vec::new(),
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness").join("rooms"),
        std::path::PathBuf::from,
    );
    let rows: Vec<(&str, Result<String, String>)> = match args.first().map(String::as_str) {
        Some("all") => ROWS.into_iter().flat_map(|name| row(name, &dir)).collect(),
        Some(name) => row(name, &dir),
        None => Vec::new(),
    };
    if rows.is_empty() {
        eprintln!("usage: bench-peer rooms {} | all [dir]", ROWS.join(" | "));
        return ExitCode::FAILURE;
    }
    let mut green = true;
    for (name, outcome) in rows {
        match outcome {
            Ok(said) => println!("rooms {name}: held, {said}"),
            Err(why) => {
                println!("rooms {name}: RED {why}");
                green = false;
            }
        }
    }
    if green {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The account scope's account root.
const ACCOUNT: [u8; 32] = [110; 32];

fn accounted() -> sequence::room::Scope {
    sequence::room::Scope::Account { root: ACCOUNT }
}

/// The account log's first `count` devices, each its key and its place.
fn placed(count: u8) -> Vec<([u8; 32], u32)> {
    (1..=count).map(|at| (key(at), u32::from(at))).collect()
}

/// The account scope's members as its log seats them: each device an account of its own at its
/// place (docs/spec/sync/peers.yaml, Scope).
fn siblings(count: u8) -> Vec<Member> {
    (1..=count)
        .map(|at| Member {
            root: key(at),
            admitted: [0; 32],
            devices: vec![Device {
                key: key(at),
                author: author(at),
            }],
        })
        .collect()
}

/// The account's second device's end of its account scope.
fn sibling() -> Stream {
    let tables: Tables =
        std::iter::once(("logs".to_owned(), std::collections::BTreeSet::new())).collect();
    Stream::new(
        (memory(), accounted()),
        ACCOUNT,
        key(2),
        author(2),
        &[2; 32],
        &siblings(2),
        (
            tables,
            std::rc::Rc::new(
                |_: &Resolve<'_>, table: &str, _: &str, _: Option<&value::Value>| {
                    Ok(table == "logs")
                },
            ),
        ),
    )
}

/// [`record_at`] writing the row `row` of `logs`, a table naming no audience.
fn logged(row: &str, counter: u64, value: &str) -> (storage::push::Push, storage::Writes) {
    let (mut push, mut written) = record_at(row, counter, "title", value);
    for image in push.after_images.iter_mut().chain(&mut written.images) {
        if let storage::push::Image::Value { table, .. } = image {
            "logs".clone_into(table);
        }
    }
    (push, written)
}

/// The turn and writer of the account-scope frame the push of `mutation` carries.
fn account_turn(store: &EmbeddedStore, mutation: &str) -> Result<(u32, [u8; 17]), String> {
    let pushed = store
        .rooms()
        .pushed(mutation)
        .map_err(|error| error.to_string())?;
    let name = remote::link::room::named(&accounted());
    let frame = pushed
        .iter()
        .find(|frame| frame.room == name)
        .ok_or("no account-scope frame pushed")?;
    let digest = remote::link::room::digest(&name, &frame.header);
    let header =
        sequence::room::Header::decode(&frame.header, digest).map_err(|error| error.to_string())?;
    Ok((header.turn, header.writer))
}

/// Account 1's device in its account scope, the log naming its first `count` devices.
fn account_device(
    dir: &Path,
    label: &str,
    count: u8,
) -> Result<(Arc<EmbeddedStore>, kernel::Rooms, Option<usize>), String> {
    let home = dir.join(format!("rooms-account-{label}"));
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let devices: Vec<([u8; 32], u32)> = placed(count).into_iter().skip(1).collect();
    let named = if label == "awaited" {
        devices
    } else {
        placed(count)
    };
    let (rooms, awaited) = kernel::Rooms::accounted(
        &store,
        &schema(),
        (ACCOUNT, &named, Vec::new()),
        (&key(1), &[1; 32]),
    )
    .map_err(|error| error.to_string())?;
    Ok((store, rooms, awaited))
}

/// One keystroke's cost on a row of `logs` in the account scope, averaged over `n`: store keys
/// its framing read and wrote, those its turn read and wrote, and the room work of both.
fn account_typed(dir: &Path, n: u64) -> Result<[u64; 5], String> {
    let (store, mut device, _) = account_device(dir, &format!("typed-{n}"), 2)?;
    let mut peer = sibling();
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut costs = [0; 5];
    for counter in 1..=n {
        let (push, written) = logged("l1", counter, &format!("k{counter}"));
        let before = work();
        let [points, scans, writes] = touched(&mut || {
            device
                .committed(&store, (&push, &written), [1; 16])
                .map_err(|error| error.to_string())
        })?;
        let [turn_points, turn_scans, turn_writes] =
            touched(&mut || carry(&store, &mut device, &mut peer, &mut naming, &mut sent))?;
        costs[0] += points + scans;
        costs[1] += writes;
        costs[2] += turn_points + turn_scans;
        costs[3] += turn_writes;
        costs[4] += work() - before;
        device.settled(
            &store,
            Principal::replica(&[1; 16], counter),
            &push.mutation_id,
            false,
            &[],
        );
        if counter % 10 == 0 {
            let mut marks = sequence::room::Marks::default();
            marks.take(
                &accounted(),
                author(1),
                u32::try_from(counter - 1).unwrap_or(u32::MAX),
            );
            let mut encoded = value::Writer::new();
            marks.encode(&mut encoded);
            let mut units = value::Writer::new();
            units.count(1);
            units.str("logs");
            units.str("l1");
            units.count(1);
            units.str("");
            units.bytes(&encoded.finish());
            units.bytes(&[0]);
            units.count(0);
            units.bool(false);
            device
                .land(&store, &units.finish())
                .map_err(|error| error.to_string())?;
            carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
        }
    }
    Ok(costs.map(|cost| cost / n.max(1)))
}

/// docs/spec/sync/peers.yaml, Scope, Carried, Room: see the module's `account`.
fn account(dir: &Path) -> Result<String, String> {
    let failed = |error: StorageError| error.to_string();
    let (_, _, awaited) = account_device(dir, "awaited", 2)?;
    let (store, mut device, seated) = account_device(dir, "seated", 2)?;
    let (push, written) = logged("l1", 1, "a");
    device
        .committed(&store, (&push, &written), [1; 16])
        .map_err(failed)?;
    let first = account_turn(&store, "m1")?;
    let mut peer = sibling();
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let offline = peer
        .render("logs", "l1", "title")
        .map_err(|error| error.to_string())?
        .is_some_and(|rendered| rendered.standing.is_some());
    let carried = peer
        .carried(Principal::replica(&[1; 16], 1))
        .map_err(failed)?
        .is_some();
    let (push, written) = logged("l1", 2, "b");
    device
        .committed(&store, (&push, &written), [2; 16])
        .map_err(failed)?;
    let second = account_turn(&store, "m2")?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let rotated = second.0 > first.0 && second.1 != first.1;
    let write = Named {
        table: "logs".to_owned(),
        ..named("l3", "title")
    };
    drop(
        peer.frame(&[write], Principal::default(), &mut sign(2))
            .map_err(|error| error.to_string())?,
    );
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let shown = device.shows("logs", "l3", "title");
    device
        .account(
            &store,
            (ACCOUNT, &placed(1), vec![key(2)]),
            (&key(1), &[1; 32]),
        )
        .map_err(failed)?;
    let effects = device
        .turn(&store, kernel::Reach::Open(None))
        .map_err(failed)?;
    let refused = effects.iter().any(|effect| {
        matches!(effect, CoreEffect::Unlink { link: 7, refusal: Some(why) } if why == "identity")
    });
    let decided = !device.shows("logs", "l3", "title");
    let small = account_typed(dir, 100)?;
    let large = account_typed(dir, 1_000)?;
    let names = [
        "store keys the framing read",
        "store writes the framing",
        "store keys the turn read",
        "store writes the turn",
        "room work",
    ];
    let costs = names
        .iter()
        .zip(small.iter().zip(&large))
        .map(|(name, (small, large))| format!("{name} {small} -> {large}"))
        .collect::<Vec<_>>()
        .join(", ");
    let flat = small
        .iter()
        .zip(&large)
        .all(|(small, large)| *large <= (*small).max(1) * 2);
    let said = format!(
        "an unnamed device awaits past length {awaited:?}, a named one seated {}; an offline write turn {} shows at the sibling {offline}; a second writer's turn {} ({rotated}); the sibling finds the record to carry {carried}; the sibling's write shown {shown}, decided by its Remove {decided}, its link refused identity {refused}; {costs} a keystroke at 100 -> 1,000 keystrokes",
        seated.is_none(),
        first.0,
        second.0,
    );
    if awaited.is_some()
        && seated.is_none()
        && offline
        && rotated
        && carried
        && shown
        && decided
        && refused
        && flat
    {
        Ok(said)
    } else {
        Err(said)
    }
}

/// See the module's `switched`: the title a co-member's undecided write leaves on a row whose
/// answer landed online, the co-member this device's own account's other device where `sibling`.
fn switched_at(dir: &Path, sibling: bool) -> Result<String, String> {
    let failed = |error: StorageError| error.to_string();
    let home = dir.join(format!("rooms-switched-{sibling}"));
    std::fs::remove_dir_all(&home).ok();
    let store = tabled(&home)?;
    let x = bench_trace::fixture::minted("notes", 0);
    let landed = value::Object::from([
        ("team".to_owned(), value::Value::String(NAME.to_owned())),
        ("title".to_owned(), value::Value::String("orig".to_owned())),
    ]);
    paged(&store, &x, landed, Vec::new())?;
    let writer = if sibling {
        Author {
            account: 1,
            device: 2,
        }
    } else {
        author(2)
    };
    let mut seated = members(2);
    if sibling {
        for member in &mut seated {
            if let Some(device) = member.devices.first_mut()
                && device.author == author(2)
            {
                device.key = key(3);
            }
        }
        if let Some(own) = seated.first_mut() {
            own.devices.push(Device {
                key: key(2),
                author: writer,
            });
        }
    }
    let mut device = kernel::Rooms::open(
        &store,
        &schema(),
        (
            ("teams".to_owned(), NAME.to_owned()),
            RING,
            author(1),
            seated.clone(),
        ),
        &key(1),
        &[1; 32],
    )
    .map_err(failed)?;
    let mut peer = Stream::new(
        (memory(), scope()),
        RING,
        key(2),
        writer,
        &[2; 32],
        &seated,
        (tables(), unowned()),
    );
    joined(&store, &mut device, &mut peer)?;
    let (mut naming, mut sent) = (true, Vec::new());
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    let mut title = named(&x, "title");
    title.value = Some(value::Value::String("p".to_owned()));
    peer.frame(
        &[title],
        Principal {
            writer: [0xcd; 17],
            counter: 1,
        },
        &mut sign(2),
    )
    .map_err(|error| error.to_string())?;
    carry(&store, &mut device, &mut peer, &mut naming, &mut sent)?;
    device.show(&store, false).map_err(failed)?;
    let offline = field(&store, &x, "title");
    device.landed(&store, "notes", &x).map_err(failed)?;
    device.show(&store, true).map_err(failed)?;
    Ok(format!("{offline} -> {}", field(&store, &x, "title")))
}

/// docs/spec/sync/peers.yaml, Released: a row whose answer landed online moves to the deployment's
/// copy under this end's own account's pending writes, so another account's undecided write leaves
/// it and the account's other device's stays until a landing decides it.
fn switched(dir: &Path) -> Result<String, String> {
    let sibling = switched_at(dir, true)?;
    let other = switched_at(dir, false)?;
    let shown = "Some(String(\"p\"))";
    let said = format!("the account's other device's write {sibling}; another account's {other}");
    let kept = sibling == format!("{shown} -> {shown}");
    let left = other == format!("{shown} -> Some(String(\"orig\"))");
    if kept && left { Ok(said) } else { Err(said) }
}
