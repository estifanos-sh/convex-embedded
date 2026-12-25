//! docs/spec/sync/keys.yaml, Unlocked, Unlock, Approved, Leave, Invited

use value::{Hex, Object, Value};

use super::registry::Placement;
use super::session::{Fault, Session, authored, fault, text};
use crate::sealer::{self, Listed, Moved, Status, Unverified};

impl Session<'_, '_> {
    #[inline(never)]
    pub(super) fn keys(&mut self, argument: &Value) -> Result<Value, Fault> {
        let local = self
            .state
            .top()
            .is_some_and(|frame| frame.placement == Placement::Local);
        if !local {
            return Err(fault(
                "EMBEDDED_DEFINITION",
                "_embedded/keys runs on the device alone",
            ));
        }
        self.state.tracker.table(sealer::KEYS);
        match text(argument, "step").unwrap_or("") {
            "state" => match self.env.sealer.status(self.env.store).map_err(Box::new)? {
                Some(status) => Ok(stated(status)),
                None => Err(self.waits()),
            },
            "devices" => match self.env.sealer.devices(self.env.store).map_err(Box::new)? {
                Some(devices) => Ok(Value::Array(devices.into_iter().map(listed).collect())),
                None => Err(self.waits()),
            },
            "unlock" => {
                let value = text(argument, "value").unwrap_or("");
                let moved = self
                    .env
                    .sealer
                    .unlock(self.env.sealing, self.env.store, value);
                self.moved(moved)
            }
            "remove" => {
                let device = text(argument, "device").unwrap_or("");
                let moved = self
                    .env
                    .sealer
                    .remove(self.env.sealing, self.env.store, device);
                self.moved(moved)
            }
            "invite" => {
                let audience = text(argument, "audience").unwrap_or("");
                let url = text(argument, "url").unwrap_or("");
                let moved = self
                    .env
                    .sealer
                    .invite(self.env.sealing, self.env.store, audience, url);
                let waiting = matches!(moved, Moved::Waits);
                let answer = self.moved(moved);
                // docs/spec/sync/keys.yaml, Invited
                if waiting && self.env.sealer.share_held() {
                    self.state.waits(super::Unready::Shared);
                }
                answer
            }
            _ => Err(fault("EMBEDDED_INVARIANT", "no keys step")),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Port; docs/spec/sync/keys.yaml, Unlocked
    fn waits(&mut self) -> Fault {
        self.state.tracker.waiting = true;
        authored(storage::StorageError::Unheld(
            "the device's keys".to_owned(),
        ))
    }

    fn moved(&mut self, moved: Moved) -> Result<Value, Fault> {
        match moved {
            Moved::Done => Ok(Value::Null),
            Moved::Linked(linked) => {
                let mut out = Object::new();
                out.insert("token", Value::String(linked.token));
                out.insert("link", Value::String(linked.link));
                Ok(Value::Object(out))
            }
            Moved::Entered(entered) => {
                let mut out = Object::new();
                out.insert("audience", Value::String(entered.audience));
                out.insert("token", Value::String(entered.token));
                Ok(Value::Object(out))
            }
            Moved::Waits => {
                self.state.waits(super::Unready::Unlanded);
                Err(authored(storage::StorageError::Unheld(
                    "the device's keys".to_owned(),
                )))
            }
            Moved::Refused(code, message) => Err(fault(code, &message)),
            Moved::Halted(failure) => Err(failure),
        }
    }
}

fn stated(status: Status) -> Value {
    let mut out = Object::new();
    out.insert(
        "kind",
        Value::String(
            if status.unlocked {
                "unlocked"
            } else {
                "locked"
            }
            .to_owned(),
        ),
    );
    out.insert("link", status.link.map_or(Value::Null, Value::String));
    out.insert(
        "recovery",
        status.recovery.map_or(Value::Null, Value::String),
    );
    out.insert("fingerprint", Value::String(status.fingerprint));
    out.insert(
        "unverified",
        Value::Array(status.unverified.into_iter().map(unverified).collect()),
    );
    out.insert("request", status.request.map_or(Value::Null, Value::String));
    Value::Object(out)
}

fn unverified((user, kind): (String, Unverified)) -> Value {
    let mut out = Object::new();
    out.insert("user", Value::String(user));
    out.insert(
        "kind",
        Value::String(
            match kind {
                Unverified::Unpinned => "unpinned",
                Unverified::Changed => "changed",
            }
            .to_owned(),
        ),
    );
    Value::Object(out)
}

fn listed(device: Listed) -> Value {
    let mut out = Object::new();
    out.insert("device", Value::String(Hex::encode(&device.device)));
    out.insert("name", Value::String(device.name));
    out.insert("current", Value::Boolean(device.current));
    Value::Object(out)
}
