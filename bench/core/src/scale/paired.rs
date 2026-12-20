//! `paired <pack> <socket> [dir]`: two principals' devices sharing one room end to end
//! (docs/spec/sync/peers.yaml, Room, Homes, Ranked, Projected; docs/spec/sync/keys.yaml, Invited;
//! docs/spec/fields/sealed.yaml, Audience): real kernel cores over the bench application's pack,
//! each signed in to the bench application's deployment in process (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`), whose `embedded:push`, `embedded:pull` and
//! `_embedded/keyrings` are the component's and the server's own code, and whose links are played
//! in process: a dial of a key reaches the device whose endpoint listens under it, and every byte
//! a stream transmits is received at its far end.
//!
//! Steps, each judged as it ends:
//!
//! - `alice`: Alice signs in; her keys root her account, she creates a vault (`vaults:create`)
//!   and invites to it (`_embedded/keys:invite`), the share carrying the link.
//! - `bob`: Bob signs in, unlocks the link's text (`_embedded/keys:unlock`), holds the vault and
//!   runs the application's join (`vaults:forge`, his own membership row): his join is admitted and
//!   his `Invited` appended, so both devices' keys trust the vault and seat its room.
//! - `token`: Bob's unlock answered the vault's id and the token Alice's invite answered
//!   (docs/spec/sync/keys.yaml, Unlock).
//! - `dialed`: each room asks the directory for its co-member's home (`homes`), and a link between
//!   the two devices carries the room's stream.
//! - `planted`: Alice plants two nodes in the vault row's own tree (`vaults:plant`), online, which
//!   both devices show.
//! - `unlanded`: both offline, Alice moves the tree's second node first; Bob, who never wrote the
//!   tree, followed its chunks when the room disclosed it, so he shows `[2, 1]` offline and after
//!   both return (Ranked). Alice moves it back online, and Bob plants a third node the deployment
//!   then prunes.
//! - `offline`: both leave the deployment; each writes a sealed row (`vaults:write`), which shows
//!   on its own device, and its frame crosses the link with its body, the insert whole to the
//!   co-member as to every member of the room, so each device shows both rows
//!   (docs/spec/sync/peers.yaml, Projected).
//! - `peers`: each device's `peers` report names its room by the vault's id and its co-member by
//!   the user id the verified log roots, taken directly from that co-member's own device, the
//!   co-member's offline write held (docs/spec/sync/peers.yaml, Observed).
//! - `unmarked`: Alice's file system refuses her next marker write and she writes twice offline:
//!   the first write's frame waits behind the refused write, no link ends, and the second write's
//!   marker counts both frames, which then reach Bob (docs/spec/storage/durability.md, Marker).
//! - `overlapped`: Alice writes twice offline in back-to-back turns, her host answering each
//!   marker write a round late: her core asks the second write only once the first is answered, so
//!   none races and no link ends (docs/spec/storage/durability.md, Marker).
//! - `moved`: Alice, still offline, moves the tree's second node first (`vaults:move`): the move of
//!   the audience row crosses the link, and Bob shows the new order (Projected).
//! - `unwiped`: as both return, every answer either device publishes of the vault row shows the
//!   moved tree, `[2, 1]`: the move leaves a reader's held tree only with the chunks that hold it
//!   (Ranked), never through a render holding neither.
//! - `online`: both return. Each push carries its frame (`y`), named by the room's id, which the
//!   component's signature check admits and renders; no record is rejected, both devices and the
//!   deployment hold the same rows, and every answer's room units decode where they land.
//! - `deployed`: the deployment's own write of the last row's audience field, a second source in
//!   its unit (`paired.ts`): the answers carrying it land, the last cell naming that source.
//! - `audience`: the deployment's own write of the vault row itself, the audience row, which is its
//!   own room (Projected): its unit is rendered, and the answers carrying it land on both devices.
//! - `restarted`: Bob's core ends and a fresh one opens his store offline: every row stands.
//! - `reopened`: the vault row's tree Bob reopened shows `[2, 1]`, each node once.
//! - `refused`: Bob, back online a moment so his links stand again after his restart, and Alice
//!   both offline, Bob moves the tree's last node first, which Alice shows;
//!   the deployment's own write prunes that node, so Bob's push, as he returns, is rejected
//!   (`NOT_FOUND`): his settle decides his room frame and signs the verdict, which reaches Alice
//!   offline, who shows the tree as she last landed it (docs/spec/sync/peers.yaml, Released).
//! - `approved`: that second device, approved after the vault's room exists and holding the vault
//!   row alone (`vaults:vault`), none of its sealed rows, is seated in the vault's room: its keys
//!   learn the audience from the deployment's answer of the audience row (docs/spec/sync/peers.yaml,
//!   Keyrings, Room).
//! - `carried`: a second device of Alice's, approved by its request, takes her first device's
//!   offline write by custody and pushes it carried, its room frame as `y`, which is admitted
//!   (docs/spec/sync/peers.yaml, Carried).
//! - `custodied`: Alice's core crashes while the deployment owes her an answer, so her store takes a
//!   fresh writer; her second device carries the record queued under the retired one under the
//!   writer that minted it, and it never runs again (docs/spec/sync/peers.yaml, Carried).
//! - `resent`: Alice's second device carries a record of hers the deployment already admitted, its
//!   answer lost: the resend is answered from its receipt, never `reclaimed`, however its binder
//!   spells the ids it names (docs/spec/sync/push.yaml, Lost).
//! - `kept`: as `resent`, the carried record a revision checkpoint of a memo Alice minted, which
//!   its binder may spell either way (docs/spec/mutations/admission.yaml, Claim).
//! - `halfopen`: the link between Alice's two devices ends idle at the end that dialed it while
//!   the end that accepted it still counts it, as QUIC's idle deadline can pass at one end first:
//!   the dialer dials again and the acceptor takes the new link over the one it still counts, so
//!   the world quiets with one link between them and Alice's offline write reaches the
//!   deployment through her second device (docs/spec/sync/peers.yaml, Members, Dialed).
//! - `reset`: the deployment resets Bob's socket and refuses the next while his network stays up,
//!   and Alice writes online: her frame crosses the link, and Bob's list, answering from his store
//!   as a device whose socket is lost does, shows her row (docs/spec/sync/status.yaml, States;
//!   docs/spec/queries/watches.yaml, Connected).
//! - `removed`: Bob, offline, writes while still seated; Alice removes him (`vaults:remove`) and
//!   writes offline: no byte crosses to Bob, whose view lacks the row.
//! - `learns`: Bob returns; his log read is refused naming the `Remove`, which his keys verify
//!   (docs/spec/sync/keys.yaml, Appended): his room leaves, he dials Alice no more, his write
//!   stands or is kept `rejected`, and his list answers as the deployment's.
//! - `relocated`: Alice, online, opens a second vault and moves her secret 1 into it: her device
//!   seals its pay again to the second vault (`j`), the deployment swaps it in after its replay,
//!   and the deployment's copy opens on her device under the second vault's keyring
//!   (docs/spec/sync/peers.yaml, Departed).
//! - `traced`: no core traced a failure to its host in all, and no core asked a second marker
//!   write of one slot before its host answered the first, while every host answers each write a
//!   round late and writes of one slot asked at once race as one shared temporary file makes them.
//! - `launched`: Carol creates a vault in the turn she signs in, before her keys load: her
//!   membership insert waits for them, then applies (docs/spec/sync/keys.yaml, Added).
//! - `left`: Carol joins a vault by link and leaves it; later links, to it and to a vault she
//!   never joined, open for her (docs/spec/sync/keys.yaml, Added, Invited).
//! - `returns`: Bob, restored, creates a vault: it lands under the fresh writer his store took on
//!   finding its predecessor, as does his next (docs/spec/sync/reclaim.yaml, Fresh).
//! - `unbound`: Dana's host cannot open her endpoint for her fresh core's `listen`, as a socket
//!   that does not bind: her core reports the endpoint closed, traces the failure, and asks once
//!   more when her network returns, which opens it (docs/spec/runtime/kernel.yaml, Listened).
//!
//! Judged throughout: no write lost (each written row reaches every device and the deployment, or
//! the step is red), online truth (each device online shows the deployment's rows), no push failed
//! or rejected, and every step quiet (a world that never quiets is a stall, red).

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a row's `n` is a small whole number the harness wrote"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Stand};
use value::{Object, Value};

use super::device::{Driven, request};
use super::driver::base64;
use super::heavy::Socket;

pub(super) mod answers;
pub(super) mod created;
pub(super) mod demoted;
pub(super) mod followed;
pub(super) mod oracle;
pub(super) mod purged;
pub(super) mod spaced;

const RUN: &str = "paired";
const URL: &str = "https://notes.example/join";
/// Convex Auth's core under the socket's deployment: its tokens' issuer (`socket.ts`).
const ISSUER: &str = "https://oracle.convex.cloud/components/auth";
/// The rounds of every device's turn the world takes before it calls a step stalled.
const ROUNDS: usize = 400;
const LIST: u32 = 1;
/// The vault row itself, which a device holds before it seals into its audience.
const AUDIENCE: u32 = 2;
/// The vault's membership rows, which a device holds before its call deletes one.
const MEMBERS: u32 = 3;
/// docs/spec/sync/peers.yaml, Scope: a plain sheet, a row of the account scope.
const SHEET: u32 = 4;
/// The vault's rows a page at a time (`vaults:page`), as an application's paginated list reads them.
const PAGED: u32 = 5;

/// A Convex Auth access token of `user`'s session, as the socket's deployment reads it: its
/// subject the session, which Convex Auth's `getSession` answers is `user`'s.
pub(super) fn token(user: &str) -> String {
    signed(ISSUER, &format!("session-{user}"))
}

/// An access token of `subject` from `issuer`, as the socket's deployment reads it.
fn signed(issuer: &str, subject: &str) -> String {
    let payload = base64(format!(r#"{{"iss":"{issuer}","sub":"{subject}"}}"#).as_bytes())
        .replace('+', "-")
        .replace('/', "_");
    format!("e30.{}.c2ln", payload.trim_end_matches('='))
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

/// A notes list's arguments as its client's `usePaginatedQuery` asks its first page: `entries`
/// with `paginationOpts`, every notes list being paginated.
fn paginated(entries: &[(&str, Value)]) -> Value {
    let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
    object(&[entries, &[("paginationOpts", opts)]].concat())
}

/// The rows of a paginated list's answer, `None` when it is no page.
fn page_rows(answer: Value) -> Option<Vec<Value>> {
    match answer {
        Value::Object(mut result) => match result.remove("page") {
            Some(Value::Array(rows)) => Some(rows),
            _ => None,
        },
        _ => None,
    }
}

/// One device: its core, the host's slots and endpoint, and what the host saw.
struct Peer {
    user: &'static str,
    session: u32,
    driven: Driven,
    provider: u32,
    slots: BTreeMap<String, Vec<u8>>,
    /// Each device slot's marker, as Apple's and Android's hosts keep it out of every backup
    /// (docs/spec/sync/keys.yaml, Slot; docs/spec/storage/durability.md, Marker).
    markers: BTreeMap<String, u32>,
    /// The device slots the host emptied as their marker counted more room frames than the store.
    rolled: u32,
    /// The marker writes asked and not yet performed, each `(op, name, count)`: the host performs
    /// them a round late, as Apple's and Android's do off the core's queue.
    marks: Vec<(u32, String, u32)>,
    /// The rounds that found two writes of one slot's marker asked at once.
    overlaps: u32,
    /// The marker writes still to fail, as a device's file system refuses one.
    unmarked: u32,
    /// The marker writes that failed, each its slot's name.
    failed: Vec<String>,
    online: bool,
    /// The deployment refuses the device's every socket while its network stays up, as a proxy
    /// that resets each connection does: no `offline` reaches the core.
    refused: bool,
    socket: Option<u32>,
    endpoint: bool,
    /// The `listen`s the core asked.
    listens: u32,
    /// The `listen`s still to fail, as a host whose socket does not bind.
    unbound: u32,
    key: Option<[u8; 32]>,
    shares: Vec<String>,
    state: String,
    rings: Vec<String>,
    reach: String,
    /// Every failure the core traced to its host.
    traces: Vec<String>,
    /// The token the host answers the core's auth with.
    token: String,
    /// The routes the device's rooms report: none once no room seats it.
    rooms: usize,
    /// The slot reads the host holds unanswered, each `(op, name, count)`, while it holds any: a
    /// host whose keystore answers late, as Android's does.
    unanswered: Option<Vec<(u32, String, Option<u32>)>>,
    /// The rooms' members the `peers` report last named (docs/spec/sync/peers.yaml, Observed).
    seats: Vec<binding::PeersRoom>,
    /// The vault's newest log as the device verified it: its length and member accounts.
    vault: Option<(u32, u32)>,
    inbox: Vec<CoreInput<'static>>,
}

impl Peer {
    fn new(user: &'static str, session: u32, driven: Driven) -> Self {
        Self {
            user,
            session,
            driven,
            provider: 0,
            slots: BTreeMap::new(),
            markers: BTreeMap::new(),
            rolled: 0,
            marks: Vec::new(),
            overlaps: 0,
            unmarked: 0,
            failed: Vec::new(),
            online: true,
            refused: false,
            socket: None,
            endpoint: false,
            listens: 0,
            unbound: 0,
            key: None,
            shares: Vec::new(),
            state: String::new(),
            rings: Vec::new(),
            reach: String::new(),
            traces: Vec::new(),
            token: token(user),
            rooms: 0,
            unanswered: None,
            seats: Vec::new(),
            vault: None,
            inbox: Vec::new(),
        }
    }

    /// The host's answer to the slot read `op` of `name`, the store counting `count`: a seed
    /// found without its marker, or whose marker counts more than its store, is emptied first
    /// (docs/spec/storage/durability.md, Marker).
    fn slotted(&mut self, op: u32, name: &str, count: Option<u32>) -> CoreInput<'static> {
        if let Some(count) = count
            && self.slots.contains_key(name)
            && self.markers.get(name).is_none_or(|marked| *marked > count)
        {
            self.slots.remove(name);
            self.markers.remove(name);
            self.rolled += 1;
        }
        CoreInput::Slotted {
            op,
            secret: self.slots.get(name).cloned(),
            failure: None,
            marker: true,
        }
    }

    /// The host's own opening of a fresh core: its network, its reports observed, the client and
    /// its provider signed in.
    fn boot(&mut self) -> Result<(), String> {
        self.driven.heard.get_or_insert_with(Vec::new);
        self.driven.peered.get_or_insert_with(Vec::new);
        self.driven.others.get_or_insert_with(Vec::new);
        self.driven.published.get_or_insert_with(Vec::new);
        self.socket = None;
        self.endpoint = false;
        let arrive = self.driven.next_call();
        self.driven.drive(vec![
            CoreInput::Network {
                online: self.online,
            },
            CoreInput::Observe {
                peers: true,
                keys: true,
                spans: false,
            },
            CoreInput::Arrive {
                call: arrive,
                hosted: true,
            },
        ])?;
        let Some(CoreAnswer::Provider { provider }) = self.driven.settled(arrive) else {
            return Err(format!("{}: arrive numbered no provider", self.user));
        };
        self.provider = provider;
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        }])
    }

    /// The rows of the vault the device's list shows, by `n`, each its owner's name.
    fn shown(&self) -> Option<BTreeMap<u64, String>> {
        let Value::Array(rows) = Value::decode(self.driven.shown(LIST)?).ok()? else {
            return None;
        };
        Some(
            rows.iter()
                .filter_map(|row| {
                    let n = match row.get("n") {
                        Some(Value::Float64(n)) => *n as u64,
                        _ => return None,
                    };
                    let owner = row
                        .get("pay")
                        .and_then(|pay| pay.get("owner"))
                        .and_then(Value::as_str)
                        .unwrap_or("?")
                        .to_owned();
                    Some((n, owner))
                })
                .collect(),
        )
    }
}

/// Performs the marker writes `peer`'s core asked a round before, each answered onto `inputs`:
/// whether there were any. Writes of one slot asked at once race as one shared temporary file
/// makes them (docs/spec/storage/durability.md, Marker): the first asked renames its count into
/// place, and each later one finds the file gone and is answered first.
fn perform(peer: &mut Peer, inputs: &mut Vec<CoreInput<'static>>) -> bool {
    let marks = std::mem::take(&mut peer.marks);
    let performed = !marks.is_empty();
    let mut slots: BTreeMap<String, Vec<(u32, u32)>> = BTreeMap::new();
    for (op, name, count) in marks {
        slots.entry(name).or_default().push((op, count));
    }
    for (name, asked) in slots {
        if asked.len() > 1 {
            peer.overlaps += 1;
        }
        for (at, (op, count)) in asked.into_iter().enumerate().rev() {
            let failure = if at > 0 {
                Some("No such file or directory")
            } else if peer.unmarked > 0 {
                peer.unmarked -= 1;
                Some("Input/output error")
            } else {
                peer.markers.insert(name.clone(), count);
                None
            };
            if failure.is_some() {
                peer.failed.push(name.clone());
            }
            inputs.push(CoreInput::Marked {
                op,
                failure: failure.map(|message| binding::HostFailure {
                    kind: binding::HostFailureKind::Refused,
                    message: message.to_owned(),
                }),
            });
        }
    }
    performed
}

/// The devices, the deployment, and the links between the devices' endpoints.
struct World {
    socket: Socket,
    peers: Vec<Peer>,
    /// Each link's far end, by the device and its own id for the link.
    links: BTreeMap<(usize, u32), (usize, u32)>,
    /// The end of each link that dialed it.
    dialers: BTreeSet<(usize, u32)>,
    next: u32,
    dials: u64,
    /// The dials each device asked.
    dialed: BTreeMap<usize, u64>,
    /// The links a device's core ended.
    unlinked: u64,
    transmitted: u64,
    /// The bytes each device's streams carried to each other device.
    sent: BTreeMap<(usize, usize), u64>,
    /// The device whose pushes of a kind (`batch`, `forward`) the deployment runs but answers
    /// late, with the answers it kept, as a slow deployment's arrive.
    late: Option<(usize, &'static str, Vec<CoreInput<'static>>)>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings: the key records messages room streams carried,
    /// and their bytes.
    keyed: (u64, u64),
}

impl World {
    /// Every device's turn until none asks anything: its socket answered while online, its host
    /// effects performed, each other online device handed the commits that moved its queries.
    fn settle(&mut self) -> Result<(), String> {
        self.settle_within(ROUNDS)
    }

    /// [`Self::settle`], stalled only past `rounds`.
    fn settle_within(&mut self, rounds: usize) -> Result<(), String> {
        for _ in 0..rounds {
            let mut busy = false;
            for at in 0..self.peers.len() {
                busy |= self.serve(at)?;
            }
            for at in 0..self.peers.len() {
                let Some(peer) = self.peers.get_mut(at) else {
                    continue;
                };
                if !peer.online || peer.socket.is_none() {
                    continue;
                }
                self.socket.seat(peer.session);
                self.socket.moved(&mut peer.driven)?;
                busy |= !peer.driven.wire.is_empty()
                    || peer.driven.others.as_ref().is_some_and(|others| {
                        others.iter().any(|effect| {
                            matches!(
                                effect,
                                CoreEffect::Listen { .. }
                                    | CoreEffect::Unlisten
                                    | CoreEffect::Dial { .. }
                                    | CoreEffect::Channel { .. }
                                    | CoreEffect::Transmit { .. }
                                    | CoreEffect::Unlink { .. }
                                    | CoreEffect::Share { .. }
                            )
                        })
                    });
            }
            if !busy {
                return Ok(());
            }
        }
        Err(format!("the world never quieted in {rounds} rounds"))
    }

    /// Device `at`'s socket and host effects answered once: whether it asked for anything.
    #[expect(
        clippy::too_many_lines,
        reason = "one host: the socket, the slots, the token, the endpoint and the links"
    )]
    fn serve(&mut self, at: usize) -> Result<bool, String> {
        let mut far: Vec<(usize, CoreInput<'static>)> = Vec::new();
        let keys: Vec<(Option<[u8; 32]>, bool)> = self
            .peers
            .iter()
            .map(|peer| (peer.key, peer.endpoint))
            .collect();
        let Some(peer) = self.peers.get_mut(at) else {
            return Ok(false);
        };
        let mut inputs = std::mem::take(&mut peer.inbox);
        let mut busy = perform(peer, &mut inputs);
        let wire = std::mem::take(&mut peer.driven.wire);
        if !wire.is_empty() {
            busy = true;
            if peer.refused {
                for effect in &wire {
                    if let CoreEffect::Connect { socket, .. } = effect {
                        inputs.push(CoreInput::Closed {
                            socket: *socket,
                            reason: "refused".to_owned(),
                            code: None,
                        });
                    }
                }
            } else if peer.online {
                for effect in &wire {
                    if let CoreEffect::Connect { socket, .. } = effect {
                        peer.socket = Some(*socket);
                    }
                }
                peer.driven.wire = wire;
                self.socket.seat(peer.session);
                match &mut self.late {
                    Some((slow, kind, kept)) if *slow == at => {
                        let kind = *kind;
                        kept.extend(
                            self.socket
                                .answering_late(&mut peer.driven, &|asked| asked == kind)?,
                        );
                    }
                    _ => {
                        self.socket.answer(&mut peer.driven)?;
                    }
                }
            }
        }
        let token = peer.token.clone();
        for effect in peer
            .driven
            .heard
            .as_mut()
            .map_or_else(Vec::new, std::mem::take)
        {
            match effect {
                CoreEffect::Auth { op, .. } => inputs.push(CoreInput::Token {
                    op,
                    token: Some(token.clone()),
                    failure: None,
                }),
                CoreEffect::Close { socket } => {
                    if peer.socket == Some(socket) {
                        peer.socket = None;
                    }
                    inputs.push(CoreInput::Closed {
                        socket,
                        reason: "the host closed it".to_owned(),
                        code: None,
                    });
                }
                CoreEffect::Trace { span, failure } => {
                    peer.traces.push(format!("{span}: {}", failure.message));
                }
                CoreEffect::Ended { failure } | CoreEffect::Terminal { failure } => {
                    eprintln!("ended {}: {}", peer.user, failure.message);
                }
                CoreEffect::Keys { report } => {
                    peer.state = super::keysload::stated(report.state);
                    peer.vault = report
                        .keyrings
                        .iter()
                        .find(|ring| ring.newest && ring.table.as_deref() == Some("vaults"))
                        .map(|ring| (ring.length, ring.members));
                    peer.rings = report
                        .keyrings
                        .iter()
                        .map(|ring| {
                            format!(
                                "{}:{} len {} members {} gens {} newest {}",
                                ring.table.as_deref().unwrap_or("account"),
                                ring.principal.chars().take(12).collect::<String>(),
                                ring.length,
                                ring.members,
                                ring.generations,
                                ring.newest
                            )
                        })
                        .collect();
                }
                _ => {}
            }
        }
        for effect in peer
            .driven
            .peered
            .as_mut()
            .map_or_else(Vec::new, std::mem::take)
        {
            match effect {
                CoreEffect::Slot {
                    op, name, count, ..
                } => {
                    if let Some(unanswered) = &mut peer.unanswered {
                        unanswered.push((op, name, count));
                        continue;
                    }
                    inputs.push(peer.slotted(op, &name, count));
                }
                CoreEffect::Fill {
                    op,
                    name,
                    secret,
                    synced,
                    count,
                } => {
                    if !synced {
                        peer.key = seal::Seed::take(secret.clone()).map(|seed| seed.key());
                    }
                    if let Some(count) = count {
                        peer.markers.insert(name.clone(), count);
                    }
                    peer.slots.insert(name, secret);
                    inputs.push(CoreInput::Filled { op, failure: None });
                }
                CoreEffect::Empty { op, name, .. } => {
                    peer.slots.remove(&name);
                    peer.markers.remove(&name);
                    inputs.push(CoreInput::Emptied { op, failure: None });
                }
                CoreEffect::Mark { op, name, count } => peer.marks.push((op, name, count)),
                _ => {}
            }
        }
        for effect in peer
            .driven
            .others
            .as_mut()
            .map_or_else(Vec::new, std::mem::take)
        {
            match effect {
                CoreEffect::Listen { relay, .. } => {
                    peer.listens += 1;
                    if peer.unbound > 0 {
                        peer.unbound -= 1;
                        inputs.push(CoreInput::Endpoint {
                            open: false,
                            relay: None,
                            failure: Some(binding::HostFailure {
                                kind: binding::HostFailureKind::Network,
                                message: "the endpoint's socket did not bind".to_owned(),
                            }),
                        });
                    } else {
                        peer.endpoint = true;
                        inputs.push(CoreInput::Endpoint {
                            open: true,
                            relay,
                            failure: None,
                        });
                    }
                }
                CoreEffect::Unlisten => {
                    peer.endpoint = false;
                    inputs.push(CoreInput::Endpoint {
                        open: false,
                        relay: None,
                        failure: None,
                    });
                    let ended: Vec<(u32, (usize, u32))> = self
                        .links
                        .iter()
                        .filter(|((near, _), _)| *near == at)
                        .map(|((_, link), far)| (*link, *far))
                        .collect();
                    for (link, (other, theirs)) in ended {
                        self.links.remove(&(at, link));
                        self.links.remove(&(other, theirs));
                        inputs.push(CoreInput::Unlinked {
                            link,
                            ended: "closed".to_owned(),
                        });
                        far.push((
                            other,
                            CoreInput::Unlinked {
                                link: theirs,
                                ended: "closed".to_owned(),
                            },
                        ));
                    }
                }
                CoreEffect::Dial { key, .. } => {
                    self.dials += 1;
                    *self.dialed.entry(at).or_default() += 1;
                    let reached = <[u8; 32]>::try_from(key.as_slice()).ok().and_then(|key| {
                        keys.iter()
                            .position(|(held, open)| *open && *held == Some(key))
                    });
                    match (reached, peer.key) {
                        (Some(other), Some(mine)) if other != at => {
                            let (near, theirs) = (self.next, self.next + 1);
                            self.next += 2;
                            self.links.insert((at, near), (other, theirs));
                            self.links.insert((other, theirs), (at, near));
                            self.dialers.insert((at, near));
                            inputs.push(CoreInput::Dialed {
                                key: key.clone(),
                                link: Some(near),
                            });
                            inputs.push(CoreInput::Linked {
                                link: near,
                                key,
                                dialed: true,
                            });
                            far.push((
                                other,
                                CoreInput::Linked {
                                    link: theirs,
                                    key: mine.to_vec(),
                                    dialed: false,
                                },
                            ));
                        }
                        _ => inputs.push(CoreInput::Dialed { key, link: None }),
                    }
                }
                CoreEffect::Channel { link } => {
                    let stream = self.next;
                    self.next += 1;
                    inputs.push(CoreInput::Channeled {
                        link,
                        channel: Some(stream),
                        opened: true,
                    });
                    if let Some((other, theirs)) = self.links.get(&(at, link)).copied() {
                        far.push((
                            other,
                            CoreInput::Channeled {
                                link: theirs,
                                channel: Some(stream),
                                opened: false,
                            },
                        ));
                    }
                }
                CoreEffect::Transmit {
                    link,
                    channel,
                    bytes,
                } => {
                    self.transmitted += bytes.len() as u64;
                    let mut message = value::Reader::new(&bytes);
                    if message.count().is_ok()
                        && message.u64().ok() == Some(remote::link::room::KEYS)
                    {
                        self.keyed.0 += 1;
                        self.keyed.1 += bytes.len() as u64;
                    }
                    inputs.push(CoreInput::Writable { link, channel });
                    if let Some((other, theirs)) = self.links.get(&(at, link)).copied() {
                        *self.sent.entry((at, other)).or_default() += bytes.len() as u64;
                        far.push((
                            other,
                            CoreInput::Received {
                                link: theirs,
                                channel,
                                bytes,
                            },
                        ));
                    }
                }
                CoreEffect::Unlink { link, refusal } => {
                    self.unlinked += 1;
                    // A refusal ends the link at both ends under its reason, as the endpoint
                    // reports `Ended::Refused`.
                    let ended = refusal.unwrap_or_else(|| "closed".to_owned());
                    if let Some((other, theirs)) = self.links.remove(&(at, link)) {
                        self.links.remove(&(other, theirs));
                        far.push((
                            other,
                            CoreInput::Unlinked {
                                link: theirs,
                                ended: ended.clone(),
                            },
                        ));
                    }
                    inputs.push(CoreInput::Unlinked { link, ended });
                }
                CoreEffect::Share { link, .. } => peer.shares.push(link),
                CoreEffect::Peers { report } => {
                    peer.reach = format!(
                        "endpoint {} relay {:?} relayed {} links {} members {} routes {} down {:?} refused {:?}",
                        report.endpoint,
                        report.relay,
                        report.relayed,
                        report.links,
                        report.members.len(),
                        report.routes.len(),
                        report.down,
                        report.refused
                    );
                    peer.rooms = report.routes.len();
                    peer.seats = report.rooms;
                }
                _ => {}
            }
        }
        busy |= !peer.marks.is_empty();
        if !inputs.is_empty() {
            busy = true;
            peer.driven.drive(inputs)?;
        }
        for (other, input) in far {
            if let Some(peer) = self.peers.get_mut(other) {
                peer.inbox.push(input);
            }
        }
        Ok(busy)
    }

    /// Calls `name` on device `at` and settles the world until the call settles: what it returned.
    fn call(
        &mut self,
        at: usize,
        kind: CallKind,
        name: &str,
        args: &Value,
    ) -> Result<Value, String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let call = peer.driven.next_call();
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: request(kind, name, args),
        }])?;
        self.settle()?;
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        match peer.driven.settled(call) {
            Some(CoreAnswer::Returned { value }) => Value::decode(&value)
                .map_err(|_| format!("{name} returned bytes that are not a value")),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => Err(format!(
                "{} {name}: {} {}",
                peer.user,
                failure.code.unwrap_or_default(),
                failure.message
            )),
            Some(_) => Err(format!("{} {name}: no value", peer.user)),
            None => Err(format!("{} {name}: never settled", peer.user)),
        }
    }

    /// Device `at`'s list of the vault's rows, the vault and its members, watched as an application
    /// does: the deployment's copy online, the store's offline.
    fn watch(&mut self, at: usize, vault: &Value) -> Result<(), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let provider = peer.provider;
        let args = object(&[("vault", vault.clone())]);
        peer.driven.drive(vec![
            CoreInput::Watch {
                watch: LIST,
                provider,
                request: request(CallKind::Query, "vaults:list", &args),
                hosted: true,
            },
            CoreInput::Watch {
                watch: AUDIENCE,
                provider,
                request: request(CallKind::Query, "vaults:vault", &args),
                hosted: true,
            },
            CoreInput::Watch {
                watch: MEMBERS,
                provider,
                request: request(CallKind::Query, "vaults:members", &args),
                hosted: true,
            },
        ])?;
        self.settle()
    }

    /// Device `at`'s watch of the vault row alone, the audience row, as an application's list of
    /// its spaces holds each space's row.
    fn hold(&mut self, at: usize, vault: &Value) -> Result<(), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch: AUDIENCE,
            provider,
            request: request(
                CallKind::Query,
                "vaults:vault",
                &object(&[("vault", vault.clone())]),
            ),
            hosted: true,
        }])?;
        self.settle()
    }

    /// Device `at`'s core ends and a fresh one opens its store, `online` or not: its endpoint went
    /// with it, so every link it held ends at the far end.
    /// `between` is handed the store's path while no core holds it.
    fn restart_between(
        &mut self,
        at: usize,
        online: bool,
        between: &dyn Fn(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        self.restart(at, online, &mut |mut driven| {
            driven.relaunch_between(true, between)?;
            Ok(driven)
        })
    }

    /// As [`Self::restart_between`], device `at`'s core ended with no close, as a power cut ends
    /// it, so its store opens with its marker set.
    fn crash(&mut self, at: usize, online: bool) -> Result<(), String> {
        self.restart(at, online, &mut |driven| driven.relaunch_crashed(true))
    }

    fn restart(
        &mut self,
        at: usize,
        online: bool,
        relaunch: &mut dyn FnMut(Driven) -> Result<Driven, String>,
    ) -> Result<(), String> {
        self.relaunched(at, online, relaunch)?;
        self.settle()
    }

    /// Device `at`'s core relaunched by `relaunch`, its links ended at the far end, and booted:
    /// nothing else takes a turn.
    fn relaunched(
        &mut self,
        at: usize,
        online: bool,
        relaunch: &mut dyn FnMut(Driven) -> Result<Driven, String>,
    ) -> Result<(), String> {
        let ended: Vec<((usize, u32), (usize, u32))> = self
            .links
            .iter()
            .filter(|((near, _), _)| *near == at)
            .map(|(near, far)| (*near, *far))
            .collect();
        for (near, (other, theirs)) in ended {
            self.links.remove(&near);
            self.links.remove(&(other, theirs));
            if let Some(peer) = self.peers.get_mut(other) {
                peer.inbox.push(CoreInput::Unlinked {
                    link: theirs,
                    ended: "closed".to_owned(),
                });
            }
        }
        if at >= self.peers.len() {
            return Err("no such device".to_owned());
        }
        let mut peer = self.peers.remove(at);
        peer.driven = relaunch(peer.driven)?;
        peer.online = online;
        peer.boot()?;
        self.peers.insert(at, peer);
        Ok(())
    }

    /// The deployment refuses device `at`'s sockets, its open one ended, or takes them again,
    /// while its network stays up.
    fn refuse(&mut self, at: usize, refused: bool) -> Result<(), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        peer.refused = refused;
        peer.online = !refused;
        if refused && let Some(socket) = peer.socket.take() {
            peer.driven.drive(vec![CoreInput::Closed {
                socket,
                reason: "reset".to_owned(),
                code: None,
            }])?;
        }
        self.settle()
    }

    /// Device `at` leaves the deployment or returns to it, as its network does.
    fn network(&mut self, at: usize, online: bool) -> Result<(), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        peer.online = online;
        peer.driven.drive(vec![CoreInput::Network { online }])?;
        self.settle()
    }

    /// The `n` of each deployment's row of the vault, as its own run of `vaults:list` answers
    /// another client, whose pay is sealed.
    fn deployed(&mut self, vault: &Value) -> Result<std::collections::BTreeSet<u64>, String> {
        let Value::String(vault) = vault else {
            return Err("the vault's id is no string".to_owned());
        };
        let frame = serde_json::json!({
            "type": "ModifyQuerySet",
            "baseVersion": 0,
            "newVersion": 1,
            "modifications": [{
                "type": "Add",
                "queryId": 0,
                "udfPath": "vaults:list",
                "args": [{ "vault": vault }],
            }],
        });
        let frames = self.socket.read(&frame.to_string())?;
        let transition: serde_json::Value = frames
            .first()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default();
        let value = &transition["modifications"][0]["value"];
        Ok(value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| Some(row["n"].as_f64()? as u64))
            .collect())
    }
}

/// What the steps saw: each step's line and every failed check.
#[derive(Default)]
struct Judged {
    lines: Vec<String>,
    failures: Vec<(String, String)>,
}

impl Judged {
    fn check(&mut self, step: &str, held: bool, said: String) {
        self.lines.push(format!(
            "paired {step}: {} {said}",
            if held { "held" } else { "RED" }
        ));
        if !held {
            self.failures.push((step.to_owned(), said));
        }
    }
}

/// What the deployment heard of pushes: the room frames (`y`) their records carried, of carried
/// batches alone where `carried`, and every record answer it rejected, its code and words.
fn pushes(heard: &[String], carried: bool) -> (usize, Vec<String>) {
    let parsed: Vec<serde_json::Value> = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .collect();
    let framed = parsed
        .iter()
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
        .filter(|frame| !carried || frame["args"][0]["request"]["carried"] == true)
        .map(|frame| {
            frame["args"][0]["request"]["records"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|record| record["y"].as_array().map_or(0, Vec::len))
                .sum::<usize>()
        })
        .sum();
    let rejected = parsed
        .iter()
        .filter(|frame| frame["type"] == "MutationResponse")
        .flat_map(|frame| {
            frame["result"]["answers"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|answer| answer["outcome"] == "rejected")
        .map(|answer| {
            format!(
                "{} {}",
                answer["error"]["code"].as_str().unwrap_or("uncoded"),
                answer["error"]["data"]["message"].as_str().unwrap_or("")
            )
        })
        .collect();
    (framed, rejected)
}

/// The `vaults:write` arguments of row `n` of `vault`, its pay `owner`'s.
fn row(vault: &Value, n: f64, owner: &str) -> Value {
    object(&[
        ("vault", vault.clone()),
        ("n", Value::Float64(n)),
        (
            "pay",
            object(&[
                ("owner", Value::String(owner.to_owned())),
                ("salary", Value::Float64(n)),
            ]),
        ),
    ])
}

/// The `n` of each node of the vault row's tree as device `peer` shows it, in order.
fn pages(peer: &Peer) -> Option<Vec<u64>> {
    tree(peer.driven.shown(AUDIENCE)?)
}

/// The `n` of each node of the tree of the vault row `bytes` encodes, in order.
fn tree(bytes: &[u8]) -> Option<Vec<u64>> {
    let vault = Value::decode(bytes).ok()?;
    let Some(Value::Array(nodes)) = vault.get("pages") else {
        return Some(Vec::new());
    };
    Some(
        nodes
            .iter()
            .filter_map(|node| match node.get("n") {
                Some(Value::Float64(n)) => Some(*n as u64),
                _ => None,
            })
            .collect(),
    )
}

/// What device `peer`'s report says of the room `audience`: each member's user, held, heard and via.
fn seated(peer: &Peer, audience: &str) -> String {
    peer.seats
        .iter()
        .filter(|room| room.audience == audience)
        .flat_map(|room| &room.members)
        .map(|member| {
            format!(
                "{} held {} heard {} via {}",
                member.user,
                member.held,
                member.heard,
                member.via.as_deref().unwrap_or("none")
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Whether device `peer`'s report names `user` in the room `audience`, taken from `user`'s own
/// device, with at least `held` of its turns held.
fn names(peer: &Peer, audience: &str, user: &str, held: i64) -> bool {
    peer.seats
        .iter()
        .filter(|room| room.audience == audience)
        .flat_map(|room| &room.members)
        .any(|member| {
            member.user == user
                && member.via.as_deref() == Some(user)
                && member.held >= held
                && member.heard >= member.held
        })
}

/// The units the deployment holds in the reserved field of `table`'s rows, of the row `id` alone
/// when named (docs/spec/runtime/schema.yaml, Versioned; docs/spec/sync/peers.yaml, Ranked).
fn unit_count(socket: &mut Socket, table: &str, id: Option<&str>) -> Result<usize, String> {
    Ok(socket
        .rows(table)?
        .iter()
        .filter(|row| id.is_none_or(|id| row["_id"].as_str() == Some(id)))
        .map(|row| row["embedded"]["units"].as_array().map_or(0, Vec::len))
        .sum())
}

fn shows(peer: &Peer) -> String {
    peer.shown().map_or_else(
        || "loading".to_owned(),
        |rows| {
            rows.iter()
                .map(|(n, owner)| format!("{n}:{owner}"))
                .collect::<Vec<_>>()
                .join(",")
        },
    )
}

#[expect(
    clippy::too_many_lines,
    reason = "one scenario: each step and its checks in order"
)]
fn scenario(pack: &str, program: &str, dir: &Path, judged: &mut Judged) -> Result<(), String> {
    let mut world = World {
        socket: Socket::open(program)?,
        peers: Vec::new(),
        links: BTreeMap::new(),
        dialers: BTreeSet::new(),
        next: 1,
        dials: 0,
        dialed: BTreeMap::new(),
        unlinked: 0,
        transmitted: 0,
        keyed: (0, 0),
        sent: BTreeMap::new(),
        late: None,
    };
    world.socket.heard = Some(Vec::new());
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    // A vault before the scenario's, so the scenario's id is no particular one: a room record's
    // place in a held field never rests on how its keys happen to sort.
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String("unrelated".to_owned()))]),
    )?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(RUN.to_owned()))]),
    )?;
    // The vault as every device names it once the deployment holds it: its hosted id, which a
    // member learns from the deployment, never another device's local spelling.
    let vault = world
        .socket
        .rows("vaults")?
        .iter()
        .find(|row| row["run"] == RUN)
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or("the deployment holds no vault")?;
    let invited = world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", vault.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    );
    let link = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last().cloned());
    judged.check(
        "alice",
        invited.is_ok() && link.is_some(),
        format!(
            "keys {}, invite {}, share {}",
            world.peers.first().map_or("", |peer| peer.state.as_str()),
            invited
                .as_ref()
                .map_or_else(Clone::clone, |_| "answered".to_owned()),
            link.as_deref().unwrap_or("none")
        ),
    );
    let text = link
        .as_deref()
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    let unlocked = world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(text))]),
    );
    for at in 0..2 {
        world.watch(at, &vault)?;
    }
    let joined = world.call(
        1,
        CallKind::Mutation,
        "vaults:forge",
        &object(&[
            ("vault", vault.clone()),
            ("user", Value::String("bob".to_owned())),
        ]),
    );
    let rings: Vec<String> = world
        .peers
        .iter()
        .map(|peer| {
            format!(
                "{} keys {} [{}]",
                peer.user,
                peer.state,
                peer.rings.join("; ")
            )
        })
        .collect();
    judged.check(
        "bob",
        unlocked.is_ok() && joined.is_ok(),
        format!(
            "unlock {}, join {}; {}",
            unlocked
                .as_ref()
                .map_or_else(Clone::clone, |_| "answered".to_owned()),
            joined
                .as_ref()
                .map_or_else(Clone::clone, |_| "answered".to_owned()),
            rings.join(", ")
        ),
    );
    let token = invited
        .as_ref()
        .ok()
        .and_then(|invited| invited.get("token"))
        .and_then(Value::as_str);
    let answered = unlocked.as_ref().ok();
    let audience = answered
        .and_then(|answered| answered.get("audience"))
        .and_then(Value::as_str);
    let id = vault.as_str().unwrap_or("");
    judged.check(
        "token",
        token.is_some()
            && answered
                .and_then(|answered| answered.get("token"))
                .and_then(Value::as_str)
                == token
            && audience == Some(id),
        format!(
            "unlock answered {}; the invite answered token {}, the vault is {id}",
            answered.map_or_else(|| "nothing".to_owned(), |answered| format!("{answered:?}")),
            token.unwrap_or("none")
        ),
    );
    let linked = world.links.len() / 2;
    let mut tables = Vec::new();
    tables.push(format!("failed pushes {:?}", world.socket.failed));
    for table in [
        "entries",
        "directory",
        "seats",
        "invites",
        "keyrings",
        "vaultMembers",
        "stagings",
    ] {
        tables.push(format!("{table} {}", world.socket.documents(table)?));
    }
    judged.check(
        "dialed",
        linked > 0,
        format!(
            "{} dial(s), {linked} link(s), {} byte(s) transmitted; deployment {}; {}",
            world.dials,
            world.transmitted,
            tables.join(", "),
            world
                .peers
                .iter()
                .map(|peer| format!("{} {}", peer.user, peer.reach))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    );
    let planted = [1.0, 2.0].iter().try_for_each(|n| {
        world
            .call(
                0,
                CallKind::Mutation,
                "vaults:plant",
                &object(&[("vault", vault.clone()), ("n", Value::Float64(*n))]),
            )
            .map(drop)
    });
    judged.check(
        "planted",
        planted.is_ok()
            && world
                .peers
                .iter()
                .all(|peer| pages(peer) == Some(vec![1, 2])),
        format!(
            "alice planted 1 and 2 online: {}; alice shows {:?}, bob shows {:?}",
            planted
                .as_ref()
                .map_or_else(Clone::clone, |()| "written".to_owned()),
            world.peers.first().and_then(pages),
            world.peers.get(1).and_then(pages),
        ),
    );
    unlanded(&mut world, &vault, judged)?;
    for at in 0..2 {
        world.network(at, false)?;
    }
    let before = world.transmitted;
    let keyed = world.keyed;
    let mut written = BTreeMap::new();
    let mut refused = Vec::new();
    for (at, (n, owner)) in [(0, (1.0, "alice")), (1, (2.0, "bob"))] {
        let wrote = world.call(
            at,
            CallKind::Mutation,
            "vaults:write",
            &object(&[
                ("vault", vault.clone()),
                ("n", Value::Float64(n)),
                (
                    "pay",
                    object(&[
                        ("owner", Value::String(owner.to_owned())),
                        ("salary", Value::Float64(n)),
                    ]),
                ),
            ]),
        );
        match wrote {
            Ok(_) => {
                written.insert(n as u64, owner.to_owned());
            }
            Err(error) => refused.push(error),
        }
    }
    let both = |peer: &Peer, written: &BTreeMap<u64, String>| {
        peer.shown().is_some_and(|rows| rows == *written)
    };
    let own = |peer: &Peer| {
        peer.shown().is_some_and(|rows| {
            written
                .iter()
                .filter(|(_, owner)| owner.as_str() == peer.user)
                .all(|(n, owner)| rows.get(n) == Some(owner))
        })
    };
    let crossed = world.transmitted - before;
    judged.check(
        "offline",
        refused.is_empty() && world.peers.iter().all(own) && world.peers.iter().all(|peer| both(peer, &written)) && crossed > 0,
        format!(
            "written {written:?}, refused {refused:?}; alice shows {}, bob shows {}, {crossed} byte(s) crossed the link, {} key records message(s) of {} byte(s) among them ({} of {} byte(s) online before); their lists last refused {:?}",
            world.peers.first().map_or_else(String::new, shows),
            world.peers.get(1).map_or_else(String::new, shows),
            world.keyed.0 - keyed.0,
            world.keyed.1 - keyed.1,
            keyed.0,
            keyed.1,
            world
                .peers
                .iter()
                .map(|peer| peer.driven.refused(LIST).unwrap_or("nothing"))
                .collect::<Vec<_>>(),
        ),
    );
    let (alice, bob) = (world.peers.first(), world.peers.get(1));
    judged.check(
        "peers",
        alice.is_some_and(|alice| names(alice, id, "bob", 1))
            && bob.is_some_and(|bob| names(bob, id, "alice", 1)),
        format!(
            "alice's report of {id}: [{}]; bob's: [{}]",
            alice.map_or_else(String::new, |alice| seated(alice, id)),
            bob.map_or_else(String::new, |bob| seated(bob, id)),
        ),
    );
    unmarked(&mut world, &vault, &mut written, judged)?;
    let before = world.transmitted;
    let moved = world.call(
        0,
        CallKind::Mutation,
        "vaults:move",
        &object(&[("vault", vault.clone()), ("n", Value::Float64(2.0))]),
    );
    let crossed = world.transmitted - before;
    let mut read = Vec::new();
    for at in 0..2 {
        read.push(
            world
                .call(
                    at,
                    CallKind::Query,
                    "vaults:vault",
                    &object(&[("vault", vault.clone())]),
                )
                .map(|row| row.get("pages").map(|pages| format!("{pages:?}"))),
        );
    }
    judged.check(
        "moved",
        moved.is_ok()
            && crossed > 0
            && world.peers.iter().all(|peer| pages(peer) == Some(vec![2, 1])),
        format!(
            "alice moved 2 first offline: {}; {crossed} byte(s) crossed the link; alice shows {:?} (her watch last refused {:?}; each device's call of vaults:vault answers {read:?}), bob shows {:?}",
            moved.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            world.peers.first().and_then(pages),
            world.peers.first().and_then(|alice| alice.driven.refused(AUDIENCE)),
            world.peers.get(1).and_then(pages),
        ),
    );
    let failed_before = world.socket.failed.len();
    for peer in &mut world.peers {
        peer.driven.published = Some(Vec::new());
    }
    for at in 0..2 {
        world.network(at, true)?;
    }
    let shown: Vec<Vec<Option<Vec<u64>>>> = world
        .peers
        .iter_mut()
        .map(|peer| {
            peer.driven
                .published
                .take()
                .unwrap_or_default()
                .into_iter()
                .filter(|publication| publication.watch == AUDIENCE)
                .map(|publication| match publication.answer {
                    Some(CoreAnswer::Returned { value }) => tree(&value),
                    _ => None,
                })
                .collect()
        })
        .collect();
    judged.check(
        "unwiped",
        world.peers.iter().all(|peer| pages(peer) == Some(vec![2, 1]))
            && shown
                .iter()
                .flatten()
                .all(|pages| pages.as_deref() == Some(&[2, 1][..])),
        format!(
            "as both returned, alice's tree published {:?} and bob's {:?}; alice shows {:?}, bob shows {:?}",
            shown.first(),
            shown.get(1),
            world.peers.first().and_then(pages),
            world.peers.get(1).and_then(pages),
        ),
    );
    let heard = world.socket.heard.take().unwrap_or_default();
    let (framed, rejected) = pushes(&heard, false);
    let records = world.socket.documents("roomRecords")?;
    let units = unit_count(&mut world.socket, "vaults", None)?
        + unit_count(&mut world.socket, "secrets", None)?;
    let failed: Vec<String> = world.socket.failed[failed_before..].to_vec();
    let deployed = world.deployed(&vault)?;
    let agree = world.peers.iter().all(|peer| both(peer, &written));
    let traced: Vec<String> = world
        .peers
        .iter()
        .flat_map(|peer| {
            peer.traces
                .iter()
                .map(move |trace| format!("{} {trace}", peer.user))
        })
        .collect();
    judged.check(
        "online",
        framed >= written.len() && records >= written.len() as u64 && failed.is_empty() && rejected.is_empty() && agree && deployed.iter().eq(written.keys()) && traced.is_empty(),
        format!(
            "{framed} frame(s) pushed as y, {records} room record(s) admitted, {units} unit(s), failed pushes {failed:?}, rejected {rejected:?}, traced {traced:?}; deployment {deployed:?}; alice shows {}, bob shows {}",
            world.peers.first().map_or_else(String::new, shows),
            world.peers.get(1).map_or_else(String::new, shows),
        ),
    );
    let secret = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["n"].as_f64() == Some(2.0))
        .and_then(|row| row["_id"].as_str().map(str::to_owned));
    let touched = match secret {
        Some(secret) => world
            .socket
            .write("paired:touch", &serde_json::json!({ "id": secret }))
            .map(drop)
            .and_then(|()| world.settle()),
        None => Err("the deployment holds no secret 2".to_owned()),
    };
    let units_after = unit_count(&mut world.socket, "vaults", None)?
        + unit_count(&mut world.socket, "secrets", None)?;
    let traced: Vec<String> = world
        .peers
        .iter()
        .flat_map(|peer| {
            peer.traces
                .iter()
                .map(move |trace| format!("{} {trace}", peer.user))
        })
        .collect();
    judged.check(
        "deployed",
        touched.is_ok() && traced.is_empty() && world.peers.iter().all(|peer| both(peer, &written)),
        format!(
            "the deployment's own write of the last secret's vault {}: {units_after} unit(s), traced {traced:?}; alice shows {}, bob shows {}",
            touched.as_ref().map_or_else(Clone::clone, |()| "committed".to_owned()),
            world.peers.first().map_or_else(String::new, shows),
            world.peers.get(1).map_or_else(String::new, shows),
        ),
    );
    let units_before = unit_count(&mut world.socket, "vaults", vault.as_str())?;
    let renamed = match &vault {
        Value::String(id) => world
            .socket
            .write("paired:rename", &serde_json::json!({ "id": id }))
            .map(drop)
            .and_then(|()| world.settle()),
        _ => Err("the vault's id is no string".to_owned()),
    };
    let audienced = unit_count(&mut world.socket, "vaults", vault.as_str())?;
    let traced: Vec<String> = world
        .peers
        .iter()
        .flat_map(|peer| {
            peer.traces
                .iter()
                .map(move |trace| format!("{} {trace}", peer.user))
        })
        .collect();
    judged.check(
        "audience",
        renamed.is_ok() && audienced > 0 && traced.is_empty() && world.peers.iter().all(|peer| both(peer, &written)),
        format!(
            "the deployment's own write of the vault row {}: {units_before} -> {audienced} unit(s) of the audience row, traced {traced:?}; alice shows {}, bob shows {}",
            renamed.as_ref().map_or_else(Clone::clone, |()| "committed".to_owned()),
            world.peers.first().map_or_else(String::new, shows),
            world.peers.get(1).map_or_else(String::new, shows),
        ),
    );
    let backup = dir.join("bob-backup");
    let restarted = world
        .restart_between(1, false, &|db| back_up(db, &backup))
        .and_then(|()| world.watch(1, &vault));
    judged.check(
        "restarted",
        restarted.is_ok() && world.peers.get(1).is_some_and(|peer| both(peer, &written)),
        format!(
            "bob shows {} after his core ended and reopened offline (keys {}){}",
            world.peers.get(1).map_or_else(String::new, shows),
            world.peers.get(1).map_or("", |bob| bob.state.as_str()),
            restarted.err().map_or_else(String::new, |error| format!(
                "; {error}: {} dial(s) in all",
                world.dials
            ))
        ),
    );
    judged.check(
        "reopened",
        world.peers.get(1).and_then(pages) == Some(vec![2, 1]),
        format!(
            "bob's tree after his core reopened offline: {:?}",
            world.peers.get(1).and_then(pages)
        ),
    );
    own_refused(&mut world, &vault, judged)?;
    carried(&mut world, pack, dir, &vault, judged)?;
    unloaded(&mut world, pack, dir, &vault, judged)?;
    accounted(&mut world, judged)?;
    custodied(&mut world, judged)?;
    resent(&mut world, &vault, judged)?;
    kept(&mut world, &vault, judged)?;
    halfopen(&mut world, &vault, judged)?;
    reset(&mut world, &vault, judged)?;
    let unsent = world.call(
        1,
        CallKind::Mutation,
        "vaults:write",
        &row(&vault, 4.0, "bob"),
    );
    let removal = world
        .call(
            0,
            CallKind::Mutation,
            "vaults:remove",
            &object(&[
                ("vault", vault.clone()),
                ("user", Value::String("bob".to_owned())),
            ]),
        )
        .and_then(|_| world.network(0, false));
    let before = world.sent.get(&(0, 1)).copied().unwrap_or(0);
    let after_removal = removal.and_then(|()| {
        world.call(
            0,
            CallKind::Mutation,
            "vaults:write",
            &row(&vault, 3.0, "alice"),
        )
    });
    let crossed = world.sent.get(&(0, 1)).copied().unwrap_or(0) - before;
    let withheld = world
        .peers
        .get(1)
        .and_then(Peer::shown)
        .is_some_and(|rows| !rows.contains_key(&3));
    judged.check(
        "removed",
        after_removal.is_ok() && crossed == 0 && withheld,
        format!(
            "alice removed bob, then wrote 3 offline: {}; {crossed} byte(s) crossed to bob; alice shows {}, bob shows {}; {} dial(s) in all; {}",
            after_removal.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            world.peers.first().map_or_else(String::new, shows),
            world.peers.get(1).map_or_else(String::new, shows),
            world.dials,
            world
                .peers
                .iter()
                .map(|peer| format!("{} keys [{}]", peer.user, peer.rings.join("; ")))
                .collect::<Vec<_>>()
                .join(", "),
        ),
    );
    learns(&mut world, &vault, &unsent.map(drop), judged)?;
    relocated(&mut world, &vault, judged)?;
    unopened(&mut world, &vault, judged);
    let raised = computed(&mut world, judged)?;
    superseded(&mut world, &raised, judged)?;
    sprouted(&mut world, judged)?;
    floated(&mut world, judged)?;
    argued(&mut world, judged)?;
    unplaced(&mut world, judged)?;
    pathed(&mut world, judged)?;
    defaulted(&mut world, judged)?;
    rooted(&mut world, judged)?;
    keyless(&mut world, judged)?;
    unrooted(&mut world, judged);
    bypassed(&mut world, judged);
    borne(&mut world, judged)?;
    stray(&mut world, judged)?;
    relayed(&mut world, judged)?;
    stamped(&mut world, judged)?;
    spread(&mut world, judged)?;
    orphaned(&mut world, judged)?;
    forged(&mut world, judged)?;
    reached(&mut world, judged)?;
    founded(&mut world, dir, judged)?;
    refounded(&mut world, dir, judged)?;
    twinned(&mut world, judged)?;
    shared(&mut world, judged)?;
    noted(&mut world, judged)?;
    renoted(&mut world, judged)?;
    leaked(&mut world, judged);
    deleted(&mut world, judged)?;
    plainfile(pack, dir, judged)?;
    let traced: Vec<String> = world
        .peers
        .iter()
        .flat_map(|peer| {
            peer.traces
                .iter()
                .map(move |trace| format!("{} {trace}", peer.user))
        })
        .collect();
    let overlaps: u32 = world.peers.iter().map(|peer| peer.overlaps).sum();
    judged.check(
        "traced",
        traced.is_empty() && overlaps == 0,
        format!(
            "{} failure(s) traced in all: {traced:?}; {overlaps} round(s) found two marker writes of one slot asked at once",
            traced.len()
        ),
    );
    restored(&mut world, &backup, judged)?;
    launched(&mut world, pack, dir, judged)?;
    left(&mut world, judged)?;
    returns(&mut world, judged)?;
    rolled(&mut world, 1, "early", dir, judged)?;
    let dana = Peer::new("dana", 6, Driven::apart(pack, &dir.join("dana"))?);
    world.peers.push(dana);
    let at = world.peers.len() - 1;
    world.peers.get_mut(at).ok_or("no dana")?.boot()?;
    world.settle()?;
    rolled(&mut world, at, "unframed", dir, judged)?;
    unbound(&mut world, at, judged)?;
    affixed(&mut world, judged)?;
    disclosed(&mut world, judged)?;
    world.socket.close();
    Ok(())
}

/// `unbound`: device `at`'s host cannot open its endpoint for its fresh core's `listen`, as a
/// socket that does not bind: the core reports the endpoint closed and traces the failure, asks
/// nothing more while nothing moved, and asks once more when the network returns, which opens it
/// (docs/spec/runtime/kernel.yaml, Listened; `principles.Events`).
fn unbound(world: &mut World, at: usize, judged: &mut Judged) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    peer.unbound = 1;
    peer.reach.clear();
    let (listens, before) = (peer.listens, peer.traces.len());
    world.restart_between(at, true, &|_| Ok(()))?;
    let peer = world.peers.get(at).ok_or("no such device")?;
    let (asked, refused, closed) = (peer.listens - listens, !peer.endpoint, peer.reach.clone());
    world.network(at, false)?;
    world.network(at, true)?;
    let peer = world.peers.get(at).ok_or("no such device")?;
    let again = peer.listens - listens;
    let traced: Vec<&String> = peer.traces.iter().skip(before).collect();
    judged.check(
        "unbound",
        asked == 1
            && refused
            && closed.starts_with("endpoint false")
            && again == 2
            && peer.endpoint
            && peer.reach.starts_with("endpoint true")
            && traced.len() == 1,
        format!(
            "{}'s fresh core asked {asked} listen(s) of a host whose socket did not bind and reported [{closed}]; her network back, it had asked {again} and reports [{}]; traced {traced:?}",
            peer.user, peer.reach,
        ),
    );
    Ok(())
}

/// `launched`: Carol's first launch, a vault created in the turn she signs in, while her keys
/// load: her membership insert waits for them, then applies (docs/spec/sync/keys.yaml, Added).
fn launched(world: &mut World, pack: &str, dir: &Path, judged: &mut Judged) -> Result<(), String> {
    let mut carol = Peer::new("carol", 5, Driven::apart(pack, &dir.join("carol"))?);
    carol.boot()?;
    let created = carol.driven.next_call();
    carol.driven.drive(vec![CoreInput::Call {
        call: created,
        request: CallRequest {
            stand: Stand::Provider {
                provider: carol.provider,
            },
            ..request(
                CallKind::Mutation,
                "vaults:create",
                &object(&[("run", Value::String("launched".to_owned()))]),
            )
        },
    }])?;
    world.peers.push(carol);
    let at = world.peers.len() - 1;
    let settled = world.settle();
    let answer = world
        .peers
        .get_mut(at)
        .and_then(|carol| carol.driven.settled(created));
    let held = world
        .socket
        .rows("vaultMembers")?
        .iter()
        .any(|row| row["user"] == "carol");
    judged.check(
        "launched",
        settled.is_ok() && matches!(answer, Some(CoreAnswer::Returned { .. })) && held,
        format!(
            "carol created a vault in the turn she signed in, before her keys loaded: {}; the deployment holds her membership {held}",
            match &answer {
                Some(CoreAnswer::Returned { .. }) => "returned".to_owned(),
                Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => format!(
                    "{} {}",
                    failure.code.as_deref().unwrap_or_default(),
                    failure.message
                ),
                _ => settled.err().unwrap_or_else(|| "never settled".to_owned()),
            }
        ),
    );
    Ok(())
}

/// `unmarked`: both offline, Alice's file system refuses her next marker write, then she writes
/// twice: the first write's frame waits behind the refused write and no link ends; her second
/// write's marker counts both frames, which then cross to Bob, and his list shows both rows
/// (docs/spec/storage/durability.md, Marker).
fn unmarked(
    world: &mut World,
    vault: &Value,
    written: &mut BTreeMap<u64, String>,
    judged: &mut Judged,
) -> Result<(), String> {
    let (unlinked, dials) = (world.unlinked, world.dials);
    let alice = world.peers.first_mut().ok_or("no alice")?;
    let failed = alice.failed.len();
    alice.unmarked = 1;
    let first = world.call(
        0,
        CallKind::Mutation,
        "vaults:write",
        &row(vault, 7.0, "alice"),
    );
    let held = world
        .peers
        .get(1)
        .and_then(Peer::shown)
        .is_some_and(|rows| !rows.contains_key(&7));
    let second = world.call(
        0,
        CallKind::Mutation,
        "vaults:write",
        &row(vault, 8.0, "alice"),
    );
    let bob = world.peers.get(1).ok_or("no bob")?;
    let shown = bob
        .shown()
        .is_some_and(|rows| rows.contains_key(&7) && rows.contains_key(&8));
    let bob = shows(bob);
    let alice = world.peers.first_mut().ok_or("no alice")?;
    let refused = alice.failed.len() - failed;
    judged.check(
        "unmarked",
        first.is_ok()
            && second.is_ok()
            && refused == 1
            && held
            && shown
            && world.unlinked == unlinked
            && world.dials == dials,
        format!(
            "alice wrote 7 then 8 offline, the first's marker write refused: {}, {}; {refused} marker write(s) refused; bob {} 7 before the second write, shows {bob} after; {} link(s) ended, {} dial(s) since",
            first.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            second.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            if held { "lacked" } else { "showed" },
            world.unlinked - unlinked,
            world.dials - dials,
        ),
    );
    alice
        .traces
        .retain(|trace| !trace.ends_with("Input/output error"));
    let (unlinked, dials, overlaps) = (world.unlinked, world.dials, alice.overlaps);
    let mut calls = Vec::new();
    for n in [9.0, 10.0] {
        let call = alice.driven.next_call();
        alice.driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "vaults:write", &row(vault, n, "alice")),
        }])?;
        calls.push(call);
    }
    world.settle()?;
    let alice = world.peers.first_mut().ok_or("no alice")?;
    let answered = calls.iter().all(|call| {
        matches!(
            alice.driven.settled(*call),
            Some(CoreAnswer::Returned { .. })
        )
    });
    let overlapped = alice.overlaps - overlaps;
    let bob = world.peers.get(1).ok_or("no bob")?;
    let shown = bob
        .shown()
        .is_some_and(|rows| rows.contains_key(&9) && rows.contains_key(&10));
    judged.check(
        "overlapped",
        answered
            && overlapped == 0
            && shown
            && world.unlinked == unlinked
            && world.dials == dials,
        format!(
            "alice wrote 9 and 10 offline in back-to-back turns, her host answering a round late: answered {answered}; {overlapped} round(s) found two of her marker writes asked at once; bob shows {}; {} link(s) ended, {} dial(s) since",
            shows(bob),
            world.unlinked - unlinked,
            world.dials - dials,
        ),
    );
    for n in [7, 8, 9, 10] {
        written.insert(n, "alice".to_owned());
    }
    Ok(())
}

/// `restored`: Bob's store, copied as a backup holds it when his core restarted, is restored over
/// his store once he has written room frames since, while his host's marker, which no backup
/// holds, keeps the count it last wrote: the store counts fewer room frames than the marker, so
/// his host empties his device slot and a fresh seed fills it, and his room author's turns are
/// never signed again under the key that signed them (docs/spec/sync/keys.yaml, Slot;
/// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Forked).
fn restored(world: &mut World, backup: &Path, judged: &mut Judged) -> Result<(), String> {
    let bob = world.peers.get(1).ok_or("no bob")?;
    let (key, rolled, marked) = (bob.key, bob.rolled, bob.markers.clone());
    let traced = bob.traces.len();
    let restored = world.restart_between(1, false, &|db| restore(backup, db));
    let bob = world.peers.get(1).ok_or("no bob")?;
    let counted: Vec<(u32, u32)> = marked
        .iter()
        .filter_map(|(name, before)| bob.markers.get(name).map(|after| (*before, *after)))
        .collect();
    let failed: Vec<&String> = bob.traces[traced.min(bob.traces.len())..]
        .iter()
        .filter(|trace| trace.starts_with("slot") || trace.starts_with("marker"))
        .collect();
    judged.check(
        "restored",
        restored.is_ok()
            && bob.rolled == rolled + 1
            && bob.key.is_some()
            && bob.key != key
            && !counted.is_empty()
            && counted.iter().all(|(before, after)| after < before)
            && failed.is_empty(),
        format!(
            "bob's store restored from the backup of his restart: {}; marker before -> after {counted:?}; {} slot(s) emptied by their marker; key {} -> {}; slot traces {failed:?}",
            restored.as_ref().map_or_else(Clone::clone, |()| "reopened".to_owned()),
            bob.rolled - rolled,
            key.map_or_else(String::new, |key| value::Hex::encode(&key[..4])),
            bob.key.map_or_else(String::new, |key| value::Hex::encode(&key[..4])),
        ),
    );
    Ok(())
}

fn back_up(db: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|error| error.to_string())?;
    for file in files(db)? {
        let name = file.file_name().ok_or("a store file with no name")?;
        std::fs::copy(&file, to.join(name)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn restore(from: &Path, db: &Path) -> Result<(), String> {
    for file in files(db)? {
        std::fs::remove_file(file).map_err(|error| error.to_string())?;
    }
    let dir = db.parent().ok_or("a store with no directory")?;
    for entry in std::fs::read_dir(from).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        std::fs::copy(entry.path(), dir.join(entry.file_name()))
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn files(db: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    let dir = db.parent().ok_or("a store with no directory")?;
    let name = db
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("a store with no name")?;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let file = entry.file_name();
        let file = file.to_string_lossy();
        if file == name || file.starts_with(&format!("{name}-")) {
            files.push(entry.path());
        }
    }
    Ok(files)
}

/// `carried`: a second device of Alice's signs in, shows its request, and her first device
/// approves it (docs/spec/sync/keys.yaml, Approved), so the logs seat it in the room; her first
/// device then writes offline, its lane down, and hands the record to the second by custody,
/// whose carried push sends the record's room frame (`y`) as the rooms took it, which the
/// component admits (docs/spec/sync/peers.yaml, Carried, Ranked).
fn carried(
    world: &mut World,
    pack: &str,
    dir: &Path,
    vault: &Value,
    judged: &mut Judged,
) -> Result<(), String> {
    let mut second = Peer::new("alice", 3, Driven::apart(pack, &dir.join("alice-second"))?);
    second.boot()?;
    world.peers.push(second);
    world.settle()?;
    let request = world
        .call(2, CallKind::Query, "_embedded/keys:state", &object(&[]))
        .and_then(|state| {
            state
                .get("request")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| "the second device shows no request".to_owned())
        });
    let approved = request.and_then(|text| {
        world
            .call(
                0,
                CallKind::Mutation,
                "_embedded/keys:unlock",
                &object(&[("value", Value::String(text))]),
            )
            .map(drop)
    });
    let held = approved.and_then(|()| world.hold(2, vault));
    let id = vault.as_str().unwrap_or_default();
    let second = world.peers.get(2);
    judged.check(
        "approved",
        held.is_ok()
            && second.is_some_and(|second| second.seats.iter().any(|room| room.audience == id)),
        format!(
            "the second device, approved after the vault existed and holding its row alone ({}): keys {}, rooms {:?}",
            held.as_ref().map_or_else(Clone::clone, |()| "held".to_owned()),
            second.map_or("", |second| second.state.as_str()),
            second.map_or_else(Vec::new, |second| second
                .seats
                .iter()
                .map(|room| room.audience.clone())
                .collect()),
        ),
    );
    let watched = held.and_then(|()| world.watch(2, vault));
    let linked = world.links.keys().any(|(near, _)| *near == 2);
    let records = world.socket.documents("roomRecords")?;
    let failed = world.socket.failed.len();
    world.socket.heard = Some(Vec::new());
    let wrote = watched.and_then(|()| {
        world.network(0, false)?;
        world.call(
            0,
            CallKind::Mutation,
            "vaults:write",
            &row(vault, 5.0, "alice"),
        )
    });
    let heard = world.socket.heard.take().unwrap_or_default();
    let (framed, rejected) = pushes(&heard, true);
    let admitted = world.socket.documents("roomRecords")? - records;
    let failed: Vec<String> = world.socket.failed[failed..].to_vec();
    let deployed = world.deployed(vault)?;
    judged.check(
        "carried",
        wrote.is_ok()
            && linked
            && framed > 0
            && admitted > 0
            && deployed.contains(&5)
            && rejected.is_empty()
            && failed.is_empty(),
        format!(
            "second device {} ({}), linked {linked}; alice wrote 5 offline: {}; {framed} frame(s) carried as y, {admitted} room record(s) admitted, rejected {rejected:?}, failed pushes {failed:?}; deployment {deployed:?}",
            world.peers.get(2).map_or("", |peer| peer.state.as_str()),
            world.peers.get(2).map_or_else(String::new, |peer| peer.reach.clone()),
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    world.network(0, true)
}

/// docs/spec/sync/peers.yaml, Keyrings, Room: alice's third device, whose host answers its slot
/// reads late, holds the vault row while its keys cannot load, then has its slot answered and is
/// approved: its keys meet the row they found held as they load, so it is seated in the vault's
/// room with no later change of the row.
fn unloaded(
    world: &mut World,
    pack: &str,
    dir: &Path,
    vault: &Value,
    judged: &mut Judged,
) -> Result<(), String> {
    let mut third = Peer::new("alice", 4, Driven::apart(pack, &dir.join("alice-third"))?);
    third.unanswered = Some(Vec::new());
    third.boot()?;
    world.peers.push(third);
    let at = world.peers.len() - 1;
    world.settle()?;
    let held = world.hold(at, vault);
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let unloaded = peer.state.clone();
    for (op, name, count) in peer.unanswered.take().unwrap_or_default() {
        let slotted = peer.slotted(op, &name, count);
        peer.inbox.push(slotted);
    }
    world.settle()?;
    let request = world
        .call(at, CallKind::Query, "_embedded/keys:state", &object(&[]))
        .and_then(|state| {
            state
                .get("request")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| "the third device shows no request".to_owned())
        });
    let approved = held.and(request).and_then(|text| {
        world
            .call(
                0,
                CallKind::Mutation,
                "_embedded/keys:unlock",
                &object(&[("value", Value::String(text))]),
            )
            .map(drop)
    });
    let settled = approved.and_then(|()| world.settle());
    let id = vault.as_str().unwrap_or_default();
    let third = world.peers.get(at);
    judged.check(
        "unloaded",
        settled.is_ok() && third.is_some_and(|third| third.seats.iter().any(|room| room.audience == id)),
        format!(
            "the third device held the vault row while its keys were {unloaded:?}, then was approved ({}): keys {}, rings [{}], rooms {:?}",
            settled.as_ref().map_or_else(Clone::clone, |()| "approved".to_owned()),
            third.map_or("", |third| third.state.as_str()),
            third.map_or_else(String::new, |third| third.rings.join("; ")),
            third.map_or_else(Vec::new, |third| third
                .seats
                .iter()
                .map(|room| room.audience.clone())
                .collect()),
        ),
    );
    Ok(())
}

/// docs/spec/sync/peers.yaml, Carried, Scope: a plain row, an account scope's, that alice's second
/// device renamed online while the deployment answered it late, then alice renamed offline over
/// what its frames showed her, holds alice's rename at the deployment once that device carried it,
/// and after her own reconnect: the carried record never lands before what it read.
fn accounted(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    const RUN: &str = "accounted";
    world.socket.write(
        "structured:create",
        &serde_json::json!({ "run": RUN, "name": "" }),
    )?;
    for at in [0, 2] {
        let peer = world.peers.get_mut(at).ok_or("no such device")?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch: SHEET,
            provider,
            request: request(
                CallKind::Query,
                "structured:held",
                &object(&[("run", Value::String(RUN.to_owned()))]),
            ),
            hosted: true,
        }])?;
    }
    world.settle()?;
    let named = |world: &mut World| -> Result<Option<String>, String> {
        Ok(world
            .socket
            .rows("sheets")?
            .iter()
            .find(|row| row["run"] == RUN)
            .and_then(|row| row["name"].as_str().map(str::to_owned)))
    };
    let rename = |world: &mut World, at: usize, name: &str| {
        world.call(
            at,
            CallKind::Mutation,
            "structured:rename",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("name", Value::String(name.to_owned())),
            ]),
        )
    };
    world.network(0, false)?;
    world.late = Some((2, "batch", Vec::new()));
    let mut typed = String::new();
    let mut second = Ok(());
    for _ in 0..3 {
        typed.push('a');
        second = second.and_then(|()| rename(world, 2, &typed).map(drop));
    }
    typed.push('b');
    world.socket.heard = Some(Vec::new());
    let wrote = second.and_then(|()| rename(world, 0, &typed));
    if let Some((slow, _, kept)) = world.late.take() {
        world
            .peers
            .get_mut(slow)
            .ok_or("no such device")?
            .driven
            .drive(kept)?;
    }
    world.settle()?;
    let heard = world.socket.heard.take().unwrap_or_default();
    let carries = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["carried"] == true
        })
        .count();
    let landed = named(world)?;
    let shown = world
        .peers
        .get(2)
        .and_then(|peer| peer.driven.shown(SHEET))
        .and_then(|bytes| Value::decode(bytes).ok())
        .and_then(|held| held.get("sheet")?.get("name")?.as_str().map(str::to_owned));
    world.network(0, true)?;
    let reconnected = named(world)?;
    let want = Some(typed.clone());
    judged.check(
        "accounted",
        wrote.is_ok() && carries > 0 && landed == want && shown == want && reconnected == want,
        format!(
            "her second device renamed a plain sheet 3 times, answered late, then alice renamed it {typed:?} offline: {}; {carries} carried push(es); the deployment's name {landed:?} after the carry, the carrier's {shown:?}, {reconnected:?} after her reconnect ({want:?} is the law)",
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `custodied`: alice renames the `accounted` sheet online while the deployment runs her push but
/// answers late, its record her writer's first, since her core crashed before it; her second device
/// renames it after her; then her core crashes again, so her store opens with its marker set and
/// takes a fresh writer, the record queued under the retired one (docs/spec/sync/reclaim.yaml,
/// Fresh). Offline, she hands it to her second device by custody, which pushes it under the writer
/// that minted it, so the deployment answers it from its receipt and her rename never runs over
/// her second device's again (docs/spec/sync/peers.yaml, Carried; docs/spec/mutations/admission.yaml,
/// Resend).
fn custodied(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    const RUN: &str = "accounted";
    let named = |world: &mut World| -> Result<Option<String>, String> {
        Ok(world
            .socket
            .rows("sheets")?
            .iter()
            .find(|row| row["run"] == RUN)
            .and_then(|row| row["name"].as_str().map(str::to_owned)))
    };
    let rename = |world: &mut World, at: usize, name: &str| {
        world.call(
            at,
            CallKind::Mutation,
            "structured:rename",
            &object(&[
                ("run", Value::String(RUN.to_owned())),
                ("name", Value::String(name.to_owned())),
            ]),
        )
    };
    world.crash(0, true)?;
    world.late = Some((0, "batch", Vec::new()));
    let first = rename(world, 0, "custodied").map(drop);
    let second = first.and_then(|()| rename(world, 2, "kept").map(drop));
    let before = named(world)?;
    world.crash(0, true)?;
    world.late = Some((0, "batch", Vec::new()));
    world.socket.heard = Some(Vec::new());
    world.network(0, false)?;
    world.late = None;
    let heard = world.socket.heard.take().unwrap_or_default();
    let carries = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["carried"] == true
        })
        .count();
    let handed = named(world)?;
    world.network(0, true)?;
    let reconnected = named(world)?;
    let want = Some("kept".to_owned());
    judged.check(
        "custodied",
        second.is_ok()
            && carries > 0
            && before == want
            && handed == want
            && reconnected == want,
        format!(
            "alice renamed the sheet, answered late, then her second device renamed it {want:?}: {}; the deployment's name {before:?}; her core crashed and she went offline: {carries} carried push(es), the name {handed:?} after the carry, {reconnected:?} after her reconnect ({want:?} is the law)",
            second.as_ref().map_or_else(Clone::clone, |()| "renamed".to_owned()),
        ),
    );
    Ok(())
}

/// `resent`: alice writes 12 online while the deployment runs her push but answers late, her core
/// restarts and she goes offline, so her second device carries the record the deployment already
/// admitted. The carried resend names the vault as the deployment's id or as alice minted it,
/// whichever its binder holds, and is answered from the receipt either way, never `reclaimed`, and
/// 12 runs once (docs/spec/sync/push.yaml, Lost; docs/spec/sync/peers.yaml, Carried).
fn resent(world: &mut World, vault: &Value, judged: &mut Judged) -> Result<(), String> {
    let runs = |world: &mut World| -> Result<usize, String> {
        Ok(world
            .socket
            .rows("secrets")?
            .iter()
            .filter(|row| row["n"].as_f64() == Some(12.0))
            .count())
    };
    world.late = Some((0, "batch", Vec::new()));
    let wrote = world
        .call(
            0,
            CallKind::Mutation,
            "vaults:write",
            &row(vault, 12.0, "alice"),
        )
        .map(drop);
    world.restart_between(0, true, &|_| Ok(()))?;
    world.late = Some((0, "batch", Vec::new()));
    world.socket.heard = Some(Vec::new());
    world.network(0, false)?;
    world.late = None;
    let heard = world.socket.heard.take().unwrap_or_default();
    let parsed: Vec<serde_json::Value> = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .collect();
    let carries = parsed
        .iter()
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["carried"] == true
        })
        .count();
    let outcomes: Vec<String> = parsed
        .iter()
        .filter(|frame| frame["type"] == "MutationResponse")
        .flat_map(|frame| {
            frame["result"]["answers"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|answer| answer["outcome"].as_str().unwrap_or("uncoded").to_owned())
        .collect();
    world.network(0, true)?;
    let ran = runs(world)?;
    judged.check(
        "resent",
        wrote.is_ok()
            && carries > 0
            && !outcomes.iter().any(|outcome| outcome == "reclaimed" || outcome == "taken")
            && ran == 1,
        format!(
            "alice wrote 12 online, answered late: {}; her core restarted and she went offline: {carries} carried push(es), answered {outcomes:?}; 12 ran {ran} time(s) after her reconnect (from its receipt, once, is the law)",
            wrote.as_ref().map_or_else(Clone::clone, |()| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `kept`: alice notes memo 13 offline, so her application holds the id her device minted, then
/// online saves a revision of it while the deployment runs her push but answers late; her core restarts and she goes offline, so her
/// second device carries the record the deployment already admitted. Its revision checkpoint names
/// the memo as the deployment's id or as alice minted it, whichever its binder holds, and the
/// resend is answered from its receipt either way, never `reclaimed` (docs/spec/sync/push.yaml,
/// Lost; docs/spec/mutations/admission.yaml, Claim).
fn kept(world: &mut World, vault: &Value, judged: &mut Judged) -> Result<(), String> {
    world.network(0, false)?;
    let memo = world.call(
        0,
        CallKind::Mutation,
        "vaults:note",
        &object(&[
            ("vault", vault.clone()),
            ("n", Value::Float64(13.0)),
            ("memo", Value::String("kept".to_owned())),
        ]),
    )?;
    world.network(0, true)?;
    world.late = Some((0, "batch", Vec::new()));
    let saved = world
        .call(
            0,
            CallKind::Mutation,
            "vaults:keep",
            &object(&[("memo", memo)]),
        )
        .map(drop);
    world.restart_between(0, true, &|_| Ok(()))?;
    world.late = Some((0, "batch", Vec::new()));
    world.socket.heard = Some(Vec::new());
    world.network(0, false)?;
    world.late = None;
    let heard = world.socket.heard.take().unwrap_or_default();
    let parsed: Vec<serde_json::Value> = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .collect();
    let checkpoints = parsed
        .iter()
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["carried"] == true
        })
        .flat_map(|frame| {
            frame["args"][0]["request"]["records"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|record| record["n"] == "vaults:keep")
        .count();
    let outcomes: Vec<String> = parsed
        .iter()
        .filter(|frame| frame["type"] == "MutationResponse")
        .flat_map(|frame| {
            frame["result"]["answers"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|answer| answer["outcome"].as_str().unwrap_or("uncoded").to_owned())
        .collect();
    world.network(0, true)?;
    judged.check(
        "kept",
        saved.is_ok()
            && checkpoints > 0
            && !outcomes
                .iter()
                .any(|outcome| outcome == "reclaimed" || outcome == "taken"),
        format!(
            "alice saved a revision of memo 13, answered late: {}; her core restarted and she went offline: {checkpoints} carried keep record(s), answered {outcomes:?} (from its receipt is the law)",
            saved.as_ref().map_or_else(Clone::clone, |()| "saved".to_owned()),
        ),
    );
    Ok(())
}

/// `reset`: the deployment refuses Bob's sockets while his network stays up, and Alice writes
/// online: her frame crosses the link and Bob's list shows her row, for a device whose socket is
/// lost answers from its store (docs/spec/sync/status.yaml, States; docs/spec/queries/watches.yaml,
/// Connected, Online; docs/spec/sync/peers.yaml, Room).
fn reset(world: &mut World, vault: &Value, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    world.network(1, true)?;
    let peer = world.peers.get_mut(1).ok_or("no bob")?;
    let provider = peer.provider;
    peer.driven.published = Some(Vec::new());
    peer.driven.drive(vec![CoreInput::Watch {
        watch: PAGED,
        provider,
        request: request(
            CallKind::Query,
            "vaults:page",
            &object(&[
                ("vault", vault.clone()),
                (
                    "paginationOpts",
                    object(&[("numItems", Value::Float64(64.0)), ("cursor", Value::Null)]),
                ),
            ]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    // The core numbers its own watches: the one this host's `PAGED` subscribes to.
    let own = world
        .peers
        .get(1)
        .and_then(|bob| bob.driven.published.as_ref())
        .and_then(|published| {
            published
                .iter()
                .find(|publication| publication.subscribers.contains(&PAGED))
                .map(|publication| publication.watch)
        })
        .ok_or("bob's page was never published")?;
    // The last publication, a loading one among them: `shown` keeps the last value through it.
    let paged = |world: &World| -> Option<Vec<u64>> {
        let last = world
            .peers
            .get(1)?
            .driven
            .published
            .as_ref()?
            .iter()
            .rev()
            .find(|publication| publication.watch == own)?;
        let Some(CoreAnswer::Returned { value }) = &last.answer else {
            return None;
        };
        let shown = Value::decode(value).ok()?;
        let Some(Value::Array(rows)) = shown.get("page") else {
            return None;
        };
        Some(
            rows.iter()
                .filter_map(|row| match row.get("n") {
                    Some(Value::Float64(n)) => Some(*n as u64),
                    _ => None,
                })
                .collect(),
        )
    };
    let before = world.peers.get(1).map_or_else(String::new, shows);
    let paged_before = paged(world);
    world.refuse(1, true)?;
    let paged_cut = paged(world);
    let cut = world.peers.get(1).map_or_else(String::new, shows);
    let sent = world.sent.get(&(0, 1)).copied().unwrap_or(0);
    let wrote = world.call(
        0,
        CallKind::Mutation,
        "vaults:write",
        &row(vault, 7.0, "alice"),
    );
    let crossed = world.sent.get(&(0, 1)).copied().unwrap_or(0) - sent;
    let paged_after = paged(world);
    let bob = world.peers.get(1).ok_or("no bob")?;
    let shown = bob.shown();
    judged.check(
        "reset",
        wrote.is_ok()
            && crossed > 0
            && shown.as_ref().is_some_and(|rows| rows.contains_key(&7))
            && paged_after.as_ref().is_some_and(|rows| rows.contains(&7)),
        format!(
            "bob showed {before} online and {cut} once the deployment reset his socket and refused the next, his page {paged_before:?} then {paged_cut:?}; alice wrote 7 online: {}; {crossed} byte(s) crossed to bob, who shows {} and his page {paged_after:?} (refused {}, page refused {})",
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            shows(bob),
            bob.driven.refused(LIST).unwrap_or("nothing"),
            bob.driven.refused(own).unwrap_or("nothing"),
        ),
    );
    world.refuse(1, false)?;
    world.network(1, false)
}

fn halfopen(world: &mut World, vault: &Value, judged: &mut Judged) -> Result<(), String> {
    let pair = world
        .links
        .iter()
        .find(|((near, _), (far, _))| (*near, *far) == (0, 2))
        .map(|(near, far)| (*near, *far));
    let Some((first, second)) = pair else {
        judged.check("halfopen", false, "alice's devices hold no link".to_owned());
        return Ok(());
    };
    let (dialer, acceptor) = if world.dialers.contains(&first) {
        (first, second)
    } else {
        (second, first)
    };
    world.links.remove(&dialer);
    world.links.remove(&acceptor);
    let dials = world.dials;
    world
        .peers
        .get_mut(dialer.0)
        .ok_or("no such device")?
        .inbox
        .push(CoreInput::Unlinked {
            link: dialer.1,
            ended: "idle".to_owned(),
        });
    let quiet = world.settle();
    let redials = world.dials - dials;
    let linked = world
        .links
        .iter()
        .filter(|((near, _), (far, _))| (*near, *far) == (0, 2))
        .count();
    let wrote = quiet.clone().and_then(|()| {
        world.network(0, false)?;
        world.call(
            0,
            CallKind::Mutation,
            "vaults:write",
            &row(vault, 6.0, "alice"),
        )
    });
    let deployed = world.deployed(vault)?;
    judged.check(
        "halfopen",
        quiet.is_ok() && wrote.is_ok() && linked == 1 && deployed.contains(&6),
        format!(
            "the link device {} dialed ended idle there alone: {}, {redials} dial(s) after, {linked} link(s) between alice's devices; alice wrote 6 offline: {}; deployment {deployed:?}",
            dialer.0,
            quiet.as_ref().map_or_else(Clone::clone, |()| "quiet".to_owned()),
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    quiet?;
    world.network(0, true)
}

/// The deployment's own write of the vault's tree without node `n`, as another client's.
fn prune(world: &mut World, vault: &Value, n: f64) -> Result<(), String> {
    let Value::String(id) = vault else {
        return Err("the vault's id is no string".to_owned());
    };
    world
        .socket
        .write("paired:prune", &serde_json::json!({ "id": id, "n": n }))
        .map(drop)
        .and_then(|()| world.settle())
}

/// `unlanded`: both offline, Alice moves the tree's second node first. Bob never wrote the tree,
/// but its online disclosure followed its canonical chunks, so her record folds offline over
/// keys both held. Bob shows `[2, 1]` offline and after both return. Alice then moves it back
/// online, and Bob plants and the deployment prunes a third node online
/// (docs/spec/sync/peers.yaml, Ranked).
fn unlanded(world: &mut World, vault: &Value, judged: &mut Judged) -> Result<(), String> {
    for at in 0..2 {
        world.network(at, false)?;
    }
    let before = world.transmitted;
    let wrote = world.call(0, CallKind::Mutation, "vaults:move", &moved(2.0, vault));
    let crossed = world.transmitted - before;
    let offline = world.peers.get(1).and_then(pages);
    for at in 0..2 {
        world.network(at, true)?;
    }
    let returned = world.peers.get(1).and_then(pages);
    judged.check(
        "unlanded",
        wrote.is_ok() && crossed > 0 && offline == Some(vec![2, 1]) && returned == Some(vec![2, 1]),
        format!(
            "alice moved 2 first offline: {}; {crossed} byte(s) crossed the link; bob, who never wrote the tree, showed {offline:?} offline and {returned:?} once both returned",
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    world.call(0, CallKind::Mutation, "vaults:move", &moved(1.0, vault))?;
    world.call(
        1,
        CallKind::Mutation,
        "vaults:plant",
        &object(&[("vault", vault.clone()), ("n", Value::Float64(3.0))]),
    )?;
    prune(world, vault, 3.0)
}

fn moved(n: f64, vault: &Value) -> Value {
    object(&[("vault", vault.clone()), ("n", Value::Float64(n))])
}

/// `refused`: Bob's own record the deployment rejects reaches every member's room order: his
/// settle decides its frame (`kernel::Rooms::settled`) and the verdict his device key signs takes
/// it out of Alice's offline view (docs/spec/sync/peers.yaml, Released). Bob ends offline.
fn own_refused(world: &mut World, vault: &Value, judged: &mut Judged) -> Result<(), String> {
    world.network(1, true)?;
    world.network(1, false)?;
    world.network(0, false)?;
    let wrote = world.call(1, CallKind::Mutation, "vaults:move", &moved(1.0, vault));
    let shown = world.peers.first().and_then(pages);
    prune(world, vault, 1.0)?;
    world.socket.heard = Some(Vec::new());
    world.network(1, true)?;
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let alice = world.peers.first().and_then(pages);
    let bob = world.peers.get(1).and_then(pages);
    judged.check(
        "refused",
        wrote.is_ok()
            && shown == Some(vec![1, 2])
            && rejected.len() == 1
            && alice == Some(vec![2, 1])
            && bob == Some(vec![2]),
        format!(
            "bob moved 1 first offline: {}; alice offline showed {shown:?}; the deployment pruned 1 and bob returned: rejected {rejected:?}; alice offline shows {alice:?}, bob online {bob:?}",
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    world.network(0, true)?;
    world.network(1, false)
}

/// `learns`: Bob, removed while offline, returns; his read of the vault's log is refused naming
/// the `Remove`, which his keys verify from the log they hold plus the entries the refusal carries
/// (docs/spec/sync/keys.yaml, Appended), so his verified log no longer admits his account and his
/// room leaves: no dial of his reaches Alice again, the write he made seated is pushed with its
/// frame, never vanished, and his list answers as the deployment answers any client
/// (docs/spec/sync/peers.yaml, Room; docs/spec/principles.yaml, `NoLoss`).
fn learns(
    world: &mut World,
    vault: &Value,
    unsent: &Result<(), String>,
    judged: &mut Judged,
) -> Result<(), String> {
    let failed = world.socket.failed.len();
    world.socket.heard = Some(Vec::new());
    let returned = world.network(1, true);
    let dialed = world.dialed.get(&1).copied().unwrap_or(0);
    let settled = returned.and_then(|()| world.settle());
    let redialed = world.dialed.get(&1).copied().unwrap_or(0) - dialed;
    let heard = world.socket.heard.take().unwrap_or_default();
    let (framed, rejected) = pushes(&heard, false);
    let failed: Vec<String> = world.socket.failed[failed..].to_vec();
    let deployed = world.deployed(vault)?;
    let alice = world.peers.first().and_then(|alice| alice.vault);
    let bob = world.peers.get(1).ok_or("no bob")?;
    let kept = deployed.contains(&4) || !rejected.is_empty();
    let answered = bob
        .shown()
        .is_some_and(|rows| rows.keys().copied().eq(deployed.iter().copied()));
    judged.check(
        "learns",
        unsent.is_ok()
            && framed > 0
            && settled.is_ok()
            && bob.vault.is_some_and(|(_, members)| members == 1)
            && redialed == 0
            && kept
            && answered
            && failed.is_empty(),
        format!(
            "bob wrote 4 seated, its push carrying {framed} frame(s): {}; returned: {}; bob's vault log {:?} (alice's {alice:?}), {} room route(s), {redialed} dial(s) after; rejected {rejected:?}, failed pushes {failed:?}; deployment {deployed:?}, bob shows {}",
            unsent.as_ref().map_or_else(Clone::clone, |()| "written".to_owned()),
            settled.as_ref().map_or_else(Clone::clone, |()| "settled".to_owned()),
            bob.vault,
            bob.rooms,
            shows(bob),
        ),
    );
    Ok(())
}

/// `relocated`: Alice, online, opens a second vault and moves her secret 1 into it
/// (`vaults:relocate`, which writes the row's `vault` alone): her device seals its pay again to the
/// second vault's newest generation, and the deployment swaps that envelope in after its replay
/// (docs/spec/sync/peers.yaml, Departed; docs/spec/fields/sealed.yaml, Audience), so her own
/// device and the deployment's copy open the pay under the second vault's keyring, the first
/// vault's list no longer holds the row, and no record is rejected.
fn relocated(world: &mut World, vault: &Value, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let failed = world.socket.failed.len();
    world.socket.heard = Some(Vec::new());
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(format!("{RUN}-second")))]),
    );
    let second = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(&format!("{RUN}-second")))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())));
    let secret = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["n"].as_f64() == Some(1.0))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())));
    let (Some(second), Some(secret)) = (second, secret) else {
        judged.check(
            "relocated",
            false,
            format!(
                "the deployment holds no second vault or no secret 1; alice's create {}",
                created
                    .as_ref()
                    .map_or_else(Clone::clone, |_| "answered".to_owned()),
            ),
        );
        return Ok(());
    };
    let moved = world.call(
        0,
        CallKind::Mutation,
        "vaults:relocate",
        &object(&[("secret", secret), ("vault", second.clone())]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let swapped = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
        .flat_map(|frame| {
            frame["args"][0]["request"]["records"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|record| record["j"].as_array().map_or(0, Vec::len))
        .sum::<usize>();
    let failed: Vec<String> = world.socket.failed[failed..].to_vec();
    let left = world.deployed(vault)?;
    let arrived = world.deployed(&second)?;
    let opened = world.call(
        0,
        CallKind::Query,
        "vaults:list",
        &object(&[("vault", second.clone())]),
    );
    let owner = opened.as_ref().ok().and_then(|rows| match rows {
        Value::Array(rows) => rows
            .iter()
            .find(|row| row.get("n") == Some(&Value::Float64(1.0)))
            .and_then(|row| row.get("pay"))
            .and_then(|pay| pay.get("owner"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    });
    judged.check(
        "relocated",
        created.is_ok()
            && moved.is_ok()
            && settled.is_ok()
            && swapped == 1
            && rejected.is_empty()
            && failed.is_empty()
            && !left.contains(&1)
            && arrived.contains(&1)
            && owner.as_deref() == Some("alice"),
        format!(
            "alice opened a second vault: {}; moved secret 1 into it: {}; {swapped} swap(s) pushed as j; rejected {rejected:?}, failed pushes {failed:?}; the first vault's deployment rows {left:?}, the second's {arrived:?}; alice's list of the second vault, the deployment's copy opened on her device: {}",
            created.as_ref().map_or_else(Clone::clone, |_| "created".to_owned()),
            moved.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            match (&opened, &owner) {
                (Err(error), _) => error.clone(),
                (Ok(_), Some(owner)) => format!("secret 1's pay names {owner}"),
                (Ok(rows), None) => format!("no secret 1 opened in {rows:?}"),
            },
        ),
    );
    Ok(())
}

/// `unopened`: Bob, removed from the vault, calls its list online: the rows sealed under the
/// generations he held open, and row 3, which Alice sealed after his removal, reads as its
/// envelope in place, so one value he cannot open refuses no answer
/// (docs/spec/fields/sealed.yaml, Delivered, Unkeyed).
fn unopened(world: &mut World, vault: &Value, judged: &mut Judged) {
    let listed = world.call(
        1,
        CallKind::Query,
        "vaults:list",
        &object(&[("vault", vault.clone())]),
    );
    let pays: BTreeMap<u64, &Value> = match &listed {
        Ok(Value::Array(rows)) => rows
            .iter()
            .filter_map(|row| match (row.get("n"), row.get("pay")) {
                (Some(Value::Float64(n)), Some(pay)) => Some((*n as u64, pay)),
                _ => None,
            })
            .collect(),
        _ => BTreeMap::new(),
    };
    let sealed = matches!(pays.get(&3), Some(Value::Bytes(_)));
    let opened = pays
        .iter()
        .filter(|(n, _)| **n != 3)
        .all(|(_, pay)| pay.get("owner").is_some());
    judged.check(
        "unopened",
        sealed && opened && pays.len() > 1,
        format!(
            "bob's list of the vault he left: {}",
            match &listed {
                Err(error) => error.clone(),
                Ok(_) => format!(
                    "{} row(s); row 3's pay {}; the rest opened {opened}",
                    pays.len(),
                    if sealed {
                        "an envelope"
                    } else {
                        "not an envelope"
                    }
                ),
            }
        ),
    );
}

/// The second vault and its secret 1, by their hosted ids, and the envelope the deployment holds
/// as that secret's pay, as Convex's JSON spells it.
fn second(world: &mut World) -> Result<(Value, Value, serde_json::Value), String> {
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(&format!("{RUN}-second")))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or("the deployment holds no second vault")?;
    let secret = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["n"].as_f64() == Some(1.0) && row["vault"].as_str() == vault.as_str())
        .ok_or("the second vault holds no secret 1")?;
    let id = secret["_id"]
        .as_str()
        .map(|id| Value::String(id.to_owned()))
        .ok_or("secret 1 has no id")?;
    Ok((vault, id, secret["pay"].clone()))
}

/// The salary of secret 1 as device `at`'s list of `vault` opens it.
fn salary(world: &mut World, at: usize, vault: &Value) -> Result<Option<f64>, String> {
    let listed = world.call(
        at,
        CallKind::Query,
        "vaults:list",
        &object(&[("vault", vault.clone())]),
    )?;
    let Value::Array(rows) = listed else {
        return Ok(None);
    };
    Ok(rows
        .iter()
        .find(|row| row.get("n") == Some(&Value::Float64(1.0)))
        .and_then(|row| row.get("pay"))
        .and_then(|pay| pay.get("salary"))
        .and_then(|salary| match salary {
            Value::Float64(salary) => Some(*salary),
            _ => None,
        }))
}

/// `computed`: Alice, online, raises secret 1's salary in one call (`vaults:raise`), whose handler
/// computes the new pay over the sealed one with `ctx.open`: her device seals the result at the
/// commit to the vault the row names and pushes it as the record's one after-image (`j`), the
/// deployment stores that envelope where its replay wrote the device's result, and her list opens
/// the raised salary from the deployment's copy (docs/spec/fields/sealed.yaml, Opened, Call).
fn computed(world: &mut World, judged: &mut Judged) -> Result<serde_json::Value, String> {
    world.network(0, true)?;
    let (vault, secret, before) = second(world)?;
    let was = salary(world, 0, &vault)?;
    let failed = world.socket.failed.len();
    world.socket.heard = Some(Vec::new());
    let raised = world.call(
        0,
        CallKind::Mutation,
        "vaults:raise",
        &object(&[("secret", secret), ("by", Value::Float64(1000.0))]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let images = after_images(&heard);
    let failed: Vec<String> = world.socket.failed[failed..].to_vec();
    let (_, _, after) = second(world)?;
    let now = salary(world, 0, &vault)?;
    let envelope = after["$bytes"]
        .as_str()
        .is_some_and(|bytes| bytes.len() > 64);
    judged.check(
        "computed",
        raised.is_ok()
            && settled.is_ok()
            && images == 1
            && rejected.is_empty()
            && failed.is_empty()
            && after != before
            && envelope
            && was.zip(now).is_some_and(|(was, now)| (now - was - 1000.0).abs() < 0.5),
        format!(
            "alice raised secret 1 by 1000: {}; {images} after-image(s) pushed as j; rejected {rejected:?}, failed pushes {failed:?}; the deployment's pay {} and {}; her list's salary {was:?} then {now:?}",
            raised.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            if after == before { "unchanged" } else { "replaced" },
            if envelope { "an envelope" } else { "no envelope" },
        ),
    );
    Ok(before)
}

/// docs/spec/sync/pages.yaml, Release: alice creates a vault offline, its membership row naming the
/// id her device minted; once the create settles, its answer carrying neither row back, and she
/// watches the vault, her `vaults:add` by the vault's hosted id runs on her device and finds her
/// membership row.
fn reached(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(1, true)?;
    world.network(0, false)?;
    let run = "paired-reached".to_owned();
    let minted = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run.clone()))]),
    )?;
    world.network(0, true)?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or("the deployment holds no vault of the run")?;
    world.watch(0, &vault)?;
    let added = world.call(
        0,
        CallKind::Mutation,
        "vaults:add",
        &object(&[
            ("vault", vault.clone()),
            ("user", Value::String("bob".to_owned())),
        ]),
    );
    judged.check(
        "reached",
        vault != minted && added.is_ok(),
        format!(
            "alice's vault minted {minted:?}, hosted {vault:?}; her add by the hosted id: {}",
            added.map_or_else(|error| error, |_| "added".to_owned())
        ),
    );
    Ok(())
}

/// `sprouted`: Alice, online, inserts a new secret 7 into the second vault whose pay her handler
/// computes over secret 1's with `ctx.open` (`vaults:sprout`): its after-image names the row by
/// the id her device minted, which the deployment's replay binds to the row its insert takes, so
/// the record lands, the deployment holds an envelope and her list opens the raised salary
/// (docs/spec/fields/sealed.yaml, Image; docs/spec/storage/ids.md, Minted).
fn sprouted(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (vault, secret, _) = second(world)?;
    let was = salary(world, 0, &vault)?;
    world.socket.heard = Some(Vec::new());
    let sprouted = world.call(
        0,
        CallKind::Mutation,
        "vaults:sprout",
        &object(&[
            ("secret", secret),
            ("n", Value::Float64(7.0)),
            ("by", Value::Float64(2.0)),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let images = after_images(&heard);
    let held = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["n"].as_f64() == Some(7.0) && row["vault"].as_str() == vault.as_str())
        .map(|row| row["pay"].clone());
    let envelope = held
        .as_ref()
        .is_some_and(|pay| pay["$bytes"].as_str().is_some_and(|bytes| bytes.len() > 64));
    let listed = world.call(
        0,
        CallKind::Query,
        "vaults:list",
        &object(&[("vault", vault)]),
    )?;
    let opened = match &listed {
        Value::Array(rows) => rows
            .iter()
            .find(|row| row.get("n") == Some(&Value::Float64(7.0)))
            .and_then(|row| row.get("pay"))
            .and_then(|pay| pay.get("salary"))
            .and_then(|salary| match salary {
                Value::Float64(salary) => Some(*salary),
                _ => None,
            }),
        _ => None,
    };
    judged.check(
        "sprouted",
        sprouted.is_ok()
            && settled.is_ok()
            && images == 1
            && rejected.is_empty()
            && envelope
            && was.zip(opened).is_some_and(|(was, now)| (now - was - 2.0).abs() < 0.5),
        format!(
            "alice inserted secret 7 computed over secret 1's sealed pay: {}; {images} after-image(s) pushed as j; rejected {rejected:?}; the deployment's pay {}; her list's salary of secret 1 {was:?}, of secret 7 {opened:?}",
            sprouted.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            if envelope { "an envelope" } else { "no envelope" },
        ),
    );
    Ok(())
}

/// `floated`: Alice, online, inserts ledger row 11 of the second vault by a nested call her handler
/// leaves un-awaited (`vaults:float`), a plain record, and in one sealed record a secret 12 computed
/// over secret 1's pay with ledger row 13 by such a call (`vaults:sprawl`). The deployment's replay
/// runs an un-awaited call before it decides the run's writes, so each insert takes the row its
/// device minted: both records land and, offline, her device finds each ledger row by the
/// deployment's id
/// (docs/spec/mutations/nested.yaml, Serial; docs/spec/fields/sealed.yaml, Image).
fn floated(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (vault, secret, _) = second(world)?;
    world.socket.heard = Some(Vec::new());
    let control = world.call(
        0,
        CallKind::Mutation,
        "vaults:ledger",
        &object(&[
            ("vault", vault.clone()),
            ("n", Value::Float64(10.0)),
            (
                "pay",
                object(&[
                    ("owner", Value::String("code".into())),
                    ("salary", Value::Float64(10.0)),
                ]),
            ),
        ]),
    );
    let floated = world.call(
        0,
        CallKind::Mutation,
        "vaults:float",
        &object(&[("vault", vault.clone()), ("n", Value::Float64(11.0))]),
    );
    let sprawled = world.call(
        0,
        CallKind::Mutation,
        "vaults:sprawl",
        &object(&[
            ("secret", secret),
            ("n", Value::Float64(12.0)),
            ("m", Value::Float64(13.0)),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let hosted: BTreeSet<String> = world
        .socket
        .rows("ledgers")?
        .into_iter()
        .filter(|row| row["vault"].as_str() == vault.as_str())
        .filter_map(|row| row["_id"].as_str().map(ToOwned::to_owned))
        .collect();
    let envelope = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["n"].as_f64() == Some(12.0) && row["vault"].as_str() == vault.as_str())
        .is_some_and(|row| row["pay"]["$bytes"].is_string());
    world.network(0, false)?;
    let mut named = BTreeSet::new();
    for id in &hosted {
        if let Ok(Value::Object(row)) = world.call(
            0,
            CallKind::Query,
            "vaults:entryOf",
            &object(&[("id", Value::String(id.clone()))]),
        ) && row.get("n").is_some()
        {
            named.insert(id.clone());
        }
    }
    world.network(0, true)?;
    judged.check(
        "floated",
        floated.is_ok()
            && sprawled.is_ok()
            && settled.is_ok()
            && rejected.is_empty()
            && control.is_ok()
            && hosted.len() == 3
            && envelope
            && named == hosted,
        format!(
            "control {control:?}; alice floated a ledger row: {}; sprawled a sealed secret and a floated ledger row: {}; rejected {rejected:?}; the deployment's ledger rows {hosted:?}, its secret 12 {}; offline her device finds by the hosted id {named:?}",
            floated.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            sprawled.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            if envelope { "an envelope" } else { "no envelope" },
        ),
    );
    Ok(())
}

/// `argued`: Alice adds a salary she passes as a sealed argument to secret 1's sealed pay in one
/// call: her device seals the argument at the call, and `ctx.open` opens it under the vault's
/// keyring as it opens the row's pay (docs/spec/fields/sealed.yaml, Opened, Call), so her list
/// shows the sum and the deployment stores one after-image naming both envelopes.
fn argued(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (vault, secret, _) = second(world)?;
    let was = salary(world, 0, &vault)?;
    world.socket.heard = Some(Vec::new());
    let added = world.call(
        0,
        CallKind::Mutation,
        "vaults:topUp",
        &object(&[
            ("secret", secret),
            ("vault", vault.clone()),
            (
                "pay",
                object(&[
                    ("owner", Value::String("alice".into())),
                    ("salary", Value::Float64(5.0)),
                ]),
            ),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let images = after_images(&heard);
    let now = salary(world, 0, &vault)?;
    judged.check(
        "argued",
        added.is_ok()
            && settled.is_ok()
            && images == 1
            && rejected.is_empty()
            && was.zip(now).is_some_and(|(was, now)| (now - was - 5.0).abs() < 0.5),
        format!(
            "alice added a sealed salary of 5 to secret 1: {}; {images} after-image(s) pushed as j; rejected {rejected:?}; her list's salary {was:?} then {now:?}",
            added.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `unplaced`: Alice adds a bonus she passes as a sealed argument whose validator sits at no table
/// field (`vaults:reward`): her device checks it against its own validator, seals it to the vault
/// its `vault` argument names, and opens it in `ctx.open` (docs/spec/fields/sealed.yaml, Call,
/// Bound), so her list shows the sum and the deployment stores one after-image.
fn unplaced(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (vault, secret, _) = second(world)?;
    let was = salary(world, 0, &vault)?;
    world.socket.heard = Some(Vec::new());
    let rewarded = world.call(
        0,
        CallKind::Mutation,
        "vaults:reward",
        &object(&[
            ("secret", secret),
            ("vault", vault.clone()),
            ("bonus", Value::Float64(7.0)),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let images = after_images(&heard);
    let now = salary(world, 0, &vault)?;
    judged.check(
        "unplaced",
        rewarded.is_ok()
            && settled.is_ok()
            && images == 1
            && rejected.is_empty()
            && was.zip(now).is_some_and(|(was, now)| (now - was - 7.0).abs() < 0.5),
        format!(
            "alice added an argument-only sealed bonus of 7 to secret 1: {}; {images} after-image(s) pushed as j; rejected {rejected:?}; her list's salary {was:?} then {now:?}",
            rewarded.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `plainfile`: a device of its own, offline, stores a plain file of `application/octet-stream`
/// whose bytes begin as a PNG's, names it in a plain argument and reads its URL. Its record states
/// it plain, so the device serves it as stored and never reads its bytes as an envelope
/// (docs/spec/fields/sealed.yaml, Stated, Served).
fn plainfile(pack: &str, dir: &Path, judged: &mut Judged) -> Result<(), String> {
    let mut driven = Driven::apart(pack, &dir.join("plainfile"))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    let png = [
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, b'I', b'H', b'D', b'R',
    ];
    let bytes: Vec<u8> = png.iter().copied().cycle().take(4096).collect();
    let stored = stored(&mut driven, 0x5A, &bytes, "application/octet-stream");
    let written = stored.is_ok();
    let storage_id = stored.unwrap_or_default();
    let run = Value::String(format!("{RUN}-plainfile"));
    let attached = driven.call(
        CallKind::Mutation,
        "attachments:attach",
        &object(&[
            ("run", run.clone()),
            ("n", Value::Float64(1.0)),
            ("file", Value::String(storage_id)),
        ]),
    );
    let read = driven.call(
        CallKind::Query,
        "attachments:urls",
        &object(&[("run", run)]),
    );
    let served = read
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .is_some_and(|rows| match rows {
            Value::Array(rows) => {
                rows.len() == 1
                    && rows
                        .iter()
                        .all(|row| row.get("url").and_then(Value::as_str).is_some())
            }
            _ => false,
        });
    judged.check(
        "plainfile",
        written && attached.is_ok() && served,
        format!(
            "a device stored a plain octet-stream file whose bytes begin as a PNG's: {}; named it plain: {}; its URL read: {}",
            if written { "stored" } else { "not stored" },
            attached.as_ref().map_or_else(Clone::clone, |_| "named".to_owned()),
            match &read {
                Ok(Some(rows)) => format!("{rows:?}"),
                Ok(None) => "never settled".to_owned(),
                Err(error) => error.clone(),
            },
        ),
    );
    Ok(())
}

/// A file of `bytes` stored on `driven` as an upload URL stores it, under the id `bits` mints.
fn stored(
    driven: &mut Driven,
    bits: u8,
    bytes: &[u8],
    content_type: &str,
) -> Result<String, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Stage { call, url: None }])?;
    let Some(CoreAnswer::Transfer {
        transfer: Some(transfer),
    }) = driven.settled(call)
    else {
        return Err("the core lent no stage".to_owned());
    };
    let _appended = driven.core.call(
        super::device::now(driven.step),
        &binding::store_transfer_append(transfer.op, bytes),
    );
    let storage_id = value::Minted {
        table: "_storage",
        bits: [bits; 16],
    }
    .text();
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Write {
        call,
        op: transfer.op,
        input: binding::FileStoreInput {
            storage_id: storage_id.clone(),
            content_type: Some(content_type.to_owned()),
            source: Some("generateUploadUrl".to_owned()),
            sha256: None,
            created_time: 1,
            updated_time: 1,
        },
    }])?;
    match driven.settled(call) {
        Some(CoreAnswer::Written { .. }) => Ok(storage_id),
        _ => Err(format!("file {storage_id} was not stored")),
    }
}

/// `affixed`: Alice, offline, seals file X to her second vault, then calls `vaults:attachTwo`
/// naming a fresh file Y and X under her first vault. X opens under no key of the first vault her
/// device holds, so it refuses the call `EMBEDDED_UNHELD` before either file's seal commits, and Y
/// stays unsealed: she then seals it to her second vault (docs/spec/fields/sealed.yaml, Attached;
/// docs/spec/storage/lifecycle.yaml, Stepped).
fn affixed(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, false)?;
    let (first, _) = vaulted(world, RUN)?;
    let (second, _) = vaulted(world, &format!("{RUN}-second"))?;
    let peer = world.peers.get_mut(0).ok_or("no such device")?;
    let x = stored(
        &mut peer.driven,
        0x3C,
        b"the x file's plaintext",
        "text/plain",
    )?;
    let y = stored(
        &mut peer.driven,
        0x3D,
        b"the y file's plaintext",
        "text/plain",
    )?;
    let attach = |vault: &Value, n: f64, file: &str| {
        object(&[
            ("vault", vault.clone()),
            ("n", Value::Float64(n)),
            ("file", Value::String(file.to_owned())),
        ])
    };
    let sealed_x = world.call(
        0,
        CallKind::Mutation,
        "vaults:attach",
        &attach(&second, 40.0, &x),
    );
    let both = world.call(
        0,
        CallKind::Mutation,
        "vaults:attachTwo",
        &object(&[
            ("vault", first),
            ("n", Value::Float64(41.0)),
            ("first", Value::String(y.clone())),
            ("second", Value::String(x)),
        ]),
    );
    let sealed_y = world.call(
        0,
        CallKind::Mutation,
        "vaults:attach",
        &attach(&second, 43.0, &y),
    );
    judged.check(
        "affixed",
        sealed_x.is_ok()
            && both
                .as_ref()
                .err()
                .is_some_and(|error| error.contains("EMBEDDED_UNHELD"))
            && sealed_y.is_ok(),
        format!(
            "alice sealed x to her second vault: {}; named a fresh y and x under her first: {}; then sealed y to her second vault: {}",
            sealed_x.as_ref().map_or_else(Clone::clone, |_| "sealed".to_owned()),
            both.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            sealed_y.as_ref().map_or_else(Clone::clone, |_| "sealed".to_owned()),
        ),
    );
    Ok(())
}

/// `orphaned`: Alice inserts a sealed vault and, in the same run, writes a plain pay into its
/// first row. Her device refuses the run `EMBEDDED_INVALID_ARGUMENT`, writing nothing, so it roots no
/// keyring for the vault the refused run inserted: the deployment holds as many keyrings after it
/// as before (docs/spec/fields/sealed.yaml, Audience, Image; docs/spec/sync/keys.yaml, Rooted).
fn orphaned(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let before = world.socket.rows("keyrings")?.len();
    world.socket.heard = Some(Vec::new());
    let found = world.call(
        0,
        CallKind::Mutation,
        "vaults:foundPlain",
        &object(&[
            ("run", Value::String(format!("{RUN}-orphaned"))),
            (
                "plain",
                object(&[
                    ("owner", Value::String("alice".into())),
                    ("salary", Value::Float64(1.0)),
                ]),
            ),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let after = world.socket.rows("keyrings")?.len();
    let vaults = world
        .socket
        .rows("vaults")?
        .into_iter()
        .filter(|row| row["run"].as_str() == Some(&format!("{RUN}-orphaned")))
        .count();
    judged.check(
        "orphaned",
        found
            .as_ref()
            .err()
            .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
            && settled.is_ok()
            && rejected.is_empty()
            && vaults == 0
            && after == before,
        format!(
            "alice wrote a plain pay into the sealed vault her run inserts: {}; rejected {rejected:?}; the deployment holds {vaults} such vault(s) and {before} keyring(s) before, {after} after",
            found.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `disclosed`: Alice, offline, stores a file and names it from a plain argument in her second
/// vault's sealed file field (`vaults:attachPlain`). The vault is keyed and the file's record
/// states it plain, so it would hold its bytes plain in a sealed audience: her device's run is
/// refused, committing nothing, so her store holds no row of it and the call is the deployment's
/// to decide (mutations/online.yaml, Deployment), which refuses it as well; once she is online
/// the deployment holds no row of it (docs/spec/fields/sealed.yaml, Audience, Attached, Stated).
fn disclosed(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (second, _) = vaulted(world, &format!("{RUN}-second"))?;
    world.network(0, false)?;
    let peer = world.peers.get_mut(0).ok_or("no such device")?;
    let file = stored(
        &mut peer.driven,
        0x4E,
        b"the plain file's plaintext",
        "text/plain",
    )?;
    world.socket.heard = Some(Vec::new());
    let named = world.call(
        0,
        CallKind::Mutation,
        "vaults:attachPlain",
        &object(&[
            ("vault", second.clone()),
            ("n", Value::Float64(50.0)),
            ("file", Value::String(file)),
        ]),
    );
    let local = world
        .call(
            0,
            CallKind::Query,
            "vaults:files",
            &object(&[("vault", second.clone())]),
        )
        .map(|rows| match rows {
            Value::Array(rows) => rows
                .iter()
                .filter(|row| matches!(row.get("n"), Some(Value::Float64(n)) if (*n - 50.0).abs() < 0.5))
                .count(),
            _ => 0,
        });
    let settled = world.network(0, true);
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let held: Vec<serde_json::Value> = world
        .socket
        .rows("sealedFiles")?
        .into_iter()
        .filter(|row| row["vault"].as_str() == second.as_str() && row["n"].as_f64() == Some(50.0))
        .collect();
    judged.check(
        "disclosed",
        named.is_err()
            && local == Ok(0)
            && settled.is_ok()
            && rejected.is_empty()
            && held.is_empty(),
        format!(
            "alice named a plain file in her keyed vault's sealed file field: {}; her store's rows of it {local:?}; rejected {rejected:?}; the deployment holds {held:?}",
            named.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `pathed`: Alice adds a bonus of 3 through `vaults:reward`'s twin under an export whose path is
/// past Convex's longest identifier while each of its components is within it, as Convex admits:
/// her device binds the argument to that path (docs/spec/fields/sealed.yaml, Bound), seals and
/// opens it, so her list shows the sum and the deployment stores one after-image.
fn pathed(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (vault, secret, _) = second(world)?;
    let was = salary(world, 0, &vault)?;
    world.socket.heard = Some(Vec::new());
    let rewarded = world.call(
        0,
        CallKind::Mutation,
        "vaults:rewardUnderAFunctionPathPastConvexsLongestIdentifierOfBytes",
        &object(&[
            ("secret", secret),
            ("vault", vault.clone()),
            ("bonus", Value::Float64(3.0)),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let images = after_images(&heard);
    let now = salary(world, 0, &vault)?;
    judged.check(
        "pathed",
        rewarded.is_ok()
            && settled.is_ok()
            && images == 1
            && rejected.is_empty()
            && was.zip(now).is_some_and(|(was, now)| (now - was - 3.0).abs() < 0.5),
        format!(
            "alice added a sealed bonus of 3 through a 66-byte function path: {}; {images} after-image(s) pushed as j; rejected {rejected:?}; her list's salary {was:?} then {now:?}",
            rewarded.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `defaulted`: Alice calls a default export, `secrets`, whose sealed `pay` argument's validator
/// sits at no table field and admits a text salary, and writes it to secret 1's sealed pay. The
/// argument is bound to `secrets:default`, which no table and field spell, so her device seals it
/// again to `secrets.pay` at the commit, checking that field's validator, and refuses the text
/// salary `EMBEDDED_INVALID_ARGUMENT`, writing nothing (docs/spec/fields/sealed.yaml, Call, Bound).
fn defaulted(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (vault, secret, before) = second(world)?;
    world.socket.heard = Some(Vec::new());
    let written = world.call(
        0,
        CallKind::Mutation,
        "secrets",
        &object(&[
            ("secret", secret),
            ("vault", vault),
            (
                "pay",
                object(&[
                    ("owner", Value::String("alice".into())),
                    ("salary", Value::String("high".into())),
                ]),
            ),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (pushed, rejected) = pushes(&heard, false);
    let (_, _, after) = second(world)?;
    judged.check(
        "defaulted",
        written
            .as_ref()
            .err()
            .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
            && settled.is_ok()
            && rejected.is_empty()
            && after == before,
        format!(
            "alice wrote a text salary through a default export's unplaced sealed argument: {}; {pushed} record(s) pushed, rejected {rejected:?}; the deployment's pay {}",
            written.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            if after == before { "unchanged" } else { "replaced" },
        ),
    );
    Ok(())
}

/// `rooted`: Alice, offline, creates a vault, writes a sealed pay into it and adds Bob. Her device
/// roots the vault's keyring under the id it minted, so it seals and opens the pay before the
/// vault's insert settles (docs/spec/sync/keys.yaml, Rooted, Hosted; docs/spec/fields/sealed.yaml,
/// Unkeyed). Back online, the deployment holds an envelope and her device names the hosted id
/// (`Named`), by which Bob finds the keyring and opens the pay: his read waits on the log's
/// entries while the wrap it answered names a generation they have not reached.
fn rooted(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-offline");
    world.network(1, true)?;
    world.network(0, false)?;
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run.clone()))]),
    );
    let minted = created.as_ref().ok().cloned().unwrap_or(Value::Null);
    let wrote = world.call(
        0,
        CallKind::Mutation,
        "vaults:write",
        &row(&minted, 1.0, "alice"),
    );
    let offline = salary(world, 0, &minted)?;
    let bob = world
        .peers
        .get(1)
        .map_or_default(|peer| peer.user.to_owned());
    let added = world.call(
        0,
        CallKind::Mutation,
        "vaults:add",
        &object(&[("vault", minted.clone()), ("user", Value::String(bob))]),
    );
    world.network(0, true)?;
    let settled = world.settle();
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())));
    let Some(vault) = vault else {
        judged.check(
            "rooted",
            false,
            format!(
                "the deployment holds no offline vault; create {}, write {}",
                created
                    .as_ref()
                    .map_or_else(Clone::clone, |_| "answered".to_owned()),
                wrote
                    .as_ref()
                    .map_or_else(Clone::clone, |_| "answered".to_owned()),
            ),
        );
        return Ok(());
    };
    let envelope = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["vault"].as_str() == vault.as_str())
        .is_some_and(|row| row["pay"]["$bytes"].is_string());
    let opened = salary(world, 1, &vault);
    judged.check(
        "rooted",
        wrote.is_ok()
            && offline.is_some_and(|salary| (salary - 1.0).abs() < 0.5)
            && added.is_ok()
            && settled.is_ok()
            && envelope
            && matches!(opened, Ok(Some(salary)) if (salary - 1.0).abs() < 0.5),
        format!(
            "alice created a vault offline: {}; wrote a sealed pay into it: {}; her list offline {offline:?}; added bob: {}; online the deployment's pay {}; bob's list {opened:?}",
            created.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            added.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            if envelope { "an envelope" } else { "no envelope" },
        ),
    );
    Ok(())
}

/// `keyless`: Alice creates an open vault, adds Bob and writes a pay into it. The vault's row
/// states its audience keyless, so its sealed field holds the plain value: the deployment holds the
/// pay itself, no `Key` is ever appended, and Bob reads it (docs/spec/fields/sealed.yaml, Audience;
/// docs/spec/sync/keys.yaml, Generation).
#[expect(
    clippy::too_many_lines,
    reason = "one keyless vault's write, its rings, Bob's read and the deployment's weighing"
)]
fn keyless(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-keyless");
    world.network(0, true)?;
    world.network(1, true)?;
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String(run.clone())),
            ("open", Value::Boolean(true)),
        ]),
    );
    let vault = created.as_ref().ok().cloned().unwrap_or(Value::Null);
    let bob = world
        .peers
        .get(1)
        .map_or_default(|peer| peer.user.to_owned());
    let added = world.call(
        0,
        CallKind::Mutation,
        "vaults:add",
        &object(&[("vault", vault.clone()), ("user", Value::String(bob))]),
    );
    let written = row(&vault, 1.0, "alice");
    let wrote = world.call(0, CallKind::Mutation, "vaults:write", &written);
    let settled = world.settle();
    let hosted = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())));
    let held = hosted.as_ref().and_then(|hosted| {
        world
            .socket
            .rows("secrets")
            .ok()?
            .into_iter()
            .find(|row| row["vault"].as_str() == hosted.as_str())
            .map(|row| row["pay"].clone())
    });
    let plain = held
        .as_ref()
        .is_some_and(|pay| pay["salary"].as_f64() == Some(1.0));
    let rings: Vec<serde_json::Value> = world
        .socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| {
            hosted
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(|hosted| ring["row"].as_str() == Some(hosted))
        })
        .collect();
    let keys = rings
        .iter()
        .filter(|ring| {
            ring["generations"]
                .as_u64()
                .is_some_and(|generations| generations > 0)
        })
        .count();
    let opened = match &hosted {
        Some(hosted) => salary(world, 1, hosted),
        None => Ok(None),
    };
    // docs/spec/fields/sealed.yaml, Redacted
    let weigh = |world: &mut World, salary: serde_json::Value| {
        world.socket.write(
            "paired:weigh",
            &serde_json::json!({
                "vault": hosted.as_ref().and_then(Value::as_str),
                "pay": { "owner": "alice", "salary": salary },
            }),
        )
    };
    let wrong = weigh(world, serde_json::json!("high"));
    let right = weigh(world, serde_json::json!(2.0));
    let weighed = wrong
        .as_ref()
        .err()
        .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
        && right.is_ok();
    judged.check(
        "keyless",
        wrote.is_ok()
            && added.is_ok()
            && settled.is_ok()
            && plain
            && keys == 0
            && rings.len() == 1
            && matches!(opened, Ok(Some(salary)) if (salary - 1.0).abs() < 0.5)
            && weighed,
        format!(
            "alice created an open vault: {}; added bob: {}; wrote a pay: {}; the deployment's pay {held:?}; {} ring(s) of it, {keys} keyed; bob's list {opened:?}; the deployment weighed a pay whose salary is text: {}, a number: {}",
            created.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
            added.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            rings.len(),
            wrong.as_ref().map_or_else(Clone::clone, |_| "admitted".to_owned()),
            right.as_ref().map_or_else(Clone::clone, |_| "admitted".to_owned()),
        ),
    );
    Ok(())
}

/// A secret the deployment holds: its `n`, its id and its pay.
type Secret = (f64, Value, serde_json::Value);

/// The secrets of the vault of `run`: the vault's hosted id and each secret's `n`, id and pay.
fn vaulted(world: &mut World, run: &str) -> Result<(Value, Vec<Secret>), String> {
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or_else(|| format!("the deployment holds no vault of {run}"))?;
    let secrets = world
        .socket
        .rows("secrets")?
        .into_iter()
        .filter(|row| row["vault"].as_str() == vault.as_str())
        .filter_map(|row| {
            Some((
                row["n"].as_f64()?,
                Value::String(row["_id"].as_str()?.to_owned()),
                row["pay"].clone(),
            ))
        })
        .collect();
    Ok((vault, secrets))
}

/// `stamped`: Alice writes a pay her handler makes, a `ctx.open` with no inputs, into a sealed
/// vault and into an open one. It is plain on each side, so her device refuses the sealed vault's
/// `EMBEDDED_INVALID_ARGUMENT`, writing nothing, as the deployment would, and writes the open
/// vault's plain (docs/spec/fields/sealed.yaml, Opened, Audience, Image).
fn stamped(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (sealed, _, _) = second(world)?;
    let (open, _) = vaulted(world, &format!("{RUN}-keyless"))?;
    world.socket.heard = Some(Vec::new());
    let stamp = |vault: &Value| object(&[("vault", vault.clone()), ("n", Value::Float64(9.0))]);
    let keyed = world.call(0, CallKind::Mutation, "vaults:stamp", &stamp(&sealed));
    let keyless = world.call(0, CallKind::Mutation, "vaults:stamp", &stamp(&open));
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let held = |world: &mut World, run: &str| {
        vaulted(world, run).map(|(_, secrets)| {
            secrets
                .into_iter()
                .find(|(n, _, _)| (*n - 9.0).abs() < 0.5)
                .map(|(_, _, pay)| pay)
        })
    };
    let in_sealed = held(world, &format!("{RUN}-second"))?;
    let in_open = held(world, &format!("{RUN}-keyless"))?;
    judged.check(
        "stamped",
        keyed
            .as_ref()
            .err()
            .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
            && keyless.is_ok()
            && settled.is_ok()
            && rejected.is_empty()
            && in_sealed.is_none()
            && in_open
                .as_ref()
                .is_some_and(|pay| pay["salary"].as_f64() == Some(9.0)),
        format!(
            "alice stamped a made pay into a sealed vault: {}; into an open one: {}; rejected {rejected:?}; the deployment's sealed vault holds {in_sealed:?}, its open one {in_open:?}",
            keyed.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            keyless.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `spread`: Alice passes a pay as a sealed argument naming no audience argument, writes it to a
/// secret of an open vault and a `ctx.open` over it to a secret of a sealed one. Its commit leaves
/// it plain, the open vault's, so the deployment computes that call over a plain input and could
/// not store its result sealed: her device refuses the call `EMBEDDED_INVALID_ARGUMENT`, writing
/// nothing (docs/spec/fields/sealed.yaml, Call, Opened).
fn spread(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    let (_, sealed) = vaulted(world, &format!("{RUN}-second"))?;
    let (_, open) = vaulted(world, &format!("{RUN}-keyless"))?;
    let first = |secrets: &[(f64, Value, serde_json::Value)]| {
        secrets
            .iter()
            .find(|(n, _, _)| (*n - 1.0).abs() < 0.5)
            .map(|(_, id, pay)| (id.clone(), pay.clone()))
    };
    let (Some((secret, was)), Some((other, plain))) = (first(&sealed), first(&open)) else {
        judged.check(
            "spread",
            false,
            "no secret 1 in the sealed and the open vault".to_owned(),
        );
        return Ok(());
    };
    world.socket.heard = Some(Vec::new());
    let spread = world.call(
        0,
        CallKind::Mutation,
        "vaults:spread",
        &object(&[
            ("secret", secret),
            ("open", other),
            (
                "pay",
                object(&[
                    ("owner", Value::String("alice".into())),
                    ("salary", Value::Float64(4.0)),
                ]),
            ),
        ]),
    );
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let (_, rejected) = pushes(&heard, false);
    let (_, sealed) = vaulted(world, &format!("{RUN}-second"))?;
    let (_, open) = vaulted(world, &format!("{RUN}-keyless"))?;
    let kept = first(&sealed).is_some_and(|(_, now)| now == was)
        && first(&open).is_some_and(|(_, now)| now == plain);
    judged.check(
        "spread",
        spread
            .as_ref()
            .err()
            .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
            && settled.is_ok()
            && rejected.is_empty()
            && kept,
        format!(
            "alice spread an unaudienced sealed pay over an open and a sealed vault: {}; rejected {rejected:?}; both secrets as they were: {kept}",
            spread.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `unrooted`: the deployment's own code inserts a sealed vault, which no device roots, and then
/// writes a plain pay into it, weighs a plain pay against it, and does both again once it deleted
/// the vault: each is refused `EMBEDDED_INVALID_ARGUMENT`, since only a keyless root makes a row
/// keyless and a row no root names is keyed. The same code inserting a sealed vault and a plain pay
/// into it in one transaction is refused too, decided by the field its own insert wrote, and an
/// open vault so inserted holds its plain pay (docs/spec/fields/sealed.yaml, Rooted, Redacted).
fn unrooted(world: &mut World, judged: &mut Judged) {
    let run = format!("{RUN}-unrooted");
    let pay = serde_json::json!({ "owner": "alice", "salary": 3.0 });
    let refused = |answer: &Result<serde_json::Value, String>| {
        answer
            .as_ref()
            .err()
            .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
    };
    let said = |answer: &Result<serde_json::Value, String>| {
        answer
            .as_ref()
            .map_or_else(Clone::clone, |_| "written".to_owned())
    };
    let planted = world.socket.write(
        "paired:plant",
        &serde_json::json!({ "run": run, "kind": "sealed" }),
    );
    let vault = planted.clone().unwrap_or(serde_json::Value::Null);
    let stow = |world: &mut World| {
        world.socket.write(
            "paired:stow",
            &serde_json::json!({ "vault": vault, "pay": pay }),
        )
    };
    let weigh = |world: &mut World| {
        world.socket.write(
            "paired:weigh",
            &serde_json::json!({ "vault": vault, "pay": pay }),
        )
    };
    let stowed = stow(world);
    let weighed = weigh(world);
    let dropped = world
        .socket
        .write("paired:drop", &serde_json::json!({ "id": vault }));
    let gone_stowed = stow(world);
    let gone_weighed = weigh(world);
    let at_once = world.socket.write(
        "paired:plant",
        &serde_json::json!({ "run": format!("{run}-once"), "kind": "sealed", "pay": pay }),
    );
    let open = world.socket.write(
        "paired:plant",
        &serde_json::json!({ "run": format!("{run}-open"), "kind": "open", "pay": pay }),
    );
    let held = open.as_ref().ok().and_then(|open| {
        world
            .socket
            .rows("secrets")
            .ok()?
            .into_iter()
            .find(|row| row["vault"] == *open)
            .map(|row| row["pay"].clone())
    });
    judged.check(
        "unrooted",
        planted.is_ok()
            && refused(&stowed)
            && refused(&weighed)
            && dropped.is_ok()
            && refused(&gone_stowed)
            && refused(&gone_weighed)
            && refused(&at_once)
            && held.as_ref().is_some_and(|held| {
                held["owner"] == pay["owner"] && held["salary"].as_f64() == pay["salary"].as_f64()
            }),
        format!(
            "the deployment planted a sealed vault: {}; its plain pay into it: {}; weighed against it: {}; deleted it: {}; then its plain pay: {}; weighed: {}; a sealed vault and its plain pay in one transaction: {}; an open one: {}, holding {held:?}",
            said(&planted),
            said(&stowed),
            said(&weighed),
            said(&dropped),
            said(&gone_stowed),
            said(&gone_weighed),
            said(&at_once),
            said(&open),
        ),
    );
}

/// `replaced`, `scrawled`, `rehomed`, `flipped`: the deployment's own code inserts an open vault
/// with a plain pay and a plain memo, which its transaction admits; once that commits, no root
/// names the vault, so it is keyed. A replace writing the pay plain again, a patch of the memo's
/// collaborative text alone, plain, and a patch moving the plain pay into a sealed vault, naming
/// no sealed field, are each refused `EMBEDDED_INVALID_ARGUMENT`; so is one transaction that
/// inserts an open vault and a plain pay into it and then makes the vault sealed, or deletes it,
/// since what the transaction commits is what is checked (docs/spec/fields/sealed.yaml, Rooted,
/// Audience).
fn bypassed(world: &mut World, judged: &mut Judged) {
    let run = format!("{RUN}-bypassed");
    let pay = serde_json::json!({ "owner": "alice", "salary": 5.0 });
    let refused = |answer: &Result<serde_json::Value, String>| {
        answer
            .as_ref()
            .err()
            .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
    };
    let said = |answer: &Result<serde_json::Value, String>| {
        answer
            .as_ref()
            .map_or_else(Clone::clone, |_| "written".to_owned())
    };
    let furnished = world.socket.write(
        "paired:furnish",
        &serde_json::json!({ "run": run, "pay": pay, "text": "plain" }),
    );
    let made = furnished.clone().unwrap_or(serde_json::Value::Null);
    let sealed = world.socket.write(
        "paired:plant",
        &serde_json::json!({ "run": format!("{run}-sealed"), "kind": "sealed" }),
    );
    let rewritten = world.socket.write(
        "paired:rewrite",
        &serde_json::json!({ "id": made["secret"], "pay": pay }),
    );
    judged.check(
        "replaced",
        furnished.is_ok() && refused(&rewritten),
        format!(
            "the deployment furnished an open vault with a plain pay: {}; then replaced the pay plain: {}",
            said(&furnished),
            said(&rewritten),
        ),
    );
    let scrawled = world.socket.write(
        "paired:scrawl",
        &serde_json::json!({ "id": made["memo"], "text": "again" }),
    );
    judged.check(
        "scrawled",
        furnished.is_ok() && refused(&scrawled),
        format!(
            "the deployment patched the memo's collaborative text alone, plain: {}",
            said(&scrawled),
        ),
    );
    let rehomed = world.socket.write(
        "paired:rehome",
        &serde_json::json!({ "id": made["secret"], "vault": sealed.clone().unwrap_or_default() }),
    );
    judged.check(
        "rehomed",
        sealed.is_ok() && refused(&rehomed),
        format!(
            "the deployment planted a sealed vault: {}; then moved the plain pay into it: {}",
            said(&sealed),
            said(&rehomed),
        ),
    );
    let flips = ["sealed", "deleted"].map(|ending| {
        world.socket.write(
            "paired:flip",
            &serde_json::json!({ "run": format!("{run}-{ending}"), "pay": pay, "ending": ending }),
        )
    });
    judged.check(
        "flipped",
        flips.iter().all(refused),
        format!(
            "one transaction inserted an open vault and a plain pay, then made it sealed: {}; then deleted it: {}",
            said(&flips[0]),
            said(&flips[1]),
        ),
    );
}

/// `nested`, `drifted`: the deployment's own code runs, as a nested call, a mutation that inserts an
/// open vault and a plain pay into it and then makes the vault sealed; and in one transaction it
/// moves a memo holding an envelope into an open vault it inserts, writes the memo's collaborative
/// text plain there, and moves it back to its sealed vault. Each is refused `EMBEDDED_INVALID_ARGUMENT`: the outermost run
/// checks every row a nested call admitted keyless, and a move checks the text the transaction
/// last wrote (docs/spec/fields/sealed.yaml, Rooted).
fn leaked(world: &mut World, judged: &mut Judged) {
    let run = format!("{RUN}-leaked");
    let refused = |answer: &Result<serde_json::Value, String>| {
        answer
            .as_ref()
            .err()
            .is_some_and(|error| error.contains("EMBEDDED_INVALID_ARGUMENT"))
    };
    let said = |answer: &Result<serde_json::Value, String>| {
        answer
            .as_ref()
            .map_or_else(Clone::clone, |_| "written".to_owned())
    };
    let nested = world.socket.write(
        "paired:nest",
        &serde_json::json!({ "run": format!("{run}-nested"), "pay": { "owner": "alice", "salary": 8.0 } }),
    );
    judged.check(
        "nested",
        refused(&nested),
        format!(
            "a nested call inserted an open vault and a plain pay, then made it sealed: {}",
            said(&nested)
        ),
    );
    let enveloped = world.socket.rows("memos").ok().and_then(|rows| {
        rows.into_iter()
            .find(|row| row["memo"].get("$bytes").is_some())
            .map(|row| row["_id"].clone())
    });
    let drifted = world.socket.write(
        "paired:drift",
        &serde_json::json!({ "id": enveloped.clone().unwrap_or_default(), "text": "plain" }),
    );
    judged.check(
        "drifted",
        enveloped.is_some() && refused(&drifted),
        format!(
            "one transaction moved a sealed memo {enveloped:?} into an open vault, wrote its text plain and moved it back: {}",
            said(&drifted)
        ),
    );
}

/// `borne`: Alice creates an open vault online, and the deployment's own code writes a plain pay
/// into it the moment the vault lands, before any later turn of hers: her root rode with the push
/// that inserted the vault, so no transaction saw the vault unrooted and the write is admitted;
/// the one record that inserted it carried the root's call (docs/spec/sync/keys.yaml, Borne; docs/spec/fields/sealed.yaml, Rooted).
fn borne(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-borne");
    world.network(0, true)?;
    world.socket.heard = Some(Vec::new());
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String(run.clone())),
            ("open", Value::Boolean(true)),
        ]),
    );
    let mut landed = None;
    for _ in 0..ROUNDS {
        landed = world
            .socket
            .rows("vaults")?
            .into_iter()
            .find(|row| row["run"].as_str() == Some(run.as_str()))
            .and_then(|row| row["_id"].as_str().map(ToOwned::to_owned));
        if landed.is_some() || !world.serve(0)? {
            break;
        }
    }
    let stowed = landed.as_ref().map(|vault| {
        world.socket.write(
            "paired:stow",
            &serde_json::json!({ "vault": vault, "pay": { "owner": "alice", "salary": 4.0 } }),
        )
    });
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let carried = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
        .flat_map(|frame| {
            frame["args"][0]["request"]["records"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|record| {
            record["g"]
                .as_array()
                .is_some_and(|roots| !roots.is_empty())
        })
        .count();
    judged.check(
        "borne",
        created.is_ok() && settled.is_ok() && matches!(stowed, Some(Ok(_))) && carried == 1,
        format!(
            "alice created an open vault: {}; it landed as {landed:?}; the deployment's plain pay into it then: {}; records carrying a root {carried}",
            created.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
            stowed.map_or_else(|| "never landed".to_owned(), |stowed| stowed.map_or_else(|error| error, |_| "written".to_owned())),
        ),
    );
    Ok(())
}

/// `relayed`: Alice, offline, creates an open vault, which roots it keyless, while Bob, online
/// and linked to her, carries her record to the deployment without its root, which never leaves
/// her keyring store. Back online, her own push of the record carries the root and is answered as
/// a receipt of the copy Bob landed: the component appends the root then, since Alice authored the
/// record and no root names the vault, so the deployment's own plain pay into the vault is admitted
/// (docs/spec/sync/keys.yaml, Borne).
fn relayed(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-relayed");
    world.network(0, false)?;
    world.network(1, false)?;
    world.socket.heard = Some(Vec::new());
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String(run.clone())),
            ("open", Value::Boolean(true)),
        ]),
    );
    let mut landed = None;
    for _ in 0..ROUNDS {
        landed = world
            .socket
            .rows("vaults")?
            .into_iter()
            .find(|row| row["run"].as_str() == Some(run.as_str()))
            .and_then(|row| row["_id"].as_str().map(ToOwned::to_owned));
        if landed.is_some() || !world.serve(1)? {
            break;
        }
    }
    world.network(0, true)?;
    let settled = world.settle();
    world.network(1, true)?;
    let landed = landed.or(world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(ToOwned::to_owned)));
    let heard = world.socket.heard.take().unwrap_or_default();
    let relays = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| {
            frame["type"] == "Mutation"
                && frame["udfPath"] == "embedded:push"
                && frame["args"][0]["request"]["carried"] == true
        })
        .count();
    let rings = world
        .socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| {
            ring["status"]["kind"] == "keyless"
                && landed
                    .as_deref()
                    .is_some_and(|hosted| ring["row"].as_str() == Some(hosted))
        })
        .count();
    let stowed = landed.as_ref().map(|vault| {
        world.socket.write(
            "paired:stow",
            &serde_json::json!({ "vault": vault, "pay": { "owner": "alice", "salary": 5.0 } }),
        )
    });
    judged.check(
        "relayed",
        created.is_ok()
            && settled.is_ok()
            && relays > 0
            && rings == 1
            && matches!(stowed, Some(Ok(_))),
        format!(
            "alice created an open vault offline: {}; bob carried it ({relays} relayed push(es)), it landed as {landed:?}; keyless rings of it {rings}; the deployment's plain pay into it then: {}",
            created.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
            stowed.map_or_else(|| "never landed".to_owned(), |stowed| stowed.map_or_else(|error| error, |_| "written".to_owned())),
        ),
    );
    Ok(())
}

/// `stray`: Bob, offline, creates an open vault naming no member and writes a pay into it, which
/// roots the vault keyless. Back online, the push inserting the vault carries that root, and the
/// replay refuses it, since the record names its caller no member of the vault: no keyless ring of
/// it is admitted and the deployment holds no plain pay of it (docs/spec/sync/keys.yaml, Borne).
fn stray(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-stray");
    world.network(1, false)?;
    let created = world.call(
        1,
        CallKind::Mutation,
        "vaults:bare",
        &object(&[("run", Value::String(run.clone()))]),
    );
    let vault = created.as_ref().ok().cloned().unwrap_or(Value::Null);
    let wrote = world.call(
        1,
        CallKind::Mutation,
        "vaults:write",
        &row(&vault, 6.0, "bob"),
    );
    world.network(1, true)?;
    let settled = world.settle();
    let hosted = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(ToOwned::to_owned));
    let plain = world.socket.rows("secrets")?.into_iter().any(|row| {
        hosted
            .as_deref()
            .is_some_and(|hosted| row["vault"].as_str() == Some(hosted))
    });
    let rings = world
        .socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| {
            ring["status"]["kind"] == "keyless"
                && hosted
                    .as_deref()
                    .is_some_and(|hosted| ring["row"].as_str() == Some(hosted))
        })
        .count();
    judged.check(
        "stray",
        created.is_ok() && settled.is_ok() && !plain && rings == 0,
        format!(
            "bob created a memberless open vault offline: {}; wrote a pay into it: {}; it landed as {hosted:?}; the deployment holds its plain pay: {plain}; keyless rings of it {rings}",
            created.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
            wrote.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
        ),
    );
    Ok(())
}

/// `forged`: Alice creates a sealed vault and writes a pay into it; the deployment's own write then
/// sets the vault's keyed field to `open`, and Alice writes a second pay. Her device decides keyed or
/// keyless from the row's signed root alone, never from the field the deployment can write, so the
/// second pay reaches the deployment sealed (docs/spec/sync/keys.yaml, Generation;
/// docs/spec/fields/sealed.yaml, Audience).
fn forged(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-forged");
    world.network(0, true)?;
    world.network(1, true)?;
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run.clone()))]),
    );
    let first = world.call(
        0,
        CallKind::Mutation,
        "vaults:write",
        &row(
            &created.as_ref().ok().cloned().unwrap_or(Value::Null),
            1.0,
            "alice",
        ),
    );
    world.settle()?;
    let hosted = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(ToOwned::to_owned));
    let Some(hosted) = hosted else {
        judged.check(
            "forged",
            false,
            "the deployment holds no forged vault".to_owned(),
        );
        return Ok(());
    };
    let unkeyed = world
        .socket
        .write("paired:unkey", &serde_json::json!({ "id": hosted }))
        .map(drop)
        .and_then(|()| world.settle());
    let seen = world
        .call(
            0,
            CallKind::Query,
            "vaults:vault",
            &object(&[("vault", Value::String(hosted.clone()))]),
        )
        .map(|row| row.get("kind").cloned());
    let second = world.call(
        0,
        CallKind::Mutation,
        "vaults:write",
        &row(&Value::String(hosted.clone()), 2.0, "alice"),
    );
    let settled = world.settle();
    let pays: Vec<serde_json::Value> = world
        .socket
        .rows("secrets")?
        .into_iter()
        .filter(|row| row["vault"].as_str() == Some(hosted.as_str()))
        .map(|row| row["pay"].clone())
        .collect();
    let sealed = pays.len() == 2 && pays.iter().all(|pay| pay.get("$bytes").is_some());
    let kind = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["_id"].as_str() == Some(hosted.as_str()))
        .map(|row| row["kind"].clone());
    judged.check(
        "forged",
        first.is_ok() && unkeyed.is_ok() && second.is_ok() && settled.is_ok() && sealed,
        format!(
            "alice wrote a pay into a sealed vault: {}; the deployment set its kind open: {}, which alice reads as {seen:?}; her second pay: {}; the deployment's kind {kind:?}, pays {pays:?}",
            first.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            unkeyed.as_ref().map_or_else(Clone::clone, |()| "written".to_owned()),
            second.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `founded`: Alice, offline, creates a vault and writes its row 1's pay in one call
/// (`vaults:found`), the pay a sealed argument whose audience is the vault the call creates. Her
/// device seals it at the run's commit to that vault, so the call commits offline and her list reads
/// it at once; online the deployment holds an envelope. The plaintext persists nowhere: no file of her
/// store and no trace holds its owner (docs/spec/fields/sealed.yaml, Call).
fn founded(world: &mut World, dir: &Path, judged: &mut Judged) -> Result<(), String> {
    const OWNER: &str = "founded-owner-7331";
    let run = format!("{RUN}-founded");
    world.network(1, true)?;
    world.network(0, false)?;
    let pay = object(&[
        ("owner", Value::String(OWNER.to_owned())),
        ("salary", Value::Float64(7331.25)),
    ]);
    let found = world.call(
        0,
        CallKind::Mutation,
        "vaults:found",
        &object(&[("run", Value::String(run.clone())), ("pay", pay)]),
    );
    let minted = found.as_ref().ok().cloned().unwrap_or(Value::Null);
    let offline = salary(world, 0, &minted);
    let unsent = scanned(&dir.join("alice"), OWNER)?;
    world.network(0, true)?;
    let settled = world.settle();
    let hosted = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(ToOwned::to_owned));
    let held = hosted.as_ref().and_then(|hosted| {
        world
            .socket
            .rows("secrets")
            .ok()?
            .into_iter()
            .find(|row| row["vault"].as_str() == Some(hosted.as_str()))
            .map(|row| row["pay"].clone())
    });
    let sealed = held.as_ref().is_some_and(|pay| pay.get("$bytes").is_some());
    let online = match &hosted {
        Some(hosted) => salary(world, 0, &Value::String(hosted.clone())),
        None => Ok(None),
    };
    let mut leaked = scanned(&dir.join("alice"), OWNER)?;
    leaked.extend(unsent);
    let traced = world
        .peers
        .iter()
        .flat_map(|peer| peer.traces.iter())
        .filter(|trace| trace.contains(OWNER))
        .count();
    let at = |listed: &Result<Option<f64>, String>| matches!(listed, Ok(Some(salary)) if (salary - 7331.25).abs() < 0.01);
    judged.check(
        "founded",
        found.is_ok()
            && at(&offline)
            && settled.is_ok()
            && sealed
            && at(&online)
            && leaked.is_empty()
            && traced == 0,
        format!(
            "alice created a vault and its pay offline in one call: {}; her list offline {offline:?}; online the deployment's pay {}, her list {online:?}; {} file(s) of her store, offline or after, and {traced} trace(s) hold the plaintext {leaked:?}",
            found.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
            if sealed { "an envelope".to_owned() } else { format!("{held:?}") },
            leaked.len(),
        ),
    );
    Ok(())
}

/// `twinned`: Alice's first device creates an open vault online; her second device, which holds
/// no link to it, finds its keyless keyring by the row it names and writes a pay there, plain
/// (docs/spec/sync/keys.yaml, Rooted; docs/spec/fields/sealed.yaml, Audience, Unkeyed).
fn twinned(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-twinned");
    world.network(0, true)?;
    world.network(2, true)?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String(run.clone())),
            ("open", Value::Boolean(true)),
        ]),
    )?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or_else(|| format!("the deployment holds no vault {run}"))?;
    world.call(
        2,
        CallKind::Query,
        "vaults:vault",
        &object(&[("vault", vault.clone())]),
    )?;
    let wrote = world.call(
        2,
        CallKind::Mutation,
        "vaults:write",
        &row(&vault, 1.0, "alice"),
    );
    let settled = world.settle();
    let held = world
        .socket
        .rows("secrets")?
        .into_iter()
        .find(|row| row["vault"].as_str() == vault.as_str())
        .map(|row| row["pay"].clone());
    let plain = held
        .as_ref()
        .is_some_and(|pay| pay["salary"].as_f64() == Some(1.0));
    judged.check(
        "twinned",
        wrote.is_ok() && settled.is_ok() && plain,
        format!(
            "alice's second device wrote a pay to her open vault: {}; the deployment's pay {held:?}",
            wrote.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// `shared`: Alice, offline, creates a sealed vault whose members are she and Bob, with its pay,
/// in one call: her device roots the vault's keyring at the commit with every member the run owes, so
/// the root's first generation reaches Bob and he opens the pay (docs/spec/fields/sealed.yaml,
/// Call; docs/spec/sync/keys.yaml, Rooted, Added).
fn shared(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let run = format!("{RUN}-shared");
    world.network(1, true)?;
    world.network(0, false)?;
    let bob = world
        .peers
        .get(1)
        .map_or_default(|peer| peer.user.to_owned());
    let pay = object(&[
        ("owner", Value::String("alice".to_owned())),
        ("salary", Value::Float64(4242.0)),
    ]);
    let shared = world.call(
        0,
        CallKind::Mutation,
        "vaults:share",
        &object(&[
            ("run", Value::String(run.clone())),
            ("user", Value::String(bob)),
            ("pay", pay),
        ]),
    );
    world.network(0, true)?;
    let settled = world.settle();
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())));
    let ring = vault.as_ref().and_then(|vault| {
        world
            .socket
            .rows("keyrings")
            .ok()?
            .into_iter()
            .find(|ring| ring["row"].as_str() == vault.as_str())
    });
    let members = ring.as_ref().and_then(|ring| ring["members"].as_u64());
    let opened = match &vault {
        Some(vault) => salary(world, 1, vault),
        None => Ok(None),
    };
    let minted = shared.as_ref().ok().cloned().unwrap_or(Value::Null);
    let revised = world.call(
        0,
        CallKind::Query,
        "vaults:revised",
        &object(&[("id", minted)]),
    );
    judged.check(
        "shared",
        shared.is_ok()
            && settled.is_ok()
            && members == Some(2)
            && matches!(opened, Ok(Some(salary)) if (salary - 4242.0).abs() < 0.5),
        format!(
            "alice created a vault with bob and its pay in one call offline: {}; settled {settled:?}; the deployment's vault {vault:?}, her revisions of it {revised:?}; its ring's members {members:?}; bob's list {opened:?}",
            shared.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
        ),
    );
    Ok(())
}

/// `noted`: one field, `memo: e.sealed(e.text(), "vault")`, serves both kinds of vault
/// (docs/spec/fields/sealed.yaml, Unindexed). Alice adds Bob to a sealed and an open vault of
/// hers, and Bob unlocks each one's link, so he trusts her admission. In the open one Alice and Bob, both offline, each edit memo 1 from "hello"; online
/// again, both and the deployment read the per-character merge "bob hello alice". In the sealed
/// one Alice writes a memo, the deployment holds an envelope, and Bob reads the text.
fn noted(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    world.network(1, true)?;
    let failed = world.socket.failed.len();
    let vaults = [
        noting(world, "noted", false)?,
        noting(world, "noted", true)?,
    ];
    let [(sealed, _), (open, alice_memo)] = vaults.as_slice() else {
        return Err("noted made no two vaults".to_owned());
    };
    world.call(
        1,
        CallKind::Query,
        "vaults:vault",
        &object(&[("vault", open.clone())]),
    )?;
    let before = memo(world, 1, open)?;
    let bob_memo = before.as_ref().map_or(Value::Null, |(id, _)| id.clone());
    let warm = world.call(
        1,
        CallKind::Mutation,
        "vaults:annotate",
        &object(&[
            ("memo", bob_memo.clone()),
            ("vault", open.clone()),
            ("text", Value::String("hello".to_owned())),
        ]),
    );
    world.network(0, false)?;
    world.network(1, false)?;
    let annotate = |world: &mut World, at: usize, memo: &Value, text: &str| {
        world.call(
            at,
            CallKind::Mutation,
            "vaults:annotate",
            &object(&[
                ("memo", memo.clone()),
                ("vault", open.clone()),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    let alice = annotate(world, 0, alice_memo, "hello alice");
    let bobs = annotate(world, 1, &bob_memo, "bob hello");
    world.network(0, true)?;
    world.network(1, true)?;
    let settled = world.settle();
    let merged = (memo(world, 0, open)?, memo(world, 1, open)?);
    let hosted = |world: &mut World, vault: &Value| -> Result<serde_json::Value, String> {
        Ok(world
            .socket
            .rows("memos")?
            .into_iter()
            .find(|row| row["vault"].as_str() == vault.as_str())
            .map_or(serde_json::Value::Null, |row| row["memo"].clone()))
    };
    let open_held = hosted(world, open)?;
    let sealed_held = hosted(world, sealed)?;
    let envelope = sealed_held.get("$bytes").is_some();
    let opened = memo(world, 1, sealed)?;
    let pushed = world
        .socket
        .failed
        .get(failed..)
        .unwrap_or_default()
        .to_vec();
    let text = |memo: &Option<(Value, String)>| memo.as_ref().map(|(_, text)| text.clone());
    let want = Some("bob hello alice".to_owned());
    judged.check(
        "noted",
        warm.is_ok()
            && alice.is_ok()
            && bobs.is_ok()
            && settled.is_ok()
            && text(&merged.0) == want
            && text(&merged.1) == want
            && open_held.as_str() == Some("bob hello alice")
            && envelope
            && text(&opened).as_deref() == Some("sealed memo")
            && pushed.is_empty(),
        format!(
            "open vault from {:?}, bob's online write {}: alice wrote {}, bob {}, offline; online alice reads {:?}, bob {:?}, the deployment {open_held}; sealed vault: the deployment's memo {}, bob reads {:?}; failed pushes {pushed:?}",
            text(&before),
            warm.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
            alice.as_ref().map_or_else(Clone::clone, |_| "hello alice".to_owned()),
            bobs.as_ref().map_or_else(Clone::clone, |_| "bob hello".to_owned()),
            text(&merged.0),
            text(&merged.1),
            if envelope { "an envelope".to_owned() } else { sealed_held.to_string() },
            text(&opened),
        ),
    );
    Ok(())
}

/// `renoted`: in a sealed vault of `noted`'s kind, Alice keeps a revision of her memo, replaces the
/// memo whole, then restores the revision: each a merge field holding an envelope, which every
/// path keeps as the row's plain value (docs/spec/fields/sealed.yaml, Unindexed). After each,
/// the deployment holds an envelope, and Alice and Bob read the text it seals.
fn renoted(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    world.network(0, true)?;
    world.network(1, true)?;
    let failed = world.socket.failed.len();
    let (vault, held) = noting(world, "renoted", false)?;
    let envelope = |world: &mut World| -> Result<Option<String>, String> {
        Ok(world
            .socket
            .rows("memos")?
            .into_iter()
            .find(|row| row["vault"].as_str() == vault.as_str())
            .and_then(|row| {
                row["memo"]["$bytes"]
                    .as_str()
                    .map(|bytes| bytes.chars().rev().take(12).collect())
            }))
    };
    let text = |memo: Option<(Value, String)>| memo.map(|(_, text)| text);
    world.call(
        1,
        CallKind::Query,
        "vaults:vault",
        &object(&[("vault", vault.clone())]),
    )?;
    let first = (
        envelope(world)?,
        text(memo(world, 0, &vault)?),
        text(memo(world, 1, &vault)?),
    );
    let kept = world.call(
        0,
        CallKind::Mutation,
        "vaults:keep",
        &object(&[("memo", held.clone())]),
    );
    let rewritten = world.call(
        0,
        CallKind::Mutation,
        "vaults:rewrite",
        &object(&[
            ("memo", held.clone()),
            ("text", Value::String("replaced memo".to_owned())),
        ]),
    );
    let settled = world.settle();
    let replaced = (
        envelope(world)?,
        text(memo(world, 0, &vault)?),
        text(memo(world, 1, &vault)?),
    );
    world.network(0, false)?;
    world.network(1, false)?;
    let local = (text(memo(world, 0, &vault)?), text(memo(world, 1, &vault)?));
    world.network(0, true)?;
    world.network(1, true)?;
    world.settle()?;
    let reverted = match &kept {
        Ok(rev) => world.call(
            0,
            CallKind::Mutation,
            "vaults:revert",
            &object(&[("memo", held), ("revId", rev.clone())]),
        ),
        Err(error) => Err(error.clone()),
    };
    let resettled = world.settle();
    let restored = (
        envelope(world)?,
        text(memo(world, 0, &vault)?),
        text(memo(world, 1, &vault)?),
    );
    let pushed = world
        .socket
        .failed
        .get(failed..)
        .unwrap_or_default()
        .to_vec();
    let reads = |(_, alice, bob): &(Option<String>, Option<String>, Option<String>), want: &str| {
        alice.as_deref() == Some(want) && bob.as_deref() == Some(want)
    };
    judged.check(
        "renoted",
        kept.is_ok()
            && rewritten.is_ok()
            && reverted.is_ok()
            && settled.is_ok()
            && resettled.is_ok()
            && reads(&first, "sealed memo")
            && first.0.is_some()
            && replaced.0.is_some()
            && replaced.0 != first.0
            && restored.0 == first.0
            && reads(&replaced, "replaced memo")
            && reads(&restored, "sealed memo")
            && pushed.is_empty(),
        format!(
            "kept {kept:?}, replaced {rewritten:?}, restored {reverted:?}; settled {settled:?} then {resettled:?}; first (envelope, alice, bob) {first:?}; after the replace {replaced:?}, offline {local:?}; after the restore {restored:?}; failed pushes {pushed:?}"
        ),
    );
    Ok(())
}

/// A vault of Alice's for [`noted`], open or sealed, Bob added by her and trusting her by its link,
/// and her memo 1 in it: the vault's hosted id and the memo's id.
fn noting(world: &mut World, row: &str, open: bool) -> Result<(Value, Value), String> {
    let run = format!("{RUN}-{row}-{open}");
    world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[
            ("run", Value::String(run.clone())),
            ("open", Value::Boolean(open)),
        ]),
    )?;
    world.settle()?;
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or_else(|| format!("the deployment holds no vault {run}"))?;
    let bob = world
        .peers
        .get(1)
        .map_or_default(|peer| peer.user.to_owned());
    let text = link(world, 0, &vault)?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(text))]),
    )?;
    world.call(
        0,
        CallKind::Mutation,
        "vaults:add",
        &object(&[("vault", vault.clone()), ("user", Value::String(bob))]),
    )?;
    let first = if open { "hello" } else { "sealed memo" };
    let memo = world.call(
        0,
        CallKind::Mutation,
        "vaults:note",
        &object(&[
            ("vault", vault.clone()),
            ("n", Value::Float64(1.0)),
            ("memo", Value::String(first.to_owned())),
        ]),
    )?;
    world.settle()?;
    Ok((vault, memo))
}

/// Memo 1 of `vault` as device `at` lists it: its id and its text.
fn memo(world: &mut World, at: usize, vault: &Value) -> Result<Option<(Value, String)>, String> {
    let listed = world.call(
        at,
        CallKind::Query,
        "vaults:memos",
        &object(&[("vault", vault.clone())]),
    )?;
    let Value::Array(rows) = listed else {
        return Ok(None);
    };
    Ok(rows
        .iter()
        .find(|row| row.get("n") == Some(&Value::Float64(1.0)))
        .and_then(|row| match (row.get("_id"), row.get("memo")) {
            (Some(id), Some(Value::String(text))) => Some((id.clone(), text.clone())),
            _ => None,
        }))
}

/// `refounded`: Bob takes a run online; Alice, offline, creates a vault of that run and its pay in
/// one call (`vaults:found` with `once`), which her device runs, sealing the pay at the commit. The
/// deployment's replay finds the run taken and throws, so her record is rejected and kept as her
/// `rejected` revision, which carries the envelope alone: no file of her store holds the pay's
/// plaintext (docs/spec/fields/sealed.yaml, Call; docs/spec/mutations/revisions.yaml).
fn refounded(world: &mut World, dir: &Path, judged: &mut Judged) -> Result<(), String> {
    const OWNER: &str = "refounded-owner-5150";
    let run = format!("{RUN}-refounded");
    world.network(0, true)?;
    world.network(1, true)?;
    world.call(
        1,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run.clone()))]),
    )?;
    world.settle()?;
    world.network(0, false)?;
    let pay = object(&[
        ("owner", Value::String(OWNER.to_owned())),
        ("salary", Value::Float64(5150.0)),
    ]);
    let found = world.call(
        0,
        CallKind::Mutation,
        "vaults:found",
        &object(&[
            ("run", Value::String(run.clone())),
            ("pay", pay),
            ("once", Value::Boolean(true)),
        ]),
    );
    let minted = found.as_ref().ok().cloned().unwrap_or(Value::Null);
    world.network(0, true)?;
    let settled = world.settle();
    let revised = world.call(
        0,
        CallKind::Query,
        "vaults:revised",
        &object(&[("id", minted)]),
    );
    let rejected = matches!(&revised, Ok(Value::Array(revisions)) if revisions.iter().any(|revision| {
        revision.get("origin").and_then(Value::as_str) == Some("rejected")
            && revision.get("code").and_then(Value::as_str) == Some("EMBEDDED_REJECTED")
    }));
    let hosted = world
        .socket
        .rows("vaults")?
        .into_iter()
        .filter(|row| row["run"].as_str() == Some(run.as_str()))
        .count();
    let leaked = scanned(&dir.join("alice"), OWNER)?;
    let traced = world
        .peers
        .iter()
        .flat_map(|peer| peer.traces.iter())
        .filter(|trace| trace.contains(OWNER))
        .count();
    judged.check(
        "refounded",
        found.is_ok() && settled.is_ok() && rejected && hosted == 1 && leaked.is_empty() && traced == 0,
        format!(
            "alice created a vault of bob's run and its pay offline in one call: {}; settled {settled:?}; her revisions of it {revised:?}; the deployment's vaults of the run {hosted}; {} file(s) of her store and {traced} trace(s) hold the plaintext {leaked:?}",
            found.as_ref().map_or_else(Clone::clone, |_| "answered".to_owned()),
            leaked.len(),
        ),
    );
    Ok(())
}

/// The files under `root` whose bytes hold `needle`.
fn scanned(root: &Path, needle: &str) -> Result<Vec<String>, String> {
    let mut files = vec![root.to_path_buf()];
    let mut leaked = Vec::new();
    while let Some(path) = files.pop() {
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).map_err(|error| error.to_string())? {
                files.push(entry.map_err(|error| error.to_string())?.path());
            }
        } else if std::fs::read(&path)
            .map_err(|error| error.to_string())?
            .windows(needle.len())
            .any(|window| window == needle.as_bytes())
        {
            leaked.push(path.display().to_string());
        }
    }
    Ok(leaked)
}

/// `superseded`: Alice raises secret 1 offline; meanwhile the deployment's own write sets its pay
/// back to `older`, the envelope it held before `computed`. As she returns, her record's replay computes over that
/// other envelope, so the value her device sealed names another computation: the record is
/// rejected `EMBEDDED_REJECTED` with reason `superseded`, kept as her `rejected` revision, and her
/// list shows the deployment's pay (docs/spec/mutations/admission.yaml, Superseded).
fn superseded(
    world: &mut World,
    older: &serde_json::Value,
    judged: &mut Judged,
) -> Result<(), String> {
    let (vault, secret, _) = second(world)?;
    let was = salary(world, 0, &vault)?;
    world.network(0, false)?;
    let raised = world.call(
        0,
        CallKind::Mutation,
        "vaults:raise",
        &object(&[("secret", secret.clone()), ("by", Value::Float64(1.0))]),
    );
    let offline = salary(world, 0, &vault)?;
    let (Value::String(id), Value::String(room)) = (&secret, &vault) else {
        return Err("the secret's or vault's id is no string".to_owned());
    };
    world.socket.write(
        "paired:repay",
        &serde_json::json!({ "id": id, "vault": room, "pay": older }),
    )?;
    world.socket.heard = Some(Vec::new());
    world.network(0, true)?;
    let settled = world.settle();
    let heard = world.socket.heard.take().unwrap_or_default();
    let reasons: Vec<String> = heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "MutationResponse")
        .flat_map(|frame| {
            frame["result"]["answers"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .filter(|answer| answer["outcome"] == "rejected")
        .map(|answer| {
            format!(
                "{} {}",
                answer["error"]["code"].as_str().unwrap_or("uncoded"),
                answer["error"]["data"]["reason"].as_str().unwrap_or("")
            )
        })
        .collect();
    let now = salary(world, 0, &vault)?;
    judged.check(
        "superseded",
        raised.is_ok()
            && settled.is_ok()
            && offline.zip(was).is_some_and(|(offline, was)| (offline - was - 1.0).abs() < 0.5)
            && reasons == ["EMBEDDED_REJECTED superseded"]
            && now.zip(was).is_some_and(|(now, was)| (now - was + 1000.0).abs() < 0.5),
        format!(
            "alice raised secret 1 by 1 offline: {}, her list {offline:?} (was {was:?}); the deployment set the pay back; rejected {reasons:?}; her list after {now:?}",
            raised.as_ref().map_or_else(Clone::clone, |_| "written".to_owned()),
        ),
    );
    Ok(())
}

/// The after-images every push `heard` carried (`j`).
fn after_images(heard: &[String]) -> usize {
    heard
        .iter()
        .filter_map(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .filter(|frame| frame["type"] == "Mutation" && frame["udfPath"] == "embedded:push")
        .flat_map(|frame| {
            frame["args"][0]["request"]["records"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|record| record["j"].as_array().map_or(0, Vec::len))
        .sum()
}

/// A vault device `at` creates for `run`, by its hosted id, and the text of an invite link to it
/// that device mints.
fn invited(world: &mut World, at: usize, run: &str) -> Result<(Value, String), String> {
    world.call(
        at,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run.to_owned()))]),
    )?;
    let vault = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or_else(|| format!("the deployment holds no vault {run}"))?;
    Ok((vault.clone(), link(world, at, &vault)?))
}

/// The text of an invite link to `vault` device `at` mints.
fn link(world: &mut World, at: usize, vault: &Value) -> Result<String, String> {
    world.call(
        at,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", vault.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    world
        .peers
        .get(at)
        .and_then(|peer| peer.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or_else(|| "no invite link".to_owned())
}

/// `left`: Carol joins Alice's vault by a link and leaves it (`vaults:remove` of herself, the notes
/// demo's Leave), her device appending her `Remove` alone and Alice's signing the re-key
/// (docs/spec/sync/keys.yaml, Added); a link to a second vault Alice opens, which she never joined,
/// and a fresh link to the vault she left each open for her as for any account
/// (docs/spec/sync/keys.yaml, Invited, Unlock).
fn left(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let carol = world
        .peers
        .iter()
        .position(|peer| peer.user == "carol")
        .ok_or("no carol")?;
    let (vault, text) = invited(world, 0, &format!("{RUN}-left"))?;
    let unlock = |world: &mut World, text: String| {
        world.call(
            carol,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", Value::String(text))]),
        )
    };
    let member = |user: &str| {
        object(&[
            ("vault", vault.clone()),
            ("user", Value::String(user.to_owned())),
        ])
    };
    let opened = unlock(world, text);
    world.watch(carol, &vault)?;
    let joined = opened
        .and_then(|_| world.call(carol, CallKind::Mutation, "vaults:forge", &member("carol")));
    let gone = world.call(carol, CallKind::Mutation, "vaults:remove", &member("carol"));
    world.settle()?;
    let Value::String(id) = &vault else {
        return Err("the vault's id is no string".to_owned());
    };
    let ring = world
        .socket
        .rows("keyrings")?
        .into_iter()
        .find(|ring| ring["row"].as_str() == Some(id.as_str()))
        .and_then(|ring| ring["_id"].as_str().map(str::to_owned));
    let log: Vec<String> = world
        .socket
        .rows("entries")?
        .into_iter()
        .filter(|entry| entry["keyring"].as_str() == ring.as_deref())
        .map(|entry| {
            format!(
                "{}{}{}",
                entry["at"],
                if entry["removed"] == true {
                    " removed"
                } else {
                    ""
                },
                entry["key"].as_str().map_or("", |_| " key"),
            )
        })
        .collect();
    let keys: Vec<String> = [0, carol]
        .iter()
        .filter_map(|at| world.peers.get(*at))
        .map(|peer| {
            format!(
                "{} keys {} [{}]",
                peer.user,
                peer.state,
                peer.rings.join("; ")
            )
        })
        .collect();
    let other =
        invited(world, 0, &format!("{RUN}-other")).and_then(|(_, text)| unlock(world, text));
    let again = link(world, 0, &vault).and_then(|text| unlock(world, text));
    let said = |answer: &Result<Value, String>| {
        answer
            .as_ref()
            .map_or_else(Clone::clone, |_| "opened".to_owned())
    };
    judged.check(
        "left",
        joined.is_ok() && gone.is_ok() && again.is_ok() && other.is_ok(),
        format!(
            "carol joined a vault by link: {}; left it: {}; a link to a vault she never joined: {}; a fresh link to the vault she left: {}; the vault's log after the leave [{}]; {}",
            said(&joined),
            said(&gone),
            said(&other),
            said(&again),
            log.join(", "),
            keys.join(", "),
        ),
    );
    Ok(())
}

/// The component's tables that hold a keyring's rows, each beside its keyring's id.
const KEYRING_ROWS: [&str; 6] = [
    "entries", "stagings", "seats", "wraps", "invites", "senders",
];

/// `deleted`: Alice, online, opens a third vault, writes two rows into it and watches it, its rows
/// by a read only a member's run answers (`vaults:mine`), then deletes it as the notes demo deletes
/// a space (`vaults:drop`: its members and the vault row, its rows by a job the scheduler holds
/// back): her second device, watching the vault too, finds that read failing, and each device drops
/// the vault's other watches as its view leaves, the failing read still subscribed
/// (docs/spec/sync/pages.yaml, Subscribed).
/// Offline after the job ran, her store still holds the vault's rows, its list query dormant
/// (docs/spec/sync/pages.yaml, Held); subscribed again online, its catch-up answers them gone and
/// offline her store holds none (docs/spec/sync/pages.yaml, `CatchUp`, Release). The deployment
/// holds no row of the vault's keyring (docs/spec/sync/keys.yaml, Gone).
#[expect(
    clippy::too_many_lines,
    reason = "one step: its world, then its checks"
)]
fn deleted(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    const WATCHES: [(u32, &str); 4] = [
        (11, "vaults:mine"),
        (12, "vaults:vault"),
        (13, "vaults:members"),
        (14, "vaults:list"),
    ];
    /// Alice's first device, which deletes the vault, and her second, which learns of it.
    const DEVICES: [usize; 2] = [0, 2];
    let run = format!("{RUN}-deleted");
    let created = world.call(
        0,
        CallKind::Mutation,
        "vaults:create",
        &object(&[("run", Value::String(run.clone()))]),
    );
    let Some(gone) = world
        .socket
        .rows("vaults")?
        .into_iter()
        .find(|row| row["run"].as_str() == Some(run.as_str()))
        .and_then(|row| row["_id"].as_str().map(str::to_owned))
    else {
        judged.check(
            "deleted",
            false,
            format!(
                "the deployment holds no third vault; alice's create {}",
                created.map_or_else(|error| error, |_| "answered".to_owned()),
            ),
        );
        return Ok(());
    };
    let vault = Value::String(gone.clone());
    let written = world
        .call(
            0,
            CallKind::Mutation,
            "vaults:write",
            &row(&vault, 1.0, "alice"),
        )
        .and_then(|_| {
            world.call(
                0,
                CallKind::Mutation,
                "vaults:write",
                &row(&vault, 2.0, "alice"),
            )
        });
    let args = object(&[("vault", vault)]);
    for at in DEVICES {
        let peer = world.peers.get_mut(at).ok_or("no such device")?;
        let provider = peer.provider;
        peer.driven.drive(
            WATCHES
                .iter()
                .map(|(watch, name)| CoreInput::Watch {
                    watch: *watch,
                    provider,
                    request: request(CallKind::Query, name, &args),
                    hosted: true,
                })
                .collect(),
        )?;
    }
    world.settle()?;
    let keyrings: BTreeSet<String> = world
        .socket
        .rows("keyrings")?
        .into_iter()
        .filter(|ring| ring["row"].as_str() == Some(gone.as_str()))
        .filter_map(|ring| ring["_id"].as_str().map(str::to_owned))
        .collect();
    world.socket.hold()?;
    let dropped = world.call(0, CallKind::Mutation, "vaults:drop", &args);
    for at in DEVICES {
        let peer = world.peers.get_mut(at).ok_or("no such device")?;
        peer.driven.drive(
            WATCHES
                .iter()
                .skip(1)
                .map(|(watch, _)| CoreInput::Unwatch { watch: *watch })
                .collect(),
        )?;
    }
    world.settle()?;
    world.socket.seat(1);
    world.socket.released()?;
    world.settle()?;
    let mut kept = Vec::new();
    for table in std::iter::once("keyrings").chain(KEYRING_ROWS) {
        let held = world
            .socket
            .rows(table)?
            .into_iter()
            .filter(|doc| {
                let ring = if table == "keyrings" {
                    &doc["_id"]
                } else {
                    &doc["keyring"]
                };
                ring.as_str().is_some_and(|ring| keyrings.contains(ring))
            })
            .count();
        if held > 0 {
            kept.push(format!("{table} {held}"));
        }
    }
    let mine: Vec<String> = DEVICES
        .iter()
        .filter_map(|at| world.peers.get(*at))
        .map(|peer| {
            match (
                peer.driven.refused(11),
                peer.driven.shown(11).map(Value::decode),
            ) {
                (Some(code), _) => format!("failed {code}"),
                (None, Some(Ok(Value::Array(rows)))) => format!("{} row(s)", rows.len()),
                (None, shown) => format!("{shown:?}"),
            }
        })
        .collect();
    let offline = |world: &mut World| -> Result<Vec<String>, String> {
        let mut listed = Vec::new();
        for at in DEVICES {
            world.network(at, false)?;
            listed.push(
                match world.call(at, CallKind::Query, "vaults:list", &args) {
                    Ok(Value::Array(rows)) => format!("{} row(s)", rows.len()),
                    Ok(value) => format!("{value:?}"),
                    Err(error) => error,
                },
            );
            world.network(at, true)?;
        }
        Ok(listed)
    };
    let listed = offline(world)?;
    for at in DEVICES {
        let peer = world.peers.get_mut(at).ok_or("no such device")?;
        let provider = peer.provider;
        peer.driven.drive(vec![CoreInput::Watch {
            watch: 15,
            provider,
            request: request(CallKind::Query, "vaults:list", &args),
            hosted: true,
        }])?;
    }
    world.settle()?;
    let caught = offline(world)?;
    judged.check(
        "deleted",
        written.is_ok()
            && dropped.is_ok()
            && !keyrings.is_empty()
            && kept.is_empty()
            && listed.iter().all(|rows| rows == "2 row(s)")
            && caught.iter().all(|rows| rows == "0 row(s)"),
        format!(
            "alice wrote 2 rows into a third vault: {}; dropped it: {}; {} keyring(s) named it, of which the deployment still holds [{}]; offline once its watches left, her first and second devices' stores list [{}] (dormant), and [{}] once its list was subscribed again and caught up; their member's read of the vault, still subscribed, shows [{}]",
            written.map_or_else(|error| error, |_| "written".to_owned()),
            dropped.map_or_else(|error| error, |_| "answered".to_owned()),
            keyrings.len(),
            kept.join(", "),
            listed.join(", "),
            caught.join(", "),
            mine.join(", "),
        ),
    );
    Ok(())
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale paired <pack> <socket> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness").join("paired"),
        PathBuf::from,
    );
    let mut judged = Judged::default();
    let ran = scenario(pack, program, &dir, &mut judged);
    for line in &judged.lines {
        println!("{line}");
    }
    if let Err(error) = ran {
        eprintln!("paired: {error}");
        return ExitCode::FAILURE;
    }
    let Some(listed) = listed() else {
        eprintln!("paired red: packages/embedded/bench/oracle/reds.json does not decode");
        return ExitCode::FAILURE;
    };
    let mut failed = false;
    for (step, said) in &judged.failures {
        if let Some((_, owner, cause)) = listed.iter().find(|(listed, ..)| listed == step) {
            println!("paired listed: {step} (owner {owner}: {cause}): {said}");
        } else {
            eprintln!("paired red: {step}: {said}");
            failed = true;
        }
    }
    for (step, owner, _) in &listed {
        if !judged.failures.iter().any(|(failed, _)| failed == step) {
            eprintln!(
                "paired red: {step} (owner {owner}) is no longer red: delete its row in bench/oracle/reds.json"
            );
            failed = true;
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// The paired steps `reds.json` lists (a `paired` row naming its `step`, its owner and cause): a
/// listed step's red is reported, not failed, and a listed step that held fails, its row stale.
/// Only the integrator adds a row; its owner's fix deletes it.
fn listed() -> Option<Vec<(String, String, String)>> {
    let rows = serde_json::from_str::<serde_json::Value>(include_str!(
        "../../../../packages/embedded/bench/oracle/reds.json"
    ))
    .ok()?;
    let text = |row: &serde_json::Value, key: &str| row.get(key)?.as_str().map(str::to_owned);
    rows.as_array()?
        .iter()
        .filter(|row| row.get("side").and_then(serde_json::Value::as_str) == Some("paired"))
        .map(|row| Some((text(row, "step")?, text(row, "owner")?, text(row, "cause")?)))
        .collect()
}

/// `returns`: Bob's store, restored from a backup that predates writes his earlier copy pushed,
/// found its device slot emptied as it opened, so it writes under a fresh writer from then on: his create,
/// online, lands as plain Convex lands it, never at a counter the copy spent, and his next one too
/// (docs/spec/sync/reclaim.yaml, Fresh, Copies; docs/spec/sync/keys.yaml, Slot;
/// `principles.Convex`, `NoLoss`).
fn returns(world: &mut World, judged: &mut Judged) -> Result<(), String> {
    let create = |world: &mut World, run: &str| {
        world.call(
            1,
            CallKind::Mutation,
            "vaults:create",
            &object(&[("run", Value::String(run.to_owned()))]),
        )
    };
    let deployed = |world: &mut World, run: &str| -> Result<bool, String> {
        Ok(world
            .socket
            .rows("vaults")?
            .into_iter()
            .any(|row| row["run"].as_str() == Some(run)))
    };
    world.network(1, true)?;
    let first = format!("{RUN}-returns");
    let created = create(world, &first);
    let landed = deployed(world, &first)?;
    let second = format!("{RUN}-returned");
    let again = create(world, &second);
    let after = deployed(world, &second)?;
    world.network(1, false)?;
    let revised = match &created {
        Ok(id) => world
            .call(
                1,
                CallKind::Query,
                "vaults:revised",
                &object(&[("id", id.clone())]),
            )
            .ok(),
        Err(_) => None,
    };
    let kept = revised.as_ref().is_some_and(|revised| {
        let Value::Array(revisions) = revised else {
            return false;
        };
        revisions.iter().any(|revision| {
            revision.get("origin") == Some(&Value::String("rejected".to_owned()))
                && matches!(revision.get("code"), Some(Value::String(code)) if code.starts_with("EMBEDDED_"))
        })
    });
    let said = |answer: &Result<Value, String>| {
        answer
            .as_ref()
            .map_or_else(Clone::clone, |_| "returned".to_owned())
    };
    judged.check(
        "returns",
        created.is_ok() && landed && !kept && again.is_ok() && after,
        format!(
            "bob, restored, created a vault online: {}; the deployment holds it {landed}, his store's revisions of it {revised:?}; his next create: {}, the deployment holds it {after}",
            said(&created),
            said(&again),
        ),
    );
    Ok(())
}

/// `early` and `unframed`: device `at`'s store, backed up at a restart, is restored over its store
/// once it has pushed a create online since, while its host's marker, which no backup holds,
/// keeps the count it last wrote: the push's fence counted a send, so the store counts fewer than
/// the marker and the host empties the device slot. The next create, called while the host still
/// holds the slot read (`early`, Bob's, a host whose keystore answers late, so the create waits
/// unsettled), or on a device that frames no room (`unframed`, Dana's), runs once the slot
/// answers, under the fresh writer its empty answer took, and lands, never at a counter the store
/// before the restore spent (docs/spec/storage/durability.md, Marker; docs/spec/sync/reclaim.yaml,
/// Fresh; docs/spec/sync/keys.yaml, Slot; `principles.NoLoss`).
fn rolled(
    world: &mut World,
    at: usize,
    step: &str,
    dir: &Path,
    judged: &mut Judged,
) -> Result<(), String> {
    let create = |world: &mut World, run: &str| {
        world.call(
            at,
            CallKind::Mutation,
            "papers:create",
            &object(&[("run", Value::String(run.to_owned()))]),
        )
    };
    let deployed = |world: &mut World, run: &str| -> Result<bool, String> {
        Ok(world
            .socket
            .rows("papers")?
            .into_iter()
            .any(|row| row["run"].as_str() == Some(run)))
    };
    let backup = dir.join(format!("{step}-backup"));
    world.network(at, true)?;
    world.restart_between(at, true, &|db| back_up(db, &backup))?;
    let spent = format!("{RUN}-{step}-spent");
    let pushed = create(world, &spent).map(drop);
    let before = deployed(world, &spent)?;
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let rolled = peer.rolled;
    if step == "early" {
        peer.unanswered = Some(Vec::new());
    }
    world.restart_between(at, false, &|db| restore(&backup, db))?;
    world.network(at, true)?;
    let run = format!("{RUN}-{step}");
    let created = create(world, &run).map(drop);
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    for (op, name, count) in peer.unanswered.take().unwrap_or_default() {
        let slotted = peer.slotted(op, &name, count);
        peer.inbox.push(slotted);
    }
    world.settle()?;
    let landed = deployed(world, &run)?;
    let emptied = world.peers.get(at).map_or(0, |peer| peer.rolled - rolled);
    judged.check(
        step,
        pushed.is_ok() && before && landed && emptied == 1 && (step != "early" || created.is_err()),
        format!(
            "{}'s create before the restore: {pushed:?}, the deployment holds it {before}; {emptied} slot(s) emptied by their marker; the create after it: {created:?}, the deployment holds it {landed}",
            world.peers.get(at).map_or("", |peer| peer.user),
        ),
    );
    Ok(())
}
