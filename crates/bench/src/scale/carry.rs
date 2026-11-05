//! docs/spec/runtime/tabs.yaml, Receipt.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CallKind, Carried, CoreAnswer, CoreEffect, CoreInput, Fate, Replay, Replays, Stand};
use storage::EmbeddedStore;
use value::Value;

use super::device::{now, request, watch_args, Driven};
use super::scheduled::Played;
use crate::HEAP;

const INDETERMINATE: &str = "EMBEDDED_HOSTED_INDETERMINATE";

struct Leader {
    driven: Driven,
    db: String,
    root: String,
    online: bool,
    fence: String,
    term: u8,
}

impl Leader {
    fn open(pack: &str, path: &Path, online: bool) -> Result<Self, String> {
        Self::prepared(pack, path, online, &|_| Ok(()))
    }

    fn prepared(
        pack: &str,
        path: &Path,
        online: bool,
        prepare: &dyn Fn(&EmbeddedStore) -> Result<(), storage::StorageError>,
    ) -> Result<Self, String> {
        let (driven, root) = Driven::prepared(pack, None, path, online, prepare)?;
        let db = path.join("device.db").to_string_lossy().into_owned();
        let mut leader = Self {
            driven,
            db,
            root,
            online,
            fence: String::new(),
            term: 7,
        };
        leader.take(None)?;
        Ok(leader)
    }

    fn take(&mut self, floor: Option<String>) -> Result<(), String> {
        if let Some(failure) = self.driven.install(self.root.clone(), None, Vec::new())? {
            return Err(format!("install: {}", failure.message));
        }
        let call = self.driven.next_call();
        let mut inputs = vec![CoreInput::Fence {
            call,
            floor,
            leader: "leader".to_owned(),
        }];
        if self.online {
            inputs.push(CoreInput::Jobs { local: true });
            inputs.push(CoreInput::Start {
                call: self.driven.next_call(),
                options: binding::RemoteOptions {
                    url: "http://127.0.0.1:9".to_owned(),
                    convex_client_header: None,
                    schema_hash: String::new(),
                    module_graph_hash: String::new(),
                    contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
                },
            });
        }
        self.driven.drive(inputs)?;
        match self.driven.settled(call) {
            Some(CoreAnswer::Fenced { fence }) => {
                self.fence = fence;
                Ok(())
            }
            _ => Err("the leader wrote no fence".to_owned()),
        }
    }

    fn die(self) -> Result<Self, String> {
        Ok(self.after(&[])?.0)
    }

    fn receipts(mut self, asked: &[(&str, String)]) -> Result<u64, String> {
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Flush { call }])?;
        let Self { driven, db, .. } = self;
        drop(driven);
        count(&db, asked)
    }

    fn after(self, asked: &[(&str, String)]) -> Result<(Self, u64), String> {
        let Self {
            driven,
            db,
            root,
            online,
            fence,
            term,
        } = self;
        let step = driven.step;
        drop(driven);
        let held = count(&db, asked)?;
        let term = term + 1;
        let driven = Driven::after(&db, online, term, step)?;
        let mut next = Self {
            driven,
            db,
            root,
            online,
            fence: String::new(),
            term,
        };
        next.take(Some(fence))?;
        Ok((next, held))
    }
}

fn count(db: &str, asked: &[(&str, String)]) -> Result<u64, String> {
    {
        let store =
            EmbeddedStore::open(db, "", "", [9; 32], now(1)).map_err(|error| error.to_string())?;
        let mut held = 0;
        for (client, mutation) in asked {
            if store
                .mutation()
                .receipt()
                .read(client, mutation)
                .map_err(|error| error.to_string())?
                .is_some()
            {
                held += 1;
            }
        }
        Ok(held)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    Device,
    Hosted,
    Forwarded,
    Thrown,
}

struct Pending {
    id: String,
    at: u32,
    sent: bool,
    answer: Option<CoreAnswer>,
}

struct Page {
    client: String,
    written: Written,
    generation: u32,
    provider: u32,
    pending: Vec<Pending>,
    calls: BTreeMap<u32, usize>,
}

impl Page {
    fn new(client: &str, written: Written, n: u32) -> Self {
        Self {
            client: client.to_owned(),
            written,
            generation: 0,
            provider: 0,
            pending: (0..n)
                .map(|at| Pending {
                    id: format!("{client}:{at}"),
                    at,
                    sent: false,
                    answer: None,
                })
                .collect(),
            calls: BTreeMap::new(),
        }
    }

    fn worker(&self) -> String {
        format!("{}/{}", self.client, self.generation)
    }

    fn ids(&self) -> Vec<(&str, String)> {
        self.pending
            .iter()
            .map(|pending| (self.client.as_str(), pending.id.clone()))
            .collect()
    }

    fn attach(&mut self, leader: &mut Leader) -> Result<Vec<(usize, Fate)>, String> {
        self.generation += 1;
        self.calls.clear();
        let waiting: Vec<usize> = (0..self.pending.len())
            .filter(|at| self.pending[*at].answer.is_none())
            .collect();
        let carried = waiting
            .iter()
            .map(|at| Carried {
                kind: Replays::Mutation,
                sent: self.pending[*at].sent,
                mutation_id: Some(self.pending[*at].id.clone()),
                fresh: false,
            })
            .collect();
        let call = leader.driven.next_call();
        leader.driven.drive(vec![CoreInput::Attach {
            call,
            worker: self.worker(),
            client: self.client.clone(),
            hosted: self.written != Written::Device,
            carries: true,
            held: false,
            reset: false,
            carried,
        }])?;
        match leader.driven.settled(call) {
            Some(CoreAnswer::Attached { provider, fates }) => {
                self.provider = provider;
                Ok(waiting.into_iter().zip(fates).collect())
            }
            _ => Err(format!("{} did not attach", self.worker())),
        }
    }

    fn call(&mut self, leader: &mut Leader, at: usize, stood: bool) -> CoreInput<'static> {
        let call = leader.driven.next_call();
        self.calls.insert(call, at);
        self.pending[at].sent = true;
        let written = &self.pending[at];
        let run = format!("{}-{}", self.client, written.at);
        let mut asked = match self.written {
            Written::Device => request(
                CallKind::Mutation,
                "watch:seed",
                &watch_args(
                    &self.client,
                    &[
                        ("count", 1.0),
                        ("bytes", 8.0),
                        ("from", f64::from(written.at)),
                    ],
                ),
            ),
            Written::Hosted => request(
                CallKind::Mutation,
                "plain:create",
                &super::scheduled::args(&[("run", Value::String(run))]),
            ),
            Written::Forwarded => request(
                CallKind::Mutation,
                "deferred:defer",
                &super::scheduled::args(&[
                    ("run", Value::String(run)),
                    ("misnamed", Value::Boolean(true)),
                ]),
            ),
            Written::Thrown => request(
                CallKind::Mutation,
                "attachments:storeThenThrow",
                &super::scheduled::args(&[
                    ("run", Value::String(run)),
                    ("n", Value::Float64(f64::from(written.at))),
                    ("bytes", Value::Bytes(vec![0; 8])),
                ]),
            ),
        };
        if stood {
            asked.stand = Stand::Provider {
                provider: self.provider,
            };
        }
        asked.replay = Some(Replay {
            mutation_id: written.id.clone(),
            owner: self.client.clone(),
            carried: false,
        });
        CoreInput::Call {
            call,
            request: asked,
        }
    }

    fn post(&mut self, leader: &mut Leader, range: std::ops::Range<usize>) -> Result<(), String> {
        let inputs = range.map(|at| self.call(leader, at, false)).collect();
        leader.driven.drive(inputs)
    }

    fn replay(
        &mut self,
        leader: &mut Leader,
        fates: &[(usize, Fate)],
        limit: usize,
    ) -> Result<(), String> {
        let mut inputs = Vec::new();
        for (at, fate) in fates.iter().take(limit) {
            match fate {
                Fate::Run | Fate::Receipt => inputs.push(self.call(leader, *at, false)),
                Fate::Indeterminate => {
                    self.pending[*at].answer = Some(CoreAnswer::Failed {
                        failure: binding::Failure::coded(INDETERMINATE, "lost"),
                    });
                }
                Fate::Done | Fate::Fresh | Fate::Carried => {
                    return Err("a mutation came back with a fate of another kind".to_owned());
                }
            }
        }
        leader.driven.drive(inputs)
    }

    fn rows(&self, leader: &mut Leader) -> Result<u64, String> {
        let n = u32::try_from(self.pending.len()).unwrap_or(u32::MAX);
        match leader.driven.call(
            CallKind::Query,
            "watch:window",
            &watch_args(&self.client, &[("lo", 0.0), ("hi", f64::from(n))]),
        )? {
            Some(Value::Array(rows)) => Ok(rows.len() as u64),
            _ => Err("watch:window answered no rows".to_owned()),
        }
    }

    fn hear(&mut self, leader: &mut Leader) {
        for (call, at) in std::mem::take(&mut self.calls) {
            match leader.driven.settled(call) {
                Some(answer) => self.pending[at].answer = Some(answer),
                None => {
                    self.calls.insert(call, at);
                }
            }
        }
    }

    fn acknowledge(&self, leader: &mut Leader) -> Result<(), String> {
        let mutation_ids = self
            .pending
            .iter()
            .filter(|pending| pending.answer.is_some())
            .map(|pending| pending.id.clone())
            .collect();
        leader.driven.drive(vec![CoreInput::Ack {
            client: self.client.clone(),
            mutation_ids,
        }])
    }
}

#[derive(Default)]
struct Deployment {
    played: Played,
    session: u32,
    holding: bool,
    taken: BTreeMap<(u32, u64), String>,
    applied: BTreeMap<String, u64>,
    held: Vec<u64>,
    frames: u64,
    lines: Vec<String>,
}

impl Deployment {
    fn exchange(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.played.connected(socket);
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        for text in self.frame(&message)? {
                            replies.push(CoreInput::Frame {
                                socket: self.played.socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if replies.is_empty() {
                return Ok(());
            }
            driven.drive(replies)?;
        }
    }

    fn frame(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        let carried = &frame["args"][0];
        let run = carried["run"]
            .as_str()
            .or_else(|| carried["request"]["args"]["run"].as_str());
        let (true, Some(run)) = (frame["type"] == "Mutation" && run != Some("warm"), run) else {
            return self.played.reply(message);
        };
        let request = frame["requestId"].as_u64().unwrap_or(0);
        self.frames += 1;
        if self
            .taken
            .insert((self.session, request), run.to_owned())
            .is_none()
        {
            *self.applied.entry(run.to_owned()).or_default() += 1;
        }
        if self.holding {
            self.held.push(request);
            return Ok(Vec::new());
        }
        Ok(self.answer(request))
    }

    fn answer(&mut self, request: u64) -> Vec<String> {
        let run = self
            .taken
            .get(&(self.session, request))
            .cloned()
            .unwrap_or_default();
        let lines = serde_json::to_string(&self.lines).unwrap_or_default();
        self.played
            .answered(request, &format!("r{run}"))
            .into_iter()
            .map(|frame| frame.replace(r#""logLines":[]"#, &format!(r#""logLines":{lines}"#)))
            .collect()
    }

    fn release(&mut self, driven: &mut Driven) -> Result<(), String> {
        self.holding = false;
        let mut replies = Vec::new();
        for request in std::mem::take(&mut self.held) {
            for text in self.answer(request) {
                replies.push(CoreInput::Frame {
                    socket: self.played.socket,
                    text: text.into(),
                });
            }
        }
        driven.drive(replies)?;
        self.exchange(driven)
    }

    fn drop_socket(&self, driven: &mut Driven) -> Result<(), String> {
        driven.drive(vec![CoreInput::Closed {
            socket: self.played.socket,
            reason: "the network went".to_owned(),
        }])
    }

    fn warm(&mut self, driven: &mut Driven) -> Result<(), String> {
        driven.drive(vec![CoreInput::Closed {
            socket: self.played.socket,
            reason: "the gate starts the session again".to_owned(),
        }])?;
        driven.step += 60_000;
        driven.drive(Vec::new())?;
        self.exchange(driven)?;
        driven.call(
            CallKind::Mutation,
            "deferred:plain",
            &super::scheduled::args(&[("run", Value::String("warm".to_owned()))]),
        )?;
        self.exchange(driven)
    }

    fn up(&mut self, driven: &mut Driven) -> Result<(), String> {
        self.session += 1;
        self.exchange(driven)?;
        for _ in 0..2 {
            driven.step += 60_000;
            driven.drive(Vec::new())?;
            self.exchange(driven)?;
        }
        Ok(())
    }
}

#[derive(Default, Clone, Copy)]
struct Counted {
    lost: u64,
    twice: u64,
    unanswered: u64,
    indeterminate: u64,
    frames: u64,
    receipts: u64,
    kept: u64,
    unprinted: u64,
}

impl Counted {
    fn answers(&mut self, pages: &[&Page]) -> Result<(), String> {
        for page in pages {
            for pending in &page.pending {
                match &pending.answer {
                    None => self.unanswered += 1,
                    Some(CoreAnswer::Returned { .. }) => {}
                    Some(CoreAnswer::Threw { .. }) if page.written == Written::Thrown => {}
                    Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure })
                        if failure.code.as_deref() == Some(INDETERMINATE) =>
                    {
                        self.indeterminate += 1;
                    }
                    Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                        return Err(format!("{} failed: {}", pending.id, failure.message));
                    }
                    Some(_) => return Err(format!("{} was answered otherwise", pending.id)),
                }
            }
        }
        Ok(())
    }

    fn rows(&mut self, leader: &mut Leader, pages: &[&Page]) -> Result<(), String> {
        for page in pages {
            let n = u32::try_from(page.pending.len()).unwrap_or(u32::MAX);
            let held = leader
                .driven
                .call(
                    CallKind::Query,
                    "watch:window",
                    &watch_args(&page.client, &[("lo", 0.0), ("hi", f64::from(n))]),
                )?
                .ok_or_else(|| "watch:window did not settle".to_owned())?;
            let Value::Array(rows) = held else {
                return Err("watch:window answered no rows".to_owned());
            };
            let mut seen = vec![0_u64; page.pending.len()];
            for row in &rows {
                let at = match row.get("n") {
                    Some(Value::Float64(at)) => *at,
                    _ => return Err("a row names no n".to_owned()),
                };
                if let Some(count) =
                    seen.get_mut(format!("{at:.0}").parse::<usize>().unwrap_or(usize::MAX))
                {
                    *count += 1;
                }
            }
            self.lost += seen.iter().filter(|count| **count == 0).count() as u64;
            self.twice += seen
                .iter()
                .map(|count| count.saturating_sub(1))
                .sum::<u64>();
        }
        Ok(())
    }

    fn ran(&mut self, deployment: &Deployment, page: &Page) {
        self.frames = deployment.frames;
        for pending in &page.pending {
            let run = format!("{}-{}", page.client, pending.at);
            match deployment.applied.get(&run).copied().unwrap_or(0) {
                0 => self.lost += 1,
                1 => {}
                more => self.twice += more - 1,
            }
        }
    }
}

struct Ground<'a> {
    pack: &'a str,
    dir: PathBuf,
}

impl Ground<'_> {
    fn leader(&self, name: &str, n: u32, online: bool) -> Result<Leader, String> {
        Leader::open(self.pack, &self.dir.join(format!("{name}-{n}")), online)
    }
}

fn carried(page: &mut Page, leader: &mut Leader) -> Result<(), String> {
    let fates = page.attach(leader)?;
    page.replay(leader, &fates, usize::MAX)?;
    page.hear(leader);
    Ok(())
}

fn finished(mut leader: Leader, page: &Page) -> Result<Counted, String> {
    let mut counted = Counted::default();
    counted.answers(&[page])?;
    counted.rows(&mut leader, &[page])?;
    page.acknowledge(&mut leader)?;
    counted.receipts = leader.receipts(&page.ids())?;
    Ok(counted)
}

fn unsent(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("unsent", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    leader = leader.die()?;
    carried(&mut page, &mut leader)?;
    finished(leader, &page)
}

fn uncommitted(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("uncommitted", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    for pending in &mut page.pending {
        pending.sent = true;
    }
    leader = leader.die()?;
    carried(&mut page, &mut leader)?;
    finished(leader, &page)
}

fn half(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("half", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    let middle = page.pending.len() / 2;
    page.post(&mut leader, 0..middle)?;
    for pending in &mut page.pending {
        pending.sent = true;
    }
    leader = leader.die()?;
    carried(&mut page, &mut leader)?;
    finished(leader, &page)
}

fn unseen(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("unseen", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    leader = leader.die()?;
    carried(&mut page, &mut leader)?;
    finished(leader, &page)
}

fn again(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("again", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    let middle = page.pending.len() / 2;
    page.post(&mut leader, 0..middle)?;
    for pending in &mut page.pending {
        pending.sent = true;
    }
    leader = leader.die()?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, middle + middle / 2)?;
    leader = leader.die()?;
    carried(&mut page, &mut leader)?;
    finished(leader, &page)
}

fn departed(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("departed", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    leader = leader.die()?;
    page.attach(&mut leader)?;
    let older = page.worker();
    let fates = page.attach(&mut leader)?;
    leader
        .driven
        .drive(vec![CoreInput::Gone { worker: older }])?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    page.hear(&mut leader);
    finished(leader, &page)
}

fn orphaned(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("orphaned", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    let older = page.worker();
    leader
        .driven
        .drive(vec![CoreInput::Gone { worker: older }])?;
    page.post(&mut leader, 0..n as usize)?;
    for pending in &mut page.pending {
        pending.sent = true;
    }
    carried(&mut page, &mut leader)?;
    finished(leader, &page)
}

fn unacknowledged(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("unacknowledged", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    page.hear(&mut leader);
    page.acknowledge(&mut leader)?;
    leader = leader.die()?;
    let mut counted = Counted::default();
    counted.answers(&[&page])?;
    counted.rows(&mut leader, &[&page])?;
    let ids = page.ids();
    let (mut leader, kept) = leader.after(&ids)?;
    counted.kept = kept;
    leader.driven.drive(vec![CoreInput::Ended {
        client: page.client.clone(),
    }])?;
    counted.receipts = leader.receipts(&ids)?;
    Ok(counted)
}

fn ending(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("ending", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    let middle = page.pending.len() / 2;
    page.post(&mut leader, 0..middle)?;
    for pending in &mut page.pending {
        pending.sent = true;
    }
    leader = leader.die()?;
    let fates = page.attach(&mut leader)?;
    let mut inputs: Vec<CoreInput> = fates
        .iter()
        .map(|(at, _)| page.call(&mut leader, *at, false))
        .collect();
    inputs.push(CoreInput::Ended {
        client: page.client.clone(),
    });
    leader.driven.drive(inputs)?;
    page.hear(&mut leader);
    let mut counted = Counted::default();
    counted.answers(&[&page])?;
    counted.rows(&mut leader, &[&page])?;
    counted.receipts = leader.receipts(&page.ids())?;
    Ok(counted)
}

fn gone(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("gone", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    leader = leader.die()?;
    leader.driven.drive(vec![CoreInput::Ended {
        client: page.client.clone(),
    }])?;
    let mut counted = Counted::default();
    counted.rows(&mut leader, &[&page])?;
    counted.receipts = leader.receipts(&page.ids())?;
    Ok(counted)
}

fn clients(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("clients", n, false)?;
    let mut first = Page::new("first", Written::Device, n);
    let mut second = Page::new("second", Written::Device, n);
    for page in [&mut first, &mut second] {
        for pending in &mut page.pending {
            pending.id = format!("{}", pending.at);
        }
        page.attach(&mut leader)?;
        page.post(&mut leader, 0..n as usize)?;
    }
    leader = leader.die()?;
    carried(&mut first, &mut leader)?;
    carried(&mut second, &mut leader)?;
    let mut counted = Counted::default();
    counted.answers(&[&first, &second])?;
    counted.rows(&mut leader, &[&first, &second])?;
    first.acknowledge(&mut leader)?;
    second.acknowledge(&mut leader)?;
    let mut ids = first.ids();
    ids.extend(second.ids());
    counted.receipts = leader.receipts(&ids)?;
    Ok(counted)
}

fn hosted_end(mut leader: Leader, page: &Page, deployment: &Deployment) -> Result<Counted, String> {
    let mut counted = Counted::default();
    counted.answers(&[page])?;
    counted.ran(deployment, page);
    page.acknowledge(&mut leader)?;
    counted.receipts = leader.receipts(&page.ids())?;
    Ok(counted)
}

fn queued(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("queued", n, true)?;
    let mut deployment = Deployment::default();
    let mut page = Page::new("page", Written::Hosted, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    leader = leader.die()?;
    deployment.up(&mut leader.driven)?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    deployment.exchange(&mut leader.driven)?;
    page.hear(&mut leader);
    hosted_end(leader, &page, &deployment)
}

fn dropped(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("dropped", n, true)?;
    let mut deployment = Deployment::default();
    deployment.up(&mut leader.driven)?;
    deployment.drop_socket(&mut leader.driven)?;
    let mut page = Page::new("page", Written::Hosted, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    leader = leader.die()?;
    deployment.up(&mut leader.driven)?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    deployment.exchange(&mut leader.driven)?;
    page.hear(&mut leader);
    hosted_end(leader, &page, &deployment)
}

fn taken(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("taken", n, true)?;
    let mut deployment = Deployment::default();
    deployment.up(&mut leader.driven)?;
    deployment.holding = true;
    let mut page = Page::new("page", Written::Hosted, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    deployment.exchange(&mut leader.driven)?;
    leader = leader.die()?;
    deployment.held.clear();
    deployment.holding = false;
    deployment.up(&mut leader.driven)?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    deployment.exchange(&mut leader.driven)?;
    page.hear(&mut leader);
    hosted_end(leader, &page, &deployment)
}

fn kept(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("kept", n, true)?;
    let mut deployment = Deployment::default();
    deployment.up(&mut leader.driven)?;
    let mut page = Page::new("page", Written::Hosted, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    deployment.exchange(&mut leader.driven)?;
    leader = leader.die()?;
    deployment.up(&mut leader.driven)?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    deployment.exchange(&mut leader.driven)?;
    page.hear(&mut leader);
    for pending in &page.pending {
        let expected = Value::String(format!("rpage-{}", pending.at)).encode();
        if !matches!(&pending.answer, Some(CoreAnswer::Returned { value }) if *value == expected) {
            return Err(format!("{} was not answered its receipt", pending.id));
        }
    }
    hosted_end(leader, &page, &deployment)
}

fn joined(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("joined", n, true)?;
    let mut deployment = Deployment::default();
    deployment.up(&mut leader.driven)?;
    deployment.holding = true;
    let mut page = Page::new("page", Written::Hosted, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    deployment.exchange(&mut leader.driven)?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    deployment.exchange(&mut leader.driven)?;
    deployment.release(&mut leader.driven)?;
    page.hear(&mut leader);
    hosted_end(leader, &page, &deployment)
}

fn rejoined(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("rejoined", n, true)?;
    let mut deployment = Deployment::default();
    deployment.up(&mut leader.driven)?;
    let mut page = Page::new("page", Written::Hosted, n);
    page.attach(&mut leader)?;
    let older = page.worker();
    let auth = leader.driven.next_call();
    leader.driven.drive(vec![CoreInput::Auth {
        call: auth,
        provider: page.provider,
        source: true,
        fresh: true,
    }])?;
    let inputs = (0..n as usize)
        .map(|at| page.call(&mut leader, at, true))
        .collect();
    leader.driven.drive(inputs)?;
    let fates = page.attach(&mut leader)?;
    let inputs: Vec<CoreInput> = fates
        .iter()
        .map(|(at, _)| page.call(&mut leader, *at, true))
        .collect();
    leader.driven.drive(inputs)?;
    leader
        .driven
        .drive(vec![CoreInput::Gone { worker: older }])?;
    deployment.exchange(&mut leader.driven)?;
    page.hear(&mut leader);
    hosted_end(leader, &page, &deployment)
}

fn forwarded(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("forwarded", n, true)?;
    let mut deployment = Deployment::default();
    deployment.up(&mut leader.driven)?;
    deployment.warm(&mut leader.driven)?;
    deployment.holding = true;
    let mut page = Page::new("page", Written::Forwarded, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    deployment.exchange(&mut leader.driven)?;
    leader = leader.die()?;
    deployment.held.clear();
    deployment.holding = false;
    deployment.up(&mut leader.driven)?;
    deployment.warm(&mut leader.driven)?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    deployment.exchange(&mut leader.driven)?;
    page.hear(&mut leader);
    hosted_end(leader, &page, &deployment)
}

fn moved(ground: &Ground, n: u32) -> Result<Counted, String> {
    let signed = |store: &EmbeddedStore| {
        store
            .identity()
            .write("user-a", Some(&Value::String("a".to_owned())))
    };
    let path = ground.dir.join(format!("moved-{n}"));
    let mut leader = Leader::prepared(ground.pack, &path, false, &signed)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    let mut other = Page::new("other", Written::Device, 0);
    other.attach(&mut leader)?;
    let call = leader.driven.next_call();
    leader.driven.drive(vec![CoreInput::Auth {
        call,
        provider: other.provider,
        source: false,
        fresh: true,
    }])?;
    if page.rows(&mut leader)? != 0 {
        return Err("the store did not move".to_owned());
    }
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    page.hear(&mut leader);
    let mut counted = Counted::default();
    counted.answers(&[&page])?;
    counted.twice = page.rows(&mut leader)?;
    page.acknowledge(&mut leader)?;
    counted.receipts = leader.receipts(&page.ids())?;
    Ok(counted)
}

fn thrown(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("thrown", n, false)?;
    let mut page = Page::new("page", Written::Thrown, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    let (mut leader, kept) = leader.after(&page.ids())?;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    page.hear(&mut leader);
    let mut counted = Counted {
        kept,
        ..Counted::default()
    };
    counted.answers(&[&page])?;
    counted.receipts = kept + leader.receipts(&page.ids())?;
    Ok(counted)
}

fn swept(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("swept", n, false)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    page.post(&mut leader, 0..n as usize)?;
    let middle = page.pending.len() / 2;
    let awaited: Vec<String> = page.pending[middle..]
        .iter()
        .map(|pending| pending.id.clone())
        .collect();
    page.hear(&mut leader);
    for pending in &mut page.pending[middle..] {
        pending.answer = None;
    }
    leader.driven.drive(vec![CoreInput::Keep {
        client: page.client.clone(),
        mutation_ids: awaited,
    }])?;
    let client = page.client.clone();
    let ids: Vec<(&str, String)> = page
        .pending
        .iter()
        .map(|pending| (client.as_str(), pending.id.clone()))
        .collect();
    let (heard, awaited) = ids.split_at(middle);
    let (mut leader, kept) = leader.after(awaited)?;
    let (next, swept) = leader.after(heard)?;
    leader = next;
    let fates = page.attach(&mut leader)?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    page.hear(&mut leader);
    let mut counted = Counted {
        kept,
        ..Counted::default()
    };
    counted.answers(&[&page])?;
    counted.rows(&mut leader, &[&page])?;
    page.acknowledge(&mut leader)?;
    counted.receipts = swept + leader.receipts(awaited)?;
    Ok(counted)
}

fn lines(ground: &Ground, n: u32) -> Result<Counted, String> {
    let mut leader = ground.leader("lines", n, true)?;
    let mut deployment = Deployment {
        lines: vec!["[LOG] 'joined'".to_owned()],
        ..Deployment::default()
    };
    deployment.up(&mut leader.driven)?;
    deployment.holding = true;
    let mut page = Page::new("page", Written::Hosted, n);
    page.attach(&mut leader)?;
    let older = page.worker();
    page.post(&mut leader, 0..n as usize)?;
    deployment.exchange(&mut leader.driven)?;
    let fates = page.attach(&mut leader)?;
    leader
        .driven
        .drive(vec![CoreInput::Gone { worker: older }])?;
    page.replay(&mut leader, &fates, usize::MAX)?;
    deployment.exchange(&mut leader.driven)?;
    leader.driven.logged.clear();
    deployment.release(&mut leader.driven)?;
    page.hear(&mut leader);
    let printed = leader
        .driven
        .logged
        .get(&Some(page.provider))
        .copied()
        .unwrap_or(0);
    let mut counted = hosted_end(leader, &page, &deployment)?;
    counted.unprinted = u64::from(n).saturating_sub(printed);
    Ok(counted)
}

type Scenario = fn(&Ground, u32) -> Result<Counted, String>;

const SCENARIOS: [(&str, Scenario); 22] = [
    ("device: never sent", unsent),
    ("device: sent, none reached the leader", uncommitted),
    ("device: half committed, no answer read", half),
    ("device: all committed, no answer read", unseen),
    ("device: the next leader dies mid-replay", again),
    (
        "device: an older worker departs before the replays",
        departed,
    ),
    ("device: calls after their worker's end", orphaned),
    ("device: acknowledged, the acks staged", unacknowledged),
    ("device: the client ends while replays run", ending),
    ("device: the page dies with its leader", gone),
    ("device: two clients, one set of ids", clients),
    ("device: the store moved, no answer read", moved),
    ("device: a thrown run, no answer read", thrown),
    ("device: a client keeps what it awaits", swept),
    ("hosted: the lines of a joined original", lines),
    ("hosted: queued, no session", queued),
    ("hosted: queued on a session whose socket closed", dropped),
    ("hosted: the session took them, no answer", taken),
    ("hosted: answered, no answer read", kept),
    ("hosted: a newer worker replays what is on the wire", joined),
    ("hosted: replays joined originals that left", rejoined),
    ("forwarded: the session took them, no answer", forwarded),
];

fn laws(ground: &Ground) -> Result<bool, String> {
    let (n, m) = (20, 200);
    let mut held = true;
    for (name, scenario) in SCENARIOS {
        let (small, large) = (scenario(ground, n)?, scenario(ground, m)?);
        let rows: [(&str, u64, u64, bool); 8] = [
            ("lost", small.lost, large.lost, true),
            ("twice", small.twice, large.twice, true),
            ("unanswered", small.unanswered, large.unanswered, true),
            ("receipts left", small.receipts, large.receipts, true),
            ("lines unprinted", small.unprinted, large.unprinted, true),
            (
                "indeterminate",
                small.indeterminate,
                large.indeterminate,
                false,
            ),
            ("frames", small.frames, large.frames, false),
            ("kept while the client lives", small.kept, large.kept, false),
        ];
        for (counter, at, at_m, zero) in rows {
            let pass = !zero || (at == 0 && at_m == 0);
            held &= pass;
            println!(
                "{}",
                super::gate(
                    "carry",
                    &format!("{name}: {counter}"),
                    "writes",
                    (u64::from(n), u64::from(m)),
                    (at, at_m),
                    if zero { "= 0" } else { "report" },
                    pass,
                )
            );
        }
    }
    Ok(held)
}

#[derive(Default)]
struct Cost {
    bare: (u64, u64),
    receipt: (u64, u64),
    bare_disk: u64,
    receipt_disk: u64,
    replay: (u64, u64),
    attach: (u64, u64),
    ack: (u64, u64),
    keep: (u64, u64),
}

fn disk(path: &Path) -> u64 {
    std::fs::read_dir(path).map_or(0, |entries| {
        entries
            .flatten()
            .filter_map(|entry| entry.metadata().ok())
            .filter(std::fs::Metadata::is_file)
            .map(|metadata| metadata.len())
            .sum()
    })
}

fn cost(ground: &Ground, n: u32) -> Result<Cost, String> {
    let per = |usage: heap::Usage| (usage.blocks / u64::from(n), usage.allocated / u64::from(n));
    let mut cost = Cost::default();
    let path = ground.dir.join(format!("bare-{n}"));
    let mut leader = Leader::open(ground.pack, &path, false)?;
    let mut warm = Page::new("warm", Written::Device, 1);
    warm.attach(&mut leader)?;
    warm.post(&mut leader, 0..1)?;
    let before = disk(&path);
    let inputs: Vec<CoreInput> = (0..n)
        .map(|at| {
            let call = leader.driven.next_call();
            CoreInput::Call {
                call,
                request: request(
                    CallKind::Mutation,
                    "watch:seed",
                    &watch_args(
                        "bare",
                        &[("count", 1.0), ("bytes", 8.0), ("from", f64::from(at))],
                    ),
                ),
            }
        })
        .collect();
    let (usage, ran) = HEAP.measure(|| {
        for input in inputs {
            leader.driven.drive(vec![input])?;
        }
        Ok::<(), String>(())
    });
    ran?;
    cost.bare = per(usage);
    drop(leader);
    cost.bare_disk = disk(&path).saturating_sub(before) / u64::from(n);

    let path = ground.dir.join(format!("kept-{n}"));
    let mut leader = Leader::open(ground.pack, &path, false)?;
    let mut warm = Page::new("warm", Written::Device, 1);
    warm.attach(&mut leader)?;
    warm.post(&mut leader, 0..1)?;
    let mut page = Page::new("page", Written::Device, n);
    page.attach(&mut leader)?;
    let before = disk(&path);
    let inputs: Vec<CoreInput> = (0..n as usize)
        .map(|at| page.call(&mut leader, at, false))
        .collect();
    let (usage, ran) = HEAP.measure(|| {
        for input in inputs {
            leader.driven.drive(vec![input])?;
        }
        Ok::<(), String>(())
    });
    ran?;
    cost.receipt = per(usage);
    let mut leader = leader.die()?;
    cost.receipt_disk = disk(&path).saturating_sub(before) / u64::from(n);
    let (usage, fates) = HEAP.measure(|| page.attach(&mut leader));
    let fates = fates?;
    cost.attach = per(usage);
    let inputs: Vec<CoreInput> = fates
        .iter()
        .map(|(at, _)| page.call(&mut leader, *at, false))
        .collect();
    let (usage, ran) = HEAP.measure(|| {
        for input in inputs {
            leader.driven.drive(vec![input])?;
        }
        Ok::<(), String>(())
    });
    ran?;
    cost.replay = per(usage);
    page.hear(&mut leader);
    let (usage, ran) = HEAP.measure(|| {
        page.acknowledge(&mut leader)?;
        let call = leader.driven.next_call();
        leader.driven.drive(vec![CoreInput::Flush { call }])
    });
    ran?;
    cost.ack = per(usage);
    let mut swept = Page::new("swept", Written::Device, n);
    swept.attach(&mut leader)?;
    swept.post(&mut leader, 0..n as usize)?;
    let input = CoreInput::Keep {
        client: swept.client.clone(),
        mutation_ids: Vec::new(),
    };
    let (usage, ran) = HEAP.measure(|| leader.driven.drive(vec![input]));
    ran?;
    cost.keep = per(usage);
    Ok(cost)
}

fn costs(ground: &Ground) -> Result<(), String> {
    let (n, m) = (20, 200);
    let (small, large) = (cost(ground, n)?, cost(ground, m)?);
    let rows = [
        (
            "mutation, no receipt: allocations",
            small.bare.0,
            large.bare.0,
        ),
        (
            "mutation, no receipt: bytes requested",
            small.bare.1,
            large.bare.1,
        ),
        (
            "mutation, no receipt: bytes on disk",
            small.bare_disk,
            large.bare_disk,
        ),
        (
            "mutation, receipt: allocations",
            small.receipt.0,
            large.receipt.0,
        ),
        (
            "mutation, receipt: bytes requested",
            small.receipt.1,
            large.receipt.1,
        ),
        (
            "mutation, receipt: bytes on disk",
            small.receipt_disk,
            large.receipt_disk,
        ),
        (
            "attach, per write carried: allocations",
            small.attach.0,
            large.attach.0,
        ),
        (
            "attach, per write carried: bytes requested",
            small.attach.1,
            large.attach.1,
        ),
        (
            "replay from a receipt: allocations",
            small.replay.0,
            large.replay.0,
        ),
        (
            "replay from a receipt: bytes requested",
            small.replay.1,
            large.replay.1,
        ),
        ("ack and flush: allocations", small.ack.0, large.ack.0),
        ("ack and flush: bytes requested", small.ack.1, large.ack.1),
        (
            "keep, per receipt swept: allocations",
            small.keep.0,
            large.keep.0,
        ),
        (
            "keep, per receipt swept: bytes requested",
            small.keep.1,
            large.keep.1,
        ),
    ];
    for (name, at, at_m) in rows {
        println!(
            "{}",
            super::gate(
                "carry",
                name,
                "per write",
                (u64::from(n), u64::from(m)),
                (at, at_m),
                "report",
                true,
            )
        );
    }
    Ok(())
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale carry <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("convex-embedded-carry"),
        PathBuf::from,
    );
    let ground = Ground { pack, dir };
    match laws(&ground).and_then(|held| costs(&ground).map(|()| held)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("carry: {error}");
            ExitCode::FAILURE
        }
    }
}
