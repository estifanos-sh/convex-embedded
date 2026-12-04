//! This member's own records the driver pushes none of while no link machine runs over the store's
//! session: before the directory names this device's author index, or after a restart with no
//! session handle open again (docs/spec/sync/peers.yaml, Return). The first queued record whose
//! field rows stand on another member's row the store holds unanswered holds back itself and every
//! later one, as the machine holds them while it runs; the deployment would refuse it
//! (docs/spec/fields/log.yaml, Stated). The wait ends only on the store's events: its answer to
//! the row (the feed's row, the log's answer that none will land, the writer sealed), or the
//! session's close, which lowers the record's rows (docs/spec/sync/peers.yaml, Closed).

use storage::{EmbeddedStore, StorageError, Turn};

/// The first queued record that stands on a row: its key in the queue, and the other member's
/// row, `(author, turn)`, it waits on.
struct Held {
    key: (i64, String),
    on: (u32, Turn),
}

#[derive(Default)]
pub(crate) struct Hold {
    /// The last queued push found standing on no row: a row placed after a record was written is
    /// never in its frontier, so a record found standing on none never comes to.
    cursor: Option<(i64, String)>,
    held: Option<Held>,
}

impl Hold {
    /// The machine runs, or the store's session closed: what was found is looked at again from
    /// the queue's front.
    pub(crate) fn restart(&mut self) {
        self.cursor = None;
        self.held = None;
    }

    /// The record counter the driver pushes none of this member's records at or past, none while
    /// no record waits.
    #[inline(never)]
    pub(crate) fn below(&mut self, store: &EmbeddedStore) -> Result<Option<u64>, StorageError> {
        if store.session().member()?.is_none() {
            self.restart();
            return Ok(None);
        }
        let answered = store.fields().answers()?;
        let queue = store.remote().envelope();
        if let Some(held) = &self.held {
            let front = queue.after(self.cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))?;
            match front {
                Some(front)
                    if !answered.contains(&held.on)
                        && (front.push.commit_seq, front.push.mutation_id.as_str())
                            == (held.key.0, held.key.1.as_str()) =>
                {
                    return Ok(Some(front.push.counter));
                }
                _ => self.held = None,
            }
        }
        while let Some(queued) =
            queue.after(self.cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
        {
            let push = queued.push;
            if let Some(on) = store.fields().needs(&push.fields)? {
                let counter = push.counter;
                self.held = Some(Held {
                    key: (push.commit_seq, push.mutation_id),
                    on,
                });
                return Ok(Some(counter));
            }
            self.cursor = Some((push.commit_seq, push.mutation_id));
        }
        Ok(None)
    }
}
