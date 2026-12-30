//! `streams <notes pack> <deployment socket> <dir> [rooms]`: the `streams` gate
//! (docs/spec/sync/peers.yaml, Room). Two members' cores over two real endpoints, whose datagrams
//! are handed across in process. One `gate` line a case.

use std::net::SocketAddr;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use host::endpoint::{Addr, Config, Endpoint, Event, Key, Link, Protocol, Refusal, Unsent};
use value::Value;

use super::super::device::Driven;
use super::{Peer, Socket, URL, World, framed, object, paginated, said, space, within};

/// Each device's watch of its spaces.
const LISTED: u32 = 20;
const PAGES: u32 = 21;

/// The idle time the endpoints' clock is moved over at most to reach the next timer: past every
/// acknowledgement and probe timeout of a link that loses nothing.
const TIMERS: Duration = Duration::from_secs(1);

struct End {
    endpoint: Endpoint,
    unsent: Unsent,
    links: Vec<Link>,
    heard: usize,
    ended: Vec<&'static str>,
    /// The room author heading the last frame its core sent.
    author: Option<[u8; 8]>,
    /// The room author heading the first frame its core sent since a row forgot it.
    first: Option<[u8; 8]>,
    /// What becomes of the `Am` its core sends.
    am: Am,
    /// The audience each `hi` its core sent names.
    named: Vec<String>,
}

impl End {
    /// The record the device's core sent, handed to its endpoint.
    fn transmit(&mut self, link: u32, mut bytes: Vec<u8>, inputs: &mut Vec<CoreInput<'static>>) {
        if is_am(&bytes) {
            match self.am {
                Am::Sent => {}
                Am::Dropped => return,
                Am::Renamed(root) => bytes = am(&root),
            }
        }
        let sent = said(&bytes).and_then(framed);
        let author = sent.and_then(|sent| sent.first_chunk().copied());
        self.author = author.or(self.author);
        self.first = self.first.or(author);
        self.named.extend(hi_named(&bytes));
        if self.unsent.send(&mut self.endpoint, Link(link), bytes) {
            inputs.push(CoreInput::Writable { link });
        }
    }
}

/// What becomes of the record that names a device's account on a link
/// (docs/spec/sync/peers.yaml, Seated).
#[derive(Clone, Copy, Default)]
enum Am {
    #[default]
    Sent,
    Dropped,
    Renamed([u8; 32]),
}

/// The record `bytes` names where it is an `Am`.
fn is_am(bytes: &[u8]) -> bool {
    value::Reader::new(bytes).u64().ok() == Some(2)
}

fn am(root: &[u8; 32]) -> Vec<u8> {
    let mut record = value::Writer::new();
    record.u64(2);
    record.raw(root);
    record.finish()
}

/// Each device's endpoint, `None` until its core listens, and the clock they share.
pub(super) struct Wire {
    now: Instant,
    ends: [Option<End>; 2],
}

/// The audience the record `bytes` names where it is a `hi` (docs/spec/sync/peers.yaml, Room).
fn hi_named(bytes: &[u8]) -> Option<String> {
    let mut record = value::Reader::new(bytes);
    if record.u64().ok()? != 0 {
        return None;
    }
    match remote::link::room::Scope::read(&mut record).ok()? {
        remote::link::room::Scope::Audience(name) => Some(name),
        remote::link::room::Scope::Account(_) => None,
    }
}

fn address(at: usize) -> SocketAddr {
    SocketAddr::from(([10, 0, 0, u8::from(at != 0) + 1], 1000))
}

impl Wire {
    fn new() -> Self {
        Self {
            now: Instant::now(),
            ends: [None, None],
        }
    }

    /// Device `at`'s `effect` performed as the native host performs it (crates/host/src/peer.rs),
    /// or handed back where it is no endpoint's.
    pub(super) fn perform(
        &mut self,
        at: usize,
        peer: &mut Peer,
        effect: CoreEffect,
        inputs: &mut Vec<CoreInput<'static>>,
    ) -> Result<Option<CoreEffect>, String> {
        let now = self.now;
        let keys: Vec<Option<Key>> = self
            .ends
            .iter()
            .map(|end| end.as_ref().map(|end| end.endpoint.key()))
            .collect();
        // A third device has no endpoint of the wire's: its dials reach no one.
        let Some(held) = self.ends.get_mut(at) else {
            return Ok(match effect {
                CoreEffect::Dial { key, .. } => {
                    inputs.push(CoreInput::Dialed { key, link: None });
                    None
                }
                effect => Some(effect),
            });
        };
        match effect {
            CoreEffect::Listen {
                contract,
                schema,
                relay,
            } => {
                if held.is_some() {
                    return Ok(None);
                }
                let seed = peer.driven.core.seed().ok_or("a listen with no key")?;
                let config = Config {
                    protocol: Protocol { contract, schema },
                    relay: None,
                    roots: None,
                };
                let endpoint =
                    Endpoint::new(seed.bytes(), config).ok_or("the endpoint did not open")?;
                *held = Some(End {
                    endpoint,
                    unsent: Unsent::default(),
                    links: Vec::new(),
                    heard: 0,
                    ended: Vec::new(),
                    author: None,
                    first: None,
                    am: Am::Sent,
                    named: Vec::new(),
                });
                inputs.push(CoreInput::Endpoint {
                    open: true,
                    relay,
                    failure: None,
                });
            }
            CoreEffect::Unlisten => {
                if held.take().is_some_and(|end| !end.links.is_empty()) {
                    return Err("an endpoint stopped over open links".to_owned());
                }
                inputs.push(CoreInput::Endpoint {
                    open: false,
                    relay: None,
                    failure: None,
                });
            }
            CoreEffect::Dial { key, .. } => {
                let far = keys
                    .iter()
                    .position(|held| held.is_some_and(|held| held.0.as_slice() == key.as_slice()));
                let link = match (held.as_mut(), far.and_then(|far| Some((far, keys[far]?)))) {
                    (Some(end), Some((far, peer))) => end.endpoint.dial(
                        now,
                        &Addr {
                            key: peer,
                            direct: vec![address(far)],
                            relay: false,
                        },
                    ),
                    _ => None,
                };
                inputs.push(CoreInput::Dialed {
                    key,
                    link: link.map(|link| link.0),
                });
            }
            CoreEffect::Transmit { link, bytes } => {
                if let Some(end) = held {
                    end.transmit(link, bytes, inputs);
                }
            }
            CoreEffect::Unlink { link, refusal } => {
                if let Some(end) = held {
                    match refusal.as_deref().and_then(Refusal::decode) {
                        Some(refusal) => end.endpoint.refuse(now, Link(link), refusal),
                        None => end.endpoint.close(now, Link(link)),
                    }
                }
            }
            effect => return Ok(Some(effect)),
        }
        Ok(None)
    }

    /// Every datagram handed across and every timer within [`TIMERS`] run, until the endpoints
    /// hold nothing to say: what each device's core heard.
    pub(super) fn turn(&mut self) -> Vec<(usize, CoreInput<'static>)> {
        let mut heard = Vec::new();
        loop {
            let mut datagrams: Vec<(usize, Vec<u8>)> = Vec::new();
            for (at, end) in self.ends.iter_mut().enumerate() {
                if let Some(end) = end {
                    end.endpoint.drive(self.now, &mut |_, bytes| {
                        datagrams.push((at, bytes.to_vec()));
                    });
                }
            }
            let mut moved = !datagrams.is_empty();
            for (at, end) in self.ends.iter_mut().enumerate() {
                let Some(end) = end else {
                    continue;
                };
                let events: Vec<Event> = end.endpoint.events().collect();
                moved |= !events.is_empty();
                for event in events {
                    if let Some(input) = input(end, event) {
                        heard.push((at, input));
                    }
                }
            }
            for (from, bytes) in datagrams {
                if let Some(Some(end)) = self.ends.get_mut(1 - from) {
                    end.endpoint
                        .datagram(self.now, address(from), None, bytes.as_slice().into());
                }
            }
            if moved {
                continue;
            }
            let due = self
                .ends
                .iter()
                .flatten()
                .filter_map(|end| end.endpoint.deadline())
                .min();
            match due {
                Some(due) if due <= self.now + TIMERS => self.now = due.max(self.now),
                _ => return heard,
            }
        }
    }

    /// A `hi` for audience `name` written by hand on device `at`'s stream.
    fn hi(&mut self, at: usize, name: &str) -> Result<(), String> {
        let end = self.ends[at].as_mut().ok_or("no endpoint")?;
        let link = *end.links.first().ok_or("no link")?;
        let mut hi = value::Writer::new();
        hi.u64(0);
        remote::link::room::Scope::Audience(name.to_owned()).encode(&mut hi);
        hi.u32(1);
        hi.option(None::<&u32>, &mut |out, answers| out.u32(*answers));
        end.unsent.send(&mut end.endpoint, link, hi.finish());
        Ok(())
    }

    /// A room message for audience `name` written by hand on device `at`'s stream: one frame of
    /// `author`'s with no body, its signature no key's.
    fn frame(&mut self, at: usize, name: &str, author: [u8; 8]) -> Result<(), String> {
        let end = self.ends[at].as_mut().ok_or("no endpoint")?;
        let link = *end.links.first().ok_or("no link")?;
        let mut header = value::Writer::new();
        header.raw(&author);
        header.raw(&1000_u32.to_le_bytes());
        // Anchor, log, era, body, writer, commit, counter and chain.
        header.raw(&[0; 4 + 32 + 8 + 32 + 17 + 32 + 8 + 32]);
        header.bool(false);
        header.count(0);
        let mut body = value::Writer::new();
        body.u64(remote::link::room::FRAME);
        body.bytes(&header.finish());
        body.raw(&[0; 64]);
        body.option(None::<&u32>, &mut |out, writes| out.u32(*writes));
        let mut message = value::Writer::new();
        message.bytes(&body.finish());
        let mut record = value::Writer::new();
        record.u64(1);
        remote::link::room::Scope::Audience(name.to_owned()).encode(&mut record);
        record.bytes(&message.finish());
        end.unsent.send(&mut end.endpoint, link, record.finish());
        Ok(())
    }

    /// A second `Am` written by hand on device `at`'s stream.
    fn named_again(&mut self, at: usize) -> Result<(), String> {
        let end = self.ends[at].as_mut().ok_or("no endpoint")?;
        let link = *end.links.first().ok_or("no link")?;
        end.unsent.send(&mut end.endpoint, link, am(&[7; 32]));
        Ok(())
    }

    fn end_mut(&mut self, at: usize) -> Result<&mut End, String> {
        self.ends[at]
            .as_mut()
            .ok_or_else(|| "no endpoint".to_owned())
    }

    fn end(&self, at: usize) -> Result<&End, String> {
        self.ends[at]
            .as_ref()
            .ok_or_else(|| "no endpoint".to_owned())
    }

    /// Every link the first device holds closed, as a network that drops them.
    fn cut(&mut self) {
        let now = self.now;
        if let Some(end) = &mut self.ends[0] {
            for link in std::mem::take(&mut end.links) {
                end.endpoint.close(now, link);
            }
        }
    }
}

/// What the host hands its core for `event` (crates/host/src/endpoint/station.rs).
fn input(end: &mut End, event: Event) -> Option<CoreInput<'static>> {
    Some(match event {
        Event::Opened { link, peer, dialed } => {
            end.unsent.opened(link);
            end.links.push(link);
            CoreInput::Linked {
                link: link.0,
                key: peer.0.to_vec(),
                dialed,
            }
        }
        Event::Received { link, bytes } => {
            end.heard += bytes.len();
            CoreInput::Received {
                link: link.0,
                bytes: bytes.to_vec(),
            }
        }
        Event::Writable { link } => {
            if !end.unsent.writable(&mut end.endpoint, link) {
                return None;
            }
            CoreInput::Writable { link: link.0 }
        }
        Event::Ended { link, ended } => {
            end.unsent.ended(link);
            end.links.retain(|held| *held != link);
            end.ended.push(ended.name());
            CoreInput::Unlinked {
                link: link.0,
                ended: ended.name().to_owned(),
            }
        }
    })
}

/// A shared space of device `at`'s, which the other is a member of where `invited`: the space.
fn audience(world: &mut World, at: usize, invited: bool) -> Result<Value, String> {
    let created = world.call(
        at,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("shared".to_owned())),
            ("name", Value::String("Room".to_owned())),
        ]),
    )?;
    if invited {
        join(world, &created, 1, "bob")?;
    }
    Ok(created)
}

/// Device `at`'s user `user` made a member of `space` by device 0's invite link.
fn join(world: &mut World, space: &Value, at: usize, user: &str) -> Result<(), String> {
    world.call(
        0,
        CallKind::Mutation,
        "_embedded/keys:invite",
        &object(&[
            ("audience", space.clone()),
            ("url", Value::String(URL.to_owned())),
        ]),
    )?;
    let link = world
        .peer(0)?
        .shares
        .last()
        .and_then(|link| link.split_once('#'))
        .map(|(_, text)| text.to_owned())
        .ok_or("no invite link")?;
    world.call(
        at,
        CallKind::Mutation,
        "_embedded/keys:unlock",
        &object(&[("value", Value::String(link))]),
    )?;
    world.call(
        0,
        CallKind::Mutation,
        "members:create",
        &object(&[
            ("space", space.clone()),
            ("user", Value::String(user.to_owned())),
            ("name", Value::String(user.to_owned())),
            ("role", Value::String("editor".to_owned())),
        ]),
    )?;
    Ok(())
}

/// Device `at`'s watch of its spaces, which keeps every audience needed
/// (docs/spec/sync/sealer.yaml, Needed).
fn list(world: &mut World, at: usize) -> Result<(), String> {
    let peer = world.peer_mut(at)?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch: LISTED,
        provider,
        request: super::super::device::request(CallKind::Query, "spaces:list", &paginated(&[])),
        hosted: true,
    }])?;
    world.settle()
}

fn offline(world: &mut World) -> Result<(), String> {
    for at in 0..2 {
        let peer = world.peer_mut(at)?;
        peer.online = false;
        peer.driven
            .drive(vec![CoreInput::Network { online: false }])?;
    }
    world.settle()
}

/// Of the pages device `writer` writes, one in each of `spaces`, how many the other shows.
fn arrived(world: &mut World, writer: usize, spaces: &[Value]) -> Result<usize, String> {
    let mut pages = Vec::new();
    for space in spaces {
        pages.push(world.call(
            writer,
            CallKind::Mutation,
            "pages:create",
            &object(&[
                ("space", space.clone()),
                ("parent", Value::Null),
                ("after", Value::Null),
                ("title", Value::String(String::new())),
            ]),
        )?);
    }
    let mut shown = 0;
    for page in pages {
        let found = world.loaded(
            1 - writer,
            CallKind::Query,
            "pages:get",
            &object(&[("id", page)]),
        )?;
        shown += usize::from(found.is_some_and(|found| found != Value::Null));
    }
    Ok(shown)
}

fn seated(world: &World, at: usize, name: &str) -> Result<bool, String> {
    Ok(world.peer(at)?.seats().any(|room| room.audience == name))
}

fn cut(world: &mut World) -> Result<(), String> {
    world.wire.as_mut().ok_or("no wire")?.cut();
    world.settle()
}

/// `rooms` shared audiences, the link opened again with all seated, and, `late`, the second
/// device's watch started only once it is.
fn shared(
    (pack, program, dir): (&str, &str, &Path),
    rooms: usize,
    late: bool,
) -> Result<(bool, String), String> {
    let (mut world, first, _) = space(pack, program, dir, 1, Some(Wire::new()))?;
    let mut spaces = vec![first];
    for _ in 1..rooms {
        spaces.push(audience(&mut world, 0, true)?);
    }
    list(&mut world, 0)?;
    if !late {
        list(&mut world, 1)?;
    }
    cut(&mut world)?;
    if late {
        list(&mut world, 1)?;
    }
    offline(&mut world)?;
    let shown = arrived(&mut world, 0, &spaces)?;
    Ok((
        shown == rooms,
        format!("{shown} of {rooms} rooms' writes arrived"),
    ))
}

/// Device 0 names by hand an audience no one holds, then one device 1 holds and never invited
/// it to.
fn stranger((pack, program, dir): (&str, &str, &Path)) -> Result<(bool, String), String> {
    let (mut world, _, _) = space(pack, program, dir, 1, Some(Wire::new()))?;
    list(&mut world, 0)?;
    list(&mut world, 1)?;
    let private = audience(&mut world, 1, false)?;
    world.settle()?;
    let private = private.as_str().ok_or("a space with no id")?.to_owned();
    if !seated(&world, 1, &private)? || seated(&world, 0, &private)? {
        return Err("the audience is not device 1's alone".to_owned());
    }
    let mut pass = true;
    let mut found = Vec::new();
    for (case, name) in [("unheld", "nobody"), ("uninvited", private.as_str())] {
        let wire = world.wire.as_mut().ok_or("no wire")?;
        let (heard, ends) = (wire.end(0)?.heard, wire.end(0)?.ended.len());
        wire.hi(0, name)?;
        world.settle()?;
        let wire = world.wire.as_ref().ok_or("no wire")?;
        let answered = wire.end(0)?.heard - heard;
        let ended = wire.end(0)?.ended.get(ends..).unwrap_or_default().join(" ");
        pass &= answered == 0 && ended.is_empty();
        let link = if ended.is_empty() {
            "open".to_owned()
        } else {
            format!("ended {ended}")
        };
        found.push(format!("{case}: link {link}, {answered} bytes answered"));
    }
    Ok((pass, found.join("; ")))
}

/// Device 0 says by hand a frame of an author no member holds, or else of its own author, its
/// signature no key's; the first leaves the link standing for the page device 0 writes after.
fn signer(
    (pack, program, dir): (&str, &str, &Path),
    unseated: bool,
) -> Result<(bool, String), String> {
    let (mut world, space, _) = space(pack, program, dir, 1, Some(Wire::new()))?;
    list(&mut world, 0)?;
    list(&mut world, 1)?;
    cut(&mut world)?;
    offline(&mut world)?;
    let room = world
        .peer(0)?
        .seats()
        .next()
        .map(|room| room.audience.clone())
        .ok_or("device 0 reports no room")?;
    let wire = world.wire.as_mut().ok_or("no wire")?;
    let ends = wire.end(0)?.ended.len();
    let author = if unseated {
        let mut author = [0; 8];
        author[0] = 99;
        author[4] = 1;
        author
    } else {
        wire.end(0)?.author.ok_or("device 0 sent no frame")?
    };
    wire.frame(0, &room, author)?;
    world.settle()?;
    let shown = if unseated {
        arrived(&mut world, 0, std::slice::from_ref(&space))?
    } else {
        0
    };
    let wire = world.wire.as_ref().ok_or("no wire")?;
    let ended = wire.end(0)?.ended.get(ends..).unwrap_or_default().join(" ");
    let link = if ended.is_empty() {
        "open".to_owned()
    } else {
        format!("ended {ended}")
    };
    Ok(if unseated {
        (
            ended.is_empty() && shown == 1,
            format!("unseated: link {link}, {shown} of 1"),
        )
    } else {
        (ended == "identity", format!("forged: link {link}"))
    })
}

/// Device 0, off the deployment over a standing link, removes device 1's user: its own run
/// withholds them and no `Remove` is ordered, so the link opened again holds no session at device
/// 0. The `Remove` its log orders once it is back ends the link.
fn released((pack, program, dir): (&str, &str, &Path)) -> Result<(bool, String), String> {
    let (mut world, space, _) = space(pack, program, dir, 1, Some(Wire::new()))?;
    list(&mut world, 0)?;
    list(&mut world, 1)?;
    cut(&mut world)?;
    offline(&mut world)?;
    let room = world
        .peer(0)?
        .seats()
        .next()
        .map(|room| room.audience.clone())
        .ok_or("device 0 reports no room")?;
    let member = within(
        &mut world.socket,
        "members",
        "user",
        &Value::String("bob".to_owned()),
    )?;
    world.call(
        0,
        CallKind::Mutation,
        "members:remove",
        &object(&[("id", member)]),
    )?;
    let wire = world.wire.as_mut().ok_or("no wire")?;
    for end in wire.ends.iter_mut().flatten() {
        end.named.clear();
    }
    cut(&mut world)?;
    let shown = arrived(&mut world, 0, std::slice::from_ref(&space))?;
    let wire = world.wire.as_ref().ok_or("no wire")?;
    let hi = |at: usize| -> Result<usize, String> {
        Ok(wire
            .end(at)?
            .named
            .iter()
            .filter(|name| **name == room)
            .count())
    };
    let (withholder, withheld) = (hi(0)?, hi(1)?);
    let ends = wire.end(1)?.ended.len();
    let peer = world.peer_mut(0)?;
    peer.online = true;
    peer.driven
        .drive(vec![CoreInput::Network { online: true }])?;
    world.settle()?;
    let wire = world.wire.as_ref().ok_or("no wire")?;
    let ended = wire.end(1)?.ended.get(ends..).unwrap_or_default().join(" ");
    let link = if ended.is_empty() {
        "open".to_owned()
    } else {
        format!("ended {ended}")
    };
    Ok((
        withholder == 0 && withheld > 0 && shown == 0 && ended == "identity",
        format!(
            "released: {withholder} hi from device 0, {withheld} from device 1; P1 shown at 1: {shown}; after the Remove: link {link}"
        ),
    ))
}

/// A device of `user`'s booted on `world`, its index.
fn device(
    world: &mut World,
    (pack, dir): (&str, &Path),
    (user, session): (&'static str, u32),
) -> Result<usize, String> {
    let driven = Driven::apart(pack, &dir.join(format!("{user}-{session}")))?;
    let mut peer = Peer::new(user, session, driven.late());
    peer.token = super::token(user);
    peer.boot()?;
    world.peers.push(peer);
    world.settle()?;
    Ok(world.peers.len() - 1)
}

fn state(world: &mut World, at: usize, field: &str) -> Result<String, String> {
    world
        .call(at, CallKind::Query, "_embedded/keys:state", &object(&[]))?
        .get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("device {at}'s keys show no {field}"))
}

fn unlock(world: &mut World, at: usize, value: String) -> Result<(), String> {
    world
        .call(
            at,
            CallKind::Mutation,
            "_embedded/keys:unlock",
            &object(&[("value", Value::String(value))]),
        )
        .map(drop)
}

fn online(world: &mut World) -> Result<(), String> {
    for at in 0..2 {
        let peer = world.peer_mut(at)?;
        peer.online = true;
        peer.driven
            .drive(vec![CoreInput::Network { online: true }])?;
    }
    world.settle()
}

/// Two devices of one account: a row of a table naming no audience, written on one while the
/// deployment is out of reach, shows on the other over their account's own link.
fn account((pack, program, dir): (&str, &str, &Path)) -> Result<(bool, String), String> {
    let mut world = World::on(Socket::serving(program, "notes", 1)?);
    world.wire = Some(Wire::new());
    device(&mut world, (pack, dir), ("alice", 1))?;
    device(&mut world, (pack, dir), ("alice", 3))?;
    let request = state(&mut world, 1, "request")?;
    unlock(&mut world, 0, request)?;
    world.settle()?;
    let space = world.call(
        0,
        CallKind::Mutation,
        "spaces:create",
        &object(&[
            ("kind", Value::String("private".to_owned())),
            ("name", Value::String("Room".to_owned())),
        ]),
    )?;
    let invites = |world: &mut World, at: usize| -> Result<usize, String> {
        let found = world.loaded(
            at,
            CallKind::Query,
            "invites:list",
            &paginated(&[("space", space.clone())]),
        )?;
        Ok(found
            .as_ref()
            .and_then(|page| page.get("page"))
            .and_then(Value::as_array)
            .map_or(0, <[Value]>::len))
    };
    list(&mut world, 0)?;
    list(&mut world, 1)?;
    cut(&mut world)?;
    offline(&mut world)?;
    world.call(
        0,
        CallKind::Mutation,
        "invites:create",
        &object(&[
            ("space", space.clone()),
            ("token", Value::String("0".repeat(32))),
            ("role", Value::String("viewer".to_owned())),
        ]),
    )?;
    let shown = invites(&mut world, 1)?;
    Ok((
        shown == 1,
        format!("invites at the other device: {shown} of 1"),
    ))
}

fn spelled(author: Option<[u8; 8]>) -> String {
    author.map_or_else(
        || "none".to_owned(),
        |author| {
            let at = |from: usize| {
                u32::from_le_bytes([
                    author[from],
                    author[from + 1],
                    author[from + 2],
                    author[from + 3],
                ])
            };
            format!("({}, {})", at(0), at(4))
        },
    )
}

/// Device `at`'s key in a request to the account whose root starts as `root` does, as anyone
/// holding the key can spell it.
fn request(world: &World, at: usize, root: &[u8; 32]) -> Result<String, String> {
    let seed = world
        .peer(at)?
        .driven
        .core
        .seed()
        .ok_or("a device with no seed")?;
    let device = seal::Device::new(seed.bytes()).map_err(|_| "no device".to_owned())?;
    Ok(seal::Request::new(&device, root)
        .map_err(|_| "no request".to_owned())?
        .text())
}

fn prefix(fingerprint: &str) -> Result<[u8; 32], String> {
    let digits: String = fingerprint.split(' ').collect();
    let number: u128 = digits.parse().map_err(|_| "no fingerprint".to_owned())?;
    let mut root = [0; 32];
    root[..16].copy_from_slice(&number.to_be_bytes());
    Ok(root)
}

/// Alice's and Bob's devices in one audience, and Eve a member whose root sorts `later` than
/// Alice's, whose account log then approves Alice's device's key. Alice's writes reach Bob over
/// the link with Eve a member and again once she left.
fn shadowed_in(
    (pack, program, dir): (&str, &str, &Path),
    later: bool,
) -> Result<(bool, String), String> {
    let (mut world, space, _) = space(pack, program, dir, 1, Some(Wire::new()))?;
    let ann = state(&mut world, 0, "fingerprint")?;
    let mut eve = None;
    for (session, user) in [
        "carol", "dave", "erin", "frank", "grace", "heidi", "ivan", "judy",
    ]
    .into_iter()
    .enumerate()
    {
        let session = u32::try_from(session).map_err(|error| error.to_string())? + 10;
        let at = device(&mut world, (pack, dir), (user, session))?;
        let theirs = state(&mut world, at, "fingerprint")?;
        if (theirs > ann) == later {
            eve = Some((at, user, theirs));
            break;
        }
    }
    let (eve, user, fingerprint) = eve.ok_or("no root sorts as asked")?;
    // A request's name is the public its approver wraps to, which it reads among its own
    // principal's alone: her second device's, after her request's 103 symbols of Alice's key.
    let other = device(&mut world, (pack, dir), (user, 30))?;
    let theirs = state(&mut world, other, "request")?;
    let text = format!(
        "{}{}",
        &request(&world, 0, &prefix(&fingerprint)?)?[..103],
        &theirs[103..]
    );
    join(&mut world, &space, eve, user)?;
    let scanned = state(&mut world, eve, "fingerprint")?;
    unlock(&mut world, 0, scanned)?;
    list(&mut world, eve)?;
    unlock(&mut world, eve, text)?;
    world.settle()?;
    list(&mut world, 0)?;
    list(&mut world, 1)?;
    cut(&mut world)?;
    offline(&mut world)?;
    let wire = world.wire.as_mut().ok_or("no wire")?;
    wire.end_mut(0)?.first = None;
    let before = arrived(&mut world, 0, std::slice::from_ref(&space))?;
    let author = world.wire.as_ref().ok_or("no wire")?.end(0)?.first;
    online(&mut world)?;
    let member = within(
        &mut world.socket,
        "members",
        "user",
        &Value::String(user.to_owned()),
    )?;
    world.call(
        eve,
        CallKind::Mutation,
        "members:remove",
        &object(&[("id", member)]),
    )?;
    world.settle()?;
    cut(&mut world)?;
    offline(&mut world)?;
    let after = arrived(&mut world, 0, std::slice::from_ref(&space))?;
    let author = spelled(author);
    Ok((
        author == "(1, 1)" && before == 1 && after == 1,
        format!(
            "first frame of {author}; shown with eve a member: {before}, once she left: {after}"
        ),
    ))
}

fn shadowed((pack, program, dir): (&str, &str, &Path)) -> Result<(bool, String), String> {
    let mut pass = true;
    let mut found = Vec::new();
    for later in [true, false] {
        let dir = dir.join(if later { "later" } else { "earlier" });
        std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
        super::super::device::entropy_reset();
        let (passed, said) = shadowed_in((pack, program, &dir), later)?;
        pass &= passed;
        found.push(format!("eve sorts later {later}: {said}"));
    }
    Ok((pass, found.join("; ")))
}

/// A link whose far end holds no name yet, one that names a root which does not seat its key, and
/// one that names itself twice (docs/spec/sync/peers.yaml, Seated).
fn unnamed((pack, program, dir): (&str, &str, &Path)) -> Result<(bool, String), String> {
    let (mut world, space, _) = space(pack, program, dir, 1, Some(Wire::new()))?;
    list(&mut world, 0)?;
    list(&mut world, 1)?;
    let room = world
        .peer(0)?
        .seats()
        .next()
        .map(|room| room.audience.clone())
        .ok_or("device 0 reports no room")?;
    let mut pass = true;
    let mut found = Vec::new();
    for (case, am) in [("unnamed", Am::Dropped), ("renamed", Am::Renamed([7; 32]))] {
        let wire = world.wire.as_mut().ok_or("no wire")?;
        wire.end_mut(0)?.am = am;
        wire.end_mut(1)?.named.clear();
        cut(&mut world)?;
        let wire = world.wire.as_ref().ok_or("no wire")?;
        let held = wire
            .end(1)?
            .named
            .iter()
            .filter(|name| **name == room)
            .count();
        let links = wire.end(1)?.links.len();
        pass &= held == 0 && links == 1;
        found.push(format!("{case}: {held} hi for the room, {links} links"));
    }
    let wire = world.wire.as_mut().ok_or("no wire")?;
    wire.end_mut(0)?.am = Am::Sent;
    cut(&mut world)?;
    offline(&mut world)?;
    let shown = arrived(&mut world, 0, std::slice::from_ref(&space))?;
    let wire = world.wire.as_mut().ok_or("no wire")?;
    let ends = wire.end(0)?.ended.len();
    wire.named_again(0)?;
    world.settle()?;
    let wire = world.wire.as_ref().ok_or("no wire")?;
    let ended = wire.end(0)?.ended.get(ends..).unwrap_or_default().join(" ");
    pass &= shown == 1 && ended.starts_with("limit");
    found.push(format!(
        "named: {shown} of 1; named twice: link ended {ended}"
    ));
    Ok((pass, found.join("; ")))
}

/// The pages device 0 lists of the space before and after it restarts out of reach, a co-member's
/// page having reached it by a room frame and by no answer (docs/spec/queries.yaml, Shown).
pub(in super::super) fn kept(
    (pack, program, dir): (&str, &str, &Path),
) -> Result<(bool, String), String> {
    super::super::device::entropy_reset();
    remote::restated::clear();
    remote::ARGUED.with_borrow_mut(Vec::clear);
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let (mut world, space, _) = space(pack, program, dir, 1, Some(Wire::new()))?;
    list(&mut world, 0)?;
    list(&mut world, 1)?;
    pages(&mut world, &space)?;
    cut(&mut world)?;
    offline(&mut world)?;
    let made = arrived(&mut world, 1, std::slice::from_ref(&space))?;
    let before = rows(&world)?;
    world.wire = None;
    world.relaunched(0, false, &mut |mut driven| {
        driven.relaunch_between(true, &|_| Ok(()))?;
        Ok(driven)
    })?;
    world.settle()?;
    pages(&mut world, &space)?;
    let after = rows(&world)?;
    Ok((
        made == 1 && before == Some(2) && after == Some(2),
        format!("{made} of 1 arrived, the list shows {before:?} rows, after the restart {after:?}"),
    ))
}

/// Device 0's watch of its list of `space`'s pages.
fn pages(world: &mut World, space: &Value) -> Result<(), String> {
    let peer = world.peer_mut(0)?;
    let provider = peer.provider;
    peer.driven.drive(vec![CoreInput::Watch {
        watch: PAGES,
        provider,
        request: super::super::device::request(
            CallKind::Query,
            "pages:list",
            &paginated(&[("space", space.clone())]),
        ),
        hosted: true,
    }])?;
    world.settle()
}

/// The rows of the last page [`pages`]'s watch was handed.
fn rows(world: &World) -> Result<Option<usize>, String> {
    let published = world.peer(0)?.driven.published.iter().flatten();
    Ok(published
        .filter(|publication| publication.subscribers.contains(&PAGES))
        .filter_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value)
                .ok()
                .and_then(super::page_rows)
                .map(|rows| rows.len()),
            _ => None,
        })
        .next_back())
}

pub(in super::super) fn run(args: &[String]) -> ExitCode {
    let ([pack, program, dir] | [pack, program, dir, _]) = args else {
        eprintln!("usage: streams <notes pack> <deployment socket> <dir> [rooms]");
        return ExitCode::FAILURE;
    };
    // One past the 100 streams QUIC lets a far end open by default.
    let rooms = args
        .get(3)
        .and_then(|rooms| rooms.parse().ok())
        .unwrap_or(101);
    let begun = Instant::now();
    for case in std::env::var("STREAMS_CASES")
        .unwrap_or_else(|_| {
            "shared,late,stranger,released,unseated,forged,account,shadowed,unnamed".to_owned()
        })
        .split(',')
    {
        let dir = Path::new(dir).join(format!("{case}{}", begun.elapsed().as_nanos()));
        let at = (pack.as_str(), program.as_str(), dir.as_path());
        super::super::device::entropy_reset();
        remote::restated::clear();
        remote::ARGUED.with_borrow_mut(Vec::clear);
        let ran = std::fs::create_dir_all(&dir)
            .map_err(|error| error.to_string())
            .and_then(|()| match case {
                "shared" => shared(at, rooms, false),
                "late" => shared(at, rooms, true),
                "released" => released(at),
                "unseated" => signer(at, true),
                "forged" => signer(at, false),
                "account" => account(at),
                "shadowed" => shadowed(at),
                "unnamed" => unnamed(at),
                _ => stranger(at),
            });
        let (pass, found) = ran.unwrap_or_else(|error| (false, error));
        println!(
            "gate {}",
            serde_json::json!({ "gate": case, "pass": pass, "found": found })
        );
        eprintln!("streams {case}: {} ms", begun.elapsed().as_millis());
    }
    ExitCode::SUCCESS
}
