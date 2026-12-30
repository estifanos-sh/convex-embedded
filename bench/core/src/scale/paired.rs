//! The room world the oracle (`paired/oracle.rs`) drives: devices of real kernel
//! cores over a pack, each signed in to the bench application's deployment in process (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`), whose `embedded:push`, `embedded:pull` and
//! `_embedded/keyrings` are the component's and the server's own code, and whose links are played
//! in process: a dial of a key reaches the device whose endpoint listens under it, and every byte a
//! stream transmits is received at its far end (docs/spec/sync/peers.yaml, Room, Homes). Each
//! host's slots, markers and endpoint are played as Apple's and Android's hosts keep them
//! (docs/spec/sync/keys.yaml, Slot; docs/spec/storage/durability.md, Marker).

use binding::Sourced;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, DownloadResult, PeersPart,
    PeersReport, Stand, UploadResult,
};
use value::{Object, Value};

use super::device::{Driven, request};
use super::driver::base64;
use super::heavy::Socket;

pub(super) mod oracle;
pub(super) mod streams;

const MEMBERS: u32 = 15;
pub(super) const SPACE: u32 = 11;
pub(super) const PAGE: u32 = 12;
pub(super) const BLOCKS: u32 = 13;
const URL: &str = "https://notes.example/join";
/// Convex Auth's core under the socket's deployment: its tokens' issuer (`socket.ts`).
const ISSUER: &str = "https://oracle.convex.cloud/components/auth";
/// The rounds of every device's turn the world takes before it calls a step stalled.
const ROUNDS: usize = 400;
/// What a settle hands the world after each round in which a device asked something.
type Each<'a> = &'a mut dyn FnMut(&mut World) -> Result<(), String>;

/// A Convex Auth access token of `user`'s session, as the socket's deployment reads it: its
/// subject the session, which Convex Auth's `getSession` answers is `user`'s.
pub(super) fn token(user: &str) -> String {
    signed(ISSUER, &format!("session-{user}"))
}

/// [`token`] past its lifetime, its `exp` the deployment's start, which the deployment refuses
/// (`AuthError`) and a forced refetch replaces with [`token`] (docs/spec/sync/auth/switch.yaml,
/// Refreshed).
pub(super) fn expired(user: &str) -> String {
    let payload = format!(r#"{{"iss":"{ISSUER}","sub":"session-{user}","exp":0}}"#);
    jwt(&payload)
}

/// [`token`] with a minute to live on the deployment's clock.
pub(super) fn lapsing(user: &str) -> String {
    let payload = format!(r#"{{"iss":"{ISSUER}","sub":"session-{user}","exp":60}}"#);
    jwt(&payload)
}

/// An access token of `subject` from `issuer`, as the socket's deployment reads it.
fn signed(issuer: &str, subject: &str) -> String {
    jwt(&format!(r#"{{"iss":"{issuer}","sub":"{subject}"}}"#))
}

fn jwt(claims: &str) -> String {
    let payload = base64(claims.as_bytes())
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

/// How the host's last marker write of a core's slot ended (docs/spec/storage/durability.md,
/// Marker).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Marked {
    Written,
    /// Refused, which ends the core that asked it as a failed sync does, so the core that reopens
    /// or relaunches after it sends messages that carry no room frame of its own freely until its
    /// first burst that does asks a fence (docs/spec/storage/end.md, Sync).
    Relaunched,
}

/// Where a device's app stands in its lifecycle (docs/spec/storage/owner.yaml, Suspended).
#[derive(Clone, Copy, PartialEq, Eq)]
enum App {
    Foreground,
    /// Backgrounded: its store's lease let go until the foreground edge.
    Background,
}

/// Whether a device's keychain answers the core's slot reads (docs/spec/runtime/kernel.yaml,
/// Slotted).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keychain {
    Read,
    /// Refused ([`oracle::Act::Unslot`]): every read until the app opens again, so the core holds
    /// no device key until its next open.
    Refused,
}

/// Whether the deployment holds the device's session token as lapsed (docs/spec/sync/auth/switch.yaml,
/// Stale).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lapse {
    Valid,
    /// Lapsed ([`oracle::Act::Lapse`]): reported, no token update of its causing, as the core's
    /// next `Authenticate` on its open socket reaches the deployment, ahead of its answer.
    Due,
}

/// One device: its core, the host's slots and endpoint, and what the host saw.
/// An emptying of a device's store.
struct Emptied {
    /// How many answers its core had published before it.
    published: usize,
    /// The keys of the blocks the deployment held then.
    blocks: BTreeSet<String>,
}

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
    /// The marker writes asked and not yet performed, each `(op, name, count)`: the host
    /// performs them a round late, as Apple's and Android's do off the core's queue, so one a core
    /// asked may be performed after it relaunched.
    marks: Vec<(u32, String, u32)>,
    /// The rounds that found two writes of one slot's marker asked at once.
    overlaps: u32,
    /// The marker writes still to fail, as a device's file system refuses one.
    unmarked: u32,
    /// The marker writes that failed since the oracle last judged the device's calls, each its
    /// slot's name.
    failed: Vec<String>,
    /// The host's last marker write of the core's slot, as it performed it.
    marked: Marked,
    /// The frames the core sent while its host's last marker write was refused, which no marker
    /// counts (docs/spec/storage/durability.md, Marker).
    uncounted: u32,
    /// Its store's emptyings the oracle has still to read, in order.
    emptied: Vec<Emptied>,
    /// Each room frame, by its author and turn, the device took from another end: a frame it
    /// sends that it never took is its own.
    taken: BTreeSet<[u8; 12]>,
    online: bool,
    /// The deployment refuses the device's every socket while its network stays up, as a proxy
    /// that resets each connection does: no `offline` reaches the core.
    refused: bool,
    /// The dials the deployment refused while [`Self::refused`].
    refusals: u32,
    socket: Option<u32>,
    endpoint: bool,
    /// The `listen`s the core asked.
    listens: u32,
    /// The `listen`s still to fail, as a host whose socket does not bind.
    unbound: u32,
    keychain: Keychain,
    /// Its app's lifecycle: in the background its store's lease is let go, and the host hands its
    /// core nothing and wakes it at no clock until the foreground edge
    /// (docs/spec/storage/owner.yaml, Suspended).
    app: App,
    key: Option<[u8; 32]>,
    shares: Vec<String>,
    state: String,
    rings: Vec<String>,
    /// Every failure the core traced to its host.
    traces: Vec<String>,
    /// The words of each push failure a tick, which the client logs, or its span told its host.
    unpushed: Vec<String>,
    /// Each refused call a tick settled, as its client logs it: its function, code and refusal
    /// (docs/spec/mutations/settlement.yaml, Logged).
    rejections: Vec<String>,
    /// The code and message of each failure that ended its replication.
    ended: Vec<String>,
    /// The token the host answers the core's auth with; none while it is empty, as a host whose
    /// source is signed out answers none.
    token: String,
    lapse: Lapse,
    /// A second tab's token provider and the token its own source answers, while the tab is
    /// open: a tab signs in as the account it chose (docs/spec/runtime/kernel.yaml, Gated).
    tab: Option<(u32, String)>,
    /// The token reads the host answered since the oracle last took them, each by its provider
    /// and the token it delivered (docs/spec/runtime/kernel.yaml, Gated).
    answered: Vec<(u32, String)>,
    /// The slot reads the host holds unanswered, each `(op, name, count)`, while it holds any: a
    /// host whose keystore answers late, as Android's does.
    unanswered: Option<Vec<(u32, String, Option<u32>)>>,
    /// The token provider whose sign-in the host never answers (docs/spec/runtime/kernel.yaml,
    /// Gated).
    unsigned: Option<u32>,
    /// The tokens its own source hands its next forced reads, in order, an empty one naming no one;
    /// once none is left a forced read renews its token (docs/spec/sync/auth/switch.yaml, Refused).
    refetched: VecDeque<String>,
    /// What the `peers` reports fold to since the device's core opened: their head and each room's
    /// part by its scope (docs/spec/sync/peers.yaml, Observed).
    reported: Option<Reported>,
    /// The bytes of the `peers` reports its cores sent.
    carried: u64,
    /// The vault's newest log as the device verified it: its length and member accounts.
    vault: Option<(u32, u32)>,
    /// The uploads the host holds in flight, each `(op, upload)`, while it holds any: a POST a
    /// slow network keeps until [`World::hold_uploads`] lets it land.
    posting: Option<Vec<(u32, remote::upload::RemoteUploadRequest)>>,
    /// The deployment's answers the oracle's `withhold` or `late` held back, which the device's
    /// next close loses and its next turn takes before any frame sent after them.
    withheld: Vec<CoreInput<'static>>,
    inbox: Vec<CoreInput<'static>>,
    /// The status the device last emitted (docs/spec/sync/status.yaml, Emitted).
    status: Option<binding::Status>,
}

/// A `peers` report: its head, and each room's part by its scope's table and row.
struct Reported {
    head: binding::PeersHead,
    parts: BTreeMap<(Option<String>, String), PeersPart>,
}

impl Peer {
    /// Folds a `peers` report as a client does: a whole one replaces what stood, and one of the
    /// rooms that moved changes them alone, which a core sends only after a whole one
    /// (docs/spec/sync/peers.yaml, Observed).
    fn report(&mut self, report: PeersReport) -> Result<(), String> {
        let mut out = value::Writer::new();
        report.encode(&mut out);
        self.carried += out.finish().len() as u64;
        let keyed = |part: PeersPart| ((part.scope.table.clone(), part.scope.row.clone()), part);
        match report {
            PeersReport::Whole { head, parts } => {
                let parts = parts.into_iter().map(keyed).collect();
                self.reported = Some(Reported { head, parts });
            }
            PeersReport::Moved { head, parts, left } => {
                let Some(reported) = &mut self.reported else {
                    return Err(
                        "a report of the rooms that moved came before a whole one".to_owned()
                    );
                };
                if let Some(head) = head {
                    reported.head = head;
                }
                for scope in left {
                    if reported.parts.remove(&(scope.table, scope.row)).is_none() {
                        return Err("a report left a room no report held".to_owned());
                    }
                }
                reported.parts.extend(parts.into_iter().map(keyed));
            }
        }
        Ok(())
    }

    /// The rooms the device's reports last named.
    fn seats(&self) -> impl Iterator<Item = &binding::PeersRoom> {
        let parts = self.reported.iter().flat_map(|held| held.parts.values());
        parts.filter_map(|part| part.room.as_ref())
    }

    /// The app's edge to `visible` as its host tells it, for its own provider and its tab's
    /// (docs/spec/runtime/calls.yaml, Visible).
    fn shown(&self, visible: bool) -> Vec<CoreInput<'static>> {
        [Some(self.provider), self.tab.as_ref().map(|(tab, _)| *tab)]
            .into_iter()
            .flatten()
            .map(|provider| CoreInput::Visibility { provider, visible })
            .collect()
    }

    /// The host's answer to its core's token read `op` for `provider`: the token its tab holds
    /// for that provider, else its own, renewed first to `renewed` where given, recorded as
    /// delivered (docs/spec/runtime/kernel.yaml, Gated, Admitted).
    pub(super) fn answer(
        &mut self,
        op: u32,
        provider: u32,
        renewed: Option<&str>,
    ) -> CoreInput<'static> {
        let token = match &self.tab {
            _ if self.driven.sourceless.contains_key(&provider) => String::new(),
            Some((tab, token)) if *tab == provider => token.clone(),
            _ => {
                if let Some(renewed) = renewed {
                    renewed.clone_into(&mut self.token);
                }
                self.token.clone()
            }
        };
        self.answered.push((provider, token.clone()));
        CoreInput::Token {
            op,
            token: (!token.is_empty()).then_some(token),
            failure: None,
        }
    }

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
            marked: Marked::Written,
            uncounted: 0,
            emptied: Vec::new(),
            taken: BTreeSet::new(),
            online: true,
            refused: false,
            refusals: 0,
            socket: None,
            endpoint: false,
            listens: 0,
            unbound: 0,
            keychain: Keychain::Read,
            app: App::Foreground,
            key: None,
            shares: Vec::new(),
            state: String::new(),
            tab: None,
            rings: Vec::new(),
            traces: Vec::new(),
            unpushed: Vec::new(),
            rejections: Vec::new(),
            ended: Vec::new(),
            token: token(user),
            lapse: Lapse::Valid,
            answered: Vec::new(),
            unanswered: None,
            unsigned: None,
            refetched: VecDeque::new(),
            reported: None,
            carried: 0,
            vault: None,
            posting: None,
            withheld: Vec::new(),
            inbox: Vec::new(),
            status: None,
        }
    }

    /// The host's answer to the slot read `op` of `name`, the store counting `count`: a seed
    /// found without its marker, or whose marker counts more than its store, is emptied first
    /// (docs/spec/storage/durability.md, Marker).
    fn slotted(&mut self, op: u32, name: &str, count: Option<u32>) -> CoreInput<'static> {
        if self.keychain == Keychain::Refused {
            return CoreInput::Slotted {
                op,
                secret: None,
                failure: Some(binding::HostFailure {
                    kind: binding::HostFailureKind::Refused,
                    message: "the device slot could not be read".to_owned(),
                }),
                marker: true,
            };
        }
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

    /// The host's opening of a fresh core whose app hands it no auth: its network, its reports
    /// observed and its client.
    fn arrive(&mut self) -> Result<(), String> {
        self.driven.heard.get_or_insert_with(Vec::new);
        self.driven.peered.get_or_insert_with(Vec::new);
        self.driven.others.get_or_insert_with(Vec::new);
        self.driven.published.get_or_insert_with(Vec::new);
        self.driven.turns.get_or_insert_with(Vec::new);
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
        Ok(())
    }

    /// The host's own opening of a fresh core: [`Self::arrive`], and its provider signed in.
    fn boot(&mut self) -> Result<(), String> {
        self.arrive()?;
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Auth {
            call,
            provider: self.provider,
            source: Sourced::Opening,
            fresh: true,
        }])
    }
}

/// The room message `bytes` carries past its record's head, none where the record is a `hi`
/// (docs/spec/sync/peers.yaml, Room).
fn said(bytes: &[u8]) -> Option<&[u8]> {
    let mut record = value::Reader::new(bytes);
    if record.u64().ok()? != 1 {
        return None;
    }
    remote::link::room::Scope::read(&mut record).ok()?;
    record.slice().ok()
}

/// The author and turn heading `bytes` when it is a room frame (docs/spec/sync/peers.yaml,
/// Forked): the frame's signed header leads with them.
fn framed(bytes: &[u8]) -> Option<[u8; 12]> {
    let mut message = value::Reader::new(bytes);
    message.count().ok()?;
    if message.u64().ok()? != remote::link::room::FRAME {
        return None;
    }
    message.slice().ok()?.first_chunk::<12>().copied()
}

/// The audience wraps `bytes` carries when it is a room stream's keyring records, and the tips it
/// marks wrapless when it is a room stream's tips (docs/spec/sync/peers.yaml, Room).
fn wrapped(bytes: &[u8]) -> (u64, u64) {
    let mut message = value::Reader::new(bytes);
    if message.count().is_err() {
        return (0, 0);
    }
    match message.u64().ok() {
        Some(remote::link::room::KEYS) => (
            message
                .list(&mut remote::link::wire::decode_keys)
                .map_or(0, |records| {
                    records
                        .iter()
                        .filter(|records| records.wrap.is_some())
                        .count() as u64
                }),
            0,
        ),
        Some(remote::link::room::TIPS) => (
            0,
            message
                .bool()
                .and_then(|_| remote::link::wire::decode_tips(&mut message))
                .map_or(0, |tips| {
                    tips.iter().filter(|tip| tip.wrapless).count() as u64
                }),
        ),
        _ => (0, 0),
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
                peer.marked = Marked::Relaunched;
                Some("Input/output error")
            } else {
                peer.markers.insert(name.clone(), count);
                peer.marked = Marked::Written;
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

/// Convex's upload endpoint, a POST of the file's bytes, which only an online device reaches
/// (docs/spec/files/upload.yaml, One): `peer`'s answer to its upload `op`.
fn posted(
    peer: &mut Peer,
    socket: &mut Socket,
    op: u32,
    upload: &remote::upload::RemoteUploadRequest,
) -> Result<CoreInput<'static>, String> {
    let size = usize::try_from(upload.size).map_err(|error| error.to_string())?;
    // docs/spec/runtime/host.yaml, Chunked: a host fails the POST of an upload whose bytes it
    // can no longer read.
    let read = if peer.online && !peer.refused {
        peer.driven.posted(op, size)
    } else {
        Err("the network is down".to_owned())
    };
    let result = match read {
        Ok(bytes) => {
            let storage_id = socket.upload(upload.content_type.as_deref(), &bytes)?;
            UploadResult::Replied {
                reply: remote::upload::RemoteUploadReply {
                    status: 200,
                    body: serde_json::json!({ "storageId": storage_id }).to_string(),
                },
            }
        }
        Err(message) => UploadResult::Failed {
            failure: binding::HostFailure {
                kind: binding::HostFailureKind::Network,
                message,
            },
        },
    };
    Ok(CoreInput::Uploaded { op, result })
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
    /// The room frames each device's streams carried to each other device.
    frames: BTreeMap<(usize, usize), u64>,
    /// Audience wraps in the keyring records each peer sent another, and the tips it marked
    /// wrapless (docs/spec/sync/peers.yaml, Room).
    wrapped: BTreeMap<(usize, usize), (u64, u64)>,
    /// The links each device dialed to each other device that opened.
    opened: BTreeMap<(usize, usize), u64>,
    /// The messages streams carried to a device that hold each text a row looks for.
    texts: BTreeMap<&'static str, u64>,
    /// The messages each device's streams carried to each other device, in order, kept only for a
    /// gate that reads them.
    streamed: Option<Vec<(usize, usize, Vec<u8>)>>,
    /// The device whose pushes of a kind (`batch`, `forward`) the deployment runs but answers
    /// late, or whose next query set change (`query`) it answers late with every frame after it,
    /// with the answers it kept, as a slow deployment's arrive.
    late: Option<(usize, &'static str, Vec<CoreInput<'static>>)>,
    /// docs/spec/sync/peers.yaml, Room, Keyrings: the key records messages room streams carried,
    /// and their bytes.
    keyed: (u64, u64),
    /// The devices' own endpoints, which carry their links in place of the world's.
    wire: Option<streams::Wire>,
}

impl World {
    fn peer(&self, at: usize) -> Result<&Peer, String> {
        self.peers
            .get(at)
            .ok_or_else(|| "no such device".to_owned())
    }

    fn peer_mut(&mut self, at: usize) -> Result<&mut Peer, String> {
        self.peers
            .get_mut(at)
            .ok_or_else(|| "no such device".to_owned())
    }

    /// A world of no device over the deployment `socket` plays.
    fn on(socket: Socket) -> Self {
        Self {
            socket,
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
            frames: BTreeMap::new(),
            wrapped: BTreeMap::new(),
            opened: BTreeMap::new(),
            texts: BTreeMap::new(),
            streamed: None,
            late: None,
            wire: None,
        }
    }

    /// Every device's turn until none asks anything: its socket answered while online, its host
    /// effects performed, each other online device handed the commits that moved its queries.
    fn settle(&mut self) -> Result<(), String> {
        self.settle_within(ROUNDS).map(drop)
    }

    /// [`Self::settle`], stalled only past `rounds`: the rounds it took.
    fn settle_within(&mut self, rounds: usize) -> Result<usize, String> {
        self.settle_each(rounds, &mut |_| Ok(()))
    }

    /// [`Self::settle_within`], handing `each` the world after every round in which a device asked
    /// something.
    fn settle_each(&mut self, rounds: usize, each: Each<'_>) -> Result<usize, String> {
        let mut resting = vec![false; self.peers.len()];
        for round in 0..rounds {
            if !self.round(&mut resting)? {
                return Ok(round);
            }
            each(self)?;
        }
        Err(format!("the world never quieted in {rounds} rounds"))
    }

    /// One turn of every device, as [`Self::settle`] takes it: whether any asked anything.
    fn round(&mut self, resting: &mut [bool]) -> Result<bool, String> {
        let mut busy = false;
        for at in 0..self.peers.len() {
            busy |= self.serve(at)?;
            self.emptied(at)?;
        }
        for at in 0..self.peers.len() {
            let Some(peer) = self.peers.get_mut(at) else {
                continue;
            };
            if !peer.online || peer.socket.is_none() || peer.app == App::Background {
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
                                | CoreEffect::Transmit { .. }
                                | CoreEffect::Unlink { .. }
                                | CoreEffect::Share { .. }
                        )
                    })
                });
            self.emptied(at)?;
        }
        for (at, input) in self.wire.iter_mut().flat_map(streams::Wire::turn) {
            busy = true;
            self.peers
                .get_mut(at)
                .ok_or("no such device")?
                .inbox
                .push(input);
        }
        Ok(busy || self.reconnect(resting)?)
    }

    /// Notes what the deployment held as device `at`'s store emptied, where it did.
    fn emptied(&mut self, at: usize) -> Result<(), String> {
        let Some(peer) = self.peers.get_mut(at) else {
            return Ok(());
        };
        let Some(published) = peer.driven.emptied.take() else {
            return Ok(());
        };
        let blocks = self
            .socket
            .rows("blocks")?
            .iter()
            .filter_map(|row| row["key"].as_str().map(str::to_owned))
            .collect();
        peer.emptied.push(Emptied { published, blocks });
        Ok(())
    }

    /// The token of the account `held` names that the deployment takes: [`token`] of it where
    /// `held` ran past its lifetime ([`expired`]), else `held`.
    pub(super) fn renewed(&self, held: &str) -> String {
        self.peers
            .iter()
            .map(|peer| peer.user)
            .find(|user| expired(user) == held)
            .map_or_else(|| held.to_owned(), token)
    }

    /// Whether device `at`'s `provider`, its own where `None`, has a token read its host has not
    /// answered: the calls its core lays meanwhile name no account (docs/spec/storage/outbox.md,
    /// Parked).
    pub(super) fn unread(&self, at: usize, provider: Option<u32>) -> bool {
        self.peers.get(at).is_some_and(|peer| {
            let asked = provider.unwrap_or(peer.provider);
            peer.driven.heard.as_ref().is_some_and(|heard| {
                heard.iter().any(|effect| {
                    matches!(effect, CoreEffect::Auth { provider, .. } if *provider == asked)
                })
            })
        })
    }

    /// Each device's clock moved to the wake it asked for and run (docs/spec/runtime/kernel.yaml,
    /// Woken; principles.Events), except where the deployment settles the wait itself: its
    /// heartbeat keeps a socket it holds from falling silent, so a wake a minute or more past the
    /// frame the core last heard is that deadline, never due; and a device it refuses rests, for
    /// the rest of the settle, once a wake did nothing but dial into that refusal, as Convex's
    /// reconnect backoff would dial into it again for as long as it lasts. Whether any woke.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a wake is a whole millisecond past one this clock handed the core"
    )]
    fn reconnect(&mut self, resting: &mut [bool]) -> Result<bool, String> {
        let mut asked = false;
        for (peer, rests) in self.peers.iter_mut().zip(resting.iter_mut()) {
            if peer.app == App::Background {
                continue;
            }
            let silent = f64::from(peer.driven.listened) + value::Clocks::SILENCE_MS as f64;
            let Some(at) = peer
                .driven
                .wake
                .filter(|wake| !*rests && (peer.socket.is_none() || *wake < silent))
            else {
                continue;
            };
            peer.driven.step = peer.driven.step.max((at.ceil() as u32).saturating_sub(1));
            peer.driven.drive(Vec::new())?;
            *rests = peer.refused
                && peer
                    .driven
                    .wire
                    .iter()
                    .all(|effect| matches!(effect, CoreEffect::Connect { .. }))
                && peer.driven.others.as_ref().is_none_or(|others| {
                    others
                        .iter()
                        .all(|effect| matches!(effect, CoreEffect::Peers { .. }))
                });
            asked = true;
        }
        Ok(asked)
    }

    /// Device `at`'s stalled socket, which the deployment sends no transition, closed by its
    /// core's own inactivity clock and dialed again: the device's clock moved to each wake it asked
    /// until a fresh socket ends the stall (docs/spec/sync/remote.yaml, Clocked;
    /// principles.Events). A core that asks no wake waits on its host, whose answers are served
    /// first.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a wake is a whole millisecond past one this clock handed the core"
    )]
    fn silence(&mut self, at: usize) -> Result<(), String> {
        loop {
            let peer = self.peers.get_mut(at).ok_or("no such device")?;
            if !self.socket.stalled.contains(&peer.session) {
                return Ok(());
            }
            let (user, wake) = (
                peer.user,
                peer.driven
                    .wake
                    .filter(|wake| *wake > f64::from(peer.driven.step)),
            );
            let Some(wake) = wake else {
                if self.serve(at)? {
                    continue;
                }
                return Err(format!("{user}: a stalled socket asked no wake"));
            };
            let peer = self.peers.get_mut(at).ok_or("no such device")?;
            peer.driven.step = (wake.ceil() as u32).saturating_sub(1);
            peer.driven.drive(Vec::new())?;
            self.settle()?;
        }
    }

    /// The answers device `at` held back ([`Peer::withheld`]), taken: one socket's frames never
    /// pass one another.
    fn late(&mut self, at: usize) -> Result<(), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let late = std::mem::take(&mut peer.withheld);
        if late.is_empty() {
            return Ok(());
        }
        peer.driven.drive(late)
    }

    /// Device `at`'s socket and host effects answered once, what it held back taken first:
    /// whether it asked for anything.
    #[expect(
        clippy::too_many_lines,
        reason = "one host: the socket, the slots, the token, the endpoint and the links"
    )]
    fn serve(&mut self, at: usize) -> Result<bool, String> {
        self.late(at)?;
        let mut far: Vec<(usize, CoreInput<'static>)> = Vec::new();
        let keys: Vec<(Option<[u8; 32]>, bool)> = self
            .peers
            .iter()
            .map(|peer| (peer.key, peer.endpoint))
            .collect();
        let renewed = self
            .peers
            .get(at)
            .map_or_else(String::new, |peer| self.renewed(&peer.token));
        let Some(peer) = self
            .peers
            .get_mut(at)
            .filter(|peer| peer.app == App::Foreground)
        else {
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
                        peer.refusals += 1;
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
                if peer.lapse == Lapse::Due && self.socket.authenticates(&peer.driven.wire) {
                    peer.lapse = Lapse::Valid;
                    self.socket.lapse(&mut peer.driven)?;
                }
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
        if peer.driven.given_up(peer.provider) {
            // The host clears a source reported signed out, as Convex's client does
            // (docs/spec/sync/auth/switch.yaml, Refused).
            inputs.push(CoreInput::Auth {
                call: peer.driven.next_call(),
                provider: peer.provider,
                source: Sourced::None,
                fresh: true,
            });
        }
        for effect in peer
            .driven
            .heard
            .as_mut()
            .map_or_else(Vec::new, std::mem::take)
        {
            match effect {
                CoreEffect::Auth {
                    op,
                    provider,
                    force_refresh_token,
                } => {
                    if peer.unsigned == Some(provider) {
                        continue;
                    }
                    // A forced fetch renews a token past its lifetime, as a provider's refresh does.
                    let refetched = (force_refresh_token && provider == peer.provider)
                        .then(|| peer.refetched.pop_front())
                        .flatten();
                    let renewed = refetched
                        .as_deref()
                        .or_else(|| force_refresh_token.then_some(renewed.as_str()));
                    inputs.push(peer.answer(op, provider, renewed));
                }
                CoreEffect::Upload { op, upload } => {
                    if let Some(held) = &mut peer.posting {
                        held.push((op, upload));
                        continue;
                    }
                    inputs.push(posted(peer, &mut self.socket, op, &upload)?);
                }
                // docs/spec/runtime/calls.yaml, Download
                CoreEffect::Download { op, url, .. } => {
                    if !peer.online || peer.refused {
                        inputs.push(CoreInput::Downloaded {
                            op,
                            result: DownloadResult::Failed {
                                failure: binding::HostFailure {
                                    kind: binding::HostFailureKind::Network,
                                    message: "the network is down".to_owned(),
                                },
                            },
                        });
                        continue;
                    }
                    let held = url
                        .rsplit_once("/files/")
                        .and_then(|(_, id)| self.socket.files.get(id));
                    let status = match held {
                        Some(bytes) => {
                            peer.driven.fetched(op, bytes)?;
                            200
                        }
                        None => 404,
                    };
                    inputs.push(CoreInput::Downloaded {
                        op,
                        result: DownloadResult::Replied { status },
                    });
                }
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
                CoreEffect::Status { status } => peer.status = Some(status),
                CoreEffect::Trace { span, failure } => {
                    peer.traces.push(format!("{span}: {}", failure.message));
                }
                CoreEffect::Tick { tick } => {
                    peer.rejections
                        .extend(tick.events.iter().filter_map(|event| match event {
                            binding::TickEvent::Settlement { settlement }
                                if settlement.outcome == binding::Outcome::Rejected =>
                            {
                                Some(format!(
                                    "{} {} {}",
                                    settlement.function_name,
                                    settlement.code.as_deref().unwrap_or(""),
                                    settlement.refusal.as_deref().unwrap_or("")
                                ))
                            }
                            _ => None,
                        }));
                    peer.unpushed
                        .extend(tick.events.iter().filter_map(|event| match event {
                            binding::TickEvent::Settlement { settlement } => {
                                settlement.cause.as_ref().map(|cause| format!("{cause:?}"))
                            }
                            binding::TickEvent::PushError { cause } => Some(cause.clone()),
                            _ => None,
                        }));
                }
                CoreEffect::Span { span } => {
                    peer.unpushed.extend(
                        span.attributes
                            .iter()
                            .filter(|attribute| attribute.key == "push.error")
                            .map(|attribute| format!("{attribute:?}")),
                    );
                    if let binding::SpanPhase::Failed { failure, .. } = &span.phase {
                        peer.traces.push(format!("{}: {failure:?}", span.name));
                    }
                }
                CoreEffect::Ended { failure } | CoreEffect::Terminal { failure } => {
                    eprintln!("ended {}: {}", peer.user, failure.message);
                    peer.ended.push(format!(
                        "{} {}",
                        failure.code.unwrap_or_default(),
                        failure.message
                    ));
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
                    count,
                    ..
                } => {
                    // A slot holding a seed is never written again (docs/spec/runtime/swift.yaml,
                    // Keychain; browser.yaml; node.yaml).
                    if peer.slots.contains_key(&name) {
                        inputs.push(CoreInput::Filled {
                            op,
                            failure: Some(binding::HostFailure {
                                kind: binding::HostFailureKind::Refused,
                                message: "the slot holds a seed already".to_owned(),
                            }),
                        });
                        continue;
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
                CoreEffect::Mark { op, name, count } => {
                    peer.marks.push((op, name, count));
                }
                _ => {}
            }
        }
        for effect in peer
            .driven
            .others
            .as_mut()
            .map_or_else(Vec::new, std::mem::take)
        {
            let effect = match &mut self.wire {
                Some(wire) => match wire.perform(at, peer, effect, &mut inputs)? {
                    Some(effect) => effect,
                    None => continue,
                },
                None => effect,
            };
            match effect {
                // An open endpoint takes no second listen (crates/host/src/peer.rs, `perform`;
                // packages/embedded/src/storage/peer.ts, `listen`).
                CoreEffect::Listen { .. } if peer.endpoint => {}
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
                        peer.key = peer.driven.core.seed().map(seal::Seed::key);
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
                            *self.opened.entry((at, other)).or_default() += 1;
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
                CoreEffect::Transmit { link, bytes } => {
                    let message = said(&bytes).unwrap_or_default();
                    let framed = framed(message);
                    let own = framed.is_some_and(|key| !peer.taken.contains(&key));
                    if peer.marked == Marked::Relaunched && own {
                        peer.uncounted += 1;
                    }
                    self.transmitted += bytes.len() as u64;
                    let mut kind = value::Reader::new(message);
                    if kind.count().is_ok() && kind.u64().ok() == Some(remote::link::room::KEYS) {
                        self.keyed.0 += 1;
                        self.keyed.1 += bytes.len() as u64;
                    }
                    inputs.push(CoreInput::Writable { link });
                    if let Some((other, theirs)) = self.links.get(&(at, link)).copied() {
                        *self.sent.entry((at, other)).or_default() += bytes.len() as u64;
                        if framed.is_some() {
                            *self.frames.entry((at, other)).or_default() += 1;
                        }
                        let (wraps, marks) = wrapped(message);
                        let carried = self.wrapped.entry((at, other)).or_default();
                        *carried = (carried.0 + wraps, carried.1 + marks);
                        for (text, carried) in &mut self.texts {
                            let held = bytes.windows(text.len());
                            *carried += u64::from(held.into_iter().any(|at| at == text.as_bytes()));
                        }
                        if let Some(streamed) = &mut self.streamed {
                            streamed.push((at, other, bytes.clone()));
                        }
                        far.push((
                            other,
                            CoreInput::Received {
                                link: theirs,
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
                CoreEffect::Peers { report } => peer.report(report)?,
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
                if let CoreInput::Received { bytes, .. } = &input
                    && let Some(key) = said(bytes).and_then(framed)
                {
                    peer.taken.insert(key);
                }
                peer.inbox.push(input);
            }
        }
        Ok(busy)
    }

    /// Device `at`'s host holds each upload its core asks from here on in flight, or, `held` false,
    /// lets each it holds land and posts the rest at once.
    fn hold_uploads(&mut self, at: usize, held: bool) -> Result<(), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let kept = std::mem::replace(&mut peer.posting, held.then(Vec::new));
        let mut inputs = Vec::new();
        for (op, upload) in kept.into_iter().flatten() {
            inputs.push(posted(peer, &mut self.socket, op, &upload)?);
        }
        peer.driven.drive(inputs)?;
        self.settle()
    }

    /// Calls `name` on device `at` and settles the world until the call settles: what it returned.
    fn call(
        &mut self,
        at: usize,
        kind: CallKind,
        name: &str,
        args: &Value,
    ) -> Result<Value, String> {
        let user = self.peers.get(at).ok_or("no such device")?.user;
        self.loaded(at, kind, name, args)?
            .ok_or_else(|| format!("{user} {name}: never settled"))
    }

    /// Calls `name` on device `at` and settles the world: what it returned, or none while the
    /// call still loads, as a query whose answer is yet to come does.
    fn loaded(
        &mut self,
        at: usize,
        kind: CallKind,
        name: &str,
        args: &Value,
    ) -> Result<Option<Value>, String> {
        self.loaded_within(at, kind, name, args, (ROUNDS, &mut |_| Ok(())))
            .map(|(value, _)| value)
    }

    /// [`Self::loaded`], its settle stalled only past `rounds` and handing `each` the world after
    /// every busy round ([`Self::settle_each`]): what it returned and the rounds the settle took.
    fn loaded_within(
        &mut self,
        at: usize,
        kind: CallKind,
        name: &str,
        args: &Value,
        (rounds, each): (usize, Each<'_>),
    ) -> Result<(Option<Value>, usize), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let call = peer.driven.next_call();
        // docs/spec/runtime/kernel.yaml, Gated
        let stand = Stand::Provider {
            provider: peer.provider,
        };
        peer.driven.drive(vec![CoreInput::Call {
            call,
            request: CallRequest {
                stand,
                ..request(kind, name, args)
            },
        }])?;
        let took = self.settle_each(rounds, each)?;
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let value = match peer.driven.settled(call) {
            Some(CoreAnswer::Returned { value }) => Value::decode(&value)
                .map(Some)
                .map_err(|_| format!("{name} returned bytes that are not a value")),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => Err(format!(
                "{} {name}: {} {}",
                peer.user,
                failure.code.unwrap_or_default(),
                failure.message
            )),
            Some(_) => Err(format!("{} {name}: no value", peer.user)),
            None => Ok(None),
        };
        Ok((value?, took))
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
        // The uploads the old core asked died with its process; the slow link still holds the new
        // core's.
        if let Some(held) = &mut peer.posting {
            held.clear();
        }
        for emptied in &mut peer.emptied {
            emptied.published = 0;
        }
        peer.driven = relaunch(peer.driven)?;
        peer.tab = None;
        peer.app = App::Foreground;
        peer.online = online;
        peer.boot()?;
        self.peers.insert(at, peer);
        Ok(())
    }

    /// Device `at`'s app leaves for the background: its host hands the core each provider's hide
    /// and the edge's flush and lets the store's lease go (docs/spec/runtime/calls.yaml, Visible;
    /// docs/spec/storage/durability.md, Edges; owner.yaml, Suspended). Whether the flush was
    /// answered once its commits synced (docs/spec/runtime/calls.yaml, Store).
    fn background(&mut self, at: usize) -> Result<bool, String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let call = peer.driven.next_call();
        let mut inputs = peer.shown(false);
        inputs.push(CoreInput::Flush { call });
        peer.driven.drive(inputs)?;
        let flushed = matches!(peer.driven.settled(call), Some(CoreAnswer::Done));
        peer.driven.suspend()?;
        peer.app = App::Background;
        Ok(flushed)
    }

    /// Device `at`'s host flushes and the disk fails the sync as `fault` says: the flush's answer
    /// once the reopened store has read its outbox, and, once a sync met the fault, whether the
    /// disk kept any frame laid since the last sync whole and lost or rotted any
    /// (docs/spec/storage/end.md, Sync).
    #[expect(clippy::type_complexity, reason = "the answer and the fault's report")]
    fn unflush(
        &mut self,
        at: usize,
        fault: storage::outbox::Fault,
    ) -> Result<(Option<CoreAnswer>, Option<(bool, bool)>), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        let call = peer.driven.next_call();
        peer.driven.unslow();
        peer.driven.fail_sync(fault);
        peer.driven.drive(vec![CoreInput::Flush { call }])?;
        let mut answer = peer.driven.settled(call);
        if answer.is_none() {
            peer.driven.drive(Vec::new())?;
            answer = peer.driven.settled(call);
        }
        Ok((answer, peer.driven.faulted()))
    }

    /// Device `at`'s next commit's outbox write fails as `tear` says (docs/spec/storage/outbox.md,
    /// Withdrawn).
    fn uncut(&mut self, at: usize, tear: oracle::Tear) -> Result<(), String> {
        use storage::outbox::{Fault, Tear};
        let peer = self.peers.get(at).ok_or("no such device")?;
        peer.driven.fail_sync(match tear {
            oracle::Tear::Whole => Fault::Uncut(Tear::Whole),
            oracle::Tear::Lost => Fault::Uncut(Tear::Lost),
            oracle::Tear::Rot => Fault::Uncut(Tear::Rots),
            oracle::Tear::Unstaged => Fault::Unstaged,
        });
        Ok(())
    }

    fn suspended(&self, at: usize) -> bool {
        self.peers
            .get(at)
            .is_some_and(|peer| peer.app == App::Background)
    }

    /// Device `at`'s app returns to the foreground: its host takes the lease again, and the
    /// socket the system closed while it was suspended reconnects.
    fn foreground(&mut self, at: usize) -> Result<(), String> {
        let peer = self.peers.get_mut(at).ok_or("no such device")?;
        if peer.app == App::Foreground {
            return Ok(());
        }
        peer.app = App::Foreground;
        peer.driven.resume()?;
        let mut inputs = peer.shown(true);
        if let Some(socket) = peer.socket.take() {
            inputs.push(CoreInput::Closed {
                socket,
                reason: "suspended".to_owned(),
                code: None,
            });
        }
        peer.driven.drive(inputs)
    }
}

/// Alice's shared space with Bob joined by link, each holding its page and a block of their own:
/// the world and each member's block.
#[expect(
    clippy::too_many_lines,
    reason = "one scenario: the space, its invite, its member and their blocks"
)]
fn space(
    pack: &str,
    program: &str,
    dir: &Path,
    entropy: u64,
    wire: Option<streams::Wire>,
) -> Result<(World, Value, [Value; 2]), String> {
    let mut world = World::on(Socket::serving(program, "notes", entropy)?);
    world.wire = wire;
    for (user, session) in [("alice", 1), ("bob", 2)] {
        let mut peer = Peer::new(user, session, Driven::apart(pack, &dir.join(user))?.late());
        peer.token = token(user);
        peer.boot()?;
        world.peers.push(peer);
    }
    world.settle()?;
    // Alice signed up as the demo seeds every account (`seed.ts`, `run`): her sample workspace,
    // written plain by the deployment's own code, before any space of hers. The socket stores no
    // file, so the showcase image names a stand-in id.
    world.socket.write(
        "samples:workspace",
        &serde_json::json!({
            "user": "alice",
            "name": "alice",
            "image": { "storageId": "j1700000000000000000000000001qje", "size": 0 },
        }),
    )?;
    let seeded: Vec<serde_json::Value> = world.socket.rows("spaces")?;
    world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Room".to_owned())),
        ]),
    )?;
    let space = world
        .socket
        .rows("spaces")?
        .into_iter()
        .find(|row| !seeded.iter().any(|sample| sample["_id"] == row["_id"]))
        .and_then(|row| row["_id"].as_str().map(|id| Value::String(id.to_owned())))
        .ok_or("the deployment holds no room")?;
    world.call(
        0,
        CallKind::Mutation,
        "pages:create",
        &object(&[
            ("space", space.clone()),
            ("parent", Value::Null),
            ("after", Value::Null),
            ("title", Value::String(String::new())),
        ]),
    )?;
    let page = within(&mut world.socket, "pages", "space", &space)?;
    let invited = world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", space.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    if invited.get("token").and_then(Value::as_str).is_none() {
        return Err("the invite answered no token".to_owned());
    }
    let text = world
        .peers
        .first()
        .and_then(|alice| alice.shares.last())
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    world.call(
        1,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(text))]),
    )?;
    let alice = world.peers.first_mut().ok_or("no such device")?;
    let provider = alice.provider;
    alice.driven.drive(vec![CoreInput::Watch {
        watch: MEMBERS,
        provider,
        request: request(
            CallKind::Query,
            "members:list",
            &paginated(&[("space", space.clone())]),
        ),
        hosted: true,
    }])?;
    world.settle()?;
    world.call(
        0,
        CallKind::Mutation,
        "members:create",
        &object(&[
            ("space", space.clone()),
            ("user", Value::String("bob".to_owned())),
            ("name", Value::String("bob".to_owned())),
            ("role", Value::String("editor".to_owned())),
        ]),
    )?;
    let state = world.call(1, CallKind::Query, "_embedded/keys:state", &object(&[]))?;
    let fingerprint = state
        .get("fingerprint")
        .and_then(Value::as_str)
        .ok_or("bob's keys show no fingerprint")?
        .to_owned();
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(fingerprint))]),
    )?;
    world.settle()?;
    for at in 0..2 {
        watch(&mut world, at, &space, &page)?;
    }
    for at in 0..2 {
        world.call(
            at,
            CallKind::Mutation,
            "blocks:insert",
            &object(&[
                ("space", space.clone()),
                ("page", page.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("key", Value::String(format!("block-{at}"))),
                ("type", Value::String("paragraph".to_owned())),
                ("props", object(&[])),
                ("text", Value::String(String::new())),
            ]),
        )?;
    }
    let mut blocks: Vec<serde_json::Value> = world.socket.rows("blocks")?;
    blocks.retain(|row| Some(row["page"].clone()) == json(&page));
    blocks.sort_by(|a, b| {
        a["_creationTime"]
            .as_f64()
            .partial_cmp(&b["_creationTime"].as_f64())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let block = |at: usize| -> Result<Value, String> {
        blocks
            .get(at)
            .and_then(|row| row["key"].as_str())
            .map(|id| Value::String(id.to_owned()))
            .ok_or_else(|| format!("the deployment holds {} blocks", blocks.len()))
    };
    let held = [block(0)?, block(1)?];
    Ok((world, space, held))
}

/// The first row of `table` whose `field` names `id`.
fn within(socket: &mut Socket, table: &str, field: &str, id: &Value) -> Result<Value, String> {
    socket
        .rows(table)?
        .iter()
        .find(|row| Some(row[field].clone()) == json(id))
        .and_then(|row| row["_id"].as_str())
        .map(|id| Value::String(id.to_owned()))
        .ok_or_else(|| format!("the deployment holds no {table} row of {id:?}"))
}

/// An id as the deployment's JSON writes it.
fn json(id: &Value) -> Option<serde_json::Value> {
    match id {
        Value::String(id) => Some(serde_json::Value::String(id.clone())),
        _ => None,
    }
}

/// [`showing`], the world settled after it.
fn watch(world: &mut World, at: usize, space: &Value, page: &Value) -> Result<(), String> {
    showing(world, at, space, page)?;
    world.settle()
}

/// The demo's page view on device `at`: the space, the page and its blocks.
fn showing(world: &mut World, at: usize, space: &Value, page: &Value) -> Result<(), String> {
    let peer = world.peers.get_mut(at).ok_or("no such device")?;
    let provider = peer.provider;
    let opts = object(&[("numItems", Value::Float64(256.0)), ("cursor", Value::Null)]);
    let watches = [
        (SPACE, "spaces:get", object(&[("id", space.clone())])),
        (PAGE, "pages:get", object(&[("id", page.clone())])),
        (
            BLOCKS,
            "pages:blocks",
            object(&[
                ("id", page.clone()),
                ("parent", Value::Null),
                ("paginationOpts", opts),
            ]),
        ),
    ];
    peer.driven.drive(
        watches
            .into_iter()
            .map(|(watch, name, args)| CoreInput::Watch {
                watch,
                provider,
                request: request(CallKind::Query, name, &args),
                hosted: true,
            })
            .collect(),
    )
}
