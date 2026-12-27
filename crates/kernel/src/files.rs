//! docs/spec/runtime/kernel.yaml, Lent

use std::collections::{BTreeMap, HashMap};

use binding::{CoreAnswer, CoreInput, Failure, Transfer};
use remote::Lent;
use storage::StorageError;
use value::Time;

use crate::calls::CallId;
use crate::failed;
use crate::handlers::registry::Placement;
use crate::open::Open;
use crate::sealer::{Plain, Unread};
use crate::turn::Turn;

/// docs/spec/runtime/kernel.yaml, Lent
const LIFE_MS: u64 = 3_600_000;

struct Minted {
    seq: u64,
    partition: String,
    at: u64,
    /// docs/spec/files/storage.yaml, Local
    placement: Placement,
}

/// docs/spec/runtime/kernel.yaml, Lent
#[derive(Default)]
pub(crate) struct Files {
    pub(crate) urls: Urls,
    pub(crate) openings: HashMap<u32, Plain>,
    /// docs/spec/runtime/kernel.yaml, Transferred; docs/spec/runtime/calls.yaml, Reads
    pub(crate) answers: Vec<binding::ReadAnswer>,
}

/// docs/spec/runtime/kernel.yaml, Lent
#[derive(Default)]
pub(crate) struct Urls {
    next: u64,
    held: HashMap<String, Minted>,
    /// docs/spec/runtime/kernel.yaml, Lent
    order: BTreeMap<u64, String>,
    /// docs/spec/runtime/kernel.yaml, Lent
    cache: Option<String>,
}

impl Urls {
    /// docs/spec/runtime/kernel.yaml, Lent
    pub(crate) fn token(
        &mut self,
        entropy: &mut value::Entropy,
        (partition, placement): (&str, Placement),
        now: Time,
    ) -> String {
        let mut token = String::with_capacity(32);
        for byte in entropy.uuid() {
            token.extend(
                [byte >> 4, byte & 15]
                    .into_iter()
                    .filter_map(|digit| char::from_digit(u32::from(digit), 16)),
            );
        }
        self.mint(token.clone(), (partition, placement), now.monotonic_ms());
        token
    }

    fn mint(&mut self, token: String, (partition, placement): (&str, Placement), now: u64) {
        while let Some(entry) = self.order.first_entry() {
            if self
                .held
                .get(entry.get())
                .is_some_and(|minted| now.saturating_sub(minted.at) < LIFE_MS)
            {
                break;
            }
            self.held.remove(&entry.remove());
        }
        self.next += 1;
        self.order.insert(self.next, token.clone());
        self.held.insert(
            token,
            Minted {
                seq: self.next,
                partition: partition.to_owned(),
                at: now,
                placement,
            },
        );
    }

    /// docs/spec/runtime/kernel.yaml, Lent
    fn spend(&mut self, token: &str, partition: Option<&str>, now: u64) -> Option<Placement> {
        let minted = self.held.remove(token)?;
        self.order.remove(&minted.seq);
        (partition == Some(minted.partition.as_str()) && now.saturating_sub(minted.at) < LIFE_MS)
            .then_some(minted.placement)
    }

    /// docs/spec/runtime/kernel.yaml, Lent; docs/spec/files/reads.yaml, Local
    pub(crate) fn cache(&mut self, directory: Option<&str>) {
        if self.cache.as_deref() != directory {
            self.cache = directory.map(str::to_owned);
            self.sweep();
        }
    }

    pub(crate) fn directory(&self) -> Option<&str> {
        self.cache.as_deref()
    }

    /// docs/spec/runtime/kernel.yaml, Lent
    pub(crate) fn sweep(&self) {
        if let Some(directory) = &self.cache {
            #[expect(
                clippy::unused_result_ok,
                reason = "a file left behind is unreachable: every URL that named it is spent"
            )]
            std::fs::remove_dir_all(directory).ok();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Lent
    pub(crate) fn keep(&mut self, partition: Option<&str>) {
        self.sweep();
        self.held
            .retain(|_, minted| partition == Some(minted.partition.as_str()));
        let held = &self.held;
        self.order.retain(|_, token| held.contains_key(token));
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Lent
    #[inline(never)]
    pub(crate) fn files(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        match input {
            CoreInput::Stage { call, url } => {
                let answer = self.lend_stage(turn, url);
                self.settle(
                    turn,
                    CallId::Made(call),
                    answer.unwrap_or_else(|f| failed(&f)),
                );
            }
            CoreInput::Write { call, op, input } => {
                let answer = self.publish(turn, op, input);
                self.settle(
                    turn,
                    CallId::Made(call),
                    answer.unwrap_or_else(|f| failed(&f)),
                );
            }
            CoreInput::Open { call, storage_id } => {
                let answer = self.lend_body(turn, &storage_id);
                self.settle(
                    turn,
                    CallId::Made(call),
                    answer.unwrap_or_else(|f| failed(&f)),
                );
            }
            CoreInput::Release { op } => self.release(turn, op),
            _ => {}
        }
    }

    /// docs/spec/files/storage.yaml, Transfer; docs/spec/files/storage.yaml, Url
    fn lend_stage(
        &mut self,
        turn: &mut Turn<'_>,
        url: Option<String>,
    ) -> Result<CoreAnswer, Failure> {
        let placement = match url {
            None => Placement::Replicated,
            Some(token) => self
                .files
                .urls
                .spend(
                    &token,
                    Some(self.calls.partition()),
                    turn.now.monotonic_ms(),
                )
                .ok_or_else(|| {
                    Failure::from(StorageError::InvalidArgument(
                        "Embedded upload URL is expired or already used.".to_owned(),
                    ))
                })?,
        };
        let opened = turn.stored(&mut |store| store.lifecycle().stage())?;
        let lent = self.client.operations_mut().lend(match placement {
            Placement::Replicated => Lent::Stage(opened.stage),
            Placement::Local => Lent::Local(opened.stage),
        });
        match lent {
            Ok(op) => Ok(CoreAnswer::Transfer {
                transfer: Some(Transfer {
                    op,
                    size: 0,
                    chunk: bytes(opened.chunk),
                    content_type: None,
                }),
            }),
            Err(error) => {
                turn.stored(&mut |store| {
                    store.lifecycle().discard(opened.stage);
                    Ok(())
                })?;
                Err(error.into())
            }
        }
    }

    fn publish(
        &mut self,
        turn: &mut Turn<'_>,
        op: u32,
        input: storage::FileStoreInput,
    ) -> Result<CoreAnswer, Failure> {
        if self.client.operations().stage(op).is_none() {
            return Err(unheld());
        }
        let Some(lent @ (Lent::Stage(stage) | Lent::Local(stage))) =
            self.client.operations_mut().release(op)
        else {
            return Err(unheld());
        };
        let mut input = Some(input);
        // docs/spec/runtime/kernel.yaml, Lent; docs/spec/fields/sealed.yaml, Attached
        let unnamed = self.sealer.filing();
        let file = turn.stored(&mut |store| {
            let Some(input) = input.take() else {
                return Err(StorageError::Ended);
            };
            let written = match lent {
                Lent::Local(_) => store.files().write_local(stage, input),
                _ if unnamed => store.files().keep(stage, input),
                _ => store.files().write(stage, input),
            };
            if written.is_err() {
                store.lifecycle().discard(stage);
            }
            written
        })?;
        self.replication.owe();
        Ok(CoreAnswer::Written { file: file.into() })
    }

    /// docs/spec/runtime/kernel.yaml, Lent; docs/spec/fields/sealed.yaml, Served
    fn lend_body(&mut self, turn: &mut Turn<'_>, storage_id: &str) -> Result<CoreAnswer, Failure> {
        let none = CoreAnswer::Transfer { transfer: None };
        let metadata = turn.stored(&mut |store| store.files().read(storage_id))?;
        let Some(metadata) = metadata.filter(storage::FileMetadata::held) else {
            return Ok(none);
        };
        let sealer = &mut self.sealer;
        let opened = crate::broken::Broken::held(turn.own(
            crate::broken::Asked::Somebody,
            |slots| &mut slots.stored,
            |step| Ok(sealer.opening(step, &metadata)),
        ))
        .unwrap_or_else(|error| Err(Unread::Refused(error.unwrap_or(StorageError::Ended).into())));
        let opening = match opened {
            Ok(opening) => opening,
            Err(Unread::Unloaded) => return Ok(none),
            Err(Unread::Refused(failure)) => return Err(failure),
        };
        let Some(body) = turn.stored(&mut |store| store.files().body(&metadata.sha256))? else {
            return Ok(none);
        };
        let op = self
            .client
            .operations_mut()
            .lend(Lent::Body(body.content))?;
        let (size, content_type) = match opening {
            Some(opening) => {
                let described = (opening.size(), opening.content_type().map(str::to_owned));
                self.files.openings.insert(op, opening);
                described
            }
            None => (body.size, None),
        };
        Ok(CoreAnswer::Transfer {
            transfer: Some(Transfer {
                op,
                size: i64::try_from(size).unwrap_or(i64::MAX),
                chunk: bytes(body.chunk),
                content_type,
            }),
        })
    }

    fn release(&mut self, turn: &mut Turn<'_>, op: u32) {
        self.files.openings.remove(&op);
        if let Some(Lent::Stage(stage) | Lent::Local(stage)) =
            self.client.operations_mut().release(op)
        {
            discard(turn, stage);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Lent
    pub(crate) fn drop_stages(&mut self, turn: &mut Turn<'_>) {
        for stage in self.client.operations_mut().release_stages() {
            discard(turn, stage);
        }
    }
}

fn discard(turn: &mut Turn<'_>, stage: u64) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a stage the store cannot discard is the store's failure, which its next job \
            reports"
    )]
    turn.stored(&mut |store| {
        store.lifecycle().discard(stage);
        Ok(())
    })
    .ok();
}

/// docs/spec/runtime/kernel.yaml, Transferred
fn bytes(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld() -> Failure {
    Failure::from(StorageError::Invariant(
        "the transfer is not a stage the host holds".to_owned(),
    ))
}
