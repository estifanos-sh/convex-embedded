//! An attempt after an admitted prefix through one device ingest path — pull admission,
//! checkpoint import, or hydration — reported as the outcome the ingest verdict property judges
//! alike on every path in both languages.

use serde_json::{json, Value};

use super::MergeField;
use crate::types::MergeFieldKind;

fn checkpoint(frames: &[Vec<u8>]) -> Vec<u8> {
    merge::checkpoint::Checkpoint::new(frames.iter().map(Vec::as_slice).collect()).encode()
}

#[derive(Clone, Copy)]
enum Path {
    Pull,
    Checkpoint,
    Hydrate,
}

impl Path {
    fn decode(name: &str) -> Option<Self> {
        match name {
            "pull" => Some(Self::Pull),
            "checkpoint" => Some(Self::Checkpoint),
            "hydrate" => Some(Self::Hydrate),
            _ => None,
        }
    }

    /// Admit the accepted history, one earlier update per group, or the checkpoint that folds it.
    fn history(
        self,
        field: &mut MergeField,
        kind: MergeFieldKind,
        frames: &[Vec<u8>],
    ) -> Result<(), crate::StorageError> {
        match self {
            Self::Checkpoint => field.admit_checkpoint(kind, &checkpoint(frames)),
            Self::Pull | Self::Hydrate => frames
                .iter()
                .try_for_each(|frame| self.update(field, kind, frame)),
        }
    }

    /// Admit an attempt as the one update it travels as: a frame, or a container of its frames.
    /// A hydration replays only frames the store verified when it first held them, so bytes from
    /// elsewhere reach a hydrating field through admission, and the hydration is `reopened`.
    fn attempt(
        self,
        field: &mut MergeField,
        kind: MergeFieldKind,
        frames: &[Vec<u8>],
    ) -> Result<(), crate::StorageError> {
        let path = match self {
            Self::Hydrate => Self::Pull,
            path => path,
        };
        match (path, frames) {
            (Self::Checkpoint, frames) => field.admit_checkpoint(kind, &checkpoint(frames)),
            (_, [frame]) => path.update(field, kind, frame),
            (_, frames) => path.update(field, kind, &checkpoint(frames)),
        }
    }

    fn update(
        self,
        field: &mut MergeField,
        kind: MergeFieldKind,
        update: &[u8],
    ) -> Result<(), crate::StorageError> {
        match self {
            Self::Hydrate => field.admit_hydrated(kind, update),
            Self::Pull | Self::Checkpoint => field.admit(kind, update),
        }
    }
}

/// The field as a device read projects it.
fn read(field: &MergeField, kind: MergeFieldKind) -> Result<Value, String> {
    super::merge_doc_value(field, kind).map_err(|error| error.to_string())
}

/// Admit `accepted` then `attempt` into a fresh field through `path` (`pull`, `checkpoint` or
/// `hydrate`), and report `{admission, code?, before, after, reopened, inert}`: `reopened` is the
/// field hydrated again from exactly what it holds, and `inert` lists the reasons it names. A
/// history that cannot be staged at all is `{error}`.
pub(crate) fn attempt(kind: &str, path: &str, accepted: &[Vec<u8>], attempt: &[Vec<u8>]) -> Value {
    let (Ok(kind), Some(path)) = (
        serde_json::from_value::<MergeFieldKind>(Value::from(kind)),
        Path::decode(path),
    ) else {
        return json!({ "error": format!("no field kind {kind} or ingest path {path}") });
    };
    let mut field = MergeField::default();
    if let Err(error) = path.history(&mut field, kind, accepted) {
        return json!({ "error": format!("accepted prefix refused: {error}") });
    }
    let before = match read(&field, kind) {
        Ok(value) => value,
        Err(error) => return json!({ "error": format!("accepted prefix unreadable: {error}") }),
    };
    let mut working = field.fork();
    let admitted = path.attempt(&mut working, kind, attempt);
    if admitted.is_ok() {
        field = working;
    }
    let after = match read(&field, kind) {
        Ok(value) => value,
        Err(error) => {
            return json!({ "error": format!("field unreadable after the attempt: {error}") })
        }
    };
    let mut reopened = MergeField::default();
    let held = accepted.iter().chain(
        admitted
            .is_ok()
            .then_some(attempt.iter())
            .into_iter()
            .flatten(),
    );
    for frame in held {
        if let Err(error) = reopened.admit_hydrated(kind, frame) {
            return json!({ "error": format!("reopening what the field holds failed: {error}") });
        }
    }
    let reopened = match read(&reopened, kind) {
        Ok(value) => value,
        Err(error) => return json!({ "error": format!("reopened field unreadable: {error}") }),
    };
    let inert = field
        .inert(kind)
        .map(|inert| {
            inert
                .iter()
                .filter_map(|(_, reason)| serde_json::to_value(reason).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let code = match &admitted {
        Err(crate::StorageError::Inadmissible(refusal)) => Value::from(refusal.code()),
        Err(error) => Value::from(error.to_string()),
        Ok(()) => Value::Null,
    };
    json!({
        "admission": if admitted.is_ok() { "admitted" } else { "refused" },
        "code": code,
        "before": before,
        "after": after,
        "reopened": reopened,
        "inert": inert,
    })
}
