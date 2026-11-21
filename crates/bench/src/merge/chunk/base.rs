//! wbase's oracle under hybrid H, in process (arch/writers build5.md §9): typists each on a
//! device of its own, a client each, every write a whole value diffed against `B(V, client)`, the
//! keyed view at the version the client last applied plus its own calls (`Chars::write`).
//!
//! - `await`: a typist reads the value it was handed, writes, and waits for its own read-back;
//! - `editor`: a typist keeps typing on its own value, calling on every keystroke, and applies
//!   only a transition that covers its calls.
//!
//! Every inserted char is a unique scalar, so the oracle reads identities: lost, resurrected,
//! duplicated, a sampled hand-out out of the final order, a base other than the value the caller
//! computed from, a rebase other than the view the write made, devices that end apart. Beside it:
//! the window a write and `field.rebase`'s share, extra runs and bytes (§9.3); the landings a
//! field retains above its floor against `landing rate × flight` (§9.2), with an idle reader on
//! every device acknowledging what it applies; the two-client case (§9.5), two clients of one
//! writer on one store.
//!
//! Controls: `writer` takes own by writer (main's `⊔ own`), which the two-client case must fail;
//! `unacked` leaves the idle reader's acknowledgements unsent, so its floor stays where it joined
//! and retention grows with the landings.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::chunk::op::Op;
use serde_json::{Value, json};
use storage::held::Chars;

use super::replica::{Deployment, Folded, held};
use super::world::{Out, Random, char_id, id_char, ratio, writer};
use crate::HEAP;

const BOUND: sequence::chunk::fold::Bound = sequence::chunk::fold::Bound {
    bytes: 4096,
    chars: usize::MAX,
    runs: sequence::chunk::fold::Bound::RUNS,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Await,
    Editor,
}

#[derive(Clone, Copy)]
struct Config {
    mode: Mode,
    writers: usize,
    keystrokes: usize,
    /// Typist clients on each device: two is the two-client case.
    typists: u32,
    writer: bool,
    unacked: bool,
}

struct Client {
    id: u32,
    typist: bool,
    /// The version it last applied, and the value it holds: what it was handed, with its own
    /// keystrokes since in the editor mode.
    applied: u64,
    value: String,
    /// Transitions published to it and not yet applied, each with the round it was published.
    flight: VecDeque<(u64, String, usize)>,
    acks: VecDeque<(u64, usize)>,
    /// The landing its last call took.
    last: u64,
    typed: usize,
}

struct Device {
    field: Chars,
    writer: Writer,
    clients: Vec<Client>,
    wire: FxHashSet<i64>,
    landed: usize,
}

#[derive(Default)]
struct Counts {
    calls: usize,
    records: usize,
    lost: usize,
    resurrected: usize,
    duplicated: usize,
    order: usize,
    based: usize,
    rebased: usize,
    diverged: usize,
    pending: usize,
    windowed: usize,
    window: usize,
    rebase_bytes: usize,
    landings: usize,
    retained: usize,
    retained_max: usize,
    dead: usize,
    samples: usize,
    retained_bytes: usize,
    heap_samples: usize,
    transition_flight: usize,
    transitions: usize,
    ack_flight: usize,
    acked: usize,
    idle_lag: usize,
    idle_samples: usize,
}

struct World {
    config: Config,
    deployment: Deployment,
    devices: Vec<Device>,
    random: Random,
    next_id: u32,
    inserted: FxHashSet<u32>,
    deleted: FxHashSet<u32>,
    handouts: Vec<Vec<u32>>,
    round: usize,
    counts: Counts,
}

const SEED: u32 = 20;
const IDLE: u32 = 9;

impl World {
    fn new(config: Config, seed: u32) -> Out<Self> {
        let text: String = (0..SEED).map(id_char).collect();
        let mut devices = Vec::new();
        for index in 0..config.writers {
            let mut field = Chars::seed(&text).map_err(|error| held(&error))?;
            field.controls.writer = config.writer;
            let mut clients: Vec<Client> = (1..=config.typists)
                .map(|id| Client::new(id, true, &text))
                .collect();
            clients.push(Client::new(IDLE, false, &text));
            for client in &clients {
                field.ack(client.id, 0).map_err(|error| held(&error))?;
            }
            devices.push(Device {
                field,
                writer: writer(index + 1),
                clients,
                wire: FxHashSet::default(),
                landed: 0,
            });
        }
        Ok(Self {
            config,
            deployment: Deployment::new(&text, BOUND)?,
            devices,
            random: Random::new(seed),
            next_id: SEED,
            inserted: (0..SEED).collect(),
            deleted: FxHashSet::default(),
            handouts: Vec::new(),
            round: 0,
            counts: Counts::default(),
        })
    }

    fn typing(&self) -> bool {
        self.devices.iter().any(|device| {
            device
                .clients
                .iter()
                .any(|client| client.typist && client.typed < self.config.keystrokes)
        })
    }

    fn play(&mut self) -> Out<()> {
        while self.typing() {
            self.round += 1;
            for index in 0..self.devices.len() {
                self.receive(index)?;
                self.type_on(index)?;
            }
            for index in 0..self.devices.len() {
                self.send(index)?;
            }
            self.fold()?;
            self.sample();
        }
        for _ in 0..10_000 {
            for index in 0..self.devices.len() {
                self.send(index)?;
            }
            let pending = self
                .devices
                .iter()
                .any(|device| !device.field.records.is_empty());
            if self.deployment.idle() && !pending {
                return Ok(());
            }
            self.fold()?;
        }
        Err("base: the calls did not end".to_owned())
    }

    /// Half the time a client's host task runs and applies the latest transition in its inbox
    /// (in the editor mode only one that covers its calls), and half the time its
    /// acknowledgement reaches the store.
    fn receive(&mut self, index: usize) -> Out<()> {
        let (mode, unacked, round) = (self.config.mode, self.config.unacked, self.round);
        let device = self.devices.get_mut(index).ok_or("device")?;
        for client in &mut device.clients {
            if self.random.next() < 0.5 {
                let latest = client.flight.pop_back();
                client.flight.clear();
                if let Some((sequence, value, published)) = latest {
                    let covers = sequence >= client.last;
                    if mode == Mode::Await || covers || !client.typist {
                        client.applied = sequence;
                        client.value = value;
                        self.counts.transition_flight += round - published;
                        self.counts.transitions += 1;
                        if !unacked || client.typist {
                            client.acks.push_back((sequence, round));
                        }
                    }
                }
            }
            if self.random.next() < 0.5 {
                let latest = client.acks.pop_back();
                client.acks.clear();
                if let Some((sequence, sent)) = latest {
                    device
                        .field
                        .ack(client.id, sequence)
                        .map_err(|error| held(&error))?;
                    self.counts.ack_flight += round - sent;
                    self.counts.acked += 1;
                }
            }
        }
        Ok(())
    }

    fn type_on(&mut self, index: usize) -> Out<()> {
        let (mode, keystrokes) = (self.config.mode, self.config.keystrokes);
        for at in 0..self
            .devices
            .get(index)
            .map_or_default(|device| device.clients.len())
        {
            if self.random.next() >= 0.5 {
                continue;
            }
            let device = self.devices.get_mut(index).ok_or("device")?;
            let client = device.clients.get_mut(at).ok_or("client")?;
            if !client.typist || client.typed >= keystrokes {
                continue;
            }
            if mode == Mode::Await && client.last > client.applied {
                continue;
            }
            let chars: Vec<char> = client.value.chars().collect();
            let mut written = chars.clone();
            if self.random.next() < 0.2 && !chars.is_empty() {
                let gone = written.remove(self.random.below(chars.len()));
                self.deleted.insert(char_id(gone));
            } else {
                let id = self.next_id;
                self.next_id += 1;
                written.insert(self.random.below(chars.len() + 1), id_char(id));
                self.inserted.insert(id);
            }
            let written: String = written.into_iter().collect();
            client.typed += 1;
            let (version, id) = (client.applied, client.id);
            if device.field.base(version, id) != client.value {
                self.counts.based += 1;
            }
            let window = device.field.window(version, id);
            let rebased = if window > 0 {
                self.counts.windowed += 1;
                self.counts.window += window;
                let value::Value::String(rebased) = device
                    .field
                    .rebase(&value::Value::String(written.clone()), version, id)
                    .map_err(|error| held(&error))?
                else {
                    return Err("a text's rebase that is no string".to_owned());
                };
                self.counts.rebase_bytes += rebased.len();
                Some(rebased)
            } else {
                None
            };
            self.counts.calls += 1;
            if self.counts.calls % 7 == 0 {
                self.handouts.push(written.chars().map(char_id).collect());
            }
            let authored = device
                .field
                .write(
                    &value::Value::String(written.clone()),
                    version,
                    id,
                    storage::held::Mutation::default(),
                )
                .map_err(|error| held(&error))?;
            if rebased.is_some_and(|rebased| rebased != device.field.render()) {
                self.counts.rebased += 1;
            }
            let client = device.clients.get_mut(at).ok_or("client")?;
            if authored.is_some() {
                self.counts.records += 1;
                client.last = device.field.sequence;
            }
            if mode == Mode::Editor {
                client.value = written;
            }
            if authored.is_some() {
                self.publish(index)?;
            }
        }
        Ok(())
    }

    /// The store's state at its last landing, to every client of the device.
    fn publish(&mut self, index: usize) -> Out<()> {
        let round = self.round;
        let device = self.devices.get_mut(index).ok_or("device")?;
        let (sequence, value) = (device.field.sequence, device.field.render());
        for client in &mut device.clients {
            client.flight.push_back((sequence, value.clone(), round));
        }
        self.counts.landings += 1;
        Ok(())
    }

    fn send(&mut self, index: usize) -> Out<()> {
        let device = self.devices.get_mut(index).ok_or("device")?;
        if !device.wire.is_empty() {
            return Ok(());
        }
        device.field.mint(64).map_err(|error| held(&error))?;
        let count = device
            .field
            .size(BOUND.bytes)
            .map_err(|error| held(&error))?;
        for (counter, ops) in device.field.send(count) {
            if !self
                .deployment
                .receive(device.writer, counter, ops, false)?
            {
                return Err(format!("base: an honest record refused, counter {counter}"));
            }
            device.wire.insert(counter);
        }
        Ok(())
    }

    fn fold(&mut self) -> Out<()> {
        if self.deployment.idle() {
            return Ok(());
        }
        self.deployment.fold()?;
        for index in 0..self.devices.len() {
            loop {
                let device = self.devices.get_mut(index).ok_or("device")?;
                let Some(folded) = self.deployment.log.get(device.landed) else {
                    break;
                };
                deliver(device, folded)?;
                device.landed += 1;
                self.publish(index)?;
            }
        }
        Ok(())
    }

    fn sample(&mut self) {
        for (index, device) in self.devices.iter().enumerate() {
            let retained = device.field.retained.len();
            self.counts.dead += device.field.dead.len();
            self.counts.retained += retained;
            self.counts.retained_max = self.counts.retained_max.max(retained);
            self.counts.samples += 1;
            let idle = device.field.acks.get(&IDLE).copied().unwrap_or(0);
            self.counts.idle_lag += usize::try_from(device.field.sequence - idle).unwrap_or(0);
            self.counts.idle_samples += 1;
            if index == 0 && self.round % 5 == 0 {
                let (usage, _) =
                    HEAP.measure(|| (device.field.retained.clone(), device.field.dead.clone()));
                self.counts.retained_bytes += usize::try_from(usage.live).unwrap_or(0);
                self.counts.heap_samples += 1;
            }
        }
    }

    fn judge(&mut self) {
        let head = self.deployment.field.head().text.render();
        let mut seen: FxHashMap<u32, usize> = FxHashMap::default();
        for (at, id) in head.chars().map(char_id).enumerate() {
            if seen.insert(id, at).is_some() {
                self.counts.duplicated += 1;
            }
        }
        for id in &self.inserted {
            let present = seen.contains_key(id);
            if self.deleted.contains(id) {
                self.counts.resurrected += usize::from(present);
            } else {
                self.counts.lost += usize::from(!present);
            }
        }
        for handout in &self.handouts {
            let mut last = None;
            for id in handout {
                let Some(at) = seen.get(id).copied() else {
                    continue;
                };
                if last.is_some_and(|last| at < last) {
                    self.counts.order += 1;
                    break;
                }
                last = Some(at);
            }
        }
        for device in &self.devices {
            self.counts.diverged += usize::from(device.field.render() != head);
            self.counts.pending += device.field.records.len();
        }
    }
}

impl Client {
    fn new(id: u32, typist: bool, text: &str) -> Self {
        Self {
            id,
            typist,
            applied: 0,
            value: text.to_owned(),
            flight: VecDeque::new(),
            acks: VecDeque::new(),
            last: 0,
            typed: 0,
        }
    }
}

fn deliver(device: &mut Device, folded: &Folded) -> Out<()> {
    let own = folded
        .records
        .iter()
        .find(|(_, writer, _, _)| *writer == device.writer)
        .map(|(own, _, _, _)| *own);
    let records: Vec<(u32, Option<i64>, &[Op])> = folded
        .records
        .iter()
        .map(|(own, writer, counter, ops)| {
            (
                *own,
                (*writer == device.writer).then_some(*counter),
                ops.as_slice(),
            )
        })
        .collect();
    device
        .field
        .apply(&records, folded.made.clone(), folded.router.clone(), own)
        .map_err(|error| held(&error))?;
    for (_, writer, counter, _) in &folded.records {
        if *writer == device.writer {
            device
                .field
                .forget(*counter)
                .map_err(|error| held(&error))?;
            device.wire.remove(counter);
        }
    }
    Ok(())
}

fn line(name: &str, config: Config, seeds: u32) -> Out<(Value, usize)> {
    let mut total = Counts::default();
    let mut rounds = 0;
    for seed in 0..seeds {
        let mut world = World::new(config, seed + 1)?;
        world.play()?;
        world.judge();
        rounds += world.round;
        let c = &world.counts;
        for (sum, add) in [
            (&mut total.calls, c.calls),
            (&mut total.records, c.records),
            (&mut total.lost, c.lost),
            (&mut total.resurrected, c.resurrected),
            (&mut total.duplicated, c.duplicated),
            (&mut total.order, c.order),
            (&mut total.based, c.based),
            (&mut total.rebased, c.rebased),
            (&mut total.diverged, c.diverged),
            (&mut total.pending, c.pending),
            (&mut total.windowed, c.windowed),
            (&mut total.window, c.window),
            (&mut total.rebase_bytes, c.rebase_bytes),
            (&mut total.landings, c.landings),
            (&mut total.retained, c.retained),
            (&mut total.samples, c.samples),
            (&mut total.dead, c.dead),
            (&mut total.retained_bytes, c.retained_bytes),
            (&mut total.heap_samples, c.heap_samples),
            (&mut total.transition_flight, c.transition_flight),
            (&mut total.transitions, c.transitions),
            (&mut total.ack_flight, c.ack_flight),
            (&mut total.acked, c.acked),
            (&mut total.idle_lag, c.idle_lag),
            (&mut total.idle_samples, c.idle_samples),
        ] {
            *sum += add;
        }
        total.retained_max = total.retained_max.max(c.retained_max);
    }
    let t = &total;
    let failed = t.lost
        + t.resurrected
        + t.duplicated
        + t.order
        + t.based
        + t.rebased
        + t.diverged
        + t.pending;
    let devices = config.writers * usize::try_from(seeds).unwrap_or(1);
    let rate = ratio(t.landings, rounds * config.writers);
    let flight = ratio(t.transition_flight, t.transitions) + ratio(t.ack_flight, t.acked);
    Ok((
        json!({
            "held": "base",
            "config": name,
            "writers": config.writers,
            "mode": if config.mode == Mode::Await { "await" } else { "editor" },
            "seeds": seeds,
            "calls": t.calls,
            "records": t.records,
            "lost": t.lost,
            "resurrected": t.resurrected,
            "duplicated": t.duplicated,
            "order": t.order,
            "baseMismatch": t.based,
            "rebaseMismatch": t.rebased,
            "diverged": t.diverged,
            "pendingAtEnd": t.pending,
            "windowedShare": ratio(t.windowed, t.calls),
            "window/windowed": ratio(t.window, t.windowed),
            "extraRuns/write": ratio(t.windowed, t.records),
            "rebaseBytes/write": ratio(t.rebase_bytes, t.records),
            "landings/device-round": rate,
            "flightRounds": flight,
            "retainedFormula": (rate * flight * 100.0).round() / 100.0,
            "retained/field": ratio(t.retained, t.samples),
            "retainedMax": t.retained_max,
            "deadCells/field": ratio(t.dead, t.samples),
            "retainedBytes/field": ratio(t.retained_bytes, t.heap_samples),
            "idleFloorLag": ratio(t.idle_lag, t.idle_samples),
            "devices": devices,
        }),
        failed,
    ))
}

pub(super) fn run(control: Option<&str>) -> Out<()> {
    let base = Config {
        mode: Mode::Await,
        writers: 10,
        keystrokes: 60,
        typists: 1,
        writer: control == Some("writer"),
        unacked: control == Some("unacked"),
    };
    let mut failed = 0;
    let mut lines = Vec::new();
    for mode in [Mode::Await, Mode::Editor] {
        for (writers, keystrokes, seeds) in [(10, 60, 10), (100, 12, 3)] {
            let config = Config {
                mode,
                writers,
                keystrokes,
                ..base
            };
            let (line, bad) = line("typists", config, seeds)?;
            println!("{line}");
            failed += bad;
            lines.push(line);
        }
    }
    let (long, bad) = line(
        "typists, 10x keystrokes",
        Config {
            keystrokes: 600,
            ..base
        },
        3,
    )?;
    println!("{long}");
    failed += bad;
    let (two, bad) = line(
        "two clients, one writer",
        Config {
            writers: 1,
            typists: 2,
            keystrokes: 300,
            ..base
        },
        20,
    )?;
    println!("{two}");
    failed += bad;
    let short = lines
        .first()
        .map_or(0.0, |line| super::ratio(line, "retained/field"));
    let grown = super::ratio(&long, "retained/field") > 1.5 * short;
    if grown {
        println!("{{\"held\":\"base\",\"red\":\"retention grew past 1.5x at 10x keystrokes\"}}");
    }
    if failed > 0 || grown {
        Err(format!(
            "chunk held base: {failed} oracle failures{}",
            if grown { ", retention grown" } else { "" }
        ))
    } else {
        Ok(())
    }
}
