//! `members <pack> [dir]`: the device's directory row and its wanted set as its core keeps them
//! (docs/spec/sync/peers.yaml, Members, Book), the core driven as a host drives it and the
//! deployment's directory played in process, every wait ended by the frame or input it waits on.
//!
//! - `writes`: the row writes the core sends for its endpoint opening, closing and opening again
//!   twice at one relay, then opening at another: one for the first open, none for each reopen
//!   the directory already names, one for the relay that moved.
//! - `retire`: another device of the principal listed, then retired: the core wants it, and the
//!   turn that takes the directory answer no longer naming it is the one whose `browse` drops it.
//! - `moved`: a row write the deployment refuses, answered only after the relay moved again: the
//!   refusal is the old listing's, so the new one is written on that answer (2 writes, the row at
//!   the new relay), not held refused until the next listing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use binding::{CoreEffect, CoreInput};
use pack::Digest;
use serde_json::Value as Json;

use super::device::{Driven, remote_options};
use super::driver::{signed_out, timestamp};

const SIGNED_OUT: &str = "unauthenticated";
const PEER: [u8; 32] = [3; 32];

fn hex(key: &[u8; 32]) -> String {
    Digest(*key).hex()
}

/// The deployment's directory: its rows by key, the directory read the core holds, and the row
/// writes it took.
#[derive(Default)]
struct Directory {
    rows: BTreeMap<String, Option<String>>,
    socket: u32,
    query: Option<u64>,
    version: (u64, u64),
    writes: u64,
    subscribed: u64,
    /// The next row write is refused, and its answer held back until released.
    refusing: bool,
    held: Vec<String>,
}

impl Directory {
    fn answer(&self) -> String {
        let rows = self
            .rows
            .iter()
            .map(|(key, relay)| match relay {
                Some(relay) => format!(r#"{{"key":"{key}","relay":"{relay}"}}"#),
                None => format!(r#"{{"key":"{key}"}}"#),
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(r#"{{"principal":"{SIGNED_OUT}","directory":[{rows}]}}"#)
    }

    fn transition(&mut self, query_set: u64, updates: &[(u64, String)]) -> String {
        let (set, ts) = self.version;
        let modifications = updates
            .iter()
            .map(|(query, value)| {
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        self.version = (query_set, ts + 1);
        format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":0,"ts":"{}"}},"modifications":[{modifications}]}}"#,
            timestamp(ts),
            timestamp(ts + 1)
        )
    }

    /// The frames that answer `message`, a frame the core sent.
    fn reply(&mut self, message: &str, own: &[u8; 32]) -> Result<Vec<String>, String> {
        let frame: Json = serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    let query = change["queryId"].as_u64().unwrap_or(0);
                    if change["type"] == "Remove" && self.query == Some(query) {
                        self.query = None;
                    }
                    if change["type"] != "Add" {
                        continue;
                    }
                    match change["args"][0]["request"]["kind"].as_str() {
                        Some("identity") => updates.push((query, signed_out())),
                        Some("directory") => {
                            self.query = Some(query);
                            self.subscribed += 1;
                            updates.push((query, self.answer()));
                        }
                        _ => {}
                    }
                }
                Ok(vec![self.transition(new, &updates)])
            }
            Some("Mutation") if frame["args"][0]["request"]["kind"] == "directory" => {
                let request = &frame["args"][0]["request"];
                self.writes += 1;
                let id = frame["requestId"].as_u64().unwrap_or(0);
                if std::mem::take(&mut self.refusing) {
                    self.held.push(format!(
                        r#"{{"type":"MutationResponse","requestId":{id},"success":false,"result":"refused","errorData":{{"code":"EMBEDDED_PEER_REFUSED","reason":"identity","message":"refused"}},"logLines":[]}}"#
                    ));
                    return Ok(Vec::new());
                }
                self.rows
                    .insert(hex(own), request["relay"].as_str().map(str::to_owned));
                let ts = self.version.1 + 1;
                let mut frames = vec![format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":null,"ts":"{}","logLines":[]}}"#,
                    timestamp(ts)
                )];
                frames.extend(self.moved());
                Ok(frames)
            }
            _ => Ok(Vec::new()),
        }
    }

    /// The transition that answers the directory read again, as its rows read now.
    fn moved(&mut self) -> Option<String> {
        let query = self.query?;
        let set = self.version.0;
        Some(self.transition(set, &[(query, self.answer())]))
    }
}

/// A core over the bench application's pack, online against the played directory, its slot
/// answered with a seed.
struct Device {
    driven: Driven,
    directory: Directory,
    own: [u8; 32],
    /// Each `browse` the core answered, with the step of the turn that answered it.
    browses: Vec<(u32, Vec<[u8; 32]>)>,
}

impl Device {
    fn open(pack: &str, dir: &Path) -> Result<Self, String> {
        let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
        driven.peered = Some(Vec::new());
        let options = remote_options(&root)?;
        if let Some(failure) = driven.install(root, None, Vec::new())? {
            return Err(format!("install: {}", failure.message));
        }
        let call = driven.next_call();
        let mut device = Self {
            driven,
            directory: Directory::default(),
            own: [0; 32],
            browses: Vec::new(),
        };
        device.drive(vec![
            CoreInput::Network { online: true },
            CoreInput::Start { call, options },
        ])?;
        device.own = device
            .driven
            .core
            .seed()
            .map(seal::Seed::key)
            .ok_or("the core holds no device key")?;
        Ok(device)
    }

    /// `inputs`, then every frame or input the core's effects ask for, until it asks for none.
    fn drive(&mut self, mut inputs: Vec<CoreInput<'static>>) -> Result<(), String> {
        for _ in 0..1_000 {
            self.driven.drive(std::mem::take(&mut inputs))?;
            for effect in std::mem::take(&mut self.driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.directory.socket = socket;
                        inputs.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        for text in self.directory.reply(&message, &self.own)? {
                            inputs.push(CoreInput::Frame {
                                socket: self.directory.socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            for effect in self
                .driven
                .peered
                .as_mut()
                .map_or_else(Vec::new, std::mem::take)
            {
                match effect {
                    CoreEffect::Slot { op, .. } => inputs.push(CoreInput::Slotted {
                        op,
                        secret: Some(vec![5; 32]),
                        failure: None,
                    }),
                    CoreEffect::Browse { keys } => self
                        .browses
                        .push((self.driven.step, keys.as_chunks::<32>().0.to_vec())),
                    _ => {}
                }
            }
            if inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }

    fn endpoint(&mut self, open: bool, relay: Option<&str>) -> Result<u64, String> {
        let before = self.directory.writes;
        self.drive(vec![CoreInput::Endpoint {
            open,
            relay: relay.map(str::to_owned),
        }])?;
        Ok(self.directory.writes - before)
    }

    /// The row write answers held back, handed to the core.
    fn release(&mut self) -> Result<u64, String> {
        let before = self.directory.writes;
        let socket = self.directory.socket;
        let frames = std::mem::take(&mut self.directory.held)
            .into_iter()
            .map(|text| CoreInput::Frame {
                socket,
                text: text.into(),
            })
            .collect();
        self.drive(frames)?;
        Ok(self.directory.writes - before)
    }

    /// The directory's rows moved by `change`, answered to the core as a transition.
    fn change(
        &mut self,
        change: impl FnOnce(&mut BTreeMap<String, Option<String>>),
    ) -> Result<(), String> {
        change(&mut self.directory.rows);
        let frame = self
            .directory
            .moved()
            .ok_or("the core holds no directory read")?;
        let socket = self.directory.socket;
        self.drive(vec![CoreInput::Frame {
            socket,
            text: frame.into(),
        }])
    }
}

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale members <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        PathBuf::from,
    );
    match gate(pack, &dir.join("members")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("members: {error}");
            ExitCode::FAILURE
        }
    }
}

fn gate(pack: &str, dir: &Path) -> Result<(), String> {
    let mut device = Device::open(pack, dir)?;
    let first = device.endpoint(true, Some("https://a.relay"))?;
    device.endpoint(false, None)?;
    let again = device.endpoint(true, Some("https://a.relay"))?;
    device.endpoint(false, None)?;
    let twice = device.endpoint(true, Some("https://a.relay"))?;
    let moved = device.endpoint(true, Some("https://b.relay"))?;
    let writes = [first, again, twice, moved];
    println!(
        "members writes: {first} for the first open, {again} and {twice} for two reopens at one relay, {moved} for the relay that moved ({} row writes in all, {} directory reads subscribed)",
        device.directory.writes, device.directory.subscribed
    );
    let mut pass = writes == [1, 0, 0, 1];
    println!(
        "{}",
        super::gate(
            "members",
            "row writes: first open, reopen, reopen, moved relay",
            "row writes",
            (1, 4),
            (format!("\"{writes:?}\""), "\"[1, 0, 0, 1]\"".to_owned()),
            "= [1, 0, 0, 1]",
            pass,
        )
    );

    let peer = hex(&PEER);
    device.change(|rows| {
        rows.insert(peer.clone(), Some("https://a.relay".to_owned()));
    })?;
    let listed = device
        .browses
        .last()
        .is_some_and(|(_, keys)| keys == &[PEER]);
    let at = device.driven.step + 1;
    device.change(|rows| {
        rows.remove(&peer);
    })?;
    let (step, keys) = device
        .browses
        .last()
        .cloned()
        .ok_or("the core browsed nothing")?;
    let dropped = keys.is_empty() && step == at;
    println!(
        "members retire: the listed peer wanted {listed}; the answer without it browsed {} keys in the turn that took the frame ({dropped})",
        keys.len(),
    );
    pass &= listed && dropped;
    println!(
        "{}",
        super::gate(
            "members",
            "a retired member leaves wanted in the turn its answer lands",
            "browsed keys",
            (1, 0),
            (
                u64::from(listed),
                u64::try_from(keys.len()).unwrap_or(u64::MAX)
            ),
            "1 then 0, same turn",
            listed && dropped,
        )
    );

    device.directory.refusing = true;
    let sent = device.endpoint(true, Some("https://c.relay"))?;
    let during = device.endpoint(true, Some("https://d.relay"))?;
    let after = device.release()?;
    let at = device
        .directory
        .rows
        .get(&hex(&device.own))
        .cloned()
        .flatten();
    let rewritten = [sent, during, after] == [1, 0, 1] && at.as_deref() == Some("https://d.relay");
    println!(
        "members moved: {sent} write for a relay the deployment refuses, {during} while that write is in flight and the relay moves, {after} once its refusal lands; the row at {}",
        at.as_deref().unwrap_or("none")
    );
    pass &= rewritten;
    println!(
        "{}",
        super::gate(
            "members",
            "a refusal of a listing since moved holds the new one back",
            "row writes",
            (1, 2),
            (sent, sent + during + after),
            "1 then 2, row at the new relay",
            rewritten,
        )
    );
    if !pass {
        return Err("a directory write or the wanted set did not follow its event".to_owned());
    }
    Ok(())
}
