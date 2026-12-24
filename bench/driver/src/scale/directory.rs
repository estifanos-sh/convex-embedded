//! `directory`: the answers of a session's directory read the driver takes no effect from
//! (docs/spec/sync/peers.yaml, Members; docs/spec/sync/remote.yaml, Listed): a page it refuses
//! writes none of its relays, a completed page with no change keeps the change it was asked from,
//! and a page short of the completed sync reads the book's relays alone, none of its members.

use std::path::Path;
use std::sync::Arc;

use remote::Card;
use serde_json::Value as Json;

use super::driver::{Deployment, base64, identity_read, laid, linked};

/// The principal the device lists under, and its key.
const PRINCIPAL: &str = "alice";
const KEY: [u8; 32] = [1; 32];
/// Another device of the principal.
const OTHER: [u8; 32] = [2; 32];

/// A directory page: its rows, the principal it reads, its reach, whether it completes the
/// sync, and the relays the deployment lists.
struct Page<'a> {
    members: &'a [[u8; 32]],
    through: i64,
    done: bool,
    relays: &'a [&'a str],
}

/// `n` as Convex JSON spells an int64.
fn int(n: i64) -> Json {
    serde_json::json!({ "$integer": base64(&n.to_le_bytes()) })
}

impl Page<'_> {
    fn answer(&self) -> String {
        let rows: Vec<Json> = self
            .members
            .iter()
            .zip(0_i64..)
            .map(|(key, index)| serde_json::json!({ "key": value::Hex::encode(key), "index": int(index) }))
            .collect();
        serde_json::json!({
            "directory": rows,
            "gone": [],
            "principal": PRINCIPAL,
            "through": int(self.through),
            "done": self.done,
            "relays": self.relays,
        })
        .to_string()
    }
}

/// A listed session's directory read: the deployment, and each read the driver added, by its
/// query, its query set and the change it asks from.
struct Read {
    deployment: Deployment,
    asked: Vec<(u64, u32, Option<Json>)>,
    /// The newest query set the driver sent.
    set: u32,
    /// The store steps the driver's ticks reported.
    jobs: usize,
    /// The diagnostics the driver's ticks reported.
    notices: usize,
}

impl Read {
    fn open(dir: &Path, name: &str) -> Result<Self, String> {
        let (store, entropy) = laid(dir, name)?;
        let (driver, socket, effects) = linked(Arc::clone(&store), entropy)?;
        let (_, set) = identity_read(&effects).ok_or("the session read no identity")?;
        let set = u32::try_from(set).map_err(|error| error.to_string())?;
        let mut deployment = Deployment::new(driver, store, socket);
        deployment.version = (set, 1);
        let card = Card {
            principal: PRINCIPAL.to_owned(),
            key: KEY,
            proof: [0; 64],
            published: Box::default(),
            added: None,
        };
        deployment.driver.list(value::Time::ZERO, Some(&card));
        let mut read = Self {
            deployment,
            asked: Vec::new(),
            set,
            jobs: 0,
            notices: 0,
        };
        read.sent();
        Ok(read)
    }

    /// Takes what the driver sent and reported, keeping each directory read it added.
    fn sent(&mut self) {
        for effect in self.deployment.driver.effects() {
            let frame = match effect {
                remote::Effect::Send { frame, .. } => frame,
                remote::Effect::Tick(tick) => {
                    self.jobs += tick.store_jobs;
                    self.notices += tick
                        .events
                        .iter()
                        .filter(|event| matches!(event, remote::TickEvent::Diagnostic(_)))
                        .count();
                    continue;
                }
                _ => continue,
            };
            let Ok(frame) = serde_json::from_str::<Json>(&frame) else {
                continue;
            };
            let Some(set) = frame["newVersion"]
                .as_u64()
                .and_then(|set| u32::try_from(set).ok())
            else {
                continue;
            };
            for add in frame["modifications"].as_array().into_iter().flatten() {
                let request = &add["args"][0]["request"];
                if add["type"] == "Add" && request["kind"] == "directory" {
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    self.asked.push((query, set, request.get("after").cloned()));
                }
            }
            self.set = self.set.max(set);
        }
    }

    /// Answers the directory read added last with `page`.
    fn answer(&mut self, page: &Page<'_>) -> Result<(), String> {
        let (query, _, _) = *self.asked.last().ok_or("the session read no directory")?;
        self.deployment
            .transition(self.set, &[(query, page.answer())]);
        self.sent();
        Ok(())
    }
}

/// A gate line held to `bound` at one size.
fn gate(name: &str, unit: &str, count: u64, bound: &str, holds: bool) -> bool {
    println!(
        "{}",
        super::gate("driver", name, unit, (1, 1), (count, count), bound, holds)
    );
    holds
}

pub fn directory(dir: &Path) -> Result<bool, String> {
    let mut held = true;

    let mut refused = Read::open(dir, "directory-refused")?;
    refused.answer(&Page {
        members: &[],
        through: 0,
        done: false,
        relays: &["wss://relay.one"],
    })?;
    let relays = refused
        .deployment
        .store
        .book()
        .relays()
        .map_err(|error| error.to_string())?;
    held &= gate(
        "directory: a page reaching no change",
        "relays written",
        relays.len() as u64,
        "= 0",
        relays.is_empty() && refused.notices > 0,
    );

    let mut kept = Read::open(dir, "directory-kept")?;
    kept.answer(&Page {
        members: &[OTHER],
        through: 5,
        done: true,
        relays: &["wss://relay.one"],
    })?;
    let relayed = kept
        .deployment
        .store
        .book()
        .relays()
        .map_err(|error| error.to_string())?
        .len();
    let asked = kept.asked.len();
    kept.answer(&Page {
        members: &[],
        through: 9,
        done: true,
        relays: &[],
    })?;
    let moved = kept.asked[asked..]
        .iter()
        .filter(|(_, _, after)| after.is_some())
        .count();
    held &= gate(
        "directory: an empty completed page past its ask",
        "reads asked from its reach",
        moved as u64,
        "= 0",
        moved == 0 && asked == 2 && kept.asked[1].2 == Some(int(5)) && relayed == 1,
    );

    let mut gathered = Read::open(dir, "directory-gathered")?;
    let mut answered = Ok(());
    let keyspaces = storage::operated(&mut || {
        answered = gathered.answer(&Page {
            members: &[OTHER],
            through: 5,
            done: false,
            relays: &[],
        });
        Ok(())
    })
    .map_err(|error| error.to_string())?;
    answered?;
    let read = keyspaces.get("Book").map_or(0, |[read, _, _]| *read);
    held &= gate(
        "directory: a page short of the completed sync",
        "book entries read",
        read,
        "= 1, its relays",
        read == 1 && gathered.asked.len() == 2,
    );
    Ok(held)
}
