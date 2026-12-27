//! docs/spec/sync/keys.yaml, Unlocked, Unlock, Approved, Leave, Invited

use value::{Hex, Object, Value};

use super::registry::Placement;
use super::session::{Fault, Session, authored, fault, text};
use crate::sealer::{Listed, Moved, Status, Unverified};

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
        self.state.reads.tracker.table(crate::sealer::KEYS);
        let asked = |name| text(argument, name).unwrap_or("");
        let env = &mut *self.env;
        let store = env.store.embedded();
        let moved = match asked("step") {
            "state" => {
                let status = env.sealer.status(store).map_err(Box::new)?;
                return self.read_keys(status.map(stated));
            }
            "devices" => {
                let devices = env.sealer.devices(store).map_err(Box::new)?;
                let listed = |devices: Vec<Listed>| devices.into_iter().map(listed).collect();
                return self.read_keys(devices.map(|devices| Value::Array(listed(devices))));
            }
            "unlock" => env.sealer.unlock(env.sealing, store, asked("value")),
            "remove" => env.sealer.remove(env.sealing, store, asked("device")),
            "invite" => env
                .sealer
                .invite(env.sealing, env.store, asked("audience"), asked("url")),
            _ => return Err(fault("EMBEDDED_INVARIANT", "no keys step")),
        };
        self.moved(moved)
    }

    /// docs/spec/runtime/dispatch.yaml, Port; docs/spec/sync/keys.yaml, Unlocked
    fn read_keys(&mut self, held: Option<Value>) -> Result<Value, Fault> {
        held.ok_or_else(|| {
            self.state.reads.tracker.waiting = true;
            unheld_keys()
        })
    }

    fn moved(&mut self, moved: Moved) -> Result<Value, Fault> {
        let (first, second) = match moved {
            Moved::Done => return Ok(Value::Null),
            Moved::Linked(linked) => (("token", linked.token), ("link", linked.link)),
            Moved::Entered(entered) => (("audience", entered.audience), ("token", entered.token)),
            Moved::Waits => {
                self.state.waits(super::Unready::Unlanded);
                return Err(unheld_keys());
            }
            Moved::Refused(code, message) => return Err(fault(code, &message)),
            Moved::Halted(failure) => return Err(failure),
        };
        Ok(Value::Object(Object::from(
            [first, second].map(|(name, text)| (name, Value::String(text))),
        )))
    }
}

/// docs/spec/sync/keys.yaml, Unlocked
#[cold]
#[optimize(size)]
#[inline(never)]
fn unheld_keys() -> Fault {
    authored(storage::StorageError::Unheld(
        "the device's keys".to_owned(),
    ))
}

fn stated(status: Status) -> Value {
    let kind = if status.unlocked {
        "unlocked"
    } else {
        "locked"
    };
    let optional = |held: Option<String>| held.map_or(Value::Null, Value::String);
    Value::Object(Object::from([
        ("kind", Value::String(kind.to_owned())),
        ("link", optional(status.link)),
        ("recovery", optional(status.recovery)),
        ("fingerprint", Value::String(status.fingerprint)),
        (
            "unverified",
            Value::Array(status.unverified.into_iter().map(unverified).collect()),
        ),
        ("request", optional(status.request)),
    ]))
}

fn unverified((user, kind): (String, Unverified)) -> Value {
    let kind = match kind {
        Unverified::Unpinned => "unpinned",
        Unverified::Changed => "changed",
    };
    Value::Object(Object::from([
        ("user", Value::String(user)),
        ("kind", Value::String(kind.to_owned())),
    ]))
}

fn listed(device: Listed) -> Value {
    Value::Object(Object::from([
        ("device", Value::String(Hex::encode(&device.device))),
        ("name", Value::String(device.name)),
        ("current", Value::Boolean(device.current)),
    ]))
}
