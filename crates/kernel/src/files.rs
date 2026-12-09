//! The application's files in the core: the upload URLs its mutations mint and
//! the transfers that move a file's bytes. Handlers still run on the host, which asks for each
//! step as a call and moves the bytes by the transfer the core answers (`transfer.chunk`,
//! `transfer.append`), as it does for the POSTs and downloads the core issues itself.

use std::collections::{BTreeMap, HashMap};

use binding::{CoreAnswer, CoreInput, Failure, Transfer};
use remote::Lent;
use storage::StorageError;
use value::Time;

use crate::sealer::Unread;
use crate::{Core, failed};

/// How long an upload URL lives, as Convex's do.
const LIFE_MS: u64 = 3_600_000;

struct Minted {
    seq: u64,
    partition: String,
    at: u64,
}

/// The upload URLs minted and not yet spent, each good in the partition it was minted in.
#[derive(Default)]
pub(crate) struct Urls {
    next: u64,
    held: HashMap<String, Minted>,
    /// The URLs by mint order, so the expired ones are the first.
    order: BTreeMap<u64, String>,
    /// The directory the host gave for the local file URLs, none where the host mints them.
    cache: Option<String>,
}

impl Urls {
    /// Mints the token of an upload URL good in `partition` until it is spent or an hour passes.
    pub(crate) fn token(
        &mut self,
        entropy: &mut value::Entropy,
        partition: &str,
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
        self.mint(token.clone(), partition, now.monotonic_ms());
        token
    }

    fn mint(&mut self, token: String, partition: &str, now: u64) {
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
            },
        );
    }

    /// Spends `token`: whether it was minted in `partition`, and has neither expired nor been
    /// spent.
    fn spend(&mut self, token: &str, partition: Option<&str>, now: u64) -> bool {
        let Some(minted) = self.held.remove(token) else {
            return false;
        };
        self.order.remove(&minted.seq);
        partition == Some(minted.partition.as_str()) && now.saturating_sub(minted.at) < LIFE_MS
    }

    /// The directory the files behind local file URLs are written in (docs/spec/files/reads.yaml,
    /// Local); one that is not the directory already held starts empty, for what an earlier
    /// process left is no URL's.
    pub(crate) fn cache(&mut self, directory: Option<&str>) {
        if self.cache.as_deref() != directory {
            self.cache = directory.map(str::to_owned);
            self.sweep();
        }
    }

    pub(crate) fn directory(&self) -> Option<&str> {
        self.cache.as_deref()
    }

    /// Removes every file written behind a local file URL.
    pub(crate) fn sweep(&self) {
        if let Some(directory) = &self.cache {
            #[expect(
                clippy::unused_result_ok,
                reason = "a file left behind is unreachable: every URL that named it is spent"
            )]
            std::fs::remove_dir_all(directory).ok();
        }
    }

    /// The store moved to `partition`: every URL minted elsewhere is spent, and every file written
    /// behind a local file URL goes.
    pub(crate) fn keep(&mut self, partition: Option<&str>) {
        self.sweep();
        self.held
            .retain(|_, minted| partition == Some(minted.partition.as_str()));
        let held = &self.held;
        self.order.retain(|_, token| held.contains_key(token));
    }
}

impl Core {
    /// Takes one of the host's file calls, answering it at once.
    #[inline(never)]
    pub(crate) fn files(&mut self, now: Time, input: CoreInput) {
        match input {
            CoreInput::Stage { call, url } => {
                let answer = self.lend_stage(now, url);
                self.outbox
                    .settle(call, answer.unwrap_or_else(|f| failed(&f)));
            }
            CoreInput::Write { call, op, input } => {
                let answer = self.publish(op, input);
                self.outbox
                    .settle(call, answer.unwrap_or_else(|f| failed(&f)));
            }
            CoreInput::Open { call, storage_id } => {
                let answer = self.lend_body(&storage_id);
                self.outbox
                    .settle(call, answer.unwrap_or_else(|f| failed(&f)));
            }
            CoreInput::Release { op } => self.release(op),
            _ => {}
        }
    }

    fn lend_stage(&mut self, now: Time, url: Option<String>) -> Result<CoreAnswer, Failure> {
        if let Some(token) = url
            && !self
                .urls
                .spend(&token, Some(self.calls.partition()), now.monotonic_ms())
        {
            return Err(Failure::from(StorageError::InvalidArgument(
                "Embedded upload URL is expired or already used.".to_owned(),
            )));
        }
        let opened = self.stored(&mut |store| store.stage().open())?;
        let lent = self.operations_mut().lend(Lent::Stage(opened.stage));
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
                self.stored(&mut |store| {
                    store.stage().discard(opened.stage);
                    Ok(())
                })?;
                Err(error.into())
            }
        }
    }

    fn publish(&mut self, op: u32, input: binding::FileStoreInput) -> Result<CoreAnswer, Failure> {
        if self.operations().stage(op).is_none() {
            return Err(unheld());
        }
        let Some(Lent::Stage(stage)) = self.operations_mut().release(op) else {
            return Err(unheld());
        };
        let mut input = Some(storage::FileStoreInput::from(input));
        // docs/spec/fields/sealed.yaml, Attached: no byte leaves before a call names the file.
        let unnamed = self.outbox.sealer.filing();
        let file = self.stored(&mut |store| {
            let Some(input) = input.take() else {
                return Err(StorageError::Ended);
            };
            let written = if unnamed {
                store.file().keep(stage, input)
            } else {
                store.file().write(stage, input)
            };
            if written.is_err() {
                store.stage().discard(stage);
            }
            written
        })?;
        self.replication.owe();
        Ok(CoreAnswer::Written { file: file.into() })
    }

    /// A transfer reading the file `storage_id` names: a sealed file's opened, its size and
    /// content type its envelope's (docs/spec/fields/sealed.yaml, Served).
    fn lend_body(&mut self, storage_id: &str) -> Result<CoreAnswer, Failure> {
        let none = CoreAnswer::Transfer { transfer: None };
        let Some(metadata) = self.stored(&mut |store| store.file().read(storage_id))? else {
            return Ok(none);
        };
        let opening = match self.outbox.sealer.opening(&self.store, &metadata) {
            Ok(opening) => opening,
            Err(Unread::Unloaded) => return Ok(none),
            Err(Unread::Refused(failure)) => return Err(failure),
        };
        let Some(body) = self.stored(&mut |store| store.file().body(&metadata.sha256))? else {
            return Ok(none);
        };
        let op = self.operations_mut().lend(Lent::Body(body.content))?;
        let (size, content_type) = match opening {
            Some(opening) => {
                let described = (opening.size(), opening.content_type().map(str::to_owned));
                self.openings.insert(op, opening);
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

    fn release(&mut self, op: u32) {
        self.openings.remove(&op);
        if let Some(Lent::Stage(stage)) = self.operations_mut().release(op) {
            self.discard(stage);
        }
    }

    /// Drops every stage still lent: the exclusive call that wrote them ended, or the store moved
    /// to another partition, so none of them may publish into the one it stands in.
    pub(crate) fn drop_stages(&mut self) {
        for stage in self.operations_mut().release_stages() {
            self.discard(stage);
        }
    }

    fn discard(&mut self, stage: u64) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a stage the store cannot discard is the store's failure, which its next job \
                reports"
        )]
        self.stored(&mut |store| {
            store.stage().discard(stage);
            Ok(())
        })
        .ok();
    }
}

/// A chunk's byte count as the call table carries it, saturating past what it holds.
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
