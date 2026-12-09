//! This member's own records the driver pushes none of while no link machine runs over the store's
//! session: before the directory names this device's author index, or after a restart with no
//! session handle open again (docs/spec/sync/peers.yaml, Return). The first queued record that
//! stands on something ([`Stands`]: a field whose log has yet to land, or another member's row the
//! store holds unanswered) holds back itself and every later one, as the machine holds them while
//! it runs, judged by the one rule the machine judges by; the deployment would refuse a record
//! pushed on such a row (docs/spec/fields/log.yaml, Stated). The wait ends only on the store's
//! events: the field's landing, or its answer to the row (the feed's row, the log's answer that
//! none will land, the writer sealed), or the session's close, which lowers the record's rows
//! (docs/spec/sync/peers.yaml, Closed). A restart is not one.

use storage::{EmbeddedStore, Stands, StorageError};

/// The first queued record that stands on something: its key in the queue, and what it waits on.
struct Held {
    key: (i64, String),
    on: Stands,
}

#[derive(Default)]
pub(crate) struct Hold {
    /// The last queued push found standing on nothing: a row placed after a record's write landed
    /// is never in its frontier, so a record found standing on nothing never comes to.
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
            if let Some(front) = front
                && (front.push.commit_seq, front.push.mutation_id.as_str())
                    == (held.key.0, held.key.1.as_str())
            {
                let waits = match held.on {
                    Stands::Row(author, turn) => !answered.contains(&(author, turn)),
                    Stands::Unlanded => store.fields().landing(&front.push)?,
                };
                if waits {
                    return Ok(Some(front.push.counter));
                }
            }
            self.held = None;
        }
        while let Some(queued) =
            queue.after(self.cursor.as_ref().map(|(seq, id)| (*seq, id.as_str())))?
        {
            let push = queued.push;
            if let Some(on) = store.fields().stands(&push)? {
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
